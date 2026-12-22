//! 基于 tokio 的异步 TCP 与可选 rustls 服务端连接读写辅助，保持 `#![forbid(unsafe_code)]`
//! Async TCP and optional rustls server I/O helpers built on tokio, keeping `#![forbid(unsafe_code)]`

use std::io::{self, Cursor};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::http::HeadError;

/// 丢弃认证失败或 503 请求体时的字节上限（16 KiB）
/// Byte budget for discarding unauthorized or 503 request bodies (16 KiB)
const DRAIN_MAX_BYTES: usize = 16 * 1024;
/// 丢弃请求体的时间上限（200 ms）
/// Time budget for discarding request bodies (200 ms)
const DRAIN_BUDGET: Duration = Duration::from_millis(200);

/// 异步服务端连接封装：明文直接读写 `TcpStream`，TLS 通过 `rustls::ServerConnection` 手动驱动加解密缓冲
/// Async server connection wrapper: plain reads/writes `TcpStream` directly; TLS drives `rustls::ServerConnection` buffers
pub(crate) enum AsyncConn {
    Plain {
        stream: TcpStream,
        /// 已从套接字预读但尚未消费的字节（例如请求头与正文同包到达时的正文前缀）
        /// Pre-read bytes not yet consumed (e.g. body prefix arriving in the same packet as headers)
        pending: Vec<u8>,
        pending_pos: usize,
    },
    #[cfg(feature = "tls")]
    Tls {
        stream: TcpStream,
        conn: Box<rustls::ServerConnection>,
        read_buf: Vec<u8>,
        write_buf: Vec<u8>,
        pending: Vec<u8>,
        pending_pos: usize,
        eof: bool,
    },
}

impl AsyncConn {
    pub(crate) fn plain(stream: TcpStream) -> Self {
        Self::Plain {
            stream,
            pending: Vec::new(),
            pending_pos: 0,
        }
    }

    #[cfg(feature = "tls")]
    pub(crate) async fn accept_tls(
        mut stream: TcpStream,
        config: std::sync::Arc<rustls::ServerConfig>,
    ) -> io::Result<Self> {
        let mut conn = Box::new(
            rustls::ServerConnection::new(config)
                .map_err(|_| io::Error::other("tls server setup failed"))?,
        );
        let mut read_buf = vec![0u8; 16 * 1024];
        let mut write_buf = Vec::with_capacity(4096);
        let mut eof = false;

        while conn.is_handshaking() {
            flush_tls_writes(&mut stream, &mut conn, &mut write_buf).await?;
            if !conn.is_handshaking() {
                break;
            }
            if conn.wants_read() {
                let n = read_tls_once(&mut stream, &mut conn, &mut read_buf).await?;
                if n == 0 {
                    eof = true;
                    break;
                }
                conn.process_new_packets()
                    .map_err(|_| io::Error::other("tls handshake failed"))?;
            }
        }
        flush_tls_writes(&mut stream, &mut conn, &mut write_buf).await?;
        if conn.is_handshaking() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "tls handshake incomplete",
            ));
        }
        Ok(Self::Tls {
            stream,
            conn,
            read_buf,
            write_buf,
            pending: Vec::new(),
            pending_pos: 0,
            eof,
        })
    }

    pub(crate) async fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain {
                stream,
                pending,
                pending_pos,
            } => {
                if *pending_pos < pending.len() {
                    let avail = &pending[*pending_pos..];
                    let n = avail.len().min(out.len());
                    out[..n].copy_from_slice(&avail[..n]);
                    *pending_pos += n;
                    if *pending_pos == pending.len() {
                        pending.clear();
                        *pending_pos = 0;
                    }
                    return Ok(n);
                }
                stream.read(out).await
            }
            #[cfg(feature = "tls")]
            Self::Tls {
                stream,
                conn,
                read_buf,
                write_buf,
                pending,
                pending_pos,
                eof,
            } => {
                if *pending_pos < pending.len() {
                    let avail = &pending[*pending_pos..];
                    let n = avail.len().min(out.len());
                    out[..n].copy_from_slice(&avail[..n]);
                    *pending_pos += n;
                    if *pending_pos == pending.len() {
                        pending.clear();
                        *pending_pos = 0;
                    }
                    return Ok(n);
                }
                loop {
                    use std::io::Read as _;
                    match conn.reader().read(out) {
                        Ok(n) => return Ok(n),
                        Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                            if *eof {
                                return Ok(0);
                            }
                            flush_tls_writes(stream, conn, write_buf).await?;
                            let n = read_tls_once(stream, conn, read_buf).await?;
                            if n == 0 {
                                *eof = true;
                                let _ = conn.process_new_packets();
                                match conn.reader().read(out) {
                                    Ok(n) => return Ok(n),
                                    Err(e)
                                        if e.kind() == io::ErrorKind::WouldBlock
                                            || e.kind() == io::ErrorKind::UnexpectedEof =>
                                    {
                                        return Ok(0);
                                    }
                                    Err(e) => return Err(e),
                                }
                            }
                            conn.process_new_packets()
                                .map_err(|_| io::Error::other("tls decode failed"))?;
                        }
                        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                        Err(err) => return Err(err),
                    }
                }
            }
        }
    }

    pub(crate) async fn read_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
        let mut filled = 0;
        while filled < buf.len() {
            let n = self.read(&mut buf[filled..]).await?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected eof",
                ));
            }
            filled += n;
        }
        Ok(())
    }

    pub(crate) async fn write_all_and_flush(&mut self, a: &[u8], b: &[u8]) -> io::Result<()> {
        match self {
            Self::Plain { stream, .. } => {
                if !a.is_empty() {
                    stream.write_all(a).await?;
                }
                if !b.is_empty() {
                    stream.write_all(b).await?;
                }
                stream.flush().await
            }
            #[cfg(feature = "tls")]
            Self::Tls {
                stream,
                conn,
                write_buf,
                ..
            } => {
                use std::io::Write as _;
                if !a.is_empty() {
                    conn.writer().write_all(a)?;
                }
                if !b.is_empty() {
                    conn.writer().write_all(b)?;
                }
                conn.writer().flush()?;
                flush_tls_writes(stream, conn, write_buf).await
            }
        }
    }

    pub(crate) async fn read_prefix(&mut self) -> io::Result<Option<[u8; 4]>> {
        let mut prefix = [0u8; 4];
        let mut filled = 0;
        while filled < 4 {
            let n = self.read(&mut prefix[filled..]).await?;
            if n == 0 {
                return Ok(None);
            }
            filled += n;
        }
        Ok(Some(prefix))
    }

    pub(crate) async fn read_http_head(
        &mut self,
        prefix: &[u8; 4],
        max_bytes: usize,
    ) -> Result<Vec<u8>, HeadError> {
        let mut buf = Vec::with_capacity(1024);
        buf.extend_from_slice(prefix);
        if let Some(end) = find_header_end(&buf) {
            self.stash_pending(&buf[end..]);
            buf.truncate(end);
            return Ok(buf);
        }
        let mut chunk = [0u8; 2048];
        loop {
            if buf.len() >= max_bytes {
                return Err(HeadError::TooLarge);
            }
            // 允许最多读取 chunk 大小（但检查头部本身是否超 max_bytes），避免逐字节系统调用
            let n = self.read(&mut chunk).await.map_err(HeadError::Io)?;
            if n == 0 {
                return Err(HeadError::Eof);
            }
            let prev_len = buf.len();
            buf.extend_from_slice(&chunk[..n]);
            let search_from = prev_len.saturating_sub(3);
            if let Some(rel_end) = find_header_end(&buf[search_from..]) {
                let end = search_from + rel_end;
                if end > max_bytes {
                    return Err(HeadError::TooLarge);
                }
                if end < buf.len() {
                    self.stash_pending(&buf[end..]);
                    buf.truncate(end);
                }
                return Ok(buf);
            }
            if buf.len() >= max_bytes {
                return Err(HeadError::TooLarge);
            }
        }
    }

    fn stash_pending(&mut self, rest: &[u8]) {
        if rest.is_empty() {
            return;
        }
        match self {
            Self::Plain {
                pending,
                pending_pos,
                ..
            } => {
                pending.extend_from_slice(rest);
                *pending_pos = 0;
            }
            #[cfg(feature = "tls")]
            Self::Tls {
                pending,
                pending_pos,
                ..
            } => {
                pending.extend_from_slice(rest);
                *pending_pos = 0;
            }
        }
    }

    pub(crate) async fn drain_body(&mut self, declared_length: u64) {
        if declared_length == 0 {
            return;
        }
        let target =
            usize::try_from(declared_length.min(DRAIN_MAX_BYTES as u64)).unwrap_or(DRAIN_MAX_BYTES);
        let _ = tokio::time::timeout(DRAIN_BUDGET, async {
            let mut remaining = target;
            let mut buf = [0u8; 4096];
            while remaining > 0 {
                let want = remaining.min(buf.len());
                match self.read(&mut buf[..want]).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => remaining -= n,
                }
            }
        })
        .await;
    }

    /// 转换为同步阻塞的 `ConnIo`，保留已预读的 `pending` 字节供 WebSocket 升级与 TCP 帧路径复用
    /// Convert into a blocking `ConnIo`, preserving pre-read `pending` bytes for WebSocket upgrade and TCP frame paths
    pub(crate) fn into_blocking(self) -> io::Result<crate::transport::ConnIo> {
        use crate::transport::{ConnIo, Stream, TimedTcp};
        match self {
            Self::Plain {
                stream,
                pending,
                pending_pos,
            } => {
                let std_tcp = stream.into_std()?;
                std_tcp.set_nonblocking(false)?;
                Ok(ConnIo::with_pending(
                    Stream::plain_timed(TimedTcp::new(std_tcp)),
                    pending,
                    pending_pos,
                ))
            }
            #[cfg(feature = "tls")]
            Self::Tls {
                stream,
                conn,
                pending,
                pending_pos,
                ..
            } => {
                let std_tcp = stream.into_std()?;
                std_tcp.set_nonblocking(false)?;
                let owned = rustls::StreamOwned::new(*conn, TimedTcp::new(std_tcp));
                Ok(ConnIo::with_pending(
                    Stream::tls_server(owned),
                    pending,
                    pending_pos,
                ))
            }
        }
    }
}

/// 在字节切片里查找 `\r\n\r\n` 结束位置（返回包含分隔符在内的长度）
/// Locate `\r\n\r\n` in the buffer and return the length including the delimiter
fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

#[cfg(feature = "tls")]
async fn read_tls_once(
    stream: &mut TcpStream,
    conn: &mut rustls::ServerConnection,
    read_buf: &mut [u8],
) -> io::Result<usize> {
    let n = stream.read(read_buf).await?;
    if n == 0 {
        return Ok(0);
    }
    let mut cursor = Cursor::new(&read_buf[..n]);
    while (cursor.position() as usize) < n {
        let consumed = conn.read_tls(&mut cursor)?;
        if consumed == 0 {
            conn.process_new_packets()
                .map_err(|_| io::Error::other("tls decode failed"))?;
            if conn.read_tls(&mut cursor)? == 0 {
                return Err(io::Error::other("tls receive buffer full"));
            }
        }
    }
    Ok(n)
}

#[cfg(feature = "tls")]
async fn flush_tls_writes(
    stream: &mut TcpStream,
    conn: &mut rustls::ServerConnection,
    write_buf: &mut Vec<u8>,
) -> io::Result<()> {
    while conn.wants_write() {
        write_buf.clear();
        conn.write_tls(write_buf)?;
        if !write_buf.is_empty() {
            stream.write_all(write_buf).await?;
        }
    }
    stream.flush().await
}
