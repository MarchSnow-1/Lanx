//! 传输抽象：按绝对截止时间设置剩余超时的 TCP 包装、缓冲连接与明文/TLS 统一流类型
//! Transport abstraction: a TCP wrapper that sets the remaining timeout from an absolute deadline, a buffered connection and a unified plain/TLS stream type

use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// 根据时长计算绝对截止时间，加法溢出时退到一年后的保守上限
/// Compute an absolute deadline from a duration, falling back to a conservative one-year ceiling when the addition overflows
pub(crate) fn deadline_after(duration: Duration) -> Instant {
    match Instant::now().checked_add(duration) {
        Some(deadline) => deadline,
        None => Instant::now() + Duration::from_secs(365 * 24 * 3600),
    }
}

/// 包装 TCP 流，在每次阻塞读写前按当前绝对截止时间设置剩余超时
/// Wrap a TCP stream and set the remaining timeout from the current absolute deadline before every blocking read or write
pub(crate) struct TimedTcp {
    inner: TcpStream,
    deadline: Option<Instant>,
}

impl TimedTcp {
    /// 包装一个 TCP 流，初始不设置截止时间
    /// Wrap a TCP stream with no initial deadline
    pub(crate) fn new(inner: TcpStream) -> Self {
        Self {
            inner,
            deadline: None,
        }
    }

    /// 设置绝对截止时间，None 表示不按截止时间调整套接字超时
    /// Set the absolute deadline; None leaves socket timeouts unchanged
    pub(crate) fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
    }

    /// 计算距截止时间剩余的时长，已过期时返回 TimedOut 错误
    /// Compute the remaining time until the deadline, returning a TimedOut error once it has passed
    fn remaining(&self) -> io::Result<Option<Duration>> {
        let Some(deadline) = self.deadline else {
            return Ok(None);
        };
        let now = Instant::now();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "absolute deadline elapsed",
            ));
        }
        // 至少保留 1ms，避免平台把不足 1ms 的超时截断为 0 而改变阻塞语义
        // Keep at least 1ms so platforms that truncate sub-millisecond timeouts to 0 do not change the blocking semantics
        Ok(Some(
            deadline
                .saturating_duration_since(now)
                .max(Duration::from_millis(1)),
        ))
    }

    /// 在下一次读之前把读超时设置为剩余时间
    /// Set the read timeout to the remaining time before the next read
    fn apply_read_timeout(&self) -> io::Result<()> {
        if let Some(remaining) = self.remaining()? {
            self.inner.set_read_timeout(Some(remaining))?;
        }
        Ok(())
    }

    /// 在下一次写之前把写超时设置为剩余时间
    /// Set the write timeout to the remaining time before the next write
    fn apply_write_timeout(&self) -> io::Result<()> {
        if let Some(remaining) = self.remaining()? {
            self.inner.set_write_timeout(Some(remaining))?;
        }
        Ok(())
    }
}

impl Read for TimedTcp {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.apply_read_timeout()?;
        self.inner.read(buf)
    }
}

impl Write for TimedTcp {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.apply_write_timeout()?;
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.apply_write_timeout()?;
        self.inner.flush()
    }
}

/// 明文 TCP 与可选 TLS 流组成的统一传输流，底层均为按截止时间计时的 TCP 包装
/// Unified transport stream made of plain TCP and optional TLS flows, both over the deadline-aware TCP wrapper
pub(crate) enum Stream {
    /// 明文 TCP 流
    /// Plain TCP stream
    Plain(TimedTcp),
    /// 客户端侧 TLS 流
    /// Client-side TLS stream
    #[cfg(feature = "tls")]
    TlsClient(Box<rustls::StreamOwned<rustls::ClientConnection, TimedTcp>>),
    /// 服务端侧 TLS 流
    /// Server-side TLS stream
    #[cfg(feature = "tls")]
    TlsServer(Box<rustls::StreamOwned<rustls::ServerConnection, TimedTcp>>),
}

impl Stream {
    /// 包装明文 TCP 流
    /// Wrap a plain TCP stream
    #[cfg(test)]
    pub(crate) fn plain(stream: TcpStream) -> Self {
        Stream::Plain(TimedTcp::new(stream))
    }

    /// 包装已经附带截止时间的明文 TCP 流
    /// Wrap a plain TCP stream that already carries its deadline
    pub(crate) fn plain_timed(stream: TimedTcp) -> Self {
        Stream::Plain(stream)
    }

    /// 包装已完成握手的客户端 TLS 流
    /// Wrap a client TLS stream whose handshake has completed
    #[cfg(feature = "tls")]
    pub(crate) fn tls_client(
        stream: rustls::StreamOwned<rustls::ClientConnection, TimedTcp>,
    ) -> Self {
        Stream::TlsClient(Box::new(stream))
    }

    /// 包装已完成握手流程所需状态的服务端 TLS 流
    /// Wrap a server TLS stream ready for the handshake
    #[cfg(feature = "tls")]
    pub(crate) fn tls_server(
        stream: rustls::StreamOwned<rustls::ServerConnection, TimedTcp>,
    ) -> Self {
        Stream::TlsServer(Box::new(stream))
    }

    /// 为整个流设置绝对截止时间，后续每次阻塞读写都会按剩余时间调整超时
    /// Set the absolute deadline of the whole stream; later blocking reads and writes adjust timeouts to the remaining time
    pub(crate) fn set_deadline(&mut self, deadline: Option<Instant>) {
        match self {
            Stream::Plain(stream) => stream.set_deadline(deadline),
            #[cfg(feature = "tls")]
            Stream::TlsClient(stream) => stream.sock.set_deadline(deadline),
            #[cfg(feature = "tls")]
            Stream::TlsServer(stream) => stream.sock.set_deadline(deadline),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(stream) => stream.read(buf),
            #[cfg(feature = "tls")]
            Stream::TlsClient(stream) => stream.read(buf),
            #[cfg(feature = "tls")]
            Stream::TlsServer(stream) => stream.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(stream) => stream.write(buf),
            #[cfg(feature = "tls")]
            Stream::TlsClient(stream) => stream.write(buf),
            #[cfg(feature = "tls")]
            Stream::TlsServer(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Plain(stream) => stream.flush(),
            #[cfg(feature = "tls")]
            Stream::TlsClient(stream) => stream.flush(),
            #[cfg(feature = "tls")]
            Stream::TlsServer(stream) => stream.flush(),
        }
    }
}

/// 带读缓冲的连接包装，读取走 BufReader，写入直达底层流，握手后剩余的已读字节保留在缓冲中
/// Connection wrapper with a read buffer; reads go through the BufReader, writes go to the underlying stream, and bytes already read after a handshake stay buffered
pub(crate) struct ConnIo {
    reader: BufReader<Stream>,
    pending: Vec<u8>,
    pending_pos: usize,
}

impl ConnIo {
    /// 用默认读缓冲大小包装底层流
    /// Wrap an underlying stream with the default read buffer size
    pub(crate) fn new(stream: Stream) -> Self {
        Self::with_pending(stream, Vec::new(), 0)
    }

    /// 包装底层流并保留异步阶段已预读但未消费的字节
    /// Wrap an underlying stream while preserving bytes pre-read during the async phase
    pub(crate) fn with_pending(stream: Stream, pending: Vec<u8>, pending_pos: usize) -> Self {
        let pending = if pending_pos < pending.len() {
            pending
        } else {
            Vec::new()
        };
        let pending_pos = if pending.is_empty() { 0 } else { pending_pos };
        Self {
            reader: BufReader::with_capacity(8192, stream),
            pending,
            pending_pos,
        }
    }

    /// 设置底层流的绝对截止时间
    /// Set the absolute deadline of the underlying stream
    pub(crate) fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.reader.get_mut().set_deadline(deadline);
    }
}

impl Read for ConnIo {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pending_pos < self.pending.len() {
            let avail = &self.pending[self.pending_pos..];
            let n = avail.len().min(buf.len());
            buf[..n].copy_from_slice(&avail[..n]);
            self.pending_pos += n;
            if self.pending_pos == self.pending.len() {
                self.pending.clear();
                self.pending_pos = 0;
            }
            return Ok(n);
        }
        self.reader.read(buf)
    }
}

impl Write for ConnIo {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.reader.get_mut().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.reader.get_mut().flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn conn_io_with_pending_reads_prefixed_bytes_before_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let mut client = TcpStream::connect(addr).expect("connect");
        let (server, _) = listener.accept().expect("accept");
        client.write_all(b"world").expect("write stream body");
        drop(client);

        let mut io = ConnIo::with_pending(Stream::plain(server), b"XXhello ".to_vec(), 2);
        let mut out = Vec::new();
        io.read_to_end(&mut out).expect("read all");
        assert_eq!(out, b"hello world");
    }
}
