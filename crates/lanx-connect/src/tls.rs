//! 可选 TLS 传输：rustls 0.23 与 ring，强制证书与主机名校验，不提供跳过校验的开关
//! Optional TLS transport: rustls 0.23 with ring, mandatory certificate and hostname verification, no switch to skip verification

use std::io::{self, Cursor};
use std::sync::Arc;

use rustls::pki_types::ServerName;
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};

use crate::error::ConnectError;
use crate::transport::{Stream, TimedTcp};

/// 固定使用 ring 密码提供者；rustls 对该入口的弃用提示与缺少后量子算法有关
/// Use the ring crypto provider; rustls marks this entry deprecated for lacking post-quantum algorithms
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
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
    let config = builder
        .with_no_client_auth()
        .with_single_cert(certificates, key)
        .map_err(|_| ConnectError::Tls("server certificate and private key do not match"))?;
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
