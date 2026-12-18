//! 离线测试支持：本机回环上的临时 CA、DoH/DoT/DoQ 与 trace 测试服务器，只在 cfg(test) 下编译
//! Offline test support: temporary CA plus DoH, DoT, DoQ and trace test servers on the loopback interface, compiled only under cfg(test)

#![cfg(test)]

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use hickory_proto::op::{Message, MessageType, OpCode, ResponseCode};
use hickory_proto::rr::rdata::{A, AAAA};
use hickory_proto::rr::{RData, Record, RecordType};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};

use crate::tls::TlsSettings;

/// 测试用 CA 与签发服务端证书的签发者
/// Test CA together with the issuer that signs server certificates
pub(crate) struct TestCa {
    cert_der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
}

impl TestCa {
    /// 生成临时 CA
    /// Generate a temporary CA
    pub(crate) fn new() -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("ca params");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, "Lanx DNS test CA");
        params.key_usages.push(KeyUsagePurpose::DigitalSignature);
        params.key_usages.push(KeyUsagePurpose::KeyCertSign);
        params.key_usages.push(KeyUsagePurpose::CrlSign);
        let key = KeyPair::generate().expect("ca key");
        let cert = params.self_signed(&key).expect("self signed ca");
        let cert_der = cert.der().clone();
        Self {
            cert_der,
            issuer: Issuer::new(params, key),
        }
    }

    /// 生成只信任该测试 CA 的客户端设置
    /// Build client settings trusting only this test CA
    pub(crate) fn settings(&self) -> TlsSettings {
        let mut roots = RootCertStore::empty();
        roots.add(self.cert_der.clone()).expect("add test ca");
        TlsSettings::from_roots(roots)
    }

    /// 签发带指定 SAN 的服务端证书并构造 rustls 服务端配置，tls13_only 为真时只允许 TLS 1.3
    /// Issue a server certificate with the given SANs and build a rustls server configuration, allowing only TLS 1.3 when tls13_only is true
    fn server_config(&self, sans: &[&str], alpn: &[&[u8]], tls13_only: bool) -> Arc<ServerConfig> {
        let mut params =
            CertificateParams::new(sans.iter().map(|san| (*san).to_owned()).collect::<Vec<_>>())
                .expect("server params");
        params
            .distinguished_name
            .push(DnType::CommonName, "example resolver");
        params.key_usages.push(KeyUsagePurpose::DigitalSignature);
        params
            .extended_key_usages
            .push(ExtendedKeyUsagePurpose::ServerAuth);
        let key = KeyPair::generate().expect("server key");
        let cert = params
            .signed_by(&key, &self.issuer)
            .expect("sign server certificate");
        let cert_der = cert.der().clone();
        let key_der: PrivateKeyDer<'static> =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        let versions: &[&'static rustls::SupportedProtocolVersion] = if tls13_only {
            &[&rustls::version::TLS13]
        } else {
            &[&rustls::version::TLS13, &rustls::version::TLS12]
        };
        let builder = ServerConfig::builder_with_provider(Arc::new(provider()))
            .with_protocol_versions(versions)
            .expect("server versions");
        let mut config = builder
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .expect("server certificate and key");
        config.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
        Arc::new(config)
    }

    /// 构造 QUIC 服务端使用的 rustls 配置，只允许 TLS 1.3 并协商 doq
    /// Build the rustls configuration for the QUIC test server, allowing only TLS 1.3 and negotiating doq
    fn quic_server_config(&self, sans: &[&str]) -> ServerConfig {
        let config = self.server_config(sans, &[b"doq".as_slice()], true);
        (*config).clone()
    }
}

/// 固定使用 ring 密码提供者
/// Use the ring crypto provider
#[allow(deprecated)]
fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// 各测试服务器共享的可调状态
/// Adjustable state shared by the test servers
struct SharedState {
    records: Vec<IpAddr>,
    status: AtomicU16,
    stall: AtomicBool,
    queries: AtomicUsize,
    chunked: bool,
    trace_body: Option<String>,
    handshake_delay_ms: AtomicU64,
}

impl SharedState {
    fn new(records: Vec<IpAddr>, chunked: bool, trace_body: Option<String>) -> Self {
        Self {
            records,
            status: AtomicU16::new(200),
            stall: AtomicBool::new(false),
            queries: AtomicUsize::new(0),
            chunked,
            trace_body,
            handshake_delay_ms: AtomicU64::new(0),
        }
    }
}

/// 测试服务器的句柄，析构时停止接受循环并等待其退出
/// Handle of a test server; dropping it stops the accept loop and waits for it to exit
pub(crate) struct TestServer {
    port: u16,
    stop: Arc<AtomicBool>,
    state: Arc<SharedState>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    /// 监听端口
    /// Listening port
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// 已处理的请求数
    /// Number of handled requests
    pub(crate) fn request_count(&self) -> usize {
        self.state.queries.load(Ordering::SeqCst)
    }

    /// 让后续 HTTP 请求返回指定状态码
    /// Make later HTTP requests return the given status code
    pub(crate) fn set_status(&self, status: u16) {
        self.state.status.store(status, Ordering::SeqCst);
    }

    /// 让后续请求在读完请求后不再响应，用于超时测试
    /// Make later requests stop responding after reading the request, for timeout tests
    pub(crate) fn stall(&self) {
        self.state.stall.store(true, Ordering::SeqCst);
    }

    /// 让后续 TLS 连接在握手前等待指定时长，用于观察取消后不再发送协议请求
    /// Make later TLS connections wait for the given time before the handshake, for observing that nothing is sent after cancellation
    pub(crate) fn set_handshake_delay(&self, delay: Duration) {
        let millis = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX);
        self.state
            .handshake_delay_ms
            .store(millis, Ordering::SeqCst);
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 等待测试停止标志，最长等待 10 秒，避免卡死的连接线程长期存活
/// Wait on the test stop flag for up to 10 seconds so a stuck connection thread does not live long
fn wait_until_stopped(stop: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !stop.load(Ordering::SeqCst) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
}

/// 按查询问题类型构造只含匹配地址记录的应答，A 查询只回 IPv4，AAAA 查询只回 IPv6
/// Build a reply containing only matching address records for the question type, replying with IPv4 only to A queries and IPv6 only to AAAA queries
fn dns_reply(query: &[u8], records: &[IpAddr]) -> Vec<u8> {
    let Ok(request) = Message::from_vec(query) else {
        return Vec::new();
    };
    let mut response = Message::new(request.metadata.id, MessageType::Response, OpCode::Query);
    response.metadata.recursion_desired = request.metadata.recursion_desired;
    response.metadata.recursion_available = true;
    response.metadata.response_code = ResponseCode::NoError;
    response.queries = request.queries.clone();
    if let Some(question) = request.queries.first() {
        for ip in records {
            match (question.query_type(), ip) {
                (RecordType::A, IpAddr::V4(address)) => {
                    response.add_answer(Record::from_rdata(
                        question.name().clone(),
                        300,
                        RData::A(A::from(*address)),
                    ));
                }
                (RecordType::AAAA, IpAddr::V6(address)) => {
                    response.add_answer(Record::from_rdata(
                        question.name().clone(),
                        300,
                        RData::AAAA(AAAA::from(*address)),
                    ));
                }
                _ => {}
            }
        }
    }
    response.to_vec().unwrap_or_default()
}

/// 从 TLS 流读取完整 HTTP 请求头与 Content-Length 指定的请求体
/// Read a complete HTTP request head and the request body given by Content-Length from a TLS stream
fn read_http_request(
    stream: &mut StreamOwned<ServerConnection, TcpStream>,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if head.len() >= 16 * 1024 {
            return None;
        }
        match stream.read(&mut byte) {
            Ok(1) => {
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            _ => return None,
        }
    }
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut request = httparse::Request::new(&mut headers);
    match request.parse(&head) {
        Ok(httparse::Status::Complete(_)) => {}
        _ => return None,
    }
    let mut content_length = 0usize;
    for header in request.headers.iter() {
        if header.name.eq_ignore_ascii_case("content-length") {
            content_length = std::str::from_utf8(header.value)
                .ok()?
                .trim()
                .parse()
                .ok()?;
        }
    }
    if content_length > 64 * 1024 {
        return None;
    }
    let mut body = vec![0u8; content_length];
    stream.read_exact(&mut body).ok()?;
    Some((head, body))
}

/// 写回一条简单 HTTP 响应，chunked 为真时把响应体按小块编码
/// Write a simple HTTP response, chunk-encoding the body in small pieces when chunked is true
fn write_http_response(
    stream: &mut StreamOwned<ServerConnection, TcpStream>,
    status: u16,
    content_type: &str,
    body: &[u8],
    chunked: bool,
) {
    let reason = if status == 200 { "OK" } else { "Error" };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nConnection: close\r\n"
    )
    .into_bytes();
    if status == 200 && chunked {
        head.extend_from_slice(b"Transfer-Encoding: chunked\r\n\r\n");
        if stream.write_all(&head).is_err() {
            return;
        }
        for chunk in body.chunks(17) {
            let prefix = format!("{:x}\r\n", chunk.len());
            if stream.write_all(prefix.as_bytes()).is_err()
                || stream.write_all(chunk).is_err()
                || stream.write_all(b"\r\n").is_err()
            {
                return;
            }
        }
        let _ = stream.write_all(b"0\r\n\r\n");
    } else {
        head.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
        if stream.write_all(&head).is_err() {
            return;
        }
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

/// HTTP 测试连接处理：记录请求数，读取 stall 标志，按状态返回 DoH 或 trace 响应
/// HTTP test connection handler: counts requests, checks the stall flag, and replies with a DoH or trace response depending on state
fn http_handler(
    stream: &mut StreamOwned<ServerConnection, TcpStream>,
    state: &SharedState,
    stop: &AtomicBool,
) {
    let Some((_head, body)) = read_http_request(stream) else {
        return;
    };
    state.queries.fetch_add(1, Ordering::SeqCst);
    if state.stall.load(Ordering::SeqCst) {
        wait_until_stopped(stop);
        return;
    }
    let status = state.status.load(Ordering::SeqCst);
    if status != 200 {
        write_http_response(stream, status, "text/plain", &[], false);
        return;
    }
    if let Some(trace_body) = &state.trace_body {
        write_http_response(
            stream,
            200,
            "text/plain; charset=utf-8",
            trace_body.as_bytes(),
            state.chunked,
        );
        return;
    }
    let reply = dns_reply(&body, &state.records);
    write_http_response(
        stream,
        200,
        "application/dns-message",
        &reply,
        state.chunked,
    );
}

/// DoT 测试连接处理：按两字节长度前缀读取查询并写回应答
/// DoT test connection handler: read a query with the two-byte length prefix and write back the reply
fn dot_handler(
    stream: &mut StreamOwned<ServerConnection, TcpStream>,
    state: &SharedState,
    stop: &AtomicBool,
) {
    let mut length = [0u8; 2];
    if stream.read_exact(&mut length).is_err() {
        return;
    }
    let length = usize::from(u16::from_be_bytes(length));
    if length == 0 || length > 64 * 1024 {
        return;
    }
    let mut query = vec![0u8; length];
    if stream.read_exact(&mut query).is_err() {
        return;
    }
    state.queries.fetch_add(1, Ordering::SeqCst);
    if state.stall.load(Ordering::SeqCst) {
        wait_until_stopped(stop);
        return;
    }
    let reply = dns_reply(&query, &state.records);
    let Ok(reply_length) = u16::try_from(reply.len()) else {
        return;
    };
    let mut framed = Vec::with_capacity(2 + reply.len());
    framed.extend_from_slice(&reply_length.to_be_bytes());
    framed.extend_from_slice(&reply);
    let _ = stream.write_all(&framed);
    let _ = stream.flush();
}

/// 在指定地址与端口的非阻塞监听套接字上接受连接，每个连接一个线程完成 TLS 握手后调用 handler，绑定失败时返回 None
/// Accept connections on a non-blocking listener at the given address and port, with one thread per connection completing the TLS handshake before calling handler, returning None when binding fails
fn spawn_tcp_tls_server_on(
    ca: &TestCa,
    sans: &[&str],
    alpn: &[&[u8]],
    state: Arc<SharedState>,
    handler: fn(&mut StreamOwned<ServerConnection, TcpStream>, &SharedState, &AtomicBool),
    bind_ip: &str,
    port: u16,
) -> Option<TestServer> {
    let config = ca.server_config(sans, alpn, false);
    let listener = TcpListener::bind((bind_ip, port)).ok()?;
    let port = listener.local_addr().expect("test listener address").port();
    listener
        .set_nonblocking(true)
        .expect("non-blocking test listener");
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let thread_state = Arc::clone(&state);
    let thread = thread::Builder::new()
        .name("lanx-dns-test-accept".to_owned())
        .spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((tcp, _)) => {
                        let config = Arc::clone(&config);
                        let state = Arc::clone(&thread_state);
                        let stop = Arc::clone(&thread_stop);
                        let _ = thread::Builder::new()
                            .name("lanx-dns-test-conn".to_owned())
                            .spawn(move || {
                                let _ = tcp.set_nonblocking(false);
                                let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                                let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
                                let delay_ms = state.handshake_delay_ms.load(Ordering::SeqCst);
                                if delay_ms > 0 {
                                    thread::sleep(Duration::from_millis(delay_ms));
                                }
                                let Ok(connection) = ServerConnection::new(config) else {
                                    return;
                                };
                                let mut stream = StreamOwned::new(connection, tcp);
                                let handshake_deadline = Instant::now() + Duration::from_secs(5);
                                while stream.conn.is_handshaking()
                                    && Instant::now() < handshake_deadline
                                {
                                    if stream.conn.complete_io(&mut stream.sock).is_err() {
                                        return;
                                    }
                                }
                                if stream.conn.is_handshaking() {
                                    return;
                                }
                                handler(&mut stream, &state, &stop);
                            });
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        })
        .ok()?;
    Some(TestServer {
        port,
        stop,
        state,
        thread: Some(thread),
    })
}

/// 在 127.0.0.1 的临时端口上启动测试服务器的快捷方式
/// Convenience wrapper that starts a test server on an ephemeral port of 127.0.0.1
fn spawn_tcp_tls_server(
    ca: &TestCa,
    sans: &[&str],
    alpn: &[&[u8]],
    state: Arc<SharedState>,
    handler: fn(&mut StreamOwned<ServerConnection, TcpStream>, &SharedState, &AtomicBool),
) -> TestServer {
    spawn_tcp_tls_server_on(ca, sans, alpn, state, handler, "127.0.0.1", 0)
        .expect("bind test listener")
}

/// 常用测试地址记录：一个 IPv4 与一个 IPv6 文档地址
/// Common test address records: one IPv4 and one IPv6 documentation address
pub(crate) fn record_ips() -> Vec<IpAddr> {
    vec![
        "192.0.2.53".parse().expect("documentation ipv4"),
        "2001:db8::53".parse().expect("documentation ipv6"),
    ]
}

/// 启动 DoH 测试服务器，证书 SAN 为 127.0.0.1，协商 HTTP/1.1
/// Start a DoH test server with a 127.0.0.1 certificate SAN and HTTP/1.1 ALPN
pub(crate) fn doh_server(ca: &TestCa, records: Vec<IpAddr>, chunked: bool) -> TestServer {
    let state = Arc::new(SharedState::new(records, chunked, None));
    spawn_tcp_tls_server(
        ca,
        &["127.0.0.1"],
        &[b"http/1.1".as_slice()],
        state,
        http_handler,
    )
}

/// 启动 DoT 测试服务器，证书 SAN 为 127.0.0.1，协商 dot
/// Start a DoT test server with a 127.0.0.1 certificate SAN and dot ALPN
pub(crate) fn dot_server(ca: &TestCa, records: Vec<IpAddr>) -> TestServer {
    let state = Arc::new(SharedState::new(records, false, None));
    spawn_tcp_tls_server(ca, &["127.0.0.1"], &[b"dot".as_slice()], state, dot_handler)
}

/// 启动 trace 测试服务器，证书 SAN 为给定域名，对 GET 请求返回固定响应体
/// Start a trace test server with the given DNS name as certificate SAN, returning a fixed body to GET requests
pub(crate) fn trace_server(ca: &TestCa, host: &str, body: &str) -> TestServer {
    let state = Arc::new(SharedState::new(Vec::new(), false, Some(body.to_owned())));
    spawn_tcp_tls_server(ca, &[host], &[b"http/1.1".as_slice()], state, http_handler)
}

/// 在指定 IP 与端口上启动 trace 测试服务器，用于构造同一端口下多个解析地址的场景；该地址无法绑定时返回 None
/// Start a trace test server on the given IP and port for scenarios with several resolved addresses on one port, returning None when that address cannot be bound
pub(crate) fn trace_server_on(
    ca: &TestCa,
    host: &str,
    body: &str,
    bind_ip: &str,
    port: u16,
) -> Option<TestServer> {
    let state = Arc::new(SharedState::new(Vec::new(), false, Some(body.to_owned())));
    spawn_tcp_tls_server_on(
        ca,
        &[host],
        &[b"http/1.1".as_slice()],
        state,
        http_handler,
        bind_ip,
        port,
    )
}

/// 处理一条 DoQ 连接上的所有双向流：读两字节长度前缀的查询并写回同格式应答
/// Handle all bidirectional streams on one DoQ connection: read queries with a two-byte length prefix and write replies in the same format
async fn handle_doq_connection(
    connection: quinn::Connection,
    state: Arc<SharedState>,
    stop: Arc<AtomicBool>,
) {
    loop {
        let Ok((mut send, mut recv)) = connection.accept_bi().await else {
            break;
        };
        let state = Arc::clone(&state);
        let stop = Arc::clone(&stop);
        tokio::spawn(async move {
            let mut length = [0u8; 2];
            if recv.read_exact(&mut length).await.is_err() {
                return;
            }
            let length = usize::from(u16::from_be_bytes(length));
            if length == 0 || length > 64 * 1024 {
                return;
            }
            let mut query = vec![0u8; length];
            if recv.read_exact(&mut query).await.is_err() {
                return;
            }
            state.queries.fetch_add(1, Ordering::SeqCst);
            if state.stall.load(Ordering::SeqCst) {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !stop.load(Ordering::SeqCst) && Instant::now() < deadline {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                return;
            }
            let reply = dns_reply(&query, &state.records);
            let Ok(reply_length) = u16::try_from(reply.len()) else {
                return;
            };
            let mut framed = Vec::with_capacity(2 + reply.len());
            framed.extend_from_slice(&reply_length.to_be_bytes());
            framed.extend_from_slice(&reply);
            if send.write_all(&framed).await.is_ok() {
                let _ = send.finish();
            }
        });
    }
}

/// 启动 DoQ 测试服务器，证书 SAN 为 127.0.0.1 并协商 doq
/// Start a DoQ test server with a 127.0.0.1 certificate SAN and doq ALPN
pub(crate) fn doq_server(ca: &TestCa, records: Vec<IpAddr>) -> TestServer {
    let state = Arc::new(SharedState::new(records, false, None));
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let thread_state = Arc::clone(&state);
    let rustls_config = ca.quic_server_config(&["127.0.0.1"]);
    let (port_sender, port_receiver) = std::sync::mpsc::channel::<u16>();
    let thread = thread::Builder::new()
        .name("lanx-dns-test-doq".to_owned())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(async move {
                let Ok(quic_config) =
                    quinn::crypto::rustls::QuicServerConfig::try_from(rustls_config)
                else {
                    return;
                };
                let server_config = quinn::ServerConfig::with_crypto(Arc::new(quic_config));
                let Ok(endpoint) =
                    quinn::Endpoint::server(server_config, SocketAddr::from(([127, 0, 0, 1], 0)))
                else {
                    return;
                };
                let port = endpoint
                    .local_addr()
                    .map(|address| address.port())
                    .unwrap_or(0);
                if port_sender.send(port).is_err() {
                    return;
                }
                loop {
                    if thread_stop.load(Ordering::SeqCst) {
                        break;
                    }
                    match tokio::time::timeout(Duration::from_millis(50), endpoint.accept()).await {
                        Ok(Some(incoming)) => {
                            let state = Arc::clone(&thread_state);
                            let stop = Arc::clone(&thread_stop);
                            tokio::spawn(async move {
                                let Ok(connection) = incoming.await else {
                                    return;
                                };
                                handle_doq_connection(connection, state, stop).await;
                            });
                        }
                        Ok(None) => break,
                        Err(_) => continue,
                    }
                }
                endpoint.close(0u32.into(), b"done");
            });
        })
        .expect("spawn doq test server");
    let port = port_receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("doq test server port");
    assert!(port != 0, "doq test server did not start");
    TestServer {
        port,
        stop,
        state,
        thread: Some(thread),
    }
}
