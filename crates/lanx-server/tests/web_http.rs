//! 真实回环 HTTP 集成测试：通过连接层明文监听完成登录、会话、列表与退出
//! Real loopback HTTP integration test: log in, check the session, list agents and log out through the plaintext listener of the connection layer

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use lanx_connect::{AuthFn, ReportFn, ServerOptions, serve_plain_with_app};
use lanx_proto::{AgentReport, CpuMetrics, MemoryMetrics, Metrics, SCHEMA_VERSION};
use lanx_server::ingest::server_now_ms;
use lanx_server::static_files::StaticServer;
use lanx_server::web::WebApp;
use serde_json::Value;

const ADMIN_USERNAME: &str = "example";
const ADMIN_PASSWORD: &str = "example-password";

struct RawResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl RawResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("JSON response body")
    }
}

fn send_request(address: SocketAddr, request: &str) -> RawResponse {
    let mut stream =
        TcpStream::connect_timeout(&address, Duration::from_secs(5)).expect("connect to listener");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("set the read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .expect("set the write timeout");
    stream
        .write_all(request.as_bytes())
        .expect("write the request");
    stream.flush().expect("flush the request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read the response");

    let head_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response head terminator");
    let head = String::from_utf8(raw[..head_end].to_vec()).expect("UTF-8 response head");
    let body = raw[head_end + 4..].to_vec();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status = status_line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .expect("status code");
    let headers = lines
        .filter_map(|line| {
            line.split_once(':')
                .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect();
    RawResponse {
        status,
        headers,
        body,
    }
}

fn post_login(address: SocketAddr, password: &str) -> RawResponse {
    let body = format!("{{\"username\":\"{ADMIN_USERNAME}\",\"password\":\"{password}\"}}");
    let request = format!(
        "POST /api/v1/auth/login HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    send_request(address, &request)
}

fn get_with_cookie(address: SocketAddr, path: &str, cookie: Option<&str>) -> RawResponse {
    let cookie_header = match cookie {
        Some(cookie) => format!("Cookie: {cookie}\r\n"),
        None => String::new(),
    };
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{cookie_header}Connection: close\r\n\r\n"
    );
    send_request(address, &request)
}

fn sample_report(agent_id: &str, timestamp_ms: u64) -> AgentReport {
    AgentReport {
        schema_version: SCHEMA_VERSION,
        agent_id: agent_id.to_owned(),
        hostname: "example-host".to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        agent_version: "0.1.0".to_owned(),
        os_name: None,
        os_version: None,
        cpu_model: None,
        region: None,
        public_ip: None,
        egress_ipv4: None,
        egress_ipv6: None,
        timestamp_ms,
        metrics: Metrics {
            cpu: CpuMetrics {
                usage_percent: 12.5,
                per_core_percent: vec![10.0, 15.0],
            },
            memory: MemoryMetrics {
                total_bytes: 1024,
                used_bytes: 512,
                available_bytes: 512,
                swap_total_bytes: 0,
                swap_used_bytes: 0,
            },
            disks: Vec::new(),
            networks: Vec::new(),
            processes: None,
            connections: None,
            load: None,
            uptime_seconds: 3600,
        },
        service_results: Vec::new(),
    }
}

#[test]
fn loopback_login_lists_agents_and_logs_out_over_http() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let now = server_now_ms();
    store
        .save_report(&sample_report("example-agent-01", now), now)
        .expect("save the example report");

    let admin_hash =
        lanx_server::session::hash_admin_password(ADMIN_PASSWORD).expect("example Argon2 hash");
    let web = Arc::new(WebApp::new(
        Arc::clone(&store),
        StaticServer::embedded(None),
        Some(ADMIN_USERNAME),
        Some(&admin_hash),
        30,
        300,
        true,
        30,
    ));
    let app = web.into_app_fn();
    let auth: AuthFn = Arc::new(|_agent_id, _token| false);
    let on_report: ReportFn = Arc::new(|_report| {
        Ok(lanx_connect::ReportAck {
            server_time_ms: 0,
            actions: Vec::new(),
            actions_revision: 0,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        })
    });
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the example listener");
    let address = listener.local_addr().expect("listener address");
    let _server_thread = thread::Builder::new()
        .name("lanx-server-web-http-test".to_owned())
        .spawn(move || {
            let _ = serve_plain_with_app(listener, ServerOptions::default(), auth, on_report, app);
        })
        .expect("spawn the test listener");

    let login = post_login(address, ADMIN_PASSWORD);
    assert_eq!(login.status, 200);
    assert_eq!(login.header("cache-control"), Some("no-store"));
    let set_cookie = login.header("set-cookie").expect("Set-Cookie header");
    assert!(set_cookie.contains("; Path=/; HttpOnly; SameSite=Strict; Max-Age=300"));
    assert!(!set_cookie.contains("Secure"));
    let cookie = set_cookie
        .split(';')
        .next()
        .expect("cookie pair")
        .to_owned();
    assert!(cookie.starts_with("lanx_session="));
    let login_json = login.json();
    assert_eq!(login_json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        login_json.get("expires_in_seconds"),
        Some(&Value::from(300))
    );
    assert!(!String::from_utf8_lossy(&login.body).contains(ADMIN_PASSWORD));

    let session = get_with_cookie(address, "/api/v1/auth/session", Some(&cookie));
    assert_eq!(session.status, 200);
    let session_json = session.json();
    assert_eq!(session_json.get("authenticated"), Some(&Value::Bool(true)));
    assert!(
        session_json
            .get("expires_in_seconds")
            .and_then(Value::as_u64)
            .is_some_and(|seconds| (1..=300).contains(&seconds))
    );

    let agents = get_with_cookie(address, "/api/v1/agents", Some(&cookie));
    assert_eq!(agents.status, 200);
    assert_eq!(agents.header("cache-control"), Some("no-store"));
    let agents_json = agents.json();
    assert_eq!(agents_json.get("ok"), Some(&Value::Bool(true)));
    assert!(
        agents_json
            .get("server_time_ms")
            .and_then(Value::as_u64)
            .is_some()
    );
    assert_eq!(
        agents_json.get("offline_after_seconds"),
        Some(&Value::from(30))
    );
    let list = agents_json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array");
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].get("agent_id"),
        Some(&Value::String("example-agent-01".to_owned()))
    );
    assert_eq!(list[0].get("online"), Some(&Value::Bool(true)));
    assert!(list[0].get("latest").is_some_and(Value::is_object));

    let unauthorized = get_with_cookie(address, "/api/v1/agents", None);
    assert_eq!(unauthorized.status, 401);
    assert_eq!(
        unauthorized.json().get("error"),
        Some(&Value::String("unauthorized".to_owned()))
    );

    let root = get_with_cookie(address, "/", None);
    assert_eq!(root.status, 200);
    assert_eq!(
        root.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(root.header("cache-control"), Some("no-cache"));
    assert!(root.header("content-security-policy").is_some());
    assert_eq!(root.header("x-frame-options"), Some("DENY"));

    let logout_request = format!(
        "POST /api/v1/auth/logout HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nCookie: {cookie}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let logout = send_request(address, &logout_request);
    assert_eq!(logout.status, 200);
    assert_eq!(
        logout.header("set-cookie"),
        Some("lanx_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0")
    );
    let after_logout = get_with_cookie(address, "/api/v1/agents", Some(&cookie));
    assert_eq!(after_logout.status, 401);
}
