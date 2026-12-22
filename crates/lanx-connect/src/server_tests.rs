//! 服务端连接处理的协议级测试：原始套接字覆盖 TCP 帧、HTTP 与 WebSocket 的鉴权、校验、限制与违规断开
//! Protocol-level tests for server connection handling: raw sockets cover authentication, validation, limits and violation disconnects for TCP frames, HTTP and WebSocket

use super::*;
use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

use crate::transport::Stream;

use lanx_proto::{ClientMessage, ServerMessage};

use crate::test_support::{example_action, sample_report, valid_token, wrong_token};
use crate::ws::{self, WsFrameHeader};

const AGENT_ID: &str = "example-agent-01";
const SECOND_AGENT_ID: &str = "example-agent-02";

fn test_options() -> ServerOptions {
    ServerOptions {
        max_connections: 64,
        handshake_timeout: Duration::from_millis(1500),
        idle_timeout: Duration::from_secs(5),
        max_message_bytes: 4096,
        max_inflight_bytes: 4 * 1024 * 1024,
    }
}

struct TestServer {
    address: SocketAddr,
    auth_calls: Arc<AtomicUsize>,
    report_calls: Arc<AtomicUsize>,
}

fn default_auth() -> impl Fn(&str, &str) -> bool + Send + Sync + 'static {
    let token = valid_token();
    move |agent_id, candidate| agent_id == AGENT_ID && candidate == token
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

fn spawn_plain_with<A, R>(options: ServerOptions, auth_check: A, on_report_impl: R) -> TestServer
where
    A: Fn(&str, &str) -> bool + Send + Sync + 'static,
    R: Fn(&AgentReport) -> Result<ReportAck, String> + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
    let address = listener.local_addr().expect("test listener address");
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let report_calls = Arc::new(AtomicUsize::new(0));
    let auth_counter = Arc::clone(&auth_calls);
    let auth: AuthFn = Arc::new(move |agent_id, token| {
        auth_counter.fetch_add(1, Ordering::SeqCst);
        auth_check(agent_id, token)
    });
    let report_counter = Arc::clone(&report_calls);
    let on_report: ReportFn = Arc::new(move |report| {
        report_counter.fetch_add(1, Ordering::SeqCst);
        on_report_impl(report)
    });
    thread::Builder::new()
        .name("example-test-server".to_owned())
        .spawn(move || {
            let _ = serve_plain(listener, options, auth, on_report);
        })
        .expect("spawn test server");
    TestServer {
        address,
        auth_calls,
        report_calls,
    }
}

fn spawn_default(options: ServerOptions) -> TestServer {
    spawn_plain_with(options, default_auth(), |_| Ok(empty_report_ack()))
}

fn connect_raw(address: SocketAddr) -> TcpStream {
    let stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(3)).expect("connect test server");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("set read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .expect("set write timeout");
    stream
}

fn send_client_message(stream: &mut TcpStream, message: &ClientMessage) {
    let payload = serde_json::to_vec(message).expect("encode client message");
    frame::write_frame(stream, &payload, HARD_MAX_MESSAGE_BYTES).expect("write client frame");
}

fn send_client_frame(stream: &mut TcpStream, payload: &[u8]) {
    frame::write_frame(stream, payload, HARD_MAX_MESSAGE_BYTES).expect("write raw client frame");
}

fn read_server_message(stream: &mut TcpStream) -> Option<ServerMessage> {
    let payload = frame::read_frame(stream, None, HARD_MAX_MESSAGE_BYTES).ok()?;
    Some(frame::decode_server_message(&payload).expect("decode server message"))
}

fn authenticate_tcp(stream: &mut TcpStream) {
    send_client_message(stream, &ClientMessage::auth(AGENT_ID, valid_token()));
    match read_server_message(stream) {
        Some(ServerMessage::Auth(ack)) if ack.ok => {}
        other => panic!("expected an auth ok acknowledgement, got {other:?}"),
    }
}

fn read_http_response(stream: &mut TcpStream) -> (u16, http::Headers, Vec<u8>) {
    let mut io = ConnIo::new(Stream::plain(
        stream.try_clone().expect("clone test stream"),
    ));
    let head = http::read_head(&mut io, &[], 64 * 1024).expect("read http response head");
    let response = http::parse_response_head(&head).expect("parse http response head");
    let body = http::read_response_body(&mut io, &response.headers, 1024 * 1024)
        .expect("read http response body");
    (response.status, response.headers, body)
}

fn http_request(address: SocketAddr, request: &[u8]) -> (u16, http::Headers, Vec<u8>) {
    let mut stream = connect_raw(address);
    stream.write_all(request).expect("write raw http request");
    stream.flush().expect("flush raw http request");
    read_http_response(&mut stream)
}

fn ack_from_body(body: &[u8]) -> Ack {
    serde_json::from_slice(body).expect("parse ack response body")
}

fn post_report_request(token: &str, header_agent_id: &str, body: &[u8]) -> Vec<u8> {
    let mut request = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {token}\r\n{AGENT_ID_HEADER}: {header_agent_id}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        REPORT_PATH,
        body.len()
    )
    .into_bytes();
    request.extend_from_slice(body);
    request
}

fn health_request() -> Vec<u8> {
    format!("GET {} HTTP/1.1\r\nHost: example\r\n\r\n", HEALTH_PATH).into_bytes()
}

fn ws_masked_header(fin: bool, opcode: u8, payload_len: usize) -> Vec<u8> {
    let mut header = vec![if fin { 0x80 } else { 0 } | opcode];
    if payload_len < 126 {
        header.push(0x80 | payload_len as u8);
    } else if payload_len <= 0xffff {
        header.push(0x80 | 126);
        header.extend_from_slice(&(payload_len as u16).to_be_bytes());
    } else {
        header.push(0x80 | 127);
        header.extend_from_slice(&(payload_len as u64).to_be_bytes());
    }
    header.extend_from_slice(&[0u8; 4]);
    header
}

fn ws_text_frame(payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    ws::write_ws_frame(&mut bytes, true, ws::opcode::TEXT, payload, true)
        .expect("encode websocket text frame");
    bytes
}

fn ws_masked_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    ws::write_ws_frame(&mut bytes, fin, opcode, payload, true)
        .expect("encode masked websocket frame");
    bytes
}

fn ws_connect(address: SocketAddr) -> TcpStream {
    let mut stream = connect_raw(address);
    stream
        .write_all(
            b"GET / HTTP/1.1\r\nHost: example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        )
        .expect("write ws handshake");
    stream.flush().expect("flush ws handshake");
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let read = stream.read(&mut byte).expect("read ws handshake byte");
        assert_eq!(read, 1, "unexpected eof during ws handshake");
        head.push(byte[0]);
        assert!(
            head.len() <= MAX_HTTP_HEADER_BYTES,
            "handshake response too large"
        );
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let response = http::parse_response_head(&head).expect("parse ws handshake response");
    assert_eq!(response.status, 101, "ws handshake was not accepted");
    assert_eq!(
        response.headers.first("sec-websocket-accept"),
        Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
    );
    stream
}

fn ws_send(stream: &mut TcpStream, bytes: &[u8]) {
    stream.write_all(bytes).expect("write websocket bytes");
    stream.flush().expect("flush websocket bytes");
}

fn ws_read_frame(stream: &mut TcpStream) -> Option<(WsFrameHeader, Vec<u8>)> {
    ws::read_ws_frame(stream, false, 1024 * 1024).ok()
}

fn ws_read_message(stream: &mut TcpStream) -> Option<ServerMessage> {
    let (header, payload) = ws_read_frame(stream)?;
    assert_eq!(
        header.opcode,
        ws::opcode::TEXT,
        "expected a websocket text frame"
    );
    assert!(header.fin, "expected an unfragmented server frame");
    Some(frame::decode_server_message(&payload).expect("decode server message"))
}

fn ws_expect_close(stream: &mut TcpStream, expected_code: u16) {
    let (header, payload) = ws_read_frame(stream).expect("expected a websocket close frame");
    assert_eq!(header.opcode, ws::opcode::CLOSE, "expected a close frame");
    assert!(!header.masked, "server frames are not masked");
    assert!(payload.len() >= 2, "close frame should carry a status code");
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    assert_eq!(code, expected_code, "unexpected websocket close code");
}

#[test]
fn tcp_requires_auth_then_accepts_validated_reports() {
    let server = spawn_default(test_options());

    let mut stream = connect_raw(server.address);
    authenticate_tcp(&mut stream);
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 1);

    send_client_message(&mut stream, &ClientMessage::report(sample_report(AGENT_ID)));
    match read_server_message(&mut stream) {
        Some(ServerMessage::Ack(ack)) => assert!(ack.ok, "valid report must be acknowledged"),
        other => panic!("expected an ack, got {other:?}"),
    }
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let mut invalid = sample_report(AGENT_ID);
    invalid.timestamp_ms = 0;
    send_client_message(&mut stream, &ClientMessage::report(invalid));
    match read_server_message(&mut stream) {
        Some(ServerMessage::Ack(ack)) => {
            assert!(!ack.ok, "invalid report must be rejected");
            assert_eq!(ack.message.as_deref(), Some("report rejected"));
        }
        other => panic!("expected a rejected ack, got {other:?}"),
    }
    assert!(
        read_server_message(&mut stream).is_none(),
        "a validation failure must close the connection after the rejection"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let mut mismatch_stream = connect_raw(server.address);
    authenticate_tcp(&mut mismatch_stream);
    send_client_message(
        &mut mismatch_stream,
        &ClientMessage::report(sample_report(SECOND_AGENT_ID)),
    );
    match read_server_message(&mut mismatch_stream) {
        Some(ServerMessage::Ack(ack)) => {
            assert!(
                !ack.ok,
                "report agent_id must equal the authenticated agent_id"
            );
            assert_eq!(ack.message.as_deref(), Some("report rejected"));
        }
        other => panic!("expected a rejected ack, got {other:?}"),
    }
    assert!(
        read_server_message(&mut mismatch_stream).is_none(),
        "an agent_id mismatch must close the connection after the rejection"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let mut second = connect_raw(server.address);
    authenticate_tcp(&mut second);
    send_client_message(&mut second, &ClientMessage::report(sample_report(AGENT_ID)));
    assert!(matches!(read_server_message(&mut second), Some(ServerMessage::Ack(ack)) if ack.ok));
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 2);

    send_client_message(&mut second, &ClientMessage::auth(AGENT_ID, valid_token()));
    match read_server_message(&mut second) {
        Some(ServerMessage::Error { message }) => assert_eq!(message, "protocol error"),
        other => panic!("expected a protocol error after a second auth, got {other:?}"),
    }
    assert!(
        read_server_message(&mut second).is_none(),
        "connection should close after the protocol error"
    );
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        3,
        "second auth must not reach the auth callback"
    );

    let failing = spawn_plain_with(test_options(), default_auth(), |_| {
        Err("example internal failure detail".to_owned())
    });
    let mut failing_stream = connect_raw(failing.address);
    authenticate_tcp(&mut failing_stream);
    for _ in 0..2 {
        send_client_message(
            &mut failing_stream,
            &ClientMessage::report(sample_report(AGENT_ID)),
        );
        match read_server_message(&mut failing_stream) {
            Some(ServerMessage::Ack(ack)) => {
                assert!(!ack.ok, "a callback error must be rejected");
                assert_eq!(ack.message.as_deref(), Some("report rejected"));
            }
            other => panic!("expected a rejected ack for a callback error, got {other:?}"),
        }
    }
    assert_eq!(
        failing.report_calls.load(Ordering::SeqCst),
        2,
        "a callback error must keep the authenticated connection usable"
    );
}

#[test]
fn tcp_rejects_unauthenticated_malformed_and_pre_auth_oversized_input() {
    let options = ServerOptions {
        max_message_bytes: HARD_MAX_MESSAGE_BYTES,
        ..test_options()
    };
    let server = spawn_default(options);

    let mut stream = connect_raw(server.address);
    send_client_message(&mut stream, &ClientMessage::report(sample_report(AGENT_ID)));
    match read_server_message(&mut stream) {
        Some(ServerMessage::Error { message }) => assert_eq!(message, "authentication required"),
        other => panic!("expected an authentication required error, got {other:?}"),
    }
    assert!(read_server_message(&mut stream).is_none());

    let mut stream = connect_raw(server.address);
    send_client_frame(&mut stream, b"not json");
    match read_server_message(&mut stream) {
        Some(ServerMessage::Error { message }) => assert_eq!(message, "protocol error"),
        other => panic!("expected a protocol error, got {other:?}"),
    }
    assert!(read_server_message(&mut stream).is_none());

    let mut stream = connect_raw(server.address);
    let oversized: u32 = (PRE_AUTH_MAX_MESSAGE_BYTES + 1) as u32;
    stream
        .write_all(&oversized.to_be_bytes())
        .expect("write oversized pre-auth length");
    stream.flush().expect("flush oversized pre-auth length");
    assert!(
        read_server_message(&mut stream).is_none(),
        "pre-auth frame above the limit must close the connection"
    );

    let mut stream = connect_raw(server.address);
    stream
        .write_all(&100u32.to_be_bytes())
        .expect("write truncated length");
    stream.write_all(b"abc").expect("write truncated body");
    stream.flush().expect("flush truncated frame");
    stream
        .shutdown(Shutdown::Write)
        .expect("shutdown truncated write half");
    assert!(
        read_server_message(&mut stream).is_none(),
        "truncated frame must close the connection"
    );

    let mut stream = connect_raw(server.address);
    send_client_message(
        &mut stream,
        &ClientMessage::auth("example agent", valid_token()),
    );
    match read_server_message(&mut stream) {
        Some(ServerMessage::Auth(ack)) => {
            assert!(!ack.ok);
            assert_eq!(ack.message.as_deref(), Some("unauthorized"));
        }
        other => panic!("expected an auth rejection, got {other:?}"),
    }
    assert!(read_server_message(&mut stream).is_none());
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        0,
        "invalid agent_id must not reach auth"
    );

    let mut stream = connect_raw(server.address);
    send_client_message(&mut stream, &ClientMessage::auth(AGENT_ID, wrong_token()));
    match read_server_message(&mut stream) {
        Some(ServerMessage::Auth(ack)) => {
            assert!(!ack.ok);
            assert_eq!(ack.message.as_deref(), Some("unauthorized"));
        }
        other => panic!("expected an auth rejection, got {other:?}"),
    }
    assert!(read_server_message(&mut stream).is_none());
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn http_health_check_and_routing() {
    let server = spawn_default(test_options());

    let (status, headers, body) = http_request(server.address, &health_request());
    assert_eq!(status, 200);
    assert_eq!(body, br#"{"ok":true,"service":"lanx-server"}"#);
    assert_eq!(headers.first("connection"), Some("close"));
    assert_eq!(headers.first("content-type"), Some("application/json"));

    let request = format!("POST {} HTTP/1.1\r\nHost: example\r\n\r\n", HEALTH_PATH);
    let (status, headers, _) = http_request(server.address, request.as_bytes());
    assert_eq!(status, 405);
    assert_eq!(headers.first("allow"), Some("GET"));

    let request = format!("GET {} HTTP/1.1\r\nHost: example\r\n\r\n", REPORT_PATH);
    let (status, headers, _) = http_request(server.address, request.as_bytes());
    assert_eq!(status, 405);
    assert_eq!(headers.first("allow"), Some("POST"));

    let request = format!("PUT {} HTTP/1.1\r\nHost: example\r\n\r\n", REPORT_PATH);
    let (status, headers, _) = http_request(server.address, request.as_bytes());
    assert_eq!(status, 405);
    assert_eq!(headers.first("allow"), Some("POST"));

    let (status, _, _) = http_request(
        server.address,
        b"GET /example HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(status, 404);
    let (status, _, _) = http_request(
        server.address,
        b"POST /example HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(status, 404);

    let (status, _, _) = http_request(server.address, b"GET / HTTP/1.0\r\nHost: example\r\n\r\n");
    assert_eq!(status, 505);

    let (status, _, _) = http_request(server.address, b"GET /api/v1/health HTTP/1.1\r\n\r\n");
    assert_eq!(status, 400, "missing Host must be rejected");

    let (status, _, _) = http_request(
        server.address,
        b"GET /api/v1/health HTTP/1.1\r\nHost: example\r\nHost: example\r\n\r\n",
    );
    assert_eq!(status, 400, "duplicate Host must be rejected");

    let (status, _, _) = http_request(
        server.address,
        b"GET /api/v1/health HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer example-token\r\nAuthorization: Bearer example-token\r\n\r\n",
    );
    assert_eq!(status, 400, "duplicate Authorization must be rejected");

    let (status, _, _) = http_request(
        server.address,
        b"GET /api/v1/health HTTP/1.1\r\nHost: example\r\nX-Test: example\rvalue\r\n\r\n",
    );
    assert_eq!(
        status, 400,
        "control characters in header values must be rejected"
    );

    let (status, _, _) = http_request(
        server.address,
        b"GET /api/v1/health HTTP/1.1\r\nHost: example\r\nX-Test: example\r\n folded\r\n\r\n",
    );
    assert_eq!(status, 400, "folded header lines must be rejected");

    let mut chunked = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nTransfer-Encoding: chunked\r\n\r\n",
        REPORT_PATH
    )
    .into_bytes();
    chunked.extend_from_slice(b"5\r\nexample\r\n0\r\n\r\n");
    let (status, _, _) = http_request(server.address, &chunked);
    assert_eq!(status, 400, "chunked bodies must be rejected");

    let request = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nexample",
        REPORT_PATH
    );
    let (status, _, _) = http_request(server.address, request.as_bytes());
    assert_eq!(status, 400, "duplicate Content-Length must be rejected");

    for bad_length in ["abc", "+5", "-1", "1 2"] {
        let request = format!(
            "POST {} HTTP/1.1\r\nHost: example\r\nContent-Length: {bad_length}\r\n\r\n",
            REPORT_PATH
        );
        let (status, _, _) = http_request(server.address, request.as_bytes());
        assert_eq!(
            status, 400,
            "invalid Content-Length {bad_length} must be rejected"
        );
    }

    let request = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Length: 5000\r\n\r\n",
        REPORT_PATH,
        valid_token()
    );
    let (status, _, _) = http_request(server.address, request.as_bytes());
    assert_eq!(
        status, 413,
        "declared body above the limit must be rejected before auth or body read"
    );

    let mut oversized_head = b"GET /api/v1/health HTTP/1.1\r\nHost: example\r\nX-Big: ".to_vec();
    oversized_head.resize(MAX_HTTP_HEADER_BYTES + 1, b'a');
    let (status, _, _) = http_request(server.address, &oversized_head);
    assert_eq!(status, 431);

    let request = format!(
        "GET {} HTTP/1.1\r\nHost: example\r\nContent-Length: 5\r\n\r\n",
        HEALTH_PATH
    );
    let (status, _, _) = http_request(server.address, request.as_bytes());
    assert_eq!(status, 400, "a health check with a body must be rejected");

    let request = b"GET /api/v1/health?example=1 HTTP/1.1\r\nHost: example\r\n\r\n";
    let (status, _, _) = http_request(server.address, request);
    assert_eq!(status, 400, "query strings are not supported");

    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn http_report_authenticates_before_reading_the_body() {
    let server = spawn_default(test_options());
    let body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");

    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, &body),
    );
    assert_eq!(status, 200);
    assert!(ack_from_body(&response).ok);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 1);

    let wrong = wrong_token();
    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&wrong, AGENT_ID, &body),
    );
    assert_eq!(status, 401);
    let ack = ack_from_body(&response);
    assert!(!ack.ok);
    assert_eq!(ack.message.as_deref(), Some("unauthorized"));
    let rendered = String::from_utf8_lossy(&response);
    assert!(
        !rendered.contains(&wrong),
        "401 body must not echo the token"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 2);

    let missing_authorization = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Length: 2\r\n\r\n{{}}",
        REPORT_PATH
    );
    let (status, _, _) = http_request(server.address, missing_authorization.as_bytes());
    assert_eq!(status, 401, "missing Authorization must be unauthorized");
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        2,
        "missing Authorization must not reach auth"
    );

    let missing_agent = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\nContent-Length: 2\r\n\r\n{{}}",
        REPORT_PATH,
        valid_token()
    );
    let (status, _, _) = http_request(server.address, missing_agent.as_bytes());
    assert_eq!(status, 401, "missing agent header must be unauthorized");
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        2,
        "missing agent header must not reach auth"
    );

    let invalid_agent = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\n{AGENT_ID_HEADER}: example agent\r\nContent-Length: 2\r\n\r\n{{}}",
        REPORT_PATH,
        valid_token()
    );
    let (status, _, _) = http_request(server.address, invalid_agent.as_bytes());
    assert_eq!(status, 401, "invalid agent header must be unauthorized");
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        2,
        "invalid agent header must not reach auth"
    );

    let duplicate_authorization = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\nAuthorization: Bearer {}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Length: 2\r\n\r\n{{}}",
        REPORT_PATH,
        valid_token(),
        valid_token()
    );
    let (status, _, _) = http_request(server.address, duplicate_authorization.as_bytes());
    assert_eq!(
        status, 400,
        "duplicate Authorization must be rejected as invalid"
    );

    let duplicate_agent = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Length: 2\r\n\r\n{{}}",
        REPORT_PATH,
        valid_token()
    );
    let (status, _, _) = http_request(server.address, duplicate_agent.as_bytes());
    assert_eq!(
        status, 400,
        "duplicate agent header must be rejected as invalid"
    );

    let mismatch_body =
        serde_json::to_vec(&sample_report(SECOND_AGENT_ID)).expect("encode mismatch report");
    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, &mismatch_body),
    );
    assert_eq!(status, 400);
    assert_eq!(
        ack_from_body(&response).message.as_deref(),
        Some("report rejected")
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let mut invalid = sample_report(AGENT_ID);
    invalid.timestamp_ms = 0;
    let invalid_body = serde_json::to_vec(&invalid).expect("encode invalid report");
    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, &invalid_body),
    );
    assert_eq!(status, 400);
    assert_eq!(
        ack_from_body(&response).message.as_deref(),
        Some("report rejected")
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, b"not json"),
    );
    assert_eq!(status, 400);
    assert_eq!(
        ack_from_body(&response).message.as_deref(),
        Some("bad request")
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let mut headers_only = connect_raw(server.address);
    let head = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Length: 100\r\n\r\n",
        REPORT_PATH,
        wrong_token()
    );
    headers_only
        .write_all(head.as_bytes())
        .expect("write headers only");
    headers_only.flush().expect("flush headers only");
    let started = Instant::now();
    let (status, _, response) = read_http_response(&mut headers_only);
    assert_eq!(status, 401, "auth must be decided before the body arrives");
    assert_eq!(
        ack_from_body(&response).message.as_deref(),
        Some("unauthorized")
    );
    assert!(started.elapsed() < Duration::from_secs(1));

    let failing = spawn_plain_with(test_options(), default_auth(), |_| {
        Err("example internal failure detail".to_owned())
    });
    let (status, _, response) = http_request(
        failing.address,
        &post_report_request(&valid_token(), AGENT_ID, &body),
    );
    assert_eq!(status, 500);
    let ack = ack_from_body(&response);
    assert!(!ack.ok);
    assert_eq!(ack.message.as_deref(), Some("report rejected"));
    let rendered = String::from_utf8_lossy(&response);
    assert!(
        !rendered.contains("example internal failure detail"),
        "callback errors must not be echoed"
    );
    assert_eq!(failing.report_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn http_auth_failure_flushes_401_and_drains_a_bounded_body() {
    let options = ServerOptions {
        max_message_bytes: 20_000,
        ..test_options()
    };
    let server = spawn_default(options);
    let mut stream = connect_raw(server.address);
    let head = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Length: 20000\r\n\r\n",
        REPORT_PATH,
        wrong_token()
    );
    stream
        .write_all(head.as_bytes())
        .expect("write auth failure head");
    stream.write_all(b"example-bo").expect("write partial body");
    stream.flush().expect("flush auth failure request");
    let started = Instant::now();
    let (status, _, response) = read_http_response(&mut stream);
    assert_eq!(status, 401);
    assert_eq!(
        ack_from_body(&response).message.as_deref(),
        Some("unauthorized")
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn auth_failures_are_rate_limited_per_ip_and_agent() {
    let second_token = "example-second-token-0123456789abcdef0123456789abcdef".to_owned();
    let first_token = valid_token();
    let first_token_auth = first_token.clone();
    let second_token_auth = second_token.clone();
    let auth = move |agent_id: &str, token: &str| {
        (agent_id == AGENT_ID && token == first_token_auth)
            || (agent_id == SECOND_AGENT_ID && token == second_token_auth)
    };
    let server = spawn_plain_with(test_options(), auth, |_| Ok(empty_report_ack()));

    for _ in 0..MAX_FAILURES_PER_WINDOW {
        let mut stream = connect_raw(server.address);
        send_client_message(&mut stream, &ClientMessage::auth(AGENT_ID, wrong_token()));
        match read_server_message(&mut stream) {
            Some(ServerMessage::Auth(ack)) => {
                assert!(!ack.ok);
                assert_eq!(ack.message.as_deref(), Some("unauthorized"));
            }
            other => panic!("expected an auth rejection, got {other:?}"),
        }
        assert!(read_server_message(&mut stream).is_none());
    }
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        MAX_FAILURES_PER_WINDOW
    );

    let mut blocked = connect_raw(server.address);
    send_client_message(&mut blocked, &ClientMessage::auth(AGENT_ID, valid_token()));
    match read_server_message(&mut blocked) {
        Some(ServerMessage::Auth(ack)) => assert!(
            !ack.ok,
            "a rate limited key must be rejected even with the correct token"
        ),
        other => panic!("expected an auth rejection, got {other:?}"),
    }
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        MAX_FAILURES_PER_WINDOW,
        "rate limited key must not reach auth"
    );

    let mut other_agent = connect_raw(server.address);
    send_client_message(
        &mut other_agent,
        &ClientMessage::auth(SECOND_AGENT_ID, &second_token),
    );
    assert!(
        matches!(read_server_message(&mut other_agent), Some(ServerMessage::Auth(ack)) if ack.ok)
    );
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        MAX_FAILURES_PER_WINDOW + 1
    );

    let first_token_http = first_token.clone();
    let second_token_http = second_token.clone();
    let auth = move |agent_id: &str, token: &str| {
        (agent_id == AGENT_ID && token == first_token_http)
            || (agent_id == SECOND_AGENT_ID && token == second_token_http)
    };
    let http_server = spawn_plain_with(test_options(), auth, |_| Ok(empty_report_ack()));
    let body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");
    for _ in 0..MAX_FAILURES_PER_WINDOW {
        let (status, _, response) = http_request(
            http_server.address,
            &post_report_request(&wrong_token(), AGENT_ID, &body),
        );
        assert_eq!(status, 401);
        assert_eq!(
            ack_from_body(&response).message.as_deref(),
            Some("unauthorized")
        );
    }
    assert_eq!(
        http_server.auth_calls.load(Ordering::SeqCst),
        MAX_FAILURES_PER_WINDOW
    );
    let (status, _, _) = http_request(
        http_server.address,
        &post_report_request(&valid_token(), AGENT_ID, &body),
    );
    assert_eq!(
        status, 401,
        "rate limited agent must be rejected over HTTP too"
    );
    assert_eq!(
        http_server.auth_calls.load(Ordering::SeqCst),
        MAX_FAILURES_PER_WINDOW
    );
    let second_report =
        serde_json::to_vec(&sample_report(SECOND_AGENT_ID)).expect("encode second report");
    let (status, _, response) = http_request(
        http_server.address,
        &post_report_request(&second_token, SECOND_AGENT_ID, &second_report),
    );
    assert_eq!(
        status, 200,
        "another agent from the same IP must not be affected"
    );
    assert!(ack_from_body(&response).ok);
    assert_eq!(http_server.report_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        http_server.auth_calls.load(Ordering::SeqCst),
        MAX_FAILURES_PER_WINDOW + 1
    );
}

#[test]
fn ws_handshake_and_message_rules() {
    let server = spawn_default(test_options());

    let mut stream = ws_connect(server.address);
    let auth_payload =
        serde_json::to_vec(&ClientMessage::auth(AGENT_ID, valid_token())).expect("encode auth");
    ws_send(&mut stream, &ws_text_frame(&auth_payload));
    match ws_read_message(&mut stream) {
        Some(ServerMessage::Auth(ack)) => assert!(ack.ok),
        other => panic!("expected an auth ok message, got {other:?}"),
    }
    let report_payload =
        serde_json::to_vec(&ClientMessage::report(sample_report(AGENT_ID))).expect("encode report");
    ws_send(&mut stream, &ws_text_frame(&report_payload));
    match ws_read_message(&mut stream) {
        Some(ServerMessage::Ack(ack)) => assert!(ack.ok),
        other => panic!("expected an ack, got {other:?}"),
    }
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::PING, b"example-ping"),
    );
    let (header, payload) = ws_read_frame(&mut stream).expect("expected a pong frame");
    assert_eq!(header.opcode, ws::opcode::PONG);
    assert!(header.fin);
    assert!(!header.masked);
    assert_eq!(payload, b"example-ping");

    ws_send(
        &mut stream,
        &ws_masked_frame(false, ws::opcode::TEXT, &report_payload[..10]),
    );
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::PING, b"example-fragment-ping"),
    );
    let (header, payload) =
        ws_read_frame(&mut stream).expect("expected a pong during fragmentation");
    assert_eq!(header.opcode, ws::opcode::PONG);
    assert_eq!(payload, b"example-fragment-ping");
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::CONTINUATION, &report_payload[10..]),
    );
    match ws_read_message(&mut stream) {
        Some(ServerMessage::Ack(ack)) => assert!(ack.ok),
        other => panic!("expected an ack for the fragmented report, got {other:?}"),
    }
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 2);

    let mut close_payload = ws::close_payload(1000).to_vec();
    close_payload.extend_from_slice(b"bye");
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::CLOSE, &close_payload),
    );
    let (header, payload) = ws_read_frame(&mut stream).expect("expected a close reply");
    assert_eq!(header.opcode, ws::opcode::CLOSE);
    assert_eq!(payload, ws::close_payload(1000));

    let mut second_auth = ws_connect(server.address);
    ws_send(&mut second_auth, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut second_auth), Some(ServerMessage::Auth(ack)) if ack.ok));
    ws_send(&mut second_auth, &ws_text_frame(&auth_payload));
    match ws_read_message(&mut second_auth) {
        Some(ServerMessage::Error { message }) => assert_eq!(message, "protocol error"),
        other => panic!("expected a protocol error after a second auth, got {other:?}"),
    }
    assert!(
        ws_read_frame(&mut second_auth).is_none(),
        "connection should close after the second auth"
    );
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 2);

    let mut unauthenticated = ws_connect(server.address);
    ws_send(&mut unauthenticated, &ws_text_frame(&report_payload));
    match ws_read_message(&mut unauthenticated) {
        Some(ServerMessage::Error { message }) => assert_eq!(message, "authentication required"),
        other => panic!("expected an authentication required error, got {other:?}"),
    }
    assert!(
        ws_read_message(&mut unauthenticated)
            .is_none_or(|message| !matches!(message, ServerMessage::Ack(_)))
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 2);

    let mut invalid_agent = ws_connect(server.address);
    let invalid_auth = serde_json::to_vec(&ClientMessage::auth("example agent", valid_token()))
        .expect("encode invalid auth");
    ws_send(&mut invalid_agent, &ws_text_frame(&invalid_auth));
    match ws_read_message(&mut invalid_agent) {
        Some(ServerMessage::Auth(ack)) => {
            assert!(!ack.ok);
            assert_eq!(ack.message.as_deref(), Some("unauthorized"));
        }
        other => panic!("expected an auth rejection, got {other:?}"),
    }
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        2,
        "invalid agent_id must not reach auth"
    );
}

#[test]
fn ws_handshake_validation_rejects_bad_requests() {
    let server = spawn_default(test_options());

    let (status, _, _) = http_request(
        server.address,
        b"GET / HTTP/1.1\r\nHost: example\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
    );
    assert_eq!(
        status, 400,
        "missing Connection upgrade token must be rejected"
    );

    let (status, headers, _) = http_request(
        server.address,
        b"GET / HTTP/1.1\r\nHost: example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 12\r\n\r\n",
    );
    assert_eq!(status, 426);
    assert_eq!(headers.first("sec-websocket-version"), Some("13"));

    let (status, _, _) = http_request(
        server.address,
        b"GET / HTTP/1.1\r\nHost: example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: not-base64\r\nSec-WebSocket-Version: 13\r\n\r\n",
    );
    assert_eq!(status, 400, "invalid websocket key must be rejected");

    let short_key = ws::base64_encode(&[0u8; 15]);
    let request = format!(
        "GET / HTTP/1.1\r\nHost: example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {short_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    let (status, _, _) = http_request(server.address, request.as_bytes());
    assert_eq!(
        status, 400,
        "keys not decoding to 16 bytes must be rejected"
    );

    let (status, _, _) = http_request(
        server.address,
        b"GET / HTTP/1.1\r\nHost: example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
    );
    assert_eq!(status, 400, "duplicate websocket keys must be rejected");

    let (status, _, _) = http_request(
        server.address,
        b"GET / HTTP/1.1\r\nHost: example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
    );
    assert_eq!(status, 101, "a valid handshake must be accepted");

    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn ws_protocol_violations_close_the_connection() {
    let server = spawn_default(test_options());
    let auth_payload =
        serde_json::to_vec(&ClientMessage::auth(AGENT_ID, valid_token())).expect("encode auth");

    let mut unmasked = Vec::new();
    ws::write_ws_frame(&mut unmasked, true, ws::opcode::TEXT, &auth_payload, false)
        .expect("encode unmasked frame");
    let mut stream = ws_connect(server.address);
    ws_send(&mut stream, &unmasked);
    ws_expect_close(&mut stream, 1002);

    let mut reserved_bit = ws_masked_frame(true, ws::opcode::TEXT, &auth_payload);
    reserved_bit[0] |= 0x40;
    let mut stream = ws_connect(server.address);
    ws_send(&mut stream, &reserved_bit);
    ws_expect_close(&mut stream, 1002);

    let mut reserved_opcode = ws_masked_frame(true, 0x3, &auth_payload);
    reserved_opcode[0] = (reserved_opcode[0] & 0x80) | 0x3;
    let mut stream = ws_connect(server.address);
    ws_send(&mut stream, &reserved_opcode);
    ws_expect_close(&mut stream, 1002);

    let mut stream = ws_connect(server.address);
    ws_send(&mut stream, &ws_masked_header(true, ws::opcode::PING, 126));
    ws_expect_close(&mut stream, 1002);

    let mut stream = ws_connect(server.address);
    ws_send(&mut stream, &ws_masked_header(false, ws::opcode::PING, 0));
    ws_expect_close(&mut stream, 1002);

    let mut stream = ws_connect(server.address);
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::CONTINUATION, b"{}"),
    );
    ws_expect_close(&mut stream, 1002);

    let mut stream = ws_connect(server.address);
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::BINARY, b"{}"),
    );
    ws_expect_close(&mut stream, 1003);

    let mut stream = ws_connect(server.address);
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::TEXT, &[0xff, 0xfe]),
    );
    ws_expect_close(&mut stream, 1007);

    let mut stream = ws_connect(server.address);
    ws_send(&mut stream, &ws_masked_frame(false, ws::opcode::TEXT, b"a"));
    ws_send(&mut stream, &ws_masked_frame(true, ws::opcode::TEXT, b"b"));
    ws_expect_close(&mut stream, 1002);

    let mut stream = ws_connect(server.address);
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::CLOSE, &[0x00]),
    );
    ws_expect_close(&mut stream, 1002);

    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);

    let options = ServerOptions {
        max_message_bytes: HARD_MAX_MESSAGE_BYTES,
        ..test_options()
    };
    let large_server = spawn_default(options);

    let mut stream = ws_connect(large_server.address);
    ws_send(
        &mut stream,
        &ws_masked_header(true, ws::opcode::TEXT, PRE_AUTH_MAX_MESSAGE_BYTES + 1),
    );
    ws_expect_close(&mut stream, 1009);

    let mut stream = ws_connect(large_server.address);
    ws_send(
        &mut stream,
        &ws_masked_frame(false, ws::opcode::TEXT, &vec![b'a'; 9000]),
    );
    ws_send(
        &mut stream,
        &ws_masked_header(true, ws::opcode::CONTINUATION, 8000),
    );
    ws_expect_close(&mut stream, 1009);

    assert_eq!(large_server.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(large_server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn inflight_budget_rejects_reports_and_is_released_between_messages() {
    let options = ServerOptions {
        max_inflight_bytes: 64 * 1024 + 1500,
        ..test_options()
    };
    let body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");
    assert!(
        body.len() > 750,
        "sample report must be large enough for this budget test"
    );
    let server = spawn_default(options);

    let mut stream = connect_raw(server.address);
    authenticate_tcp(&mut stream);
    send_client_message(&mut stream, &ClientMessage::report(sample_report(AGENT_ID)));
    assert!(
        read_server_message(&mut stream).is_none(),
        "an over-budget tcp report must close the connection"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);

    let mut second = connect_raw(server.address);
    authenticate_tcp(&mut second);
    assert_eq!(
        server.auth_calls.load(Ordering::SeqCst),
        2,
        "the budget guard must be released after a rejected report"
    );

    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, &body),
    );
    assert_eq!(status, 503);
    assert_eq!(
        ack_from_body(&response).message.as_deref(),
        Some("server busy")
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);

    let mut ws_stream = ws_connect(server.address);
    let auth_payload =
        serde_json::to_vec(&ClientMessage::auth(AGENT_ID, valid_token())).expect("encode auth");
    ws_send(&mut ws_stream, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut ws_stream), Some(ServerMessage::Auth(ack)) if ack.ok));
    let report_payload =
        serde_json::to_vec(&ClientMessage::report(sample_report(AGENT_ID))).expect("encode report");
    ws_send(&mut ws_stream, &ws_text_frame(&report_payload));
    assert!(
        ws_read_frame(&mut ws_stream).is_none(),
        "an over-budget ws report must close the connection"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn inflight_guard_is_held_through_on_report() {
    let options = ServerOptions {
        max_inflight_bytes: 64 * 1024 + 3000,
        ..test_options()
    };
    let body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");
    assert!(
        body.len() <= 1500,
        "sample report must fit the blocking budget test"
    );
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let first_call = Arc::new(AtomicUsize::new(0));
    let server = spawn_plain_with(options, default_auth(), move |_| {
        if first_call.fetch_add(1, Ordering::SeqCst) == 0 {
            let _ = entered_tx.send(());
            let _ = release_rx
                .lock()
                .expect("lock release channel")
                .recv_timeout(Duration::from_secs(5));
        }
        Ok(empty_report_ack())
    });

    let mut first = connect_raw(server.address);
    authenticate_tcp(&mut first);
    send_client_message(&mut first, &ClientMessage::report(sample_report(AGENT_ID)));
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("on_report should be entered");

    let mut blocked = connect_raw(server.address);
    send_client_message(&mut blocked, &ClientMessage::auth(AGENT_ID, valid_token()));
    assert!(
        read_server_message(&mut blocked).is_none(),
        "the in-flight guard must occupy budget while on_report runs"
    );
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 1);

    release_tx.send(()).expect("release on_report");
    match read_server_message(&mut first) {
        Some(ServerMessage::Ack(ack)) => assert!(ack.ok),
        other => panic!("expected an ack after on_report returns, got {other:?}"),
    }
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);

    let mut third = connect_raw(server.address);
    authenticate_tcp(&mut third);
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn connection_limits_and_timeouts_apply() {
    let limited = spawn_default(ServerOptions {
        max_connections: 1,
        ..test_options()
    });
    let mut first = connect_raw(limited.address);
    thread::sleep(Duration::from_millis(100));
    let mut second = connect_raw(limited.address);
    assert!(
        read_server_message(&mut second).is_none(),
        "a second connection above max_connections must be closed"
    );
    authenticate_tcp(&mut first);

    let slow_handshake = spawn_default(ServerOptions {
        handshake_timeout: Duration::from_millis(200),
        ..test_options()
    });
    let mut silent = connect_raw(slow_handshake.address);
    let started = Instant::now();
    assert!(
        read_server_message(&mut silent).is_none(),
        "a silent peer must be closed after the handshake timeout"
    );
    assert!(started.elapsed() >= Duration::from_millis(100));
    assert!(started.elapsed() < Duration::from_secs(2));

    let idle = spawn_default(ServerOptions {
        handshake_timeout: Duration::from_secs(1),
        idle_timeout: Duration::from_millis(200),
        ..test_options()
    });
    let mut idle_stream = connect_raw(idle.address);
    authenticate_tcp(&mut idle_stream);
    thread::sleep(Duration::from_millis(500));
    assert!(
        read_server_message(&mut idle_stream).is_none(),
        "an idle authenticated connection must be closed"
    );
}

#[test]
fn ws_validation_failures_close_the_connection() {
    let server = spawn_default(test_options());
    let auth_payload =
        serde_json::to_vec(&ClientMessage::auth(AGENT_ID, valid_token())).expect("encode auth");

    let mut stream = ws_connect(server.address);
    ws_send(&mut stream, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut stream), Some(ServerMessage::Auth(ack)) if ack.ok));
    let mut invalid = sample_report(AGENT_ID);
    invalid.timestamp_ms = 0;
    let invalid_payload =
        serde_json::to_vec(&ClientMessage::report(invalid)).expect("encode invalid report");
    ws_send(&mut stream, &ws_text_frame(&invalid_payload));
    match ws_read_message(&mut stream) {
        Some(ServerMessage::Ack(ack)) => {
            assert!(!ack.ok);
            assert_eq!(ack.message.as_deref(), Some("report rejected"));
        }
        other => panic!("expected a rejected ack, got {other:?}"),
    }
    assert!(
        ws_read_frame(&mut stream).is_none(),
        "a ws validation failure must close the connection"
    );

    let mut mismatch = ws_connect(server.address);
    ws_send(&mut mismatch, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut mismatch), Some(ServerMessage::Auth(ack)) if ack.ok));
    let mismatch_payload =
        serde_json::to_vec(&ClientMessage::report(sample_report(SECOND_AGENT_ID)))
            .expect("encode mismatch report");
    ws_send(&mut mismatch, &ws_text_frame(&mismatch_payload));
    match ws_read_message(&mut mismatch) {
        Some(ServerMessage::Ack(ack)) => {
            assert!(!ack.ok);
            assert_eq!(ack.message.as_deref(), Some("report rejected"));
        }
        other => panic!("expected a rejected ack, got {other:?}"),
    }
    assert!(
        ws_read_frame(&mut mismatch).is_none(),
        "a ws agent_id mismatch must close the connection"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn ws_callback_error_keeps_the_connection() {
    let failing = spawn_plain_with(test_options(), default_auth(), |_| {
        Err("example internal failure detail".to_owned())
    });
    let auth_payload =
        serde_json::to_vec(&ClientMessage::auth(AGENT_ID, valid_token())).expect("encode auth");
    let report_payload =
        serde_json::to_vec(&ClientMessage::report(sample_report(AGENT_ID))).expect("encode report");

    let mut stream = ws_connect(failing.address);
    ws_send(&mut stream, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut stream), Some(ServerMessage::Auth(ack)) if ack.ok));
    for _ in 0..2 {
        ws_send(&mut stream, &ws_text_frame(&report_payload));
        match ws_read_message(&mut stream) {
            Some(ServerMessage::Ack(ack)) => {
                assert!(!ack.ok);
                assert_eq!(ack.message.as_deref(), Some("report rejected"));
            }
            other => panic!("expected a rejected ack for a callback error, got {other:?}"),
        }
    }
    assert_eq!(failing.report_calls.load(Ordering::SeqCst), 2);

    let mut ping_after = ws_connect(failing.address);
    ws_send(&mut ping_after, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut ping_after), Some(ServerMessage::Auth(ack)) if ack.ok));
    ws_send(
        &mut ping_after,
        &ws_masked_frame(true, ws::opcode::PING, b"example-ping"),
    );
    let (header, payload) =
        ws_read_frame(&mut ping_after).expect("expected a pong after a callback error");
    assert_eq!(header.opcode, ws::opcode::PONG);
    assert_eq!(payload, b"example-ping");
}

#[test]
fn failure_limiter_counts_resets_and_expires() {
    let limiter = |window: Duration, max_failures: usize, max_keys: usize| FailureLimiter {
        window,
        max_failures,
        max_keys,
        failures: Mutex::new(HashMap::new()),
    };
    let ip: IpAddr = "127.0.0.1".parse().expect("loopback address");
    let fail_calls = Arc::new(AtomicUsize::new(0));
    let fail_counter = Arc::clone(&fail_calls);
    let fail: AuthFn = Arc::new(move |_, _| {
        fail_counter.fetch_add(1, Ordering::SeqCst);
        false
    });
    let succeed: AuthFn = Arc::new(|_, _| true);

    let counted = limiter(Duration::from_millis(100), 2, 8);
    assert!(!counted.attempt(ip, "example-agent-01", "example-token", &fail));
    assert!(!counted.attempt(ip, "example-agent-01", "example-token", &fail));
    assert!(!counted.attempt(ip, "example-agent-01", "example-token", &succeed));
    assert_eq!(
        fail_calls.load(Ordering::SeqCst),
        2,
        "a blocked key must not call auth again"
    );
    assert!(
        counted.attempt(ip, "example-agent-02", "example-token", &succeed),
        "another agent_id keeps its own counter"
    );

    let reset = limiter(Duration::from_secs(60), 2, 8);
    assert!(!reset.attempt(ip, "example-agent-01", "example-token", &fail));
    assert!(reset.attempt(ip, "example-agent-01", "example-token", &succeed));
    assert!(
        !reset
            .lock()
            .contains_key(&(ip, "example-agent-01".to_owned())),
        "a successful auth resets the key"
    );

    thread::sleep(Duration::from_millis(150));
    assert!(
        counted.attempt(ip, "example-agent-01", "example-token", &succeed),
        "failures older than the window expire"
    );
}

#[test]
fn failure_limiter_full_table_fails_closed_without_eviction() {
    let limiter = FailureLimiter {
        window: Duration::from_millis(120),
        max_failures: 1,
        max_keys: 2,
        failures: Mutex::new(HashMap::new()),
    };
    let ip: IpAddr = "127.0.0.1".parse().expect("loopback address");
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let auth_counter = Arc::clone(&auth_calls);
    let fail: AuthFn = Arc::new(move |_, _| {
        auth_counter.fetch_add(1, Ordering::SeqCst);
        false
    });
    let succeed: AuthFn = Arc::new(|_, _| true);
    let key_of = |agent_id: &str| (ip, agent_id.to_owned());

    assert!(!limiter.attempt(ip, "example-agent-01", "example-token", &fail));
    assert!(!limiter.attempt(ip, "example-agent-02", "example-token", &fail));
    assert_eq!(auth_calls.load(Ordering::SeqCst), 2);
    assert_eq!(limiter.lock().len(), 2);

    limiter.reject(ip, "example-agent-03");
    assert_eq!(
        limiter.lock().len(),
        2,
        "a full table must not grow past max_keys"
    );
    assert!(limiter.lock().contains_key(&key_of("example-agent-01")));
    assert!(limiter.lock().contains_key(&key_of("example-agent-02")));
    assert!(
        !limiter.lock().contains_key(&key_of("example-agent-03")),
        "a new key is not recorded while the table is full with unexpired keys"
    );

    assert!(
        !limiter.attempt(ip, "example-agent-01", "example-token", &succeed),
        "an existing blocked key stays blocked and keeps its record"
    );
    assert_eq!(auth_calls.load(Ordering::SeqCst), 2);
    assert!(
        !limiter.attempt(ip, "example-agent-03", "example-token", &fail),
        "a new key fails closed while the table is full"
    );
    assert!(
        !limiter.attempt(ip, "example-agent-04", "example-token", &succeed),
        "a new key is rejected before auth even with valid credentials while the table is full"
    );
    assert_eq!(
        auth_calls.load(Ordering::SeqCst),
        2,
        "fail-closed rejections for new keys must not call auth"
    );

    thread::sleep(Duration::from_millis(180));
    assert!(
        !limiter.attempt(ip, "example-agent-03", "example-token", &fail),
        "once the old entries expire, a new key can be tracked again"
    );
    assert_eq!(auth_calls.load(Ordering::SeqCst), 3);
    assert_eq!(limiter.lock().len(), 1);
    assert!(limiter.lock().contains_key(&key_of("example-agent-03")));
    assert!(
        !limiter.lock().contains_key(&key_of("example-agent-01")),
        "expired keys are pruned to make room"
    );
}

#[test]
fn failure_limiter_is_atomic_under_concurrent_attempts() {
    let limiter = Arc::new(FailureLimiter {
        window: Duration::from_secs(60),
        max_failures: 3,
        max_keys: 128,
        failures: Mutex::new(HashMap::new()),
    });
    let ip: IpAddr = "127.0.0.1".parse().expect("loopback address");
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let auth_counter = Arc::clone(&auth_calls);
    let fail: AuthFn = Arc::new(move |_, _| {
        auth_counter.fetch_add(1, Ordering::SeqCst);
        false
    });
    let mut handles = Vec::new();
    for _ in 0..16 {
        let limiter = Arc::clone(&limiter);
        let fail = Arc::clone(&fail);
        handles.push(thread::spawn(move || {
            for _ in 0..8 {
                assert!(!limiter.attempt(ip, "example-agent-01", "example-token", &fail));
            }
        }));
    }
    for handle in handles {
        handle.join().expect("join limiter thread");
    }
    assert_eq!(
        auth_calls.load(Ordering::SeqCst),
        3,
        "concurrent attempts must not call auth beyond the failure threshold"
    );
    assert!(
        !limiter.attempt(ip, "example-agent-01", "example-token", &fail),
        "the key stays blocked after the concurrent burst"
    );
    assert_eq!(auth_calls.load(Ordering::SeqCst), 3);
}

#[test]
fn failure_limiter_authenticates_distinct_keys_concurrently() {
    let limiter = Arc::new(FailureLimiter {
        window: Duration::from_secs(60),
        max_failures: 3,
        max_keys: 128,
        failures: Mutex::new(HashMap::new()),
    });
    let ip: IpAddr = "127.0.0.1".parse().expect("loopback address");
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);

    let slow_limiter = Arc::clone(&limiter);
    let slow_auth: AuthFn = Arc::new(move |_, _| {
        started_tx.send(()).expect("notify slow auth started");
        release_rx
            .lock()
            .expect("lock release receiver")
            .recv()
            .expect("wait for slow auth release");
        true
    });
    let slow_handle = thread::spawn(move || {
        slow_limiter.attempt(ip, "example-agent-slow", "example-token", &slow_auth)
    });

    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("slow auth should start");
    let fast_auth: AuthFn = Arc::new(|_, _| true);
    assert!(
        limiter.attempt(ip, "example-agent-fast", "example-token", &fast_auth),
        "another key must authenticate while the slow key's callback is in flight"
    );
    release_tx.send(()).expect("release slow auth");
    assert!(
        slow_handle.join().expect("join slow auth thread"),
        "slow auth should finish successfully"
    );
}

#[test]
fn server_options_are_validated_and_clamped_to_hard_limits() {
    assert_eq!(DEFAULT_MAX_MESSAGE_BYTES, 1024 * 1024);
    assert_eq!(DEFAULT_MAX_INFLIGHT_BYTES, 64 * 1024 * 1024);
    let defaults = ServerOptions::default();
    assert_eq!(defaults.max_message_bytes, DEFAULT_MAX_MESSAGE_BYTES);
    assert_eq!(defaults.max_inflight_bytes, DEFAULT_MAX_INFLIGHT_BYTES);
    assert_eq!(defaults.max_connections, 1024);
    assert_eq!(defaults.handshake_timeout, Duration::from_secs(10));
    assert_eq!(defaults.idle_timeout, Duration::from_secs(120));

    let oversized = ServerOptions {
        max_message_bytes: usize::MAX,
        max_inflight_bytes: usize::MAX,
        ..test_options()
    };
    let normalized =
        normalize_options(oversized).expect("options with oversized limits are clamped");
    assert_eq!(normalized.max_message_bytes, HARD_MAX_MESSAGE_BYTES);
    assert_eq!(normalized.max_inflight_bytes, HARD_MAX_INFLIGHT_BYTES);
    assert_eq!(HARD_MAX_MESSAGE_BYTES, 4 * 1024 * 1024);
    assert_eq!(HARD_MAX_INFLIGHT_BYTES, 1024 * 1024 * 1024);

    assert!(
        normalize_options(ServerOptions {
            handshake_timeout: Duration::ZERO,
            ..test_options()
        })
        .is_err()
    );
    assert!(
        normalize_options(ServerOptions {
            idle_timeout: Duration::ZERO,
            ..test_options()
        })
        .is_err()
    );
}

#[test]
fn slow_http_head_is_rejected_at_the_handshake_deadline() {
    let timeout = Duration::from_millis(200);
    let server = spawn_default(ServerOptions {
        handshake_timeout: timeout,
        ..test_options()
    });
    let stream = connect_raw(server.address);
    let mut writer = stream.try_clone().expect("clone slow header writer");
    let started = Instant::now();
    let sender = thread::spawn(move || {
        for byte in b"GET " {
            if writer
                .write_all(&[*byte])
                .and_then(|_| writer.flush())
                .is_err()
            {
                break;
            }
            thread::sleep(Duration::from_millis(90));
        }
    });
    let mut reader = stream;
    let mut byte = [0u8; 1];
    let read_result = reader.read(&mut byte);
    let elapsed = started.elapsed();
    eprintln!(
        "slow http head: read result {:?} after {:?}",
        read_result.as_ref().map(|read| *read),
        elapsed
    );
    assert!(
        matches!(read_result, Ok(0) | Err(_)),
        "the server must close a connection that drips its header"
    );
    assert!(
        elapsed >= Duration::from_millis(150),
        "the header deadline must not fire too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(600),
        "a slow header must be rejected near the handshake deadline, took {elapsed:?}"
    );
    let _ = sender.join();
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn slow_http_body_is_rejected_at_the_idle_deadline() {
    let timeout = Duration::from_millis(200);
    let server = spawn_default(ServerOptions {
        handshake_timeout: Duration::from_secs(3),
        idle_timeout: timeout,
        ..test_options()
    });
    let stream = connect_raw(server.address);
    let head = format!(
        "POST {} HTTP/1.1\r\nHost: example\r\nAuthorization: Bearer {}\r\n{AGENT_ID_HEADER}: {AGENT_ID}\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n",
        REPORT_PATH,
        valid_token()
    );
    let mut writer = stream.try_clone().expect("clone slow body writer");
    writer
        .write_all(head.as_bytes())
        .expect("write report head");
    writer.flush().expect("flush report head");
    let started = Instant::now();
    let sender = thread::spawn(move || {
        for _ in 0..6 {
            if writer.write_all(b"x").and_then(|_| writer.flush()).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(90));
        }
    });
    let mut reader = stream;
    let mut byte = [0u8; 1];
    let read_result = reader.read(&mut byte);
    let elapsed = started.elapsed();
    eprintln!(
        "slow http body: read result {:?} after {:?}",
        read_result.as_ref().map(|read| *read),
        elapsed
    );
    assert!(
        matches!(read_result, Ok(0) | Err(_)),
        "the server must close a connection that drips its report body"
    );
    assert!(
        elapsed >= Duration::from_millis(150),
        "the body deadline must not fire too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(600),
        "a slow body must be rejected near the idle deadline, took {elapsed:?}"
    );
    let _ = sender.join();
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn slow_pre_auth_tcp_frame_is_rejected_at_the_handshake_deadline() {
    let timeout = Duration::from_millis(200);
    let server = spawn_default(ServerOptions {
        handshake_timeout: timeout,
        ..test_options()
    });
    let stream = connect_raw(server.address);
    let mut writer = stream.try_clone().expect("clone slow frame writer");
    writer
        .write_all(&100u32.to_be_bytes())
        .expect("write slow frame length");
    writer.flush().expect("flush slow frame length");
    let started = Instant::now();
    let sender = thread::spawn(move || {
        for _ in 0..6 {
            if writer.write_all(b"x").and_then(|_| writer.flush()).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(90));
        }
    });
    let mut reader = stream;
    let mut byte = [0u8; 1];
    let read_result = reader.read(&mut byte);
    let elapsed = started.elapsed();
    eprintln!(
        "slow pre-auth tcp frame: read result {:?} after {:?}",
        read_result.as_ref().map(|read| *read),
        elapsed
    );
    assert!(
        matches!(read_result, Ok(0) | Err(_)),
        "the server must close a connection that drips its pre-auth frame"
    );
    assert!(
        elapsed >= Duration::from_millis(150),
        "the handshake deadline must not fire too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(600),
        "a slow pre-auth frame must be rejected near the handshake deadline, took {elapsed:?}"
    );
    let _ = sender.join();
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn slow_ws_fragmented_message_is_rejected_at_the_idle_deadline() {
    let timeout = Duration::from_millis(600);
    let server = spawn_default(ServerOptions {
        handshake_timeout: Duration::from_secs(3),
        idle_timeout: timeout,
        ..test_options()
    });
    let mut stream = ws_connect(server.address);
    let auth_payload =
        serde_json::to_vec(&ClientMessage::auth(AGENT_ID, valid_token())).expect("encode auth");
    ws_send(&mut stream, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut stream), Some(ServerMessage::Auth(ack)) if ack.ok));

    let started = Instant::now();
    ws_send(&mut stream, &ws_masked_frame(false, ws::opcode::TEXT, b"a"));
    thread::sleep(Duration::from_millis(180));
    ws_send(
        &mut stream,
        &ws_masked_frame(true, ws::opcode::PING, b"example-ping"),
    );
    let (header, payload) =
        ws_read_frame(&mut stream).expect("expected a pong for the interleaved ping");
    assert_eq!(header.opcode, ws::opcode::PONG);
    assert_eq!(payload, b"example-ping");
    let target = started + Duration::from_millis(360);
    let now = Instant::now();
    if target > now {
        thread::sleep(target - now);
    }
    ws_send(
        &mut stream,
        &ws_masked_frame(false, ws::opcode::CONTINUATION, b"b"),
    );
    let next_frame = ws_read_frame(&mut stream);
    let elapsed = started.elapsed();
    eprintln!(
        "slow ws fragments: next frame {:?} after {:?}",
        next_frame.as_ref().map(|(header, _)| header.opcode),
        elapsed
    );
    assert!(
        next_frame.is_none(),
        "the server must close the connection once the message deadline passes"
    );
    assert!(
        elapsed >= Duration::from_millis(500),
        "the message deadline must not fire too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(720),
        "fragments and interleaved pings must not extend the message deadline, took {elapsed:?}"
    );
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn transient_accept_errors_are_classified() {
    assert!(!is_transient_accept_error(&io::Error::new(
        io::ErrorKind::ConnectionRefused,
        "example"
    )));
    #[cfg(windows)]
    {
        assert!(is_transient_accept_error(&io::Error::from_raw_os_error(
            10024
        )));
        assert!(is_transient_accept_error(&io::Error::from_raw_os_error(
            10055
        )));
        assert!(!is_transient_accept_error(&io::Error::from_raw_os_error(
            10022
        )));
    }
    #[cfg(unix)]
    {
        assert!(is_transient_accept_error(&io::Error::from_raw_os_error(24)));
        assert!(is_transient_accept_error(&io::Error::from_raw_os_error(23)));
        assert!(!is_transient_accept_error(&io::Error::from_raw_os_error(
            22
        )));
        #[cfg(target_os = "linux")]
        assert!(is_transient_accept_error(&io::Error::from_raw_os_error(
            105
        )));
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        ))]
        assert!(is_transient_accept_error(&io::Error::from_raw_os_error(55)));
    }
}

#[test]
fn slow_post_auth_tcp_frame_is_rejected_at_the_idle_deadline() {
    let timeout = Duration::from_millis(200);
    let server = spawn_default(ServerOptions {
        handshake_timeout: Duration::from_secs(3),
        idle_timeout: timeout,
        ..test_options()
    });
    let stream = connect_raw(server.address);
    let mut reader = stream.try_clone().expect("clone slow frame reader");
    let mut writer = stream;
    send_client_message(&mut writer, &ClientMessage::auth(AGENT_ID, valid_token()));
    match read_server_message(&mut reader) {
        Some(ServerMessage::Auth(ack)) if ack.ok => {}
        other => panic!("expected an auth ok acknowledgement, got {other:?}"),
    }
    writer
        .write_all(&100u32.to_be_bytes())
        .expect("write slow frame length");
    writer.flush().expect("flush slow frame length");
    let started = Instant::now();
    let sender = thread::spawn(move || {
        for _ in 0..6 {
            if writer.write_all(b"x").and_then(|_| writer.flush()).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(90));
        }
    });
    let mut byte = [0u8; 1];
    let read_result = reader.read(&mut byte);
    let elapsed = started.elapsed();
    eprintln!(
        "slow post-auth tcp frame: read result {:?} after {:?}",
        read_result.as_ref().map(|read| *read),
        elapsed
    );
    assert!(
        matches!(read_result, Ok(0) | Err(_)),
        "the server must close a connection that drips a post-auth frame"
    );
    assert!(
        elapsed >= Duration::from_millis(150),
        "the idle deadline must not fire too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(600),
        "a slow post-auth frame must be rejected near the idle deadline, took {elapsed:?}"
    );
    let _ = sender.join();
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 0);
}

/// 启动带 HTTP App 的明文测试服务端，鉴权与上报回调只做计数
/// Start a plain test server with an HTTP app whose auth and report callbacks only count calls
fn spawn_plain_with_app<H>(options: ServerOptions, app: H) -> TestServer
where
    H: Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind app test listener");
    let address = listener.local_addr().expect("app test listener address");
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let report_calls = Arc::new(AtomicUsize::new(0));
    let auth_counter = Arc::clone(&auth_calls);
    let auth_check = default_auth();
    let auth: AuthFn = Arc::new(move |agent_id, token| {
        auth_counter.fetch_add(1, Ordering::SeqCst);
        auth_check(agent_id, token)
    });
    let report_counter = Arc::clone(&report_calls);
    let on_report: ReportFn = Arc::new(move |_| {
        report_counter.fetch_add(1, Ordering::SeqCst);
        Ok(empty_report_ack())
    });
    let app: HttpAppFn = Arc::new(app);
    thread::Builder::new()
        .name("example-test-app-server".to_owned())
        .spawn(move || {
            let _ = serve_plain_with_app(listener, options, auth, on_report, app);
        })
        .expect("spawn app test server");
    TestServer {
        address,
        auth_calls,
        report_calls,
    }
}

/// 发送原始 HTTP 请求并读取直到服务端关闭连接后的完整响应字节
/// Send a raw HTTP request and read the complete response bytes until the server closes the connection
fn http_request_raw(address: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut stream = connect_raw(address);
    stream.write_all(request).expect("write raw app request");
    stream.flush().expect("flush raw app request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .expect("read raw app response");
    response
}

#[test]
fn http_app_receives_request_fields() {
    let seen: Arc<Mutex<Vec<HttpRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_by_app = Arc::clone(&seen);
    let server = spawn_plain_with_app(test_options(), move |request| {
        seen_by_app
            .lock()
            .expect("lock app requests")
            .push(request.clone());
        if request.method == "POST" {
            HttpResponse::new(201, "application/json", br#"{"ok":true}"#.to_vec())
                .with_header("X-Example", "example-post")
        } else {
            HttpResponse::new(200, "text/plain", b"example-get".to_vec())
                .with_header("X-Example", "example-get")
        }
    });

    let mut stream = connect_raw(server.address);
    let get_local = stream.local_addr().expect("client local address for get");
    let request = b"GET /example/route?example=1&second=two HTTP/1.1\r\nHost: example\r\nX-Example: first\r\nX-Example: second\r\nUser-Agent: example-agent\r\n\r\n";
    stream.write_all(request).expect("write app get request");
    stream.flush().expect("flush app get request");
    let (status, headers, body) = read_http_response(&mut stream);
    assert_eq!(status, 200);
    assert_eq!(headers.first("content-type"), Some("text/plain"));
    assert_eq!(headers.first("x-example"), Some("example-get"));
    assert_eq!(headers.first("content-length"), Some("11"));
    assert_eq!(headers.first("connection"), Some("close"));
    assert_eq!(body, b"example-get");

    let body = b"example-body";
    let request = format!(
        "POST /example/submit?example=1 HTTP/1.1\r\nHost: example\r\nContent-Type: application/json\r\nX-Example: post\r\nX-Example: second\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut stream = connect_raw(server.address);
    let post_local = stream.local_addr().expect("client local address for post");
    stream
        .write_all(request.as_bytes())
        .expect("write app post head");
    stream.write_all(body).expect("write app post body");
    stream.flush().expect("flush app post request");
    let (status, headers, response) = read_http_response(&mut stream);
    assert_eq!(status, 201);
    assert_eq!(headers.first("x-example"), Some("example-post"));
    assert_eq!(response, br#"{"ok":true}"#);

    let requests = seen.lock().expect("lock app requests");
    assert_eq!(requests.len(), 2);
    let get = &requests[0];
    assert_eq!(get.method, "GET");
    assert_eq!(get.path, "/example/route");
    assert_eq!(get.query.as_deref(), Some("example=1&second=two"));
    assert_eq!(get.header("X-EXAMPLE"), Some("first"));
    assert_eq!(get.header("x-example"), Some("first"));
    assert_eq!(get.header("X-Missing"), None);
    assert!(
        get.headers
            .contains(&("x-example".to_owned(), "first".to_owned()))
    );
    assert!(
        get.headers
            .contains(&("x-example".to_owned(), "second".to_owned()))
    );
    assert!(
        get.headers
            .iter()
            .all(|(name, _)| *name == name.to_ascii_lowercase()),
        "header names must be stored lowercase"
    );
    assert!(get.body.is_empty());
    assert_eq!(get.peer.ip(), server.address.ip());
    assert_eq!(get.peer.port(), get_local.port());
    assert!(!get.is_tls, "plain listener must set is_tls to false");

    let post = &requests[1];
    assert_eq!(post.method, "POST");
    assert_eq!(post.path, "/example/submit");
    assert_eq!(post.query.as_deref(), Some("example=1"));
    assert_eq!(post.body, b"example-body");
    assert_eq!(post.header("x-example"), Some("post"));
    assert_eq!(post.peer.port(), post_local.port());
    assert!(!post.is_tls);
}

#[test]
fn http_app_does_not_handle_health_report_or_websocket() {
    let app_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&app_calls);
    let server = spawn_plain_with_app(test_options(), move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        HttpResponse::new(418, "text/plain", b"example-app".to_vec())
    });

    let (status, _, body) = http_request(server.address, &health_request());
    assert_eq!(status, 200);
    assert_eq!(body, br#"{"ok":true,"service":"lanx-server"}"#);

    let report_body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");
    let (status, _, body) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, &report_body),
    );
    assert_eq!(status, 200);
    assert!(ack_from_body(&body).ok);
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 1);
    assert_eq!(server.auth_calls.load(Ordering::SeqCst), 1);

    let (status, _, _) = http_request(
        server.address,
        b"GET /api/v1/health?example=1 HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(
        status, 400,
        "health checks with a query keep returning bad_request"
    );

    let request = format!(
        "POST {}?example=1 HTTP/1.1\r\nHost: example\r\nContent-Length: {}\r\n\r\n",
        REPORT_PATH,
        report_body.len()
    );
    let mut raw = request.into_bytes();
    raw.extend_from_slice(&report_body);
    let (status, _, _) = http_request(server.address, &raw);
    assert_eq!(
        status, 400,
        "report requests with a query keep returning bad_request"
    );

    let _ws = ws_connect(server.address);
    assert_eq!(
        app_calls.load(Ordering::SeqCst),
        0,
        "health, report and websocket upgrade requests must not reach the app"
    );
}

#[test]
fn http_app_routes_get_post_and_rejects_other_methods() {
    let app_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&app_calls);
    let server = spawn_plain_with_app(test_options(), move |request| {
        counter.fetch_add(1, Ordering::SeqCst);
        HttpResponse::new(
            200,
            "text/plain",
            format!("{} {}", request.method, request.path).into_bytes(),
        )
    });

    let (status, _, body) = http_request(
        server.address,
        b"GET /unknown HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(status, 200);
    assert_eq!(body, b"GET /unknown");
    assert_eq!(app_calls.load(Ordering::SeqCst), 1);

    let (status, _, body) = http_request(
        server.address,
        b"POST /unknown HTTP/1.1\r\nHost: example\r\nContent-Length: 0\r\n\r\n",
    );
    assert_eq!(status, 200);
    assert_eq!(body, b"POST /unknown");
    assert_eq!(app_calls.load(Ordering::SeqCst), 2);

    let (status, _, body) = http_request(
        server.address,
        b"DELETE /api/v1/agents HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(status, 200);
    assert_eq!(body, b"DELETE /api/v1/agents");
    assert_eq!(app_calls.load(Ordering::SeqCst), 3);

    for method in ["PUT", "PATCH", "OPTIONS", "HEAD"] {
        let request = format!("{method} /api/v1/agents HTTP/1.1\r\nHost: example\r\n\r\n");
        let (status, headers, body) = http_request(server.address, request.as_bytes());
        assert_eq!(status, 405, "{method} must be method_not_allowed");
        assert_eq!(headers.first("content-type"), Some("application/json"));
        assert_eq!(body, br#"{"ok":false,"error":"method_not_allowed"}"#);
    }
    assert_eq!(
        app_calls.load(Ordering::SeqCst),
        3,
        "other methods must not reach the app"
    );

    let (status, _, _) = http_request(
        server.address,
        b"GET /example HTTP/1.1\r\nHost: example\r\nContent-Length: 5\r\n\r\nexample",
    );
    assert_eq!(status, 400, "a GET request with a body must be rejected");
    assert_eq!(app_calls.load(Ordering::SeqCst), 3);
}

#[test]
fn legacy_plain_server_keeps_rejecting_queries_on_unknown_routes() {
    let server = spawn_default(test_options());

    let (status, _, _) = http_request(
        server.address,
        b"GET /example?example=1 HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(
        status, 400,
        "a server without an app keeps the legacy query rejection"
    );

    let (status, _, _) = http_request(
        server.address,
        b"GET /example HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(status, 404);
}

#[test]
fn http_app_rejects_oversized_bodies_before_calling_the_app() {
    let app_calls = Arc::new(AtomicUsize::new(0));
    let last_body: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let counter = Arc::clone(&app_calls);
    let body_store = Arc::clone(&last_body);
    let server = spawn_plain_with_app(test_options(), move |request| {
        counter.fetch_add(1, Ordering::SeqCst);
        body_store
            .lock()
            .expect("lock app body")
            .clone_from(&request.body);
        HttpResponse::new(200, "text/plain", b"example-ok".to_vec())
    });

    let body = vec![b'a'; 4096];
    let request = format!(
        "POST /example HTTP/1.1\r\nHost: example\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut raw = request.into_bytes();
    raw.extend_from_slice(&body);
    let (status, _, response) = http_request(server.address, &raw);
    assert_eq!(status, 200);
    assert_eq!(response, b"example-ok");
    assert_eq!(app_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        last_body.lock().expect("lock app body").len(),
        4096,
        "a body at max_message_bytes must reach the app"
    );

    let oversized = format!(
        "POST /example HTTP/1.1\r\nHost: example\r\nContent-Length: {}\r\n\r\n",
        4097
    );
    let (status, _, _) = http_request(server.address, oversized.as_bytes());
    assert_eq!(status, 413);
    assert_eq!(app_calls.load(Ordering::SeqCst), 1);

    let mut oversized_head = b"GET /example HTTP/1.1\r\nHost: example\r\nX-Big: ".to_vec();
    oversized_head.resize(MAX_HTTP_HEADER_BYTES + 1, b'a');
    let (status, _, _) = http_request(server.address, &oversized_head);
    assert_eq!(status, 431);
    assert_eq!(app_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn http_app_inflight_budget_rejects_before_calling_the_app() {
    let options = ServerOptions {
        max_inflight_bytes: 64 * 1024 + 1500,
        ..test_options()
    };
    let app_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&app_calls);
    let server = spawn_plain_with_app(options, move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        HttpResponse::new(200, "text/plain", b"example-ok".to_vec())
    });

    let body = vec![b'a'; 1000];
    let request = format!(
        "POST /example HTTP/1.1\r\nHost: example\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut raw = request.into_bytes();
    raw.extend_from_slice(&body);
    let (status, _, _) = http_request(server.address, &raw);
    assert_eq!(status, 503, "an over-budget body must be rejected");
    assert_eq!(app_calls.load(Ordering::SeqCst), 0);

    let body = vec![b'a'; 100];
    let request = format!(
        "POST /example HTTP/1.1\r\nHost: example\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut raw = request.into_bytes();
    raw.extend_from_slice(&body);
    let (status, _, _) = http_request(server.address, &raw);
    assert_eq!(status, 200, "a body within the budget must reach the app");
    assert_eq!(app_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn http_app_budget_guard_is_held_while_the_app_runs() {
    let options = ServerOptions {
        max_inflight_bytes: 64 * 1024 + 600,
        ..test_options()
    };
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let app_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&app_calls);
    let server = spawn_plain_with_app(options, move |_| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            let _ = entered_tx.send(());
            let _ = release_rx
                .lock()
                .expect("lock app release channel")
                .recv_timeout(Duration::from_secs(5));
        }
        HttpResponse::new(200, "text/plain", b"example-ok".to_vec())
    });

    let address = server.address;
    let body = b"example-body".to_vec();
    let first = thread::spawn(move || {
        let request = format!(
            "POST /example HTTP/1.1\r\nHost: example\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut raw = request.into_bytes();
        raw.extend_from_slice(&body);
        http_request(address, &raw)
    });
    entered_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the app should be entered");

    let (status, _, _) = http_request(
        server.address,
        b"GET /example/second HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(
        status, 503,
        "the budget guard must reject a second request while the app runs"
    );
    assert_eq!(
        app_calls.load(Ordering::SeqCst),
        1,
        "a request rejected by the budget must not reach the app"
    );

    release_tx.send(()).expect("release the app");
    let (status, _, response) = first.join().expect("join the first app request");
    assert_eq!(status, 200);
    assert_eq!(response, b"example-ok");

    let (status, _, _) = http_request(
        server.address,
        b"GET /example/third HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    assert_eq!(status, 200, "the budget guard must be released afterwards");
    assert_eq!(app_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn slow_http_app_body_is_rejected_at_the_idle_deadline() {
    let timeout = Duration::from_millis(200);
    let app_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&app_calls);
    let server = spawn_plain_with_app(
        ServerOptions {
            handshake_timeout: Duration::from_secs(3),
            idle_timeout: timeout,
            ..test_options()
        },
        move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            HttpResponse::new(200, "text/plain", b"example-ok".to_vec())
        },
    );
    let stream = connect_raw(server.address);
    let mut writer = stream.try_clone().expect("clone slow app body writer");
    writer
        .write_all(b"POST /example HTTP/1.1\r\nHost: example\r\nContent-Length: 100\r\n\r\n")
        .expect("write app request head");
    writer.flush().expect("flush app request head");
    let started = Instant::now();
    let sender = thread::spawn(move || {
        for _ in 0..6 {
            if writer.write_all(b"x").and_then(|_| writer.flush()).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(90));
        }
    });
    let mut reader = stream;
    let mut byte = [0u8; 1];
    let read_result = reader.read(&mut byte);
    let elapsed = started.elapsed();
    eprintln!(
        "slow app body: read result {:?} after {:?}",
        read_result.as_ref().map(|read| *read),
        elapsed
    );
    assert!(
        matches!(read_result, Ok(0) | Err(_)),
        "the server must close a connection that drips an app body"
    );
    assert!(
        elapsed >= Duration::from_millis(150),
        "the body deadline must not fire too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(600),
        "a slow app body must be rejected near the idle deadline, took {elapsed:?}"
    );
    let _ = sender.join();
    assert_eq!(
        app_calls.load(Ordering::SeqCst),
        0,
        "an incomplete body must not reach the app"
    );
}

#[test]
fn http_app_response_headers_are_sanitized_and_cookies_preserved() {
    let server = spawn_plain_with_app(test_options(), |request| match request.path.as_str() {
        "/example/inject" => HttpResponse::new(200, "application/json", br#"{"ok":true}"#.to_vec())
            .with_header("X-Example", "example")
            .with_header("X-Bad\r\nX-Injected", "example")
            .with_header("X-Bad Name", "example")
            .with_header("X-CRLF", "example\r\nX-Injected: example")
            .with_header("X-LF", "example\nX-Injected: example")
            .with_header("X-NUL", "example\0value")
            .with_header("X-Non-Ascii", "example\u{e9}")
            .with_header("Content-Length", "999")
            .with_header("Connection", "keep-alive")
            .with_header("Transfer-Encoding", "chunked")
            .with_header("X-Good-2", "example value\twith-tab")
            .with_header("Set-Cookie", "lanx_session=example-one; Path=/; HttpOnly")
            .with_header("Set-Cookie", "lanx_session=example-two; Path=/; HttpOnly"),
        "/example/content-type" => HttpResponse::new(
            200,
            "text/plain\r\nX-Injected: example",
            b"example".to_vec(),
        ),
        _ => HttpResponse::new(404, "text/plain", b"example-not-found".to_vec()),
    });

    let raw = http_request_raw(
        server.address,
        b"GET /example/inject HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    let text = String::from_utf8(raw).expect("utf8 raw response");
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(text.contains("Content-Type: application/json\r\n"));
    assert!(text.contains("Content-Length: 11\r\n"));
    assert!(text.contains("Connection: close\r\n"));
    assert!(text.contains("X-Example: example\r\n"));
    assert!(text.contains("X-Good-2: example value\twith-tab\r\n"));
    assert_eq!(text.matches("Set-Cookie: ").count(), 2);
    assert!(text.contains("Set-Cookie: lanx_session=example-one; Path=/; HttpOnly\r\n"));
    assert!(text.contains("Set-Cookie: lanx_session=example-two; Path=/; HttpOnly\r\n"));
    for forbidden in [
        "X-Injected",
        "X-Bad",
        "X-CRLF",
        "X-LF",
        "X-NUL",
        "X-Non-Ascii",
        "Content-Length: 999",
        "Connection: keep-alive",
        "Transfer-Encoding",
    ] {
        assert!(
            !text.contains(forbidden),
            "a forbidden or injected header must not be written: {forbidden}"
        );
    }
    assert!(text.ends_with("\r\n\r\n{\"ok\":true}"));

    let raw = http_request_raw(
        server.address,
        b"GET /example/content-type HTTP/1.1\r\nHost: example\r\n\r\n",
    );
    let text = String::from_utf8(raw).expect("utf8 raw response");
    assert!(text.contains("Content-Type: application/octet-stream\r\n"));
    assert!(!text.contains("X-Injected"));
}

#[test]
fn http_app_release_runs_after_the_response_is_written() {
    let released = Arc::new(AtomicBool::new(false));
    let release_calls = Arc::new(AtomicUsize::new(0));
    let app_released = Arc::clone(&released);
    let app_calls = Arc::clone(&release_calls);
    let server = spawn_plain_with_app(test_options(), move |_| {
        let released = Arc::clone(&app_released);
        let calls = Arc::clone(&app_calls);
        HttpResponse::new(200, "text/plain", b"example-release".to_vec())
            .with_header("X-Example", "example")
            .with_release(move || {
                released.store(true, Ordering::SeqCst);
                calls.fetch_add(1, Ordering::SeqCst);
            })
            .with_header("X-Second", "example")
    });

    let request = b"GET /example/release HTTP/1.1\r\nHost: example\r\n\r\n";
    let raw = http_request_raw(server.address, request);
    let text = String::from_utf8(raw).expect("utf8 raw response");
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(text.contains("X-Example: example\r\n"));
    assert!(text.contains("X-Second: example\r\n"));
    assert!(text.ends_with("\r\n\r\nexample-release"));
    assert!(
        released.load(Ordering::SeqCst),
        "the release hook must run once the response has been written"
    );
    assert_eq!(
        release_calls.load(Ordering::SeqCst),
        1,
        "the release hook must run exactly once per response"
    );

    let raw = http_request_raw(server.address, request);
    let text = String::from_utf8(raw).expect("utf8 raw response");
    assert!(text.ends_with("\r\n\r\nexample-release"));
    assert_eq!(
        release_calls.load(Ordering::SeqCst),
        2,
        "each response must release its own hook once"
    );
}

#[cfg(feature = "tls")]
mod tls_app_tests {
    use super::*;
    use std::net::TcpStream;

    use rcgen::{
        BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer,
        KeyPair, KeyUsagePurpose,
    };

    use crate::tls;
    use crate::transport::{ConnIo, TimedTcp, deadline_after};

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

    #[test]
    fn tls_app_receives_is_tls_true() {
        let ca = new_ca("Example Test CA");
        let (cert_pem, key_pem) = server_identity(&ca, "127.0.0.1");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind tls app listener");
        let address = listener.local_addr().expect("tls app listener address");
        let seen: Arc<Mutex<Vec<HttpRequest>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_by_app = Arc::clone(&seen);
        let app: HttpAppFn = Arc::new(move |request| {
            seen_by_app
                .lock()
                .expect("lock tls app requests")
                .push(request.clone());
            HttpResponse::new(200, "text/plain", b"example-tls".to_vec())
        });
        let auth: AuthFn = Arc::new(|_, _| false);
        let on_report: ReportFn = Arc::new(|_| Ok(empty_report_ack()));
        thread::Builder::new()
            .name("example-test-tls-app-server".to_owned())
            .spawn(move || {
                let _ = serve_tls_with_app(
                    listener,
                    test_options(),
                    cert_pem,
                    key_pem,
                    auth,
                    on_report,
                    app,
                );
            })
            .expect("spawn tls app test server");

        let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(3))
            .expect("connect tls app server");
        tcp.set_read_timeout(Some(Duration::from_secs(3)))
            .expect("set tls read timeout");
        tcp.set_write_timeout(Some(Duration::from_secs(3)))
            .expect("set tls write timeout");
        let local_port = tcp.local_addr().expect("tls client local address").port();
        let mut timed = TimedTcp::new(tcp);
        timed.set_deadline(Some(deadline_after(Duration::from_secs(3))));
        let config =
            tls::client_config(Some(ca.cert_pem.as_bytes())).expect("build tls client config");
        let stream = tls::connect(timed, "127.0.0.1", config).expect("complete tls handshake");
        let mut io = ConnIo::new(stream);
        io.set_deadline(Some(deadline_after(Duration::from_secs(3))));
        io.write_all(
            b"GET /example/tls?example=1 HTTP/1.1\r\nHost: example\r\nX-Example: tls\r\n\r\n",
        )
        .expect("write tls app request");
        io.flush().expect("flush tls app request");
        let head = http::read_head(&mut io, &[], 64 * 1024).expect("read tls app response head");
        let response = http::parse_response_head(&head).expect("parse tls app response head");
        let body = http::read_response_body(&mut io, &response.headers, 1024 * 1024)
            .expect("read tls app response body");
        assert_eq!(response.status, 200);
        assert_eq!(response.headers.first("content-type"), Some("text/plain"));
        assert_eq!(body, b"example-tls");

        let requests = seen.lock().expect("lock tls app requests");
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert!(request.is_tls, "the tls listener must set is_tls to true");
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/example/tls");
        assert_eq!(request.query.as_deref(), Some("example=1"));
        assert_eq!(request.header("x-example"), Some("tls"));
        assert_eq!(request.peer.port(), local_port);
    }
}

#[test]
fn report_ack_carries_actions_over_http_tcp_and_ws() {
    let actions = vec![
        example_action("example-service-01"),
        example_action("example-service-02"),
    ];
    let expected = Ack::ok_with_actions(1_700_000_000_123, actions.clone(), 42);
    let server = spawn_plain_with(test_options(), default_auth(), {
        let actions = actions.clone();
        move |_| {
            Ok(ReportAck {
                server_time_ms: 1_700_000_000_123,
                actions: actions.clone(),
                actions_revision: 42,
                report_interval_seconds: None,
                next_report_delay_ms: None,
            })
        }
    });

    let body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");
    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, &body),
    );
    assert_eq!(status, 200);
    assert_eq!(ack_from_body(&response), expected);

    let mut tcp = connect_raw(server.address);
    authenticate_tcp(&mut tcp);
    send_client_message(&mut tcp, &ClientMessage::report(sample_report(AGENT_ID)));
    match read_server_message(&mut tcp) {
        Some(ServerMessage::Ack(ack)) => assert_eq!(ack, expected),
        other => panic!("expected a tcp ack carrying actions, got {other:?}"),
    }

    let auth_payload =
        serde_json::to_vec(&ClientMessage::auth(AGENT_ID, valid_token())).expect("encode auth");
    let report_payload =
        serde_json::to_vec(&ClientMessage::report(sample_report(AGENT_ID))).expect("encode report");
    let mut ws_stream = ws_connect(server.address);
    ws_send(&mut ws_stream, &ws_text_frame(&auth_payload));
    assert!(matches!(ws_read_message(&mut ws_stream), Some(ServerMessage::Auth(ack)) if ack.ok));
    ws_send(&mut ws_stream, &ws_text_frame(&report_payload));
    match ws_read_message(&mut ws_stream) {
        Some(ServerMessage::Ack(ack)) => assert_eq!(ack, expected),
        other => panic!("expected a ws ack carrying actions, got {other:?}"),
    }
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 3);
}

#[test]
fn invalid_callback_action_ack_falls_back_to_generic_rejection() {
    let server = spawn_plain_with(test_options(), default_auth(), move |_| {
        Ok(ReportAck {
            server_time_ms: 1_700_000_000_000,
            actions: vec![
                example_action("example-service-01");
                lanx_proto::MAX_SERVICE_ACTIONS + 1
            ],
            actions_revision: 1,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        })
    });

    let body = serde_json::to_vec(&sample_report(AGENT_ID)).expect("encode sample report");
    let (status, _, response) = http_request(
        server.address,
        &post_report_request(&valid_token(), AGENT_ID, &body),
    );
    assert_eq!(status, 500);
    let ack = ack_from_body(&response);
    assert!(!ack.ok);
    assert_eq!(ack.message.as_deref(), Some("report rejected"));

    let mut tcp = connect_raw(server.address);
    authenticate_tcp(&mut tcp);
    send_client_message(&mut tcp, &ClientMessage::report(sample_report(AGENT_ID)));
    match read_server_message(&mut tcp) {
        Some(ServerMessage::Ack(ack)) => {
            assert!(!ack.ok);
            assert_eq!(ack.message.as_deref(), Some("report rejected"));
            assert!(ack.actions.is_empty());
        }
        other => panic!("expected a generic rejection ack, got {other:?}"),
    }
    send_client_message(&mut tcp, &ClientMessage::report(sample_report(AGENT_ID)));
    match read_server_message(&mut tcp) {
        Some(ServerMessage::Ack(ack)) => {
            assert!(!ack.ok);
            assert_eq!(ack.message.as_deref(), Some("report rejected"));
        }
        other => panic!("expected the connection to stay usable, got {other:?}"),
    }
    assert_eq!(server.report_calls.load(Ordering::SeqCst), 3);
}
