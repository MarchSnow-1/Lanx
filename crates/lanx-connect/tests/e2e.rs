//! 回环端到端测试：Client 对 serve_plain 与 serve_tls 的完整上报流程、鉴权失败、校验失败与响应上限
//! Loopback end-to-end tests: complete reporting flows, authentication failures, validation failures and response limits of Client against serve_plain and serve_tls

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use lanx_connect::{
    AuthFn, Client, ClientOptions, ConnectError, HttpAppFn, HttpRequest, HttpResponse,
    MAX_HTTP_RESPONSE_BODY_BYTES, MAX_HTTP_RESPONSE_HEADER_BYTES, MAX_SERVER_MESSAGE_BYTES,
    ReportAck, ReportFn, ServerOptions, serve_plain, serve_plain_with_app,
};
use lanx_proto::{
    AGENT_ID_HEADER, Ack, AgentReport, ClientMessage, CpuMetrics, DiskMetrics, LoadAvg,
    MemoryMetrics, Metrics, NetworkMetrics, ProcessMetrics, SCHEMA_VERSION, ServerMessage,
    ServiceAction, ServiceProbeResult,
};

const AGENT_ID: &str = "example-agent-01";
const SECOND_AGENT_ID: &str = "example-agent-02";
const TOKEN: &str = "example-token-0123456789abcdef0123456789abcdef";
const WRONG_TOKEN: &str = "example-wrong-0123456789abcdef0123456789abcdef";
const SECOND_TOKEN: &str = "example-second-token-0123456789abcdef0123456789abcdef";
const MAX_REPORT_BYTES: usize = 4096;

fn sample_report(agent_id: &str) -> AgentReport {
    AgentReport {
        schema_version: SCHEMA_VERSION,
        agent_id: agent_id.to_owned(),
        hostname: "example-host".to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        agent_version: "example-version".to_owned(),
        os_name: Some("Example Linux".to_owned()),
        os_version: Some("Example 1".to_owned()),
        cpu_model: Some("Example CPU".to_owned()),
        region: Some("EX".to_owned()),
        public_ip: Some("192.0.2.1".to_owned()),
        egress_ipv4: None,
        egress_ipv6: None,
        timestamp_ms: 1_700_000_000_000,
        metrics: Metrics {
            cpu: CpuMetrics {
                usage_percent: 12.5,
                per_core_percent: vec![10.0, 15.0],
            },
            memory: MemoryMetrics {
                total_bytes: 8 * 1024 * 1024 * 1024,
                used_bytes: 2 * 1024 * 1024 * 1024,
                available_bytes: 6 * 1024 * 1024 * 1024,
                swap_total_bytes: 1024 * 1024 * 1024,
                swap_used_bytes: 0,
            },
            disks: vec![DiskMetrics {
                name: "example-disk".to_owned(),
                mount_point: "/".to_owned(),
                total_bytes: 100_000_000_000,
                used_bytes: 40_000_000_000,
                available_bytes: 60_000_000_000,
                read_bytes: 1_000_000,
                write_bytes: 2_000_000,
                read_bytes_per_sec: 1024.0,
                write_bytes_per_sec: 2048.0,
            }],
            networks: vec![NetworkMetrics {
                interface: "example0".to_owned(),
                rx_bytes: 10_000,
                tx_bytes: 20_000,
                rx_bytes_per_sec: 100.0,
                tx_bytes_per_sec: 200.0,
                mac_address: None,
                ipv4_addrs: Vec::new(),
                ipv6_addrs: Vec::new(),
            }],
            processes: Some(ProcessMetrics { total: 24 }),
            connections: None,
            load: Some(LoadAvg {
                one: 0.5,
                five: 0.4,
                fifteen: 0.3,
            }),
            uptime_seconds: 86_400,
        },
        service_results: vec![ServiceProbeResult {
            service_id: "example-service-01".to_owned(),
            ok: true,
            latency_ms: Some(42),
            checked_ms: 1_700_000_000_000,
            message: None,
        }],
    }
}

fn empty_report_ack() -> ReportAck {
    ReportAck {
        server_time_ms: 1_700_000_000_000,
        actions: Vec::new(),
        actions_revision: 0,
        report_interval_seconds: None,
        next_report_delay_ms: None,
    }
}

fn test_options() -> ServerOptions {
    ServerOptions {
        max_connections: 64,
        handshake_timeout: Duration::from_millis(2000),
        idle_timeout: Duration::from_secs(5),
        max_message_bytes: MAX_REPORT_BYTES,
        max_inflight_bytes: 4 * 1024 * 1024,
    }
}

fn options(agent_id: &str, token: &str) -> ClientOptions {
    ClientOptions {
        agent_id: agent_id.to_owned(),
        token: token.to_owned(),
        timeout: Duration::from_secs(3),
        ca_cert_pem: None,
    }
}

struct RunningServer {
    address: SocketAddr,
    report_calls: Arc<AtomicUsize>,
}

fn counters() -> (Arc<AtomicUsize>, AuthFn, Arc<AtomicUsize>, ReportFn) {
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let auth_counter = Arc::clone(&auth_calls);
    let auth: AuthFn = Arc::new(move |agent_id, token| {
        auth_counter.fetch_add(1, Ordering::SeqCst);
        (agent_id == AGENT_ID && token == TOKEN)
            || (agent_id == SECOND_AGENT_ID && token == SECOND_TOKEN)
    });
    let report_calls = Arc::new(AtomicUsize::new(0));
    let report_counter = Arc::clone(&report_calls);
    let on_report: ReportFn = Arc::new(move |_| {
        report_counter.fetch_add(1, Ordering::SeqCst);
        Ok(empty_report_ack())
    });
    (auth_calls, auth, report_calls, on_report)
}

fn spawn_plain() -> RunningServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind plain test listener");
    let address = listener.local_addr().expect("plain test address");
    let (_, auth, report_calls, on_report) = counters();
    thread::Builder::new()
        .name("example-e2e-server".to_owned())
        .spawn(move || {
            let _ = serve_plain(listener, test_options(), auth, on_report);
        })
        .expect("spawn plain test server");
    RunningServer {
        address,
        report_calls,
    }
}

fn huge_report(agent_id: &str) -> AgentReport {
    let mut report = sample_report(agent_id);
    let disk = report.metrics.disks[0].clone();
    report.metrics.disks = vec![disk; 100];
    report
}

fn example_action(id: &str) -> ServiceAction {
    ServiceAction {
        id: id.to_owned(),
        name: format!("Example Service {id}"),
        kind: "https".to_owned(),
        target: "https://example.com/health".to_owned(),
        interval_seconds: 60,
        timeout_ms: 3000,
    }
}

#[test]
fn client_receives_actions_from_report_ack_on_http_tcp_and_ws() {
    let actions = vec![
        example_action("example-service-01"),
        example_action("example-service-02"),
    ];
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ack test listener");
    let address = listener.local_addr().expect("ack test address");
    let (_, auth, _, _) = counters();
    let on_report: ReportFn = {
        let actions = actions.clone();
        Arc::new(move |_| {
            Ok(ReportAck {
                server_time_ms: 1_700_000_000_123,
                actions: actions.clone(),
                actions_revision: 42,
                report_interval_seconds: None,
                next_report_delay_ms: None,
            })
        })
    };
    thread::Builder::new()
        .name("example-e2e-ack-server".to_owned())
        .spawn(move || {
            let _ = serve_plain(listener, test_options(), auth, on_report);
        })
        .expect("spawn ack e2e server");
    for url in [
        format!("http://{address}"),
        format!("tcp://{address}"),
        format!("ws://{address}/"),
    ] {
        let mut client =
            Client::connect(&url, &options(AGENT_ID, TOKEN)).expect("connect ack e2e client");
        let ack = client
            .send_report(&sample_report(AGENT_ID))
            .expect("report accepted with actions");
        assert_eq!(ack.server_time_ms, 1_700_000_000_123);
        assert_eq!(ack.actions, actions);
        assert_eq!(ack.actions_revision, 42);
    }
}

#[test]
fn tcp_client_reports_reconnects_and_surfaces_rejections() {
    let server = spawn_plain();
    let url = format!("tcp://{}", server.address);
    let mut client = Client::connect(&url, &options(AGENT_ID, TOKEN)).expect("connect tcp client");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("first tcp report");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    client.reconnect().expect("tcp reconnect");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("report after reconnect");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 2);

    let error =
        Client::connect(&url, &options(AGENT_ID, WRONG_TOKEN)).expect_err("wrong token must fail");
    assert_eq!(error, ConnectError::AuthRejected);
    assert!(!error.to_string().contains(WRONG_TOKEN));
    let error = Client::connect(&url, &options(SECOND_AGENT_ID, TOKEN))
        .expect_err("wrong agent token pair must fail");
    assert_eq!(error, ConnectError::AuthRejected);

    assert_eq!(
        client
            .send_report(&sample_report(SECOND_AGENT_ID))
            .expect_err("mismatched agent_id must fail"),
        ConnectError::ReportRejected
    );
    client
        .reconnect()
        .expect("reconnect after an agent_id mismatch");
    let mut invalid = sample_report(AGENT_ID);
    invalid.timestamp_ms = 0;
    assert_eq!(
        client
            .send_report(&invalid)
            .expect_err("invalid report must fail"),
        ConnectError::ReportRejected
    );
    assert_eq!(
        server.report_calls.load(Ordering::SeqCst),
        2,
        "rejected reports must not reach the callback"
    );

    client
        .reconnect()
        .expect("reconnect after a validation failure");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("connection stays usable after rejections");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 3);
}

#[test]
fn tcp_client_drops_the_connection_after_an_oversized_report() {
    let server = spawn_plain();
    let url = format!("tcp://{}", server.address);
    let mut client = Client::connect(&url, &options(AGENT_ID, TOKEN)).expect("connect tcp client");
    let huge = huge_report(AGENT_ID);
    let encoded =
        serde_json::to_vec(&ClientMessage::report(huge.clone())).expect("encode huge report");
    assert!(
        encoded.len() > MAX_REPORT_BYTES,
        "huge report must exceed the server limit"
    );
    let error = client
        .send_report(&huge)
        .expect_err("oversized report must fail");
    assert!(
        !matches!(error, ConnectError::ReportRejected),
        "oversized frame must be a protocol or connection error, got {error:?}"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        client
            .send_report(&sample_report(AGENT_ID))
            .expect_err("client should be disconnected"),
        ConnectError::NotConnected
    );
    client
        .reconnect()
        .expect("reconnect after oversized report");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("report after reconnect");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn ws_client_reports_reconnects_and_surfaces_rejections() {
    let server = spawn_plain();
    let url = format!("ws://{}/", server.address);
    let mut client = Client::connect(&url, &options(AGENT_ID, TOKEN)).expect("connect ws client");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("first ws report");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    client.reconnect().expect("ws reconnect");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("report after reconnect");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 2);

    let error =
        Client::connect(&url, &options(AGENT_ID, WRONG_TOKEN)).expect_err("wrong token must fail");
    assert_eq!(error, ConnectError::AuthRejected);
    assert!(!error.to_string().contains(WRONG_TOKEN));
    let error = Client::connect(&url, &options(SECOND_AGENT_ID, TOKEN))
        .expect_err("wrong agent token pair must fail");
    assert_eq!(error, ConnectError::AuthRejected);

    assert_eq!(
        client
            .send_report(&sample_report(SECOND_AGENT_ID))
            .expect_err("mismatched agent_id must fail"),
        ConnectError::ReportRejected
    );
    client
        .reconnect()
        .expect("reconnect after an agent_id mismatch");
    let mut invalid = sample_report(AGENT_ID);
    invalid.timestamp_ms = 0;
    assert_eq!(
        client
            .send_report(&invalid)
            .expect_err("invalid report must fail"),
        ConnectError::ReportRejected
    );
    assert_eq!(
        server.report_calls.load(Ordering::SeqCst),
        2,
        "rejected reports must not reach the callback"
    );

    client
        .reconnect()
        .expect("reconnect after a validation failure");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("connection stays usable after rejections");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 3);

    let huge = huge_report(AGENT_ID);
    let encoded =
        serde_json::to_vec(&ClientMessage::report(huge.clone())).expect("encode huge report");
    assert!(
        encoded.len() > MAX_REPORT_BYTES,
        "huge report must exceed the server limit"
    );
    let error = client
        .send_report(&huge)
        .expect_err("oversized ws report must fail");
    assert!(
        !matches!(error, ConnectError::ReportRejected),
        "unexpected error: {error:?}"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 3);
    client
        .reconnect()
        .expect("reconnect after oversized ws report");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("report after ws reconnect");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 4);
}

#[test]
fn http_client_reports_rejects_and_is_stateless() {
    let server = spawn_plain();
    let url = format!("http://{}", server.address);
    let mut client =
        Client::connect(&url, &options(AGENT_ID, TOKEN)).expect("http connect must be lazy");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("report via the default path");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let mut wrong =
        Client::connect(&url, &options(AGENT_ID, WRONG_TOKEN)).expect("http connect is lazy");
    let error = wrong
        .send_report(&sample_report(AGENT_ID))
        .expect_err("wrong token must fail");
    assert_eq!(error, ConnectError::AuthRejected);
    assert!(!error.to_string().contains(WRONG_TOKEN));

    let mut wrong_agent =
        Client::connect(&url, &options(SECOND_AGENT_ID, TOKEN)).expect("http connect is lazy");
    assert_eq!(
        wrong_agent
            .send_report(&sample_report(SECOND_AGENT_ID))
            .expect_err("wrong agent token pair must fail"),
        ConnectError::AuthRejected
    );

    assert_eq!(
        client
            .send_report(&sample_report(SECOND_AGENT_ID))
            .expect_err("mismatched agent_id must fail"),
        ConnectError::ReportRejected
    );
    let mut invalid = sample_report(AGENT_ID);
    invalid.timestamp_ms = 0;
    assert_eq!(
        client
            .send_report(&invalid)
            .expect_err("invalid report must fail"),
        ConnectError::ReportRejected
    );
    assert_eq!(
        server.report_calls.load(Ordering::SeqCst),
        1,
        "rejected reports must not reach the callback"
    );

    let huge = huge_report(AGENT_ID);
    let encoded = serde_json::to_vec(&huge).expect("encode huge report");
    assert!(
        encoded.len() > MAX_REPORT_BYTES,
        "huge report must exceed the server limit"
    );
    let error = client
        .send_report(&huge)
        .expect_err("oversized report must fail");
    assert!(
        matches!(
            error,
            ConnectError::ReportRejected | ConnectError::Io(_) | ConnectError::Timeout(_)
        ),
        "unexpected error for an oversized http report: {error:?}"
    );
    assert_eq!(
        server.report_calls.load(Ordering::SeqCst),
        1,
        "oversized reports must not reach the callback"
    );

    client.reconnect().expect("http reconnect is a no-op");
    client
        .send_report(&sample_report(AGENT_ID))
        .expect("report after reconnect");
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 2);

    let explicit_root = format!("http://{}/", server.address);
    let mut root_client =
        Client::connect(&explicit_root, &options(AGENT_ID, TOKEN)).expect("http connect is lazy");
    assert_eq!(
        root_client
            .send_report(&sample_report(AGENT_ID))
            .expect_err("an explicit / path is not the report path"),
        ConnectError::ReportRejected
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 2);

    let error = Client::connect(
        &format!("http://{}/api/v1/report?example=1", server.address),
        &options(AGENT_ID, TOKEN),
    )
    .expect_err("query strings must be rejected");
    assert!(matches!(error, ConnectError::InvalidEndpoint(_)));
    let error = Client::connect("http://user@example.com", &options(AGENT_ID, TOKEN))
        .expect_err("userinfo must be rejected");
    assert!(matches!(error, ConnectError::InvalidEndpoint(_)));
}

#[test]
fn client_rejects_oversized_http_responses() {
    let address = spawn_fake(|mut tcp| {
        let mut buffer = [0u8; 8192];
        let _ = tcp.read(&mut buffer);
        let mut response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nX-Big: ".to_vec();
        response.resize(MAX_HTTP_RESPONSE_HEADER_BYTES + 64, b'a');
        let _ = tcp.write_all(&response);
        let _ = tcp.flush();
        let _ = tcp.read(&mut buffer);
    });
    let mut client = Client::connect(&format!("http://{address}"), &options(AGENT_ID, TOKEN))
        .expect("http connect");
    let error = client
        .send_report(&sample_report(AGENT_ID))
        .expect_err("oversized response head must fail");
    assert!(
        matches!(error, ConnectError::Protocol(_)),
        "unexpected error: {error:?}"
    );

    let address = spawn_fake(|mut tcp| {
        let mut buffer = [0u8; 8192];
        let _ = tcp.read(&mut buffer);
        let oversized = MAX_HTTP_RESPONSE_BODY_BYTES + 1;
        let response =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {oversized}\r\nConnection: close\r\n\r\n");
        let _ = tcp.write_all(response.as_bytes());
        let _ = tcp.flush();
        let _ = tcp.read(&mut buffer);
    });
    let mut client = Client::connect(&format!("http://{address}"), &options(AGENT_ID, TOKEN))
        .expect("http connect");
    let error = client
        .send_report(&sample_report(AGENT_ID))
        .expect_err("oversized response body declaration must fail");
    assert_eq!(error, ConnectError::MessageTooLarge);
}

fn spawn_fake<F>(handler: F) -> SocketAddr
where
    F: FnOnce(TcpStream) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake listener");
    let address = listener.local_addr().expect("fake listener address");
    thread::spawn(move || {
        if let Ok((tcp, _)) = listener.accept() {
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(3)));
            let _ = tcp.set_write_timeout(Some(Duration::from_secs(3)));
            handler(tcp);
        }
    });
    address
}

fn read_test_frame(stream: &mut TcpStream) -> Vec<u8> {
    let mut header = [0u8; 4];
    stream
        .read_exact(&mut header)
        .expect("read test frame header");
    let length = u32::from_be_bytes(header) as usize;
    let mut payload = vec![0u8; length];
    stream
        .read_exact(&mut payload)
        .expect("read test frame payload");
    payload
}

fn write_test_frame(stream: &mut TcpStream, payload: &[u8]) {
    stream
        .write_all(&(payload.len() as u32).to_be_bytes())
        .and_then(|_| stream.write_all(payload))
        .and_then(|_| stream.flush())
        .expect("write test frame");
}

#[test]
fn client_rejects_oversized_server_frames() {
    let address = spawn_fake(|mut tcp| {
        let _auth = read_test_frame(&mut tcp);
        let ack = ServerMessage::Auth(Ack::ok(1_700_000_000_000));
        write_test_frame(
            &mut tcp,
            &serde_json::to_vec(&ack).expect("encode auth ack"),
        );
        let _report = read_test_frame(&mut tcp);
        let declared = (MAX_SERVER_MESSAGE_BYTES + 1) as u32;
        let _ = tcp.write_all(&declared.to_be_bytes());
        let _ = tcp.flush();
        let mut sink = [0u8; 1024];
        while matches!(tcp.read(&mut sink), Ok(read) if read > 0) {}
    });
    let mut client = Client::connect(&format!("tcp://{address}"), &options(AGENT_ID, TOKEN))
        .expect("connect tcp client");
    let error = client
        .send_report(&sample_report(AGENT_ID))
        .expect_err("oversized server frame must fail");
    assert_eq!(error, ConnectError::MessageTooLarge);
    assert_eq!(
        client
            .send_report(&sample_report(AGENT_ID))
            .expect_err("client should be disconnected"),
        ConnectError::NotConnected
    );
}

#[cfg(feature = "tls")]
mod tls_tests {
    use super::*;
    use lanx_connect::serve_tls;
    use rcgen::{
        BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer,
        KeyPair, KeyUsagePurpose,
    };

    struct TestCa {
        cert_pem: String,
        issuer: Issuer<'static, KeyPair>,
    }

    fn new_ca(common_name: &str) -> TestCa {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("ca params");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, common_name);
        params.key_usages.push(KeyUsagePurpose::DigitalSignature);
        params.key_usages.push(KeyUsagePurpose::KeyCertSign);
        params.key_usages.push(KeyUsagePurpose::CrlSign);
        let key = KeyPair::generate().expect("ca key");
        let cert = params.self_signed(&key).expect("self sign ca");
        TestCa {
            cert_pem: cert.pem(),
            issuer: Issuer::new(params, key),
        }
    }

    fn server_identity(ca: &TestCa, san: &str) -> (Vec<u8>, Vec<u8>) {
        let mut params = CertificateParams::new(vec![san.to_owned()]).expect("server params");
        params
            .distinguished_name
            .push(DnType::CommonName, "example-host");
        params.key_usages.push(KeyUsagePurpose::DigitalSignature);
        params
            .extended_key_usages
            .push(ExtendedKeyUsagePurpose::ServerAuth);
        let key = KeyPair::generate().expect("server key");
        let cert = params
            .signed_by(&key, &ca.issuer)
            .expect("sign server certificate");
        (cert.pem().into_bytes(), key.serialize_pem().into_bytes())
    }

    fn spawn_tls(cert_pem: Vec<u8>, key_pem: Vec<u8>) -> RunningServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls test listener");
        let address = listener.local_addr().expect("tls test address");
        let (_, auth, report_calls, on_report) = counters();
        thread::Builder::new()
            .name("example-e2e-tls-server".to_owned())
            .spawn(move || {
                let _ = serve_tls(listener, test_options(), cert_pem, key_pem, auth, on_report);
            })
            .expect("spawn tls test server");
        RunningServer {
            address,
            report_calls,
        }
    }

    fn options_with_ca(ca_pem: &[u8]) -> ClientOptions {
        let mut options = options(AGENT_ID, TOKEN);
        options.ca_cert_pem = Some(ca_pem.to_vec());
        options
    }

    #[test]
    fn tls_https_and_wss_succeed_with_a_trusted_ca() {
        let ca = new_ca("Example Test CA");
        let (cert_pem, key_pem) = server_identity(&ca, "127.0.0.1");
        let server = spawn_tls(cert_pem, key_pem);
        let ca_pem = ca.cert_pem.as_bytes();

        let mut https = Client::connect(
            &format!("https://{}", server.address),
            &options_with_ca(ca_pem),
        )
        .expect("https connect only parses the endpoint");
        https
            .send_report(&sample_report(AGENT_ID))
            .expect("report via https");
        assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);
        https.reconnect().expect("https reconnect is a no-op");

        let mut wss = Client::connect(
            &format!("wss://{}/", server.address),
            &options_with_ca(ca_pem),
        )
        .expect("wss connect");
        wss.send_report(&sample_report(AGENT_ID))
            .expect("first report via wss");
        wss.reconnect().expect("wss reconnect");
        wss.send_report(&sample_report(AGENT_ID))
            .expect("second report via wss");
        assert_eq!(server.report_calls.load(Ordering::SeqCst), 3);

        let mut bad_token = options_with_ca(ca_pem);
        bad_token.token = WRONG_TOKEN.to_owned();
        let error = Client::connect(&format!("wss://{}/", server.address), &bad_token)
            .expect_err("wrong token must fail");
        assert_eq!(error, ConnectError::AuthRejected);
        assert!(!error.to_string().contains(WRONG_TOKEN));
        let mut bad_token_https = options_with_ca(ca_pem);
        bad_token_https.token = WRONG_TOKEN.to_owned();
        let mut https_bad =
            Client::connect(&format!("https://{}", server.address), &bad_token_https)
                .expect("https connect");
        assert_eq!(
            https_bad
                .send_report(&sample_report(AGENT_ID))
                .expect_err("wrong token over https must fail"),
            ConnectError::AuthRejected
        );
    }

    #[test]
    fn tls_rejects_wrong_ca_default_roots_and_invalid_ca_pem() {
        let ca = new_ca("Example Trusted CA");
        let other_ca = new_ca("Example Other CA");
        let (cert_pem, key_pem) = server_identity(&ca, "127.0.0.1");
        let server = spawn_tls(cert_pem, key_pem);

        let wrong_ca_pem = other_ca.cert_pem.as_bytes();
        let mut https = Client::connect(
            &format!("https://{}", server.address),
            &options_with_ca(wrong_ca_pem),
        )
        .expect("https connect is lazy");
        let error = https
            .send_report(&sample_report(AGENT_ID))
            .expect_err("wrong CA must fail");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );
        let error = Client::connect(
            &format!("wss://{}/", server.address),
            &options_with_ca(wrong_ca_pem),
        )
        .expect_err("wrong CA must fail over wss");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );

        let error = Client::connect(
            &format!("wss://{}/", server.address),
            &options(AGENT_ID, TOKEN),
        )
        .expect_err("default roots must not trust the test CA");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );
        let mut default_roots_https = Client::connect(
            &format!("https://{}", server.address),
            &options(AGENT_ID, TOKEN),
        )
        .expect("https connect is lazy");
        let error = default_roots_https
            .send_report(&sample_report(AGENT_ID))
            .expect_err("default roots must not trust the test CA");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );

        let mut invalid_ca = options(AGENT_ID, TOKEN);
        invalid_ca.ca_cert_pem = Some(b"example not a pem".to_vec());
        let error = Client::connect(&format!("wss://{}/", server.address), &invalid_ca)
            .expect_err("invalid CA PEM must fail");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );
        let mut invalid_ca_https = options(AGENT_ID, TOKEN);
        invalid_ca_https.ca_cert_pem = Some(b"example not a pem".to_vec());
        let mut https_invalid =
            Client::connect(&format!("https://{}", server.address), &invalid_ca_https)
                .expect("https connect is lazy");
        let error = https_invalid
            .send_report(&sample_report(AGENT_ID))
            .expect_err("invalid CA PEM must fail over https");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );

        assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn tls_rejects_a_hostname_mismatch() {
        let ca = new_ca("Example Test CA");
        let (cert_pem, key_pem) = server_identity(&ca, "example.com");
        let server = spawn_tls(cert_pem, key_pem);
        let ca_pem = ca.cert_pem.as_bytes();

        let error = Client::connect(
            &format!("wss://{}/", server.address),
            &options_with_ca(ca_pem),
        )
        .expect_err("hostname mismatch must fail over wss");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );
        let mut https = Client::connect(
            &format!("https://{}", server.address),
            &options_with_ca(ca_pem),
        )
        .expect("https connect is lazy");
        let error = https
            .send_report(&sample_report(AGENT_ID))
            .expect_err("hostname mismatch must fail");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );
        assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn tls_server_configuration_rejects_bad_pem() {
        let ca = new_ca("Example Test CA");
        let (cert_pem, key_pem) = server_identity(&ca, "127.0.0.1");
        let (_, auth, _, on_report) = counters();
        let auth_for_later = Arc::clone(&auth);

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls bad pem listener");
        let error = serve_tls(
            listener,
            test_options(),
            b"example not a pem".to_vec(),
            key_pem.clone(),
            Arc::clone(&auth),
            Arc::clone(&on_report),
        )
        .expect_err("invalid certificate PEM must fail");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls empty key listener");
        let error = serve_tls(
            listener,
            test_options(),
            cert_pem.clone(),
            Vec::new(),
            Arc::clone(&auth),
            Arc::clone(&on_report),
        )
        .expect_err("missing private key must fail");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls bad key listener");
        let error = serve_tls(
            listener,
            test_options(),
            cert_pem.clone(),
            b"example not a pem".to_vec(),
            Arc::clone(&auth),
            Arc::clone(&on_report),
        )
        .expect_err("invalid private key must fail");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );

        let other_key = KeyPair::generate()
            .expect("other key")
            .serialize_pem()
            .into_bytes();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls mismatched key listener");
        let error = serve_tls(
            listener,
            test_options(),
            cert_pem,
            other_key,
            Arc::clone(&auth_for_later),
            Arc::clone(&on_report),
        )
        .expect_err("mismatched certificate and key must fail");
        assert!(
            matches!(error, ConnectError::Tls(_)),
            "unexpected error: {error:?}"
        );
    }
}

#[cfg(not(feature = "tls"))]
#[test]
fn tls_schemes_report_that_tls_is_not_enabled() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind placeholder listener");
    let port = listener.local_addr().expect("placeholder address").port();
    drop(listener);
    let error = Client::connect(
        &format!("https://127.0.0.1:{port}"),
        &options(AGENT_ID, TOKEN),
    )
    .expect_err("https without the tls feature must fail");
    assert_eq!(error, ConnectError::TlsNotEnabled);
    let error = Client::connect(
        &format!("wss://127.0.0.1:{port}/"),
        &options(AGENT_ID, TOKEN),
    )
    .expect_err("wss without the tls feature must fail");
    assert_eq!(error, ConnectError::TlsNotEnabled);
}

fn raw_http_request(address: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))
        .expect("connect raw app server");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("set raw app read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .expect("set raw app write timeout");
    stream.write_all(request).expect("write raw app request");
    stream.flush().expect("flush raw app request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .expect("read raw app response");
    response
}

#[test]
fn plain_app_serves_routes_and_keeps_health_and_report() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind app e2e listener");
    let address = listener.local_addr().expect("app e2e address");
    let (_, auth, report_calls, on_report) = counters();
    let app: HttpAppFn = Arc::new(|request: &HttpRequest| {
        if request.method == "GET" && request.path == "/example/page" {
            assert_eq!(request.query.as_deref(), Some("example=1"));
            assert_eq!(request.header("X-Example"), Some("example"));
            HttpResponse::new(200, "text/plain", b"example-page".to_vec())
                .with_header("Set-Cookie", "lanx_session=example-one; Path=/; HttpOnly")
                .with_header("Set-Cookie", "lanx_session=example-two; Path=/; HttpOnly")
        } else if request.method == "POST" && request.path == "/example/submit" {
            assert_eq!(request.body, b"example-body");
            HttpResponse::new(201, "application/json", br#"{"ok":true}"#.to_vec())
        } else {
            HttpResponse::new(
                404,
                "application/json",
                br#"{"ok":false,"error":"not_found"}"#.to_vec(),
            )
        }
    });
    thread::Builder::new()
        .name("example-e2e-app-server".to_owned())
        .spawn(move || {
            let _ = serve_plain_with_app(listener, test_options(), auth, on_report, app);
        })
        .expect("spawn app e2e server");

    let response = raw_http_request(
        address,
        b"GET /example/page?example=1 HTTP/1.1\r\nHost: example\r\nX-Example: example\r\n\r\n",
    );
    let text = String::from_utf8(response).expect("utf8 app response");
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(text.contains("Content-Type: text/plain\r\n"));
    assert!(text.contains("Content-Length: 12\r\n"));
    assert!(text.contains("Connection: close\r\n"));
    assert_eq!(text.matches("Set-Cookie: ").count(), 2);
    assert!(text.ends_with("\r\n\r\nexample-page"));

    let response = raw_http_request(
        address,
        b"GET /api/v1/health HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    let text = String::from_utf8(response).expect("utf8 health response");
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(text.ends_with("\r\n\r\n{\"ok\":true,\"service\":\"lanx-server\"}"));

    let report_body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");
    let request = format!(
        "POST /api/v1/report HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {TOKEN}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        report_body.len()
    );
    let mut raw = request.into_bytes();
    raw.extend_from_slice(&report_body);
    let response = raw_http_request(address, &raw);
    let text = String::from_utf8(response).expect("utf8 report response");
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    assert_eq!(report_calls.load(Ordering::SeqCst), 1);

    let body = b"example-body";
    let request = format!(
        "POST /example/submit HTTP/1.1\r\nHost: example\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut raw = request.into_bytes();
    raw.extend_from_slice(body);
    let response = raw_http_request(address, &raw);
    let text = String::from_utf8(response).expect("utf8 app post response");
    assert!(text.starts_with("HTTP/1.1 201 Created\r\n"));
    assert!(text.ends_with("\r\n\r\n{\"ok\":true}"));

    let response = raw_http_request(
        address,
        b"PUT /example/page HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    let text = String::from_utf8(response).expect("utf8 method not allowed response");
    assert!(text.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"));
    assert!(text.ends_with("\r\n\r\n{\"ok\":false,\"error\":\"method_not_allowed\"}"));
}

#[cfg(feature = "tls")]
#[test]
fn tls_app_entry_point_is_exported() {
    let _ = lanx_connect::serve_tls_with_app
        as fn(
            TcpListener,
            ServerOptions,
            Vec<u8>,
            Vec<u8>,
            AuthFn,
            ReportFn,
            HttpAppFn,
        ) -> Result<(), ConnectError>;
}
