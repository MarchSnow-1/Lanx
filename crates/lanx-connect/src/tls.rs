//! 可选 TLS 传输：rustls 0.23 与 aws-lc-rs（支持混合后量子密钥交换并兼容常规 TLS），强制证书与主机名校验，不提供跳过校验的开关
//! Optional TLS transport: rustls 0.23 with aws-lc-rs (hybrid post-quantum key exchange with standard TLS fallback), mandatory certificate and hostname verification, no switch to skip verification

use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime};

use rustls::pki_types::ServerName;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};

use crate::error::ConnectError;
use crate::transport::{Stream, TimedTcp};

/// 使用 aws-lc-rs 密码提供者以支持混合后量子密钥交换（X25519MLKEM768），对端不支持时自动回退到常规 TLS
/// Use the aws-lc-rs crypto provider for hybrid post-quantum key exchange (X25519MLKEM768), falling back to standard TLS when peers do not support it
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// 生成客户端 TLS 配置；Some 时只信任该 CA 证书，None 时使用 webpki-roots 内置根
/// Build the client TLS configuration; Some trusts only that CA certificate, None uses the built-in webpki-roots anchors
pub(crate) fn client_config(ca_cert_pem: Option<&[u8]>) -> Result<Arc<ClientConfig>, ConnectError> {
    let mut roots = RootCertStore::empty();
    match ca_cert_pem {
        Some(pem) => {
            let mut reader = Cursor::new(pem);
            let mut added = 0usize;
            for certificate in rustls_pemfile::certs(&mut reader) {
                let certificate =
                    certificate.map_err(|_| ConnectError::Tls("invalid ca certificate"))?;
                roots
                    .add(certificate)
                    .map_err(|_| ConnectError::Tls("unusable ca certificate"))?;
                added += 1;
            }
            if added == 0 {
                return Err(ConnectError::Tls("no ca certificate found"));
            }
        }
        None => {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
    }
    let builder = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|_| ConnectError::Tls("tls protocol settings failed"))?;
    Ok(Arc::new(
        builder.with_root_certificates(roots).with_no_client_auth(),
    ))
}

/// 可定时热加载的 PEM 证书解析器：到期后按 mtime 检查并在解析成功时原子替换，失败保留旧证书
/// Reloadable PEM certificate resolver: checks file mtime after the reload interval and swaps atomically on success, keeping the previous cert on error
#[derive(Debug)]
pub struct ReloadableCertResolver {
    cert_path: PathBuf,
    key_path: PathBuf,
    state: RwLock<CertReloadState>,
}

#[derive(Debug)]
struct CertReloadState {
    key: Arc<CertifiedKey>,
    interval: Duration,
    last_check: Instant,
    cert_mtime: Option<SystemTime>,
    key_mtime: Option<SystemTime>,
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
}

fn read_pem_limited(path: &Path, label: &'static str) -> Result<Vec<u8>, ConnectError> {
    const MAX_PEM_BYTES: u64 = 4 * 1024 * 1024;
    let meta = fs::metadata(path).map_err(|_| ConnectError::Tls(label))?;
    if meta.len() > MAX_PEM_BYTES {
        return Err(ConnectError::Tls(label));
    }
    fs::read(path).map_err(|_| ConnectError::Tls(label))
}

fn certified_key_from_pem(
    cert_pem: &[u8],
    key_pem: &[u8],
) -> Result<Arc<CertifiedKey>, ConnectError> {
    let mut cert_reader = Cursor::new(cert_pem);
    let mut certificates = Vec::new();
    for certificate in rustls_pemfile::certs(&mut cert_reader) {
        certificates
            .push(certificate.map_err(|_| ConnectError::Tls("invalid server certificate"))?);
    }
    if certificates.is_empty() {
        return Err(ConnectError::Tls("no server certificate found"));
    }
    let mut key_reader = Cursor::new(key_pem);
    let key = rustls_pemfile::private_key(&mut key_reader)
        .map_err(|_| ConnectError::Tls("invalid server private key"))?
        .ok_or(ConnectError::Tls("no server private key found"))?;
    let signing_key = provider()
        .key_provider
        .load_private_key(key)
        .map_err(|_| ConnectError::Tls("invalid server private key"))?;
    Ok(Arc::new(CertifiedKey::new(certificates, signing_key)))
}

impl ReloadableCertResolver {
    /// 从磁盘路径与初始 PEM 字节构造热加载解析器
    /// Build a reloadable resolver from disk paths and initially loaded PEM bytes
    pub fn new(
        cert_path: PathBuf,
        key_path: PathBuf,
        cert_pem: &[u8],
        key_pem: &[u8],
        interval: Duration,
    ) -> Result<Self, ConnectError> {
        let key = certified_key_from_pem(cert_pem, key_pem)?;
        let cert_mtime = file_mtime(&cert_path);
        let key_mtime = file_mtime(&key_path);
        Ok(Self {
            cert_path,
            key_path,
            state: RwLock::new(CertReloadState {
                key,
                interval,
                last_check: Instant::now(),
                cert_mtime,
                key_mtime,
            }),
        })
    }

    /// 动态更新证书检查间隔
    /// Update the certificate reload check interval dynamically
    pub fn set_interval(&self, interval: Duration) {
        if let Ok(mut guard) = self.state.write() {
            guard.interval = interval;
        }
    }

    /// 立即检查证书文件是否变化并在成功时热替换，返回是否加载了新证书
    /// Check the certificate files immediately and swap on success, returning whether a new certificate was loaded
    pub fn reload_if_changed(&self) -> bool {
        let (old_cert_mtime, old_key_mtime) = match self.state.read() {
            Ok(guard) => (guard.cert_mtime, guard.key_mtime),
            Err(_) => return false,
        };
        let new_cert_mtime = file_mtime(&self.cert_path);
        let new_key_mtime = file_mtime(&self.key_path);
        if new_cert_mtime.is_some()
            && new_key_mtime.is_some()
            && new_cert_mtime == old_cert_mtime
            && new_key_mtime == old_key_mtime
        {
            if let Ok(mut guard) = self.state.write() {
                guard.last_check = Instant::now();
            }
            return false;
        }
        let cert_pem = match read_pem_limited(&self.cert_path, "failed to read server certificate")
        {
            Ok(bytes) => bytes,
            Err(_) => {
                eprintln!(
                    "lanx-server: failed to reload TLS certificate from {}; keeping previous certificate",
                    self.cert_path.display()
                );
                if let Ok(mut guard) = self.state.write() {
                    guard.last_check = Instant::now();
                }
                return false;
            }
        };
        let key_pem = match read_pem_limited(&self.key_path, "failed to read server private key") {
            Ok(bytes) => bytes,
            Err(_) => {
                eprintln!(
                    "lanx-server: failed to reload TLS private key from {}; keeping previous certificate",
                    self.key_path.display()
                );
                if let Ok(mut guard) = self.state.write() {
                    guard.last_check = Instant::now();
                }
                return false;
            }
        };
        match certified_key_from_pem(&cert_pem, &key_pem) {
            Ok(next_key) => {
                if let Ok(mut guard) = self.state.write() {
                    guard.key = next_key;
                    guard.cert_mtime = new_cert_mtime;
                    guard.key_mtime = new_key_mtime;
                    guard.last_check = Instant::now();
                }
                println!(
                    "lanx-server: reloaded TLS certificate from {}",
                    self.cert_path.display()
                );
                true
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: rejected reloaded TLS certificate ({error}); keeping previous certificate"
                );
                if let Ok(mut guard) = self.state.write() {
                    guard.last_check = Instant::now();
                }
                false
            }
        }
    }
}

impl ResolvesServerCert for ReloadableCertResolver {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let should_check = match self.state.read() {
            Ok(guard) => {
                if guard.last_check.elapsed() < guard.interval {
                    return Some(Arc::clone(&guard.key));
                }
                true
            }
            Err(_) => return None,
        };
        if should_check {
            let _ = self.reload_if_changed();
        }
        self.state.read().ok().map(|guard| Arc::clone(&guard.key))
    }
}

/// 为服务端 TLS 配置启用会话恢复（TLS 1.3 无状态 Ticket 与 TLS 1.2 内存会话缓存），降低短连接重连的完整握手开销
/// Enable session resumption on the server TLS config (TLS 1.3 stateless tickets and TLS 1.2 in-memory cache) to reduce full handshakes on short reconnects
fn enable_session_resumption(config: &mut ServerConfig) {
    config.session_storage = rustls::server::ServerSessionMemoryCache::new(4096);
    if let Ok(ticketer) = rustls::crypto::aws_lc_rs::Ticketer::new() {
        config.ticketer = ticketer;
    }
}

/// 生成服务端 TLS 配置，证书链与私钥都从 PEM 字节加载，缺失或非法时返回错误
/// Build the server TLS configuration; certificate chain and private key are loaded from PEM bytes and missing or invalid input returns an error
pub(crate) fn server_config(
    cert_pem: &[u8],
    key_pem: &[u8],
) -> Result<Arc<ServerConfig>, ConnectError> {
    let mut cert_reader = Cursor::new(cert_pem);
    let mut certificates = Vec::new();
    for certificate in rustls_pemfile::certs(&mut cert_reader) {
        certificates
            .push(certificate.map_err(|_| ConnectError::Tls("invalid server certificate"))?);
    }
    if certificates.is_empty() {
        return Err(ConnectError::Tls("no server certificate found"));
    }
    let mut key_reader = Cursor::new(key_pem);
    let key = rustls_pemfile::private_key(&mut key_reader)
        .map_err(|_| ConnectError::Tls("invalid server private key"))?
        .ok_or(ConnectError::Tls("no server private key found"))?;
    let builder = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|_| ConnectError::Tls("tls protocol settings failed"))?;
    let mut config = builder
        .with_no_client_auth()
        .with_single_cert(certificates, key)
        .map_err(|_| ConnectError::Tls("server certificate and private key do not match"))?;
    enable_session_resumption(&mut config);
    Ok(Arc::new(config))
}

/// 使用热加载证书解析器构建服务端 TLS 配置
/// Build the server TLS configuration backed by a reloadable certificate resolver
pub(crate) fn server_config_from_resolver(
    resolver: Arc<ReloadableCertResolver>,
) -> Result<Arc<ServerConfig>, ConnectError> {
    let builder = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|_| ConnectError::Tls("tls protocol settings failed"))?;
    let mut config = builder.with_no_client_auth().with_cert_resolver(resolver);
    enable_session_resumption(&mut config);
    Ok(Arc::new(config))
}

/// 在已设置绝对截止时间的 TCP 流上完成客户端 TLS 握手，主机名与证书校验失败返回 Tls 错误
/// Complete the client TLS handshake over a TCP stream that already carries an absolute deadline; hostname or certificate verification failures return a Tls error
pub(crate) fn connect(
    tcp: TimedTcp,
    host: &str,
    config: Arc<ClientConfig>,
) -> Result<Stream, ConnectError> {
    let server_name = ServerName::try_from(host.to_ascii_lowercase())
        .map_err(|_| ConnectError::Tls("invalid server name for tls"))?;
    let connection = ClientConnection::new(config, server_name)
        .map_err(|_| ConnectError::Tls("tls client setup failed"))?;
    let mut stream = StreamOwned::new(connection, tcp);
    loop {
        if !stream.conn.is_handshaking() {
            break;
        }
        let (read, written) = stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(handshake_error)?;
        if read == 0 && written == 0 && stream.conn.is_handshaking() {
            return Err(ConnectError::Tls("tls handshake made no progress"));
        }
    }
    Ok(Stream::tls_client(stream))
}

/// 在已设置绝对截止时间的 TCP 流上完成服务端 TLS 握手
/// Complete the server TLS handshake over a TCP stream that already carries an absolute deadline
pub(crate) fn accept(tcp: TimedTcp, config: Arc<ServerConfig>) -> Result<Stream, ConnectError> {
    let connection =
        ServerConnection::new(config).map_err(|_| ConnectError::Tls("tls server setup failed"))?;
    let mut stream = StreamOwned::new(connection, tcp);
    loop {
        if !stream.conn.is_handshaking() {
            break;
        }
        let (read, written) = stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(handshake_error)?;
        if read == 0 && written == 0 && stream.conn.is_handshaking() {
            return Err(ConnectError::Tls("tls handshake made no progress"));
        }
    }
    Ok(Stream::tls_server(stream))
}

/// 把握手错误归为超时或通用 TLS 失败，不转发底层细节
/// Classify handshake errors as timeout or generic TLS failure without forwarding underlying details
fn handshake_error(error: io::Error) -> ConnectError {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
            ConnectError::Timeout("tls handshake timed out")
        }
        _ => ConnectError::Tls("handshake or certificate verification failed"),
    }
}
