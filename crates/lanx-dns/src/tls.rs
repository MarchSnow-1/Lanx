//! TLS 与带截止时间的 TCP 流：rustls 使用内置 webpki 根与 ring 提供者，证书与 IP/域名身份校验由 rustls 强制执行且不提供关闭开关
//! TLS and deadline-bounded TCP streams: rustls uses built-in webpki roots and the ring provider, and rustls enforces certificate and IP/name identity checks with no switch to disable them

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use crate::error::AttemptError;

/// 客户端 TLS 配置的使用场景，决定 ALPN 与允许的 TLS 版本
/// Usage scenario of a client TLS configuration, deciding ALPN and allowed TLS versions
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TlsMode {
    /// DoH 与 trace 请求使用的 HTTP/1.1
    /// HTTP/1.1 used by DoH and trace requests
    Http11,
    /// DoT 使用的 TLS 流
    /// TLS stream used by DoT
    Dot,
    /// DoQ 使用的 QUIC 加密层，只有 TLS 1.3
    /// QUIC crypto layer used by DoQ, TLS 1.3 only
    Doq,
}

/// 按传输模式缓存已构建的 rustls 客户端配置，避免并发探测重复克隆根证书库
/// Cache built rustls client configurations by transport mode so concurrent probes do not clone the root store repeatedly
#[derive(Default)]
struct ClientConfigCache {
    http11: Mutex<Option<Arc<ClientConfig>>>,
    dot: Mutex<Option<Arc<ClientConfig>>>,
    doq: Mutex<Option<Arc<ClientConfig>>>,
}

impl ClientConfigCache {
    fn slot(&self, mode: TlsMode) -> &Mutex<Option<Arc<ClientConfig>>> {
        match mode {
            TlsMode::Http11 => &self.http11,
            TlsMode::Dot => &self.dot,
            TlsMode::Doq => &self.doq,
        }
    }
}

/// TLS 信任根集合；公共入口使用内置 webpki 根，测试入口可以换成测试 CA
/// TLS trust anchors; public entry points use built-in webpki roots while the test entry point can substitute a test CA
#[derive(Clone)]
pub(crate) struct TlsSettings {
    roots: Arc<RootCertStore>,
    cache: Arc<ClientConfigCache>,
}

impl TlsSettings {
    /// 使用兼容性较广的内置 webpki 根构建默认设置并全进程复用，不读取操作系统证书库
    /// Build default settings with the portable built-in webpki roots and reuse them process-wide without reading the operating system trust store
    pub(crate) fn builtin() -> Self {
        static BUILTIN: OnceLock<TlsSettings> = OnceLock::new();
        BUILTIN
            .get_or_init(|| {
                let mut roots = RootCertStore::empty();
                roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
                Self {
                    roots: Arc::new(roots),
                    cache: Arc::new(ClientConfigCache::default()),
                }
            })
            .clone()
    }

    /// 用给定信任根构建设置，供离线测试注入测试 CA
    /// Build settings from given trust anchors, used by offline tests to inject a test CA
    #[cfg(test)]
    pub(crate) fn from_roots(roots: RootCertStore) -> Self {
        Self {
            roots: Arc::new(roots),
            cache: Arc::new(ClientConfigCache::default()),
        }
    }

    /// 返回指定场景共享的 rustls 客户端配置，按模式首次构建后复用同一 Arc
    /// Return the shared rustls client configuration for a scenario, building it once per mode and reusing the same Arc
    pub(crate) fn client_config(&self, mode: TlsMode) -> Result<Arc<ClientConfig>, AttemptError> {
        let mut guard = self
            .cache
            .slot(mode)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(config) = guard.as_ref() {
            return Ok(Arc::clone(config));
        }
        let config = self.build_client_config(mode)?;
        *guard = Some(Arc::clone(&config));
        Ok(config)
    }

    /// 生成指定场景的 rustls 客户端配置，根证书与身份校验使用 rustls 默认的安全行为
    /// Build the rustls client configuration for a scenario, keeping rustls default secure root and identity verification
    fn build_client_config(&self, mode: TlsMode) -> Result<Arc<ClientConfig>, AttemptError> {
        let versions: &[&'static rustls::SupportedProtocolVersion] = match mode {
            TlsMode::Doq => &[&rustls::version::TLS13],
            TlsMode::Http11 | TlsMode::Dot => &[&rustls::version::TLS13, &rustls::version::TLS12],
        };
        let builder = ClientConfig::builder_with_provider(crypto_provider())
            .with_protocol_versions(versions)
            .map_err(|_| AttemptError::Failed)?;
        let mut config = builder
            .with_root_certificates(Arc::clone(&self.roots))
            .with_no_client_auth();
        config.alpn_protocols = match mode {
            TlsMode::Http11 => vec![b"http/1.1".to_vec()],
            TlsMode::Dot => vec![b"dot".to_vec()],
            TlsMode::Doq => vec![b"doq".to_vec()],
        };
        Ok(Arc::new(config))
    }
}

/// 固定使用 ring 密码提供者；该入口的弃用提示只与缺少后量子算法有关，与证书校验无关
/// Use the ring crypto provider; its deprecation notice only concerns the lack of post-quantum algorithms, not certificate verification
#[allow(deprecated)]
fn crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    static PROVIDER: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    Arc::clone(PROVIDER.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider())))
}

/// 已建立客户端的 TLS 流类型
/// Type of an established client TLS stream
pub(crate) type TlsStream = StreamOwned<ClientConnection, DeadlineTcp>;

/// 连接目标 IP 并完成 TLS 握手；server_name 为 IP 地址时 rustls 校验证书的 IP SAN 且不发送 SNI
/// Connect to the target IP and complete the TLS handshake; when server_name is an IP address rustls checks the certificate IP SAN and sends no SNI
pub(crate) fn open_tls(
    mode: TlsMode,
    addr: SocketAddr,
    server_name: ServerName<'static>,
    deadline: Instant,
    settings: &TlsSettings,
) -> Result<TlsStream, AttemptError> {
    let tcp = DeadlineTcp::connect(addr, deadline)?;
    let config = settings.client_config(mode)?;
    let connection =
        ClientConnection::new(config, server_name).map_err(|_| AttemptError::Failed)?;
    let mut stream = StreamOwned::new(connection, tcp);
    loop {
        if !stream.conn.is_handshaking() {
            break;
        }
        let (read, written) = stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(map_io_error)?;
        if read == 0 && written == 0 && stream.conn.is_handshaking() {
            return Err(AttemptError::Failed);
        }
    }
    Ok(stream)
}

/// 构造 IP 地址的 TLS 服务端名称，交给 rustls 做 IP SAN 校验
/// Build a TLS server name from an IP address for rustls IP SAN verification
pub(crate) fn ip_server_name(ip: IpAddr) -> ServerName<'static> {
    ServerName::IpAddress(ip.into())
}

/// 构造 DNS 名称的 TLS 服务端名称，供 trace 请求校验目标证书
/// Build a TLS server name from a DNS name, used by trace requests to verify the target certificate
pub(crate) fn dns_server_name(host: &str) -> Result<ServerName<'static>, AttemptError> {
    ServerName::try_from(host.to_ascii_lowercase()).map_err(|_| AttemptError::Failed)
}

/// 把 IO 错误映射为内部尝试类别；超时类错误统一为 Timeout，其余为 Failed
/// Map IO errors to internal attempt categories; timeout-like errors become Timeout and others become Failed
pub(crate) fn map_io_error(error: io::Error) -> AttemptError {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => AttemptError::Timeout,
        _ => AttemptError::Failed,
    }
}

/// 在每次读写前按绝对截止时间设置 socket 超时的 TCP 流
/// TCP stream that sets the socket timeout from an absolute deadline before each read or write
pub(crate) struct DeadlineTcp {
    inner: TcpStream,
    deadline: Instant,
}

impl DeadlineTcp {
    /// 在截止时间允许的剩余时间内连接目标 IP，连接失败按超时或普通失败归类
    /// Connect to the target IP within the remaining time before the deadline, classifying failures as timeout or ordinary failure
    fn connect(addr: SocketAddr, deadline: Instant) -> Result<Self, AttemptError> {
        let remaining = remaining_or_timeout(deadline)?;
        let inner = TcpStream::connect_timeout(&addr, remaining).map_err(map_io_error)?;
        let _ = inner.set_nodelay(true);
        Ok(Self { inner, deadline })
    }

    /// 计算距离截止时间的剩余时间，至少保留 1 毫秒供系统调用使用，已经过期时返回 Timeout
    /// Compute the time remaining before the deadline, keeping at least 1 millisecond for system calls and returning Timeout once expired
    fn remaining_timeout(&self) -> Result<Duration, AttemptError> {
        let remaining = remaining_or_timeout(self.deadline)?;
        Ok(remaining.max(Duration::from_millis(1)))
    }
}

/// 计算距离截止时间的剩余时间，已经过期时返回 Timeout
/// Compute the time remaining before the deadline, returning Timeout once expired
pub(crate) fn remaining_or_timeout(deadline: Instant) -> Result<Duration, AttemptError> {
    let now = Instant::now();
    if now >= deadline {
        Err(AttemptError::Timeout)
    } else {
        Ok(deadline - now)
    }
}

impl Read for DeadlineTcp {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let timeout = self
            .remaining_timeout()
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "deadline reached"))?;
        self.inner.set_read_timeout(Some(timeout))?;
        match self.inner.read(buffer) {
            Ok(read) => Ok(read),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "read deadline reached",
                ))
            }
            Err(error) => Err(error),
        }
    }
}

impl Write for DeadlineTcp {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let timeout = self
            .remaining_timeout()
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "deadline reached"))?;
        self.inner.set_write_timeout(Some(timeout))?;
        match self.inner.write(buffer) {
            Ok(written) => Ok(written),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "write deadline reached",
                ))
            }
            Err(error) => Err(error),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_client_config_per_tls_mode() {
        let settings = TlsSettings::builtin();
        let http_first = settings.client_config(TlsMode::Http11).expect("http11");
        let http_second = settings
            .clone()
            .client_config(TlsMode::Http11)
            .expect("http11 cached");
        let dot_first = settings.client_config(TlsMode::Dot).expect("dot");
        let doq_first = settings.client_config(TlsMode::Doq).expect("doq");
        assert!(Arc::ptr_eq(&http_first, &http_second));
        assert!(!Arc::ptr_eq(&http_first, &dot_first));
        assert!(!Arc::ptr_eq(&http_first, &doq_first));
        assert!(!Arc::ptr_eq(&dot_first, &doq_first));
    }
}
