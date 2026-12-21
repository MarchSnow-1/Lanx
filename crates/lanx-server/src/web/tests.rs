use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lanx_connect::{HttpRequest, HttpResponse};
use lanx_db::{AgentSummary, DbError, ServiceTarget, Store};
use lanx_proto::{
    AgentReport, CpuMetrics, DiskMetrics, LoadAvg, MemoryMetrics, Metrics, NetworkMetrics,
    SCHEMA_VERSION, token_digest,
};
use serde_json::Value;

use super::{
    MAX_ADMIN_BODY_BYTES, MAX_API_JSON_BYTES, MAX_AUTH_BODY_BYTES, PUBLIC_RATE_MAX_REQUESTS,
    PUBLIC_RATE_WINDOW_MS, PUBLIC_SERVICES_CACHE_TTL_MS, WebApp, build_history_body,
    parse_traffic_query, serialize_limited,
};
use crate::budget::{MAX_WEB_RESPONSE_BYTES, ResponseBudget};
use crate::day::{MILLIS_PER_DAY, parse_day};
use crate::static_files::StaticServer;

const ADMIN_USERNAME: &str = "example";
const ADMIN_PASSWORD: &str = "example-password";
const WRONG_PASSWORD: &str = "example-wrong-password";
const SESSION_TTL_SECONDS: u64 = 300;
const OFFLINE_AFTER_SECONDS: u64 = 30;
const START_MS: u64 = 1_700_000_000_000;
const PEER: &str = "192.0.2.10:40000";

struct Harness {
    app: WebApp,
    store: Arc<dyn Store>,
    now: Arc<AtomicU64>,
}

fn harness_with_limits(
    store: Arc<dyn Store>,
    admin: Option<&str>,
    budget: Arc<ResponseBudget>,
    json_limit: usize,
    public_homepage: bool,
) -> Harness {
    let now = Arc::new(AtomicU64::new(START_MS));
    let clock_now = Arc::clone(&now);
    let (admin_username, admin_password_hash) = match admin {
        Some(_) => (
            Some(ADMIN_USERNAME),
            Some(crate::session::example_admin_hash()),
        ),
        None => (None, None),
    };
    let app = WebApp::with_limits(
        Arc::clone(&store),
        StaticServer::embedded(None),
        admin_username,
        admin_password_hash,
        OFFLINE_AFTER_SECONDS,
        SESSION_TTL_SECONDS,
        Arc::new(move || clock_now.load(Ordering::SeqCst)),
        budget,
        json_limit,
        public_homepage,
        30,
    );
    Harness { app, store, now }
}

fn harness_with_store(store: Arc<dyn Store>, admin: Option<&str>) -> Harness {
    harness_with_limits(
        store,
        admin,
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        MAX_API_JSON_BYTES,
        true,
    )
}

fn harness_with_homepage(admin: Option<&str>, public_homepage: bool) -> Harness {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    harness_with_limits(
        store,
        admin,
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        MAX_API_JSON_BYTES,
        public_homepage,
    )
}

fn harness_with_config_agents(configured: &[&str]) -> Harness {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    for id in configured {
        store
            .upsert_agent_credential(
                id,
                &lanx_proto::token_digest(&format!(
                    "example-token-{id}-0123456789abcdef0123456789"
                )),
                1_000,
            )
            .expect("store agent credential");
    }
    harness_with_limits(
        store,
        Some(ADMIN_PASSWORD),
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        MAX_API_JSON_BYTES,
        true,
    )
}

fn harness(admin: Option<&str>) -> Harness {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    harness_with_store(store, admin)
}

struct TempWebDir(PathBuf);

impl TempWebDir {
    fn new(name: &str) -> Self {
        let mut path = std::env::temp_dir();
        path.push(format!("lanx-server-web-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create the temporary web directory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("restrict the temporary web directory");
        }
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempWebDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn request(
    method: &str,
    path: &str,
    query: Option<&str>,
    headers: &[(&str, &str)],
    body: &[u8],
    is_tls: bool,
) -> HttpRequest {
    HttpRequest {
        method: method.to_owned(),
        path: path.to_owned(),
        query: query.map(str::to_owned),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), (*value).to_owned()))
            .collect(),
        body: body.to_vec(),
        peer: PEER.parse::<SocketAddr>().expect("example peer address"),
        is_tls,
    }
}

fn login_request(password: &str, is_tls: bool) -> HttpRequest {
    let body = format!("{{\"username\":\"{ADMIN_USERNAME}\",\"password\":\"{password}\"}}");
    request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        body.as_bytes(),
        is_tls,
    )
}

fn get_with_cookie(path: &str, query: Option<&str>, cookie: &str) -> HttpRequest {
    request("GET", path, query, &[("cookie", cookie)], b"", false)
}

fn response_header<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn body_json(response: &HttpResponse) -> Value {
    serde_json::from_slice(&response.body).expect("JSON response body")
}

fn cookie_pair(response: &HttpResponse) -> String {
    let set_cookie = response_header(response, "Set-Cookie").expect("Set-Cookie header");
    set_cookie
        .split(';')
        .next()
        .expect("cookie pair")
        .to_owned()
}

fn login(app: &WebApp, password: &str, is_tls: bool) -> HttpResponse {
    app.handle(&login_request(password, is_tls))
}

fn login_cookie(app: &WebApp, password: &str, is_tls: bool) -> String {
    let response = login(app, password, is_tls);
    assert_eq!(response.status, 200, "login should succeed");
    cookie_pair(&response)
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

fn assert_error(response: &HttpResponse, status: u16, code: &str) {
    assert_eq!(response.status, status);
    assert_eq!(response.content_type, "application/json");
    assert_eq!(response_header(response, "Cache-Control"), Some("no-store"));
    let json = body_json(response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(false)));
    assert_eq!(json.get("error"), Some(&Value::String(code.to_owned())));
    assert_eq!(
        String::from_utf8_lossy(&response.body),
        format!("{{\"ok\":false,\"error\":\"{code}\"}}")
    );
}

#[test]
fn login_sets_a_session_cookie_and_session_endpoint_reports_it() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let response = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json; charset=utf-8")],
        format!("{{\"username\":\"{ADMIN_USERNAME}\",\"password\":\"{ADMIN_PASSWORD}\"}}")
            .as_bytes(),
        false,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "application/json");
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );
    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        json.get("expires_in_seconds"),
        Some(&Value::from(SESSION_TTL_SECONDS))
    );

    let set_cookie = response_header(&response, "Set-Cookie").expect("Set-Cookie header");
    assert!(set_cookie.starts_with("lanx_session="));
    assert!(set_cookie.contains("; Path=/; HttpOnly; SameSite=Strict; Max-Age=300"));
    assert!(!set_cookie.contains("Secure"));
    let session_id = set_cookie
        .strip_prefix("lanx_session=")
        .and_then(|rest| rest.split(';').next())
        .expect("session id value");
    assert_eq!(session_id.len(), 64);
    assert!(
        session_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    assert!(
        !response
            .body
            .windows(session_id.len())
            .any(|window| window == session_id.as_bytes())
    );

    let cookie = format!("lanx_session={session_id}");
    let session = harness
        .app
        .handle(&get_with_cookie("/api/v1/auth/session", None, &cookie));
    assert_eq!(session.status, 200);
    assert_eq!(response_header(&session, "Cache-Control"), Some("no-store"));
    let json = body_json(&session);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(json.get("authenticated"), Some(&Value::Bool(true)));
    assert_eq!(
        json.get("expires_in_seconds"),
        Some(&Value::from(SESSION_TTL_SECONDS))
    );

    let agents = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(agents.status, 200);
    let json = body_json(&agents);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(json.get("agents"), Some(&Value::Array(Vec::new())));
    assert_eq!(json.get("server_time_ms"), Some(&Value::from(START_MS)));
    assert_eq!(
        json.get("offline_after_seconds"),
        Some(&Value::from(OFFLINE_AFTER_SECONDS))
    );

    let tls_response = login(&harness.app, ADMIN_PASSWORD, true);
    assert_eq!(tls_response.status, 200);
    let tls_cookie = response_header(&tls_response, "Set-Cookie").expect("Set-Cookie header");
    assert!(tls_cookie.ends_with("; Secure"));
    assert!(tls_cookie.contains("Max-Age=300"));
}

#[test]
fn login_rejects_wrong_and_malformed_tokens_and_limits_the_peer_ip() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let wrong = login(&harness.app, WRONG_PASSWORD, false);
    assert_error(&wrong, 401, "unauthorized");
    assert!(!String::from_utf8_lossy(&wrong.body).contains(WRONG_PASSWORD));

    let malformed = login(&harness.app, "short-token", false);
    assert_error(&malformed, 401, "unauthorized");
    assert!(!String::from_utf8_lossy(&malformed.body).contains("short-token"));

    for _ in 0..8 {
        let response = login(&harness.app, WRONG_PASSWORD, false);
        assert_eq!(response.status, 401);
    }
    let limited = login(&harness.app, ADMIN_PASSWORD, false);
    assert_error(&limited, 429, "rate_limited");
    assert!(!String::from_utf8_lossy(&limited.body).contains(ADMIN_PASSWORD));

    let mut other_peer = login_request(ADMIN_PASSWORD, false);
    other_peer.peer = "192.0.2.20:40000"
        .parse::<SocketAddr>()
        .expect("example peer");
    assert_eq!(harness.app.handle(&other_peer).status, 200);

    harness.now.store(START_MS + 60_000, Ordering::SeqCst);
    assert_eq!(login(&harness.app, ADMIN_PASSWORD, false).status, 200);
}

#[test]
fn login_without_admin_credentials_returns_auth_not_configured() {
    let harness = harness(None);
    let response = login(&harness.app, ADMIN_PASSWORD, false);
    assert_error(&response, 503, "auth_not_configured");
    assert!(!String::from_utf8_lossy(&response.body).contains(ADMIN_PASSWORD));

    let session = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(session.status, 200);
    let json = body_json(&session);
    assert_eq!(json.get("authenticated"), Some(&Value::Bool(false)));
    assert_eq!(json.get("expires_in_seconds"), Some(&Value::Null));

    let agents = harness
        .app
        .handle(&request("GET", "/api/v1/agents", None, &[], b"", false));
    assert_error(&agents, 401, "unauthorized");

    let root = harness
        .app
        .handle(&request("GET", "/", None, &[], b"", false));
    assert_eq!(root.status, 200);
}

#[test]
fn login_validates_method_size_content_type_and_body() {
    let harness = harness(Some(ADMIN_PASSWORD));

    let get_login =
        harness
            .app
            .handle(&request("GET", "/api/v1/auth/login", None, &[], b"", false));
    assert_error(&get_login, 405, "method_not_allowed");

    let no_type = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[],
        format!("{{\"username\":\"{ADMIN_USERNAME}\",\"password\":\"{ADMIN_PASSWORD}\"}}")
            .as_bytes(),
        false,
    ));
    assert_error(&no_type, 415, "bad_request");

    let plain_type = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "text/plain")],
        format!("{{\"username\":\"{ADMIN_USERNAME}\",\"password\":\"{ADMIN_PASSWORD}\"}}")
            .as_bytes(),
        false,
    ));
    assert_error(&plain_type, 415, "bad_request");

    for body in [
        "not json".to_owned(),
        "{}".to_owned(),
        "{\"username\":5,\"password\":\"example\"}".to_owned(),
        "{\"username\":\"example\",\"password\":\"short\",\"extra\":true}".to_owned(),
        format!("{{\"username\":\"{ADMIN_USERNAME}\",\"password\":\"{ADMIN_PASSWORD}\""),
    ] {
        let response = harness.app.handle(&request(
            "POST",
            "/api/v1/auth/login",
            None,
            &[("content-type", "application/json")],
            body.as_bytes(),
            false,
        ));
        assert_error(&response, 400, "bad_request");
        assert!(!String::from_utf8_lossy(&response.body).contains(ADMIN_PASSWORD));
        assert!(!String::from_utf8_lossy(&response.body).contains("short"));
    }

    let oversized_body = vec![b' '; MAX_AUTH_BODY_BYTES + 1];
    let oversized = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        &oversized_body,
        false,
    ));
    assert_error(&oversized, 413, "payload_too_large");

    let exact_limit = vec![b' '; MAX_AUTH_BODY_BYTES];
    let at_limit = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        &exact_limit,
        false,
    ));
    assert_error(&at_limit, 400, "bad_request");
}

#[test]
fn sessions_expire_and_logout_clears_the_cookie() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    harness
        .now
        .store(START_MS + SESSION_TTL_SECONDS * 1000, Ordering::SeqCst);
    let expired = harness
        .app
        .handle(&get_with_cookie("/api/v1/auth/session", None, &cookie));
    let json = body_json(&expired);
    assert_eq!(json.get("authenticated"), Some(&Value::Bool(false)));
    assert_eq!(json.get("expires_in_seconds"), Some(&Value::Null));
    let agents = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_error(&agents, 401, "unauthorized");

    let fresh_cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let missing_type = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/logout",
        None,
        &[("cookie", &fresh_cookie)],
        b"",
        false,
    ));
    assert_error(&missing_type, 415, "bad_request");
    let wrong_type = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/logout",
        None,
        &[("cookie", &fresh_cookie), ("content-type", "text/plain")],
        b"",
        false,
    ));
    assert_error(&wrong_type, 415, "bad_request");
    let still_valid = harness.app.handle(&get_with_cookie(
        "/api/v1/auth/session",
        None,
        &fresh_cookie,
    ));
    assert_eq!(
        body_json(&still_valid).get("authenticated"),
        Some(&Value::Bool(true))
    );
    let logout = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/logout",
        None,
        &[
            ("cookie", &fresh_cookie),
            ("content-type", "application/json"),
        ],
        b"",
        false,
    ));
    assert_eq!(logout.status, 200);
    assert_eq!(response_header(&logout, "Cache-Control"), Some("no-store"));
    assert_eq!(body_json(&logout).get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        response_header(&logout, "Set-Cookie"),
        Some("lanx_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0")
    );
    let after_logout = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &fresh_cookie));
    assert_error(&after_logout, 401, "unauthorized");

    let no_cookie = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/logout",
        None,
        &[("content-type", "application/json")],
        b"",
        false,
    ));
    assert_eq!(no_cookie.status, 200);
    assert_eq!(body_json(&no_cookie).get("ok"), Some(&Value::Bool(true)));

    let tls_logout = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/logout",
        None,
        &[("content-type", "application/json")],
        b"",
        true,
    ));
    assert_eq!(
        response_header(&tls_logout, "Set-Cookie"),
        Some("lanx_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Secure")
    );

    let oversized = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/logout",
        None,
        &[("content-type", "application/json")],
        &vec![b' '; MAX_AUTH_BODY_BYTES + 1],
        false,
    ));
    assert_error(&oversized, 413, "payload_too_large");

    let get_logout = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/logout",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&get_logout, 405, "method_not_allowed");

    let post_session = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&post_session, 405, "method_not_allowed");

    let malformed_cookie = harness.app.handle(&get_with_cookie(
        "/api/v1/auth/session",
        None,
        "lanx_session=not-a-session",
    ));
    assert_eq!(
        body_json(&malformed_cookie).get("authenticated"),
        Some(&Value::Bool(false))
    );

    let unknown_cookie = harness.app.handle(&get_with_cookie(
        "/api/v1/auth/session",
        None,
        &format!("lanx_session={}", "ab".repeat(32)),
    ));
    assert_eq!(
        body_json(&unknown_cookie).get("authenticated"),
        Some(&Value::Bool(false))
    );
}

#[test]
fn rejects_new_sessions_when_the_session_table_is_full() {
    let harness = harness(Some(ADMIN_PASSWORD));
    for index in 0..1024 {
        let response = login(&harness.app, ADMIN_PASSWORD, false);
        assert_eq!(response.status, 200, "login {index}");
    }
    let full = login(&harness.app, ADMIN_PASSWORD, false);
    assert_error(&full, 503, "internal_error");
    assert!(!String::from_utf8_lossy(&full.body).contains(ADMIN_PASSWORD));

    harness
        .now
        .store(START_MS + SESSION_TTL_SECONDS * 1000, Ordering::SeqCst);
    assert_eq!(login(&harness.app, ADMIN_PASSWORD, false).status, 200);
}

#[test]
fn agents_compute_online_from_last_seen_and_expose_latest() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let online = sample_report("example-online", START_MS - 31_000);
    let offline = sample_report("example-offline", START_MS - 31_001);
    let future = sample_report("example-future", START_MS);
    harness
        .store
        .save_report(&online, START_MS - 30_000)
        .expect("save online report");
    harness
        .store
        .save_report(&offline, START_MS - 30_001)
        .expect("save offline report");
    harness
        .store
        .save_report(&future, START_MS + 1_000)
        .expect("save future report");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "application/json");
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );
    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(json.get("server_time_ms"), Some(&Value::from(START_MS)));
    assert_eq!(
        json.get("offline_after_seconds"),
        Some(&Value::from(OFFLINE_AFTER_SECONDS))
    );
    let agents = json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array");
    assert_eq!(agents.len(), 3);

    let by_id = |agent_id: &str| {
        agents
            .iter()
            .find(|agent| agent.get("agent_id").and_then(Value::as_str) == Some(agent_id))
            .expect("agent entry")
    };
    assert_eq!(
        by_id("example-online").get("online"),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        by_id("example-offline").get("online"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        by_id("example-future").get("online"),
        Some(&Value::Bool(true))
    );
    assert!(by_id("example-online").get("first_seen_ms").is_none());
    assert_eq!(
        by_id("example-online").get("last_seen_ms"),
        Some(&Value::from(START_MS - 30_000))
    );
    assert_eq!(
        by_id("example-online").get("hostname"),
        Some(&Value::String("example-host".to_owned()))
    );
    assert_eq!(
        by_id("example-online").get("os"),
        Some(&Value::String("linux".to_owned()))
    );
    assert_eq!(
        by_id("example-online").get("arch"),
        Some(&Value::String("x86_64".to_owned()))
    );
    assert_eq!(
        by_id("example-online").get("agent_version"),
        Some(&Value::String("0.1.0".to_owned()))
    );
    let latest = by_id("example-online")
        .get("latest")
        .and_then(Value::as_object)
        .expect("latest report object");
    assert_eq!(
        latest.get("agent_id"),
        Some(&Value::String("example-online".to_owned()))
    );
    assert!(latest.get("metrics").is_some());

    let unauthenticated =
        harness
            .app
            .handle(&request("GET", "/api/v1/agents", None, &[], b"", false));
    assert_error(&unauthenticated, 401, "unauthorized");

    let post_without_session =
        harness
            .app
            .handle(&request("POST", "/api/v1/agents", None, &[], b"", false));
    assert_error(&post_without_session, 401, "unauthorized");

    let post_with_session = harness.app.handle(&request(
        "POST",
        "/api/v1/agents",
        None,
        &[("cookie", &cookie)],
        b"",
        false,
    ));
    assert_error(&post_with_session, 405, "method_not_allowed");
}

struct MockStore {
    agents: Vec<AgentSummary>,
    history: Vec<AgentReport>,
    fail_list: bool,
    fail_history: bool,
}

impl Store for MockStore {
    fn migrate(&self) -> lanx_db::Result<()> {
        Ok(())
    }

    fn save_report(&self, _report: &AgentReport, _received_ms: u64) -> lanx_db::Result<()> {
        Ok(())
    }

    fn list_agents(&self) -> lanx_db::Result<Vec<AgentSummary>> {
        if self.fail_list {
            Err(DbError::LockPoisoned)
        } else {
            Ok(self.agents.clone())
        }
    }

    fn latest_report(&self, _agent_id: &str) -> lanx_db::Result<Option<AgentReport>> {
        Ok(None)
    }

    fn report_history(&self, _agent_id: &str, _limit: usize) -> lanx_db::Result<Vec<AgentReport>> {
        if self.fail_history {
            Err(DbError::LockPoisoned)
        } else {
            Ok(self.history.clone())
        }
    }

    fn prune_agent_reports(&self, _agent_id: &str, _keep: usize) -> lanx_db::Result<u64> {
        Ok(0)
    }

    fn prune_agent_reports_to_bytes(
        &self,
        _agent_id: &str,
        _max_bytes: usize,
    ) -> lanx_db::Result<u64> {
        Ok(0)
    }
}

#[test]
fn agents_expose_null_latest_and_store_errors_use_fixed_codes() {
    let store: Arc<dyn Store> = Arc::new(MockStore {
        agents: vec![AgentSummary {
            agent_id: "example-agent-01".to_owned(),
            hostname: "example-host".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            agent_version: "0.1.0".to_owned(),
            first_seen_ms: START_MS - 10_000,
            last_seen_ms: START_MS - 5_000,
            latest: None,
        }],
        history: Vec::new(),
        fail_list: false,
        fail_history: false,
    });
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    let agent = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("agent entry");
    assert_eq!(agent.get("latest"), Some(&Value::Null));
    assert_eq!(agent.get("online"), Some(&Value::Bool(true)));

    let failing: Arc<dyn Store> = Arc::new(MockStore {
        agents: Vec::new(),
        history: Vec::new(),
        fail_list: true,
        fail_history: true,
    });
    let failing_harness = harness_with_store(failing, Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&failing_harness.app, ADMIN_PASSWORD, false);
    let list = failing_harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_error(&list, 500, "internal_error");
    assert!(!String::from_utf8_lossy(&list.body).contains("poisoned"));

    let history = failing_harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        None,
        &cookie,
    ));
    assert_error(&history, 500, "internal_error");
    assert!(!String::from_utf8_lossy(&history.body).contains("poisoned"));
}

#[test]
fn history_returns_newest_first_and_clamps_limit() {
    let harness = harness(Some(ADMIN_PASSWORD));
    for index in 0..3 {
        let report = sample_report("example-agent-01", 1_000 + index);
        harness
            .store
            .save_report(&report, START_MS - 3_000 + index)
            .expect("save history report");
    }
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let all = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        None,
        &cookie,
    ));
    assert_eq!(all.status, 200);
    assert_eq!(all.content_type, "application/json");
    assert_eq!(response_header(&all, "Cache-Control"), Some("no-store"));
    let json = body_json(&all);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        json.get("agent_id"),
        Some(&Value::String("example-agent-01".to_owned()))
    );
    let timestamps: Vec<u64> = json
        .get("history")
        .and_then(Value::as_array)
        .expect("history array")
        .iter()
        .map(|report| {
            report
                .get("timestamp_ms")
                .and_then(Value::as_u64)
                .expect("timestamp")
        })
        .collect();
    assert_eq!(timestamps, vec![1_002, 1_001, 1_000]);

    let two = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        Some("limit=2"),
        &cookie,
    ));
    assert_eq!(
        body_json(&two)
            .get("history")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );

    let encoded = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        Some("limit=%32"),
        &cookie,
    ));
    assert_eq!(
        body_json(&encoded)
            .get("history")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );

    let zero = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        Some("limit=0"),
        &cookie,
    ));
    assert_eq!(
        body_json(&zero)
            .get("history")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    for query in [
        "limit=5000",
        "limit=1001",
        "limit=999999999999999999999999999999",
        "other=1&limit=3",
    ] {
        let response = harness.app.handle(&get_with_cookie(
            "/api/v1/agents/example-agent-01/history",
            Some(query),
            &cookie,
        ));
        assert_eq!(response.status, 200, "{query}");
        assert_eq!(
            body_json(&response)
                .get("history")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(3),
            "{query}"
        );
    }

    for query in [
        "limit=abc",
        "limit=",
        "limit=-1",
        "limit=+1",
        "limit=1.5",
        "limit",
    ] {
        let response = harness.app.handle(&get_with_cookie(
            "/api/v1/agents/example-agent-01/history",
            Some(query),
            &cookie,
        ));
        assert_error(&response, 400, "bad_request");
    }

    for path in [
        "/api/v1/agents/bad%20id/history",
        "/api/v1/agents/%2e%2e/history",
        "/api/v1/agents/bad%2fid/history",
        "/api/v1/agents/%zz/history",
        "/api/v1/agents//history",
    ] {
        let response = harness.app.handle(&get_with_cookie(path, None, &cookie));
        assert_error(&response, 400, "bad_request");
    }

    let unknown = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-unknown/history",
        None,
        &cookie,
    ));
    assert_error(&unknown, 404, "not_found");

    let unauthenticated = harness.app.handle(&request(
        "GET",
        "/api/v1/agents/example-agent-01/history",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unauthenticated, 401, "unauthorized");

    let post = harness.app.handle(&request(
        "POST",
        "/api/v1/agents/example-agent-01/history",
        None,
        &[("cookie", &cookie)],
        b"",
        false,
    ));
    assert_error(&post, 405, "method_not_allowed");

    for path in [
        "/api/v1/agents/example-agent-01/other",
        "/api/v1/agents/example-agent-01",
        "/api/v1/agents/example-agent-01/history/extra",
        "/api/v1/unknown",
        "/api/v1",
        "/api/v1/auth/unknown",
    ] {
        let response = harness.app.handle(&get_with_cookie(path, None, &cookie));
        assert_error(&response, 404, "not_found");
    }
}

#[test]
fn static_requests_are_forwarded_and_api_responses_are_not_cached() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let root = harness
        .app
        .handle(&request("GET", "/", None, &[], b"", false));
    assert_eq!(root.status, 200);
    assert_eq!(root.content_type, "text/html; charset=utf-8");
    assert_eq!(response_header(&root, "Cache-Control"), Some("no-cache"));
    assert_eq!(response_header(&root, "X-Frame-Options"), Some("DENY"));
    assert_eq!(
        response_header(&root, "X-Content-Type-Options"),
        Some("nosniff")
    );
    assert!(response_header(&root, "Content-Security-Policy").is_some());

    let spa = harness.app.handle(&request(
        "GET",
        "/server/example-agent-01",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(spa.status, 200);
    assert_eq!(spa.body, root.body);

    let post = harness
        .app
        .handle(&request("POST", "/", None, &[], b"", false));
    assert_error(&post, 405, "method_not_allowed");

    let missing = harness.app.handle(&request(
        "GET",
        "/assets/example-missing.js",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&missing, 404, "not_found");

    let traversal = harness.app.handle(&request(
        "GET",
        "/%2e%2e/example.txt",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&traversal, 400, "bad_request");
}

#[test]
fn login_error_bodies_never_echo_the_submitted_token() {
    let harness = harness(Some(ADMIN_PASSWORD));
    for token in [
        ADMIN_PASSWORD,
        WRONG_PASSWORD,
        "example-visible-short-token",
    ] {
        let response = login(&harness.app, token, false);
        let rendered = String::from_utf8_lossy(&response.body);
        assert!(!rendered.contains(token), "{rendered}");
        assert!(!rendered.contains("example"));
    }
    let debug = format!("{:?}", harness.app);
    assert!(!debug.contains(ADMIN_PASSWORD));
    assert!(!debug.contains(WRONG_PASSWORD));
}

#[test]
fn static_and_json_responses_share_the_global_response_budget() {
    let directory = TempWebDir::new("budget");
    std::fs::write(directory.path().join("index.html"), vec![b'a'; 128])
        .expect("write the example index");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            directory.path().join("index.html"),
            std::fs::Permissions::from_mode(0o644),
        )
        .expect("restrict the example index");
    }
    let static_server =
        StaticServer::from_directory(directory.path(), None).expect("valid static directory");
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let budget = Arc::new(ResponseBudget::new(128));
    let now = Arc::new(AtomicU64::new(START_MS));
    let clock_now = Arc::clone(&now);
    let app = WebApp::with_limits(
        Arc::clone(&store),
        static_server,
        Some(ADMIN_USERNAME),
        Some(crate::session::example_admin_hash()),
        OFFLINE_AFTER_SECONDS,
        SESSION_TTL_SECONDS,
        Arc::new(move || clock_now.load(Ordering::SeqCst)),
        Arc::clone(&budget),
        MAX_API_JSON_BYTES,
        true,
        30,
    );

    let first = app.handle(&request("GET", "/", None, &[], b"", false));
    assert_eq!(first.status, 200);
    assert_eq!(first.body.len(), 128);
    assert_eq!(budget.used(), 128);

    let blocked_static = app.handle(&request("GET", "/", None, &[], b"", false));
    assert_error(&blocked_static, 503, "internal_error");
    assert_eq!(budget.used(), 128);
    let blocked_session = app.handle(&request(
        "GET",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&blocked_session, 503, "internal_error");
    assert_eq!(budget.used(), 128);

    drop(first);
    assert_eq!(budget.used(), 0);
    let again = app.handle(&request("GET", "/", None, &[], b"", false));
    assert_eq!(again.status, 200);
    assert_eq!(budget.used(), 128);
    drop(again);
    assert_eq!(budget.used(), 0);

    let session = app.handle(&request(
        "GET",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(session.status, 200);
    assert!(budget.used() > 0 && budget.used() <= 128);
    assert_eq!(budget.used(), session.body.len());
    drop(session);
    assert_eq!(budget.used(), 0);

    let login_response = login(&app, ADMIN_PASSWORD, false);
    assert_eq!(login_response.status, 200);
    assert_eq!(budget.used(), login_response.body.len());
    drop(login_response);
    assert_eq!(budget.used(), 0);
}

#[test]
fn agents_over_the_json_limit_return_503_and_history_truncates_newest_first() {
    let history_reports = vec![
        sample_report("example-agent-01", 3_000),
        sample_report("example-agent-01", 2_000),
        sample_report("example-agent-01", 1_000),
    ];
    let summary = AgentSummary {
        agent_id: "example-agent-01".to_owned(),
        hostname: "example-host".to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        agent_version: "0.1.0".to_owned(),
        first_seen_ms: START_MS - 10_000,
        last_seen_ms: START_MS - 5_000,
        latest: Some(history_reports[0].clone()),
    };
    let make_store = || -> Arc<dyn Store> {
        Arc::new(MockStore {
            agents: vec![summary.clone()],
            history: history_reports.clone(),
            fail_list: false,
            fail_history: false,
        })
    };

    let measure = harness_with_store(make_store(), Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&measure.app, ADMIN_PASSWORD, false);
    let agents = measure
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(agents.status, 200);
    let agents_len = agents.body.len();
    let history = measure.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        None,
        &cookie,
    ));
    assert_eq!(history.status, 200);
    let history_len = history.body.len();
    assert!(
        history_len > agents_len,
        "history {history_len} should exceed agents {agents_len}"
    );
    let limit = agents_len - 1;

    let limited = harness_with_limits(
        make_store(),
        Some(ADMIN_PASSWORD),
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        limit,
        true,
    );
    let cookie = login_cookie(&limited.app, ADMIN_PASSWORD, false);
    let agents = limited
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_error(&agents, 503, "internal_error");

    let history = limited.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        None,
        &cookie,
    ));
    assert_eq!(history.status, 200);
    assert_eq!(response_header(&history, "Cache-Control"), Some("no-store"));
    assert!(history.body.len() <= limit);
    let json = body_json(&history);
    let entries = json
        .get("history")
        .and_then(Value::as_array)
        .expect("history array");
    assert!(!entries.is_empty());
    assert!(entries.len() < 3);
    assert_eq!(entries[0].get("timestamp_ms"), Some(&Value::from(3_000u64)));
    for pair in entries.windows(2) {
        let newer = pair[0].get("timestamp_ms").and_then(Value::as_u64);
        let older = pair[1].get("timestamp_ms").and_then(Value::as_u64);
        assert!(newer > older);
    }
}

#[test]
fn limited_serialization_and_history_builder_enforce_byte_limits() {
    assert!(serialize_limited(&"example", 8).is_none());
    assert_eq!(
        serialize_limited(&"example", 9).expect("exact fit"),
        b"\"example\"".to_vec()
    );

    let reports = vec![
        sample_report("example-agent-01", 3_000),
        sample_report("example-agent-01", 2_000),
        sample_report("example-agent-01", 1_000),
    ];
    let full = build_history_body("example-agent-01", &reports, MAX_API_JSON_BYTES, true)
        .expect("full history body");
    assert!(full.len() < MAX_API_JSON_BYTES);
    assert!(build_history_body("example-agent-01", &reports, 4, true).is_none());

    let limit = full.len() - 1;
    let truncated =
        build_history_body("example-agent-01", &reports, limit, true).expect("truncated body");
    assert!(truncated.len() <= limit);
    let json: Value = serde_json::from_slice(&truncated).expect("valid JSON");
    let entries = json
        .get("history")
        .and_then(Value::as_array)
        .expect("history array");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get("timestamp_ms"), Some(&Value::from(3_000u64)));
    assert_eq!(entries[1].get("timestamp_ms"), Some(&Value::from(2_000u64)));
}

fn public_report() -> AgentReport {
    let mut report = sample_report("example-agent-01", START_MS);
    report.metrics.memory = MemoryMetrics {
        total_bytes: 1024,
        used_bytes: 512,
        available_bytes: 512,
        swap_total_bytes: 2048,
        swap_used_bytes: 128,
    };
    report.metrics.disks = vec![
        DiskMetrics {
            name: "example-disk".to_owned(),
            mount_point: "/".to_owned(),
            total_bytes: 100,
            used_bytes: 40,
            available_bytes: 60,
            read_bytes: 1,
            write_bytes: 2,
            read_bytes_per_sec: 1.0,
            write_bytes_per_sec: 2.0,
        },
        DiskMetrics {
            name: "example-data".to_owned(),
            mount_point: "/data".to_owned(),
            total_bytes: 50,
            used_bytes: 10,
            available_bytes: 40,
            read_bytes: 3,
            write_bytes: 4,
            read_bytes_per_sec: 3.0,
            write_bytes_per_sec: 4.0,
        },
    ];
    report.metrics.networks = vec![
        NetworkMetrics {
            interface: "example0".to_owned(),
            rx_bytes: 100,
            tx_bytes: 200,
            rx_bytes_per_sec: 1.5,
            tx_bytes_per_sec: 2.5,
            mac_address: None,
            ipv4_addrs: Vec::new(),
            ipv6_addrs: Vec::new(),
        },
        NetworkMetrics {
            interface: "example1".to_owned(),
            rx_bytes: 50,
            tx_bytes: 25,
            rx_bytes_per_sec: 0.5,
            tx_bytes_per_sec: 0.5,
            mac_address: None,
            ipv4_addrs: Vec::new(),
            ipv6_addrs: Vec::new(),
        },
    ];
    report.metrics.load = Some(LoadAvg {
        one: 1.0,
        five: 2.0,
        fifteen: 3.0,
    });
    report
}

fn harness_with_public_report() -> Harness {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    store
        .save_report(&public_report(), START_MS)
        .expect("save the example report");
    harness_with_store(store, Some(ADMIN_PASSWORD))
}

#[test]
fn public_agents_api_is_readable_without_a_session_and_hides_details() {
    let harness = harness_with_public_report();
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(response.content_type, "application/json");
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );

    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(json.get("server_time_ms"), Some(&Value::from(START_MS)));
    assert_eq!(
        json.get("offline_after_seconds"),
        Some(&Value::from(OFFLINE_AFTER_SECONDS))
    );
    assert!(json.get("history").is_none());

    let agent = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("public agent entry");
    assert_eq!(
        agent.get("agent_id").and_then(Value::as_str),
        Some("example-agent-01")
    );
    assert_eq!(
        agent.get("hostname").and_then(Value::as_str),
        Some("example-host")
    );
    assert_eq!(agent.get("online"), Some(&Value::Bool(true)));
    assert_eq!(agent.get("last_seen_ms"), Some(&Value::from(START_MS)));
    assert_eq!(agent.get("uptime_seconds"), Some(&Value::from(3600u64)));
    assert_eq!(agent.get("cpu_percent").and_then(Value::as_f64), Some(12.5));
    assert_eq!(
        agent.get("memory_total_bytes").and_then(Value::as_u64),
        Some(1024)
    );
    assert_eq!(
        agent.get("memory_used_bytes").and_then(Value::as_u64),
        Some(512)
    );
    assert_eq!(
        agent.get("swap_total_bytes").and_then(Value::as_u64),
        Some(2048)
    );
    assert_eq!(
        agent.get("swap_used_bytes").and_then(Value::as_u64),
        Some(128)
    );
    assert_eq!(
        agent.get("disk_total_bytes").and_then(Value::as_u64),
        Some(150)
    );
    assert_eq!(
        agent.get("disk_used_bytes").and_then(Value::as_u64),
        Some(50)
    );
    assert_eq!(agent.get("net_rx_bytes").and_then(Value::as_u64), Some(150));
    assert_eq!(agent.get("net_tx_bytes").and_then(Value::as_u64), Some(225));
    assert_eq!(
        agent.get("net_rx_bytes_per_sec").and_then(Value::as_f64),
        Some(2.0)
    );
    assert_eq!(
        agent.get("net_tx_bytes_per_sec").and_then(Value::as_f64),
        Some(3.0)
    );
    let load = agent.get("load").expect("load object");
    assert_eq!(load.get("one").and_then(Value::as_f64), Some(1.0));
    assert_eq!(load.get("five").and_then(Value::as_f64), Some(2.0));
    assert_eq!(load.get("fifteen").and_then(Value::as_f64), Some(3.0));

    for hidden in [
        "first_seen_ms",
        "latest",
        "disks",
        "networks",
        "gpus",
        "processes",
        "connections",
        "traffic",
    ] {
        assert!(agent.get(hidden).is_none(), "{hidden}");
    }
}

#[test]
fn public_agents_api_is_disabled_by_configuration() {
    let harness = harness_with_homepage(Some(ADMIN_PASSWORD), false);
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&response, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let with_session = harness
        .app
        .handle(&get_with_cookie("/api/v1/public/agents", None, &cookie));
    assert_error(&with_session, 401, "unauthorized");
}

#[test]
fn public_agents_api_only_accepts_get() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let response = harness.app.handle(&request(
        "POST",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&response, 405, "method_not_allowed");
}

#[test]
fn public_agents_api_returns_nulls_without_a_latest_report() {
    let summary = AgentSummary {
        agent_id: "example-agent-01".to_owned(),
        hostname: "example-host".to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        agent_version: "0.1.0".to_owned(),
        first_seen_ms: START_MS - 10_000,
        last_seen_ms: START_MS - 5_000,
        latest: None,
    };
    let store: Arc<dyn Store> = Arc::new(MockStore {
        agents: vec![summary],
        history: Vec::new(),
        fail_list: false,
        fail_history: false,
    });
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    let agent = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("public agent entry");
    for field in [
        "uptime_seconds",
        "cpu_percent",
        "memory_total_bytes",
        "memory_used_bytes",
        "swap_total_bytes",
        "swap_used_bytes",
        "disk_total_bytes",
        "disk_used_bytes",
        "net_rx_bytes",
        "net_tx_bytes",
        "net_rx_bytes_per_sec",
        "net_tx_bytes_per_sec",
        "load",
    ] {
        assert_eq!(agent.get(field), Some(&Value::Null), "{field}");
    }
}

#[test]
fn public_agents_api_respects_json_and_response_limits() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let limited_json = harness_with_limits(
        Arc::clone(&store),
        None,
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        64,
        true,
    );
    assert_error(
        &limited_json.app.handle(&request(
            "GET",
            "/api/v1/public/agents",
            None,
            &[],
            b"",
            false,
        )),
        503,
        "internal_error",
    );

    let limited_budget = harness_with_limits(
        store,
        None,
        Arc::new(ResponseBudget::new(16)),
        MAX_API_JSON_BYTES,
        true,
    );
    assert_error(
        &limited_budget.app.handle(&request(
            "GET",
            "/api/v1/public/agents",
            None,
            &[],
            b"",
            false,
        )),
        503,
        "internal_error",
    );
}

#[test]
fn parses_traffic_query_defaults_and_parameters() {
    let now = 1_700_000_000_000;
    let default = parse_traffic_query(None, now).expect("default query");
    assert_eq!(default.from, "2023-10-16");
    assert_eq!(default.to, "2023-11-14");
    assert_eq!(default.interface, None);

    let explicit = parse_traffic_query(
        Some("from=2024-01-01&to=2024-01-31&interface=example%30&ignored=1"),
        now,
    )
    .expect("explicit query");
    assert_eq!(explicit.from, "2024-01-01");
    assert_eq!(explicit.to, "2024-01-31");
    assert_eq!(explicit.interface.as_deref(), Some("example0"));
}

#[test]
fn rejects_invalid_traffic_queries() {
    let now = 1_700_000_000_000;
    let long_interface = format!("interface={}", "a".repeat(129));
    let cases = [
        "from=".to_owned(),
        "to=2024-13-01".to_owned(),
        "from=2024-02-30&to=2024-03-01".to_owned(),
        "from=2024-02-02&to=2024-02-01".to_owned(),
        "from=2020-01-01&to=2024-01-01".to_owned(),
        "interface=".to_owned(),
        "interface=%00".to_owned(),
        long_interface,
        "from=%zz".to_owned(),
        "from=2024-01-01&to=2024-01-01&from=bad".to_owned(),
    ];
    for case in cases {
        assert!(parse_traffic_query(Some(&case), now).is_none(), "{case}");
    }
}

#[test]
fn accepts_a_traffic_span_of_366_days() {
    let now = 1_700_000_000_000;
    assert!(parse_traffic_query(Some("from=2024-01-01&to=2024-12-31"), now).is_some());
    assert!(parse_traffic_query(Some("from=2024-01-01&to=2025-01-01"), now).is_none());
}

fn day_ms(day: &str) -> u64 {
    let days = parse_day(day).expect("example day");
    u64::try_from(days).expect("non-negative day") * MILLIS_PER_DAY
}

fn network(interface: &str, rx_bytes: u64, tx_bytes: u64) -> NetworkMetrics {
    NetworkMetrics {
        interface: interface.to_owned(),
        rx_bytes,
        tx_bytes,
        rx_bytes_per_sec: 1.0,
        tx_bytes_per_sec: 2.0,
        mac_address: None,
        ipv4_addrs: Vec::new(),
        ipv6_addrs: Vec::new(),
    }
}

fn traffic_report(
    timestamp_ms: u64,
    uptime_seconds: u64,
    networks: Vec<NetworkMetrics>,
) -> AgentReport {
    let mut report = sample_report("example-agent-01", timestamp_ms);
    report.metrics.uptime_seconds = uptime_seconds;
    report.metrics.networks = networks;
    report
}

fn seed_traffic(store: &Arc<dyn Store>) {
    let entries = [
        ("2024-01-01", 100, 1000, 2000, 50, 60),
        ("2024-01-02", 200, 1500, 2600, 80, 100),
        ("2024-01-03", 300, 1800, 3000, 90, 120),
    ];
    for (day, uptime, rx0, tx0, rx1, tx1) in entries {
        let received = day_ms(day);
        let report = traffic_report(
            received,
            uptime,
            vec![network("example0", rx0, tx0), network("example1", rx1, tx1)],
        );
        store
            .save_report(&report, received)
            .expect("save the example traffic report");
    }
}

#[test]
fn traffic_api_returns_daily_totals_and_filters_by_interface() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );
    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        json.get("agent_id").and_then(Value::as_str),
        Some("example-agent-01")
    );
    assert_eq!(json.get("from").and_then(Value::as_str), Some("2024-01-01"));
    assert_eq!(json.get("to").and_then(Value::as_str), Some("2024-01-03"));
    assert_eq!(json.get("timezone").and_then(Value::as_str), Some("UTC"));
    let days = json.get("days").and_then(Value::as_array).expect("days");
    assert_eq!(days.len(), 2);
    assert_eq!(
        days[0].get("day").and_then(Value::as_str),
        Some("2024-01-02")
    );
    assert_eq!(days[0].get("rx_bytes").and_then(Value::as_u64), Some(530));
    assert_eq!(days[0].get("tx_bytes").and_then(Value::as_u64), Some(640));
    assert_eq!(
        days[1].get("day").and_then(Value::as_str),
        Some("2024-01-03")
    );
    assert_eq!(days[1].get("rx_bytes").and_then(Value::as_u64), Some(310));
    assert_eq!(days[1].get("tx_bytes").and_then(Value::as_u64), Some(420));
    let totals = json.get("totals").expect("totals");
    assert_eq!(totals.get("rx_bytes").and_then(Value::as_u64), Some(840));
    assert_eq!(totals.get("tx_bytes").and_then(Value::as_u64), Some(1060));

    let filtered = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03&interface=example1"),
        &cookie,
    ));
    assert_eq!(filtered.status, 200);
    let json = body_json(&filtered);
    let days = json.get("days").and_then(Value::as_array).expect("days");
    assert_eq!(days.len(), 2);
    assert_eq!(days[0].get("rx_bytes").and_then(Value::as_u64), Some(30));
    assert_eq!(days[0].get("tx_bytes").and_then(Value::as_u64), Some(40));
    assert_eq!(days[1].get("rx_bytes").and_then(Value::as_u64), Some(10));
    assert_eq!(days[1].get("tx_bytes").and_then(Value::as_u64), Some(20));
    let totals = json.get("totals").expect("totals");
    assert_eq!(totals.get("rx_bytes").and_then(Value::as_u64), Some(40));
    assert_eq!(totals.get("tx_bytes").and_then(Value::as_u64), Some(60));
}

#[test]
fn traffic_api_defaults_to_thirty_days_and_returns_an_empty_shape() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        None,
        &cookie,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    assert_eq!(json.get("from").and_then(Value::as_str), Some("2023-10-16"));
    assert_eq!(json.get("to").and_then(Value::as_str), Some("2023-11-14"));
    assert_eq!(
        json.get("days").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );
    let totals = json.get("totals").expect("totals");
    assert_eq!(totals.get("rx_bytes").and_then(Value::as_u64), Some(0));
    assert_eq!(totals.get("tx_bytes").and_then(Value::as_u64), Some(0));
}

#[test]
fn traffic_api_requires_a_session_and_rejects_bad_input_and_unknown_agents() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));

    let unauthorized = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        "",
    ));
    assert_error(&unauthorized, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let unknown = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-unknown/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_error(&unknown, 404, "not_found");

    let invalid_day = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-02-30&to=2024-03-01"),
        &cookie,
    ));
    assert_error(&invalid_day, 400, "bad_request");

    let invalid_agent = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/bad%20id/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_error(&invalid_agent, 400, "bad_request");

    let method = harness.app.handle(&request(
        "POST",
        "/api/v1/agents/example-agent-01/traffic",
        None,
        &[("cookie", &cookie)],
        b"",
        false,
    ));
    assert_error(&method, 405, "method_not_allowed");
}

#[test]
fn traffic_api_respects_the_json_limit() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    seed_traffic(&store);
    let harness = harness_with_limits(
        store,
        Some(ADMIN_PASSWORD),
        Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
        64,
        true,
    );
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/traffic",
        Some("from=2024-01-01&to=2024-01-03"),
        &cookie,
    ));
    assert_error(&response, 503, "internal_error");
}

fn admin_post(path: &str, cookie: &str) -> HttpRequest {
    request(
        "POST",
        path,
        None,
        &[("content-type", "application/json"), ("cookie", cookie)],
        b"{}",
        false,
    )
}

#[test]
fn admin_agents_lists_config_and_webui_sources() {
    let harness = harness_with_config_agents(&["example-config"]);
    harness
        .store
        .save_report(&sample_report("example-webui", START_MS), START_MS)
        .expect("save the example report");
    harness
        .store
        .upsert_agent_credential("example-webui", &[0x11; 32], 1_000)
        .expect("store the example credential");

    let unauthorized = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unauthorized, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/agents", None, &cookie));
    assert_eq!(response.status, 200);
    assert_eq!(
        response_header(&response, "Cache-Control"),
        Some("no-store")
    );
    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    let agents = json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array");
    assert_eq!(agents.len(), 2);

    let config = &agents[0];
    assert_eq!(
        config.get("agent_id").and_then(Value::as_str),
        Some("example-config")
    );
    assert_eq!(config.get("source").and_then(Value::as_str), Some("webui"));
    assert_eq!(config.get("created_at_ms"), Some(&Value::from(1_000u64)));
    assert_eq!(config.get("online"), Some(&Value::Bool(false)));
    assert_eq!(config.get("hostname"), Some(&Value::Null));
    assert_eq!(config.get("last_seen_ms"), Some(&Value::Null));

    let webui = &agents[1];
    assert_eq!(
        webui.get("agent_id").and_then(Value::as_str),
        Some("example-webui")
    );
    assert_eq!(webui.get("source").and_then(Value::as_str), Some("webui"));
    assert_eq!(webui.get("created_at_ms"), Some(&Value::from(1_000u64)));
    assert_eq!(webui.get("online"), Some(&Value::Bool(true)));
    assert_eq!(
        webui.get("hostname").and_then(Value::as_str),
        Some("example-host")
    );
    assert_eq!(webui.get("last_seen_ms"), Some(&Value::from(START_MS)));
}

#[test]
fn admin_create_returns_the_token_once_and_stores_its_digest() {
    let harness = harness_with_config_agents(&[]);
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&admin_post("/api/v1/admin/agents", &cookie));
    assert_eq!(response.status, 200);

    let json = body_json(&response);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    let agent_id = json
        .get("agent_id")
        .and_then(Value::as_str)
        .expect("agent id")
        .to_owned();
    let token = json
        .get("token")
        .and_then(Value::as_str)
        .expect("token")
        .to_owned();
    assert!(agent_id.starts_with("agent-"));
    assert_eq!(agent_id.len(), "agent-".len() + 16);
    assert_eq!(token.len(), 64);
    assert!(
        token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    assert_eq!(
        harness
            .store
            .agent_credential_digest(&agent_id)
            .expect("credential digest"),
        Some(token_digest(&token))
    );

    let listed = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/agents", None, &cookie));
    let json = body_json(&listed);
    let agents = json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array");
    assert_eq!(agents.len(), 1);
    assert!(agents[0].get("token").is_none());
    assert_eq!(agents[0].get("created_at_ms"), Some(&Value::from(START_MS)));
}

#[test]
fn admin_rotate_and_delete_manage_only_webui_agents() {
    let harness = harness_with_config_agents(&["example-config"]);
    harness
        .store
        .upsert_agent_credential("example-webui", &[0x22; 32], 1_000)
        .expect("store the example credential");
    harness
        .store
        .save_report(&sample_report("example-webui", START_MS), START_MS)
        .expect("save the example report");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let rotate = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-webui/rotate",
        &cookie,
    ));
    assert_eq!(rotate.status, 200);
    let json = body_json(&rotate);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(
        json.get("agent_id").and_then(Value::as_str),
        Some("example-webui")
    );
    let token = json
        .get("token")
        .and_then(Value::as_str)
        .expect("rotated token")
        .to_owned();
    assert_eq!(
        harness
            .store
            .agent_credential_digest("example-webui")
            .expect("credential digest"),
        Some(token_digest(&token))
    );

    let rotate_config = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-config/rotate",
        &cookie,
    ));
    assert_eq!(rotate_config.status, 200);
    assert_error(
        &harness.app.handle(&admin_post(
            "/api/v1/admin/agents/example-unknown/rotate",
            &cookie,
        )),
        404,
        "not_found",
    );

    let delete = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-webui/delete",
        &cookie,
    ));
    assert_eq!(delete.status, 200);
    assert_eq!(body_json(&delete).get("ok"), Some(&Value::Bool(true)));
    assert!(harness.store.list_agents().expect("agents").is_empty());
    assert_eq!(
        harness
            .store
            .agent_credential_digest("example-webui")
            .expect("credential digest"),
        None
    );

    let delete_config = harness.app.handle(&admin_post(
        "/api/v1/admin/agents/example-config/delete",
        &cookie,
    ));
    assert_eq!(delete_config.status, 200);
    assert_error(
        &harness.app.handle(&admin_post(
            "/api/v1/admin/agents/example-unknown/delete",
            &cookie,
        )),
        404,
        "not_found",
    );
}

#[test]
fn admin_post_requires_a_session_and_json_content_type() {
    let harness = harness_with_config_agents(&[]);
    let no_session = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[("content-type", "application/json")],
        b"{}",
        false,
    ));
    assert_error(&no_session, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let no_type = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[("cookie", cookie.as_str())],
        b"{}",
        false,
    ));
    assert_error(&no_type, 415, "bad_request");

    let wrong_type = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[("content-type", "text/plain"), ("cookie", cookie.as_str())],
        b"{}",
        false,
    ));
    assert_error(&wrong_type, 415, "bad_request");

    let malformed = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        b"{",
        false,
    ));
    assert_error(&malformed, 400, "bad_request");

    let array = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        b"[]",
        false,
    ));
    assert_error(&array, 400, "bad_request");

    let oversized = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        &vec![b' '; MAX_ADMIN_BODY_BYTES + 1],
        false,
    ));
    assert_error(&oversized, 413, "payload_too_large");

    let labeled = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/agents",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
        ],
        b"{\"label\":\"example\"}",
        false,
    ));
    assert_eq!(labeled.status, 200);

    let method = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example/rotate",
        None,
        &cookie,
    ));
    assert_error(&method, 405, "method_not_allowed");
}

fn save_example_report(store: &Arc<dyn Store>, agent_id: &str) {
    store
        .save_report(&sample_report(agent_id, START_MS), START_MS)
        .expect("save the example report");
}

fn admin_json_request(path: &str, cookie: &str, body: &str) -> HttpRequest {
    request(
        "POST",
        path,
        None,
        &[("content-type", "application/json"), ("cookie", cookie)],
        body.as_bytes(),
        false,
    )
}

#[test]
fn private_agents_expose_metadata_and_omit_first_seen() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    harness
        .store
        .upsert_agent_metadata(
            "example-agent-01",
            &lanx_db::AgentMetadataInput {
                display_name: Some("Example Host".to_owned()),
                tags: vec!["example".to_owned()],
                group_name: Some("example-group".to_owned()),
                display_index: 3,
                hide_for_guest: false,
                note: Some("example note".to_owned()),
                public_note: Some("example public note".to_owned()),
                region: None,
                enable_ddns: false,
                ddns_profiles: Vec::new(),
            },
        )
        .expect("store the example metadata");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    let agent = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("agent entry");
    assert_eq!(
        agent.get("display_name").and_then(Value::as_str),
        Some("Example Host")
    );
    assert_eq!(agent.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        agent.get("group_name").and_then(Value::as_str),
        Some("example-group")
    );
    assert_eq!(agent.get("display_index").and_then(Value::as_i64), Some(3));
    assert_eq!(agent.get("hide_for_guest"), Some(&Value::Bool(false)));
    assert_eq!(
        agent.get("note").and_then(Value::as_str),
        Some("example note")
    );
    assert_eq!(
        agent.get("public_note").and_then(Value::as_str),
        Some("example public note")
    );
    assert!(agent.get("first_seen_ms").is_none());
}

#[test]
fn public_agent_endpoints_hide_guest_agents() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-visible");
    save_example_report(&harness.store, "example-hidden");
    harness
        .store
        .upsert_agent_metadata(
            "example-visible",
            &lanx_db::AgentMetadataInput {
                note: Some("example private note".to_owned()),
                public_note: Some("example public note".to_owned()),
                ..lanx_db::AgentMetadataInput::default()
            },
        )
        .expect("store the example public note");
    harness
        .store
        .upsert_agent_metadata(
            "example-hidden",
            &lanx_db::AgentMetadataInput {
                hide_for_guest: true,
                ..lanx_db::AgentMetadataInput::default()
            },
        )
        .expect("hide the example agent");

    let list = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(list.status, 200);
    let json = body_json(&list);
    let ids: Vec<&str> = json
        .get("agents")
        .and_then(Value::as_array)
        .expect("agents array")
        .iter()
        .filter_map(|agent| agent.get("agent_id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, vec!["example-visible"]);
    let visible = json
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("visible agent");
    assert_eq!(
        visible.get("public_note").and_then(Value::as_str),
        Some("example public note")
    );
    assert!(!String::from_utf8_lossy(&list.body).contains("example private note"));

    for path in [
        "/api/v1/public/agents/example-hidden",
        "/api/v1/public/agents/example-hidden/history",
        "/api/v1/public/agents/example-hidden/traffic",
    ] {
        let response = harness
            .app
            .handle(&request("GET", path, None, &[], b"", false));
        assert_error(&response, 404, "not_found");
    }
    let unknown = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-unknown",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unknown, 404, "not_found");

    let detail = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-visible",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(detail.status, 200);
    let json = body_json(&detail);
    let agent = json.get("agent").expect("agent object");
    assert!(agent.get("latest").is_some_and(Value::is_object));
    assert!(agent.get("first_seen_ms").is_none());
}

#[test]
fn online_history_reports_periods_days_and_sla() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    harness
        .store
        .record_online("example-agent-01", START_MS - 10_000, 30_000)
        .expect("record the first activity");
    harness
        .store
        .record_online("example-agent-01", START_MS, 30_000)
        .expect("record the second activity");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let response = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=1"),
        &cookie,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    assert_eq!(json.get("days"), Some(&Value::from(1u64)));
    assert_eq!(json.get("max_days"), Some(&Value::from(30u64)));
    assert_eq!(json.get("timezone").and_then(Value::as_str), Some("UTC"));
    assert_eq!(
        json.get("observed_start_ms").and_then(Value::as_u64),
        Some(START_MS - 10_000)
    );
    assert_eq!(
        json.get("total_online_ms").and_then(Value::as_u64),
        Some(10_000)
    );
    assert_eq!(
        json.get("total_offline_ms").and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(json.get("currently_online"), Some(&Value::Bool(true)));
    let sla = json
        .get("sla_percent")
        .and_then(Value::as_f64)
        .expect("SLA percentage");
    assert!((sla - 100.0).abs() < 1e-6, "unexpected sla: {sla}");
    // 默认不返回详细在线时间段，即使已登录也是空数组
    // Detailed online periods stay hidden by default even when authenticated
    assert_eq!(json.get("periods_visible"), Some(&Value::Bool(false)));
    assert_eq!(
        json.get("periods").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );

    // 显式开启 show_online_periods 后，已登录请求可见明细，未登录公开请求仍隐藏
    // After enabling show_online_periods, authenticated requests receive periods while public requests stay hidden
    let enable = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"show_online_periods\":true}}",
    ));
    assert_eq!(enable.status, 200);
    let authed_enabled = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=1"),
        &cookie,
    )));
    assert_eq!(
        authed_enabled.get("periods_visible"),
        Some(&Value::Bool(true))
    );
    let periods = authed_enabled
        .get("periods")
        .and_then(Value::as_array)
        .expect("periods array");
    assert_eq!(periods.len(), 1);
    assert_eq!(
        periods[0].get("start_ms"),
        Some(&Value::from(START_MS - 10_000))
    );
    assert_eq!(periods[0].get("end_ms"), Some(&Value::from(START_MS)));
    assert_eq!(periods[0].get("ongoing"), Some(&Value::Bool(true)));
    let public_enabled = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-agent-01/online-history",
        Some("days=1"),
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public_enabled.get("periods_visible"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        public_enabled
            .get("periods")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0)
    );
    let daily = json
        .get("daily")
        .and_then(Value::as_array)
        .expect("daily array");
    assert_eq!(daily.len(), 1);
    assert_eq!(
        daily[0].get("online_ms").and_then(Value::as_u64),
        Some(10_000)
    );

    // 无上报数据的实例返回 null SLA 与 null 观测起点，不计为低 SLA
    // An agent without reports returns null SLA and observed start instead of a low SLA
    let empty = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-empty/online-history",
        Some("days=7"),
        &cookie,
    )));
    assert_eq!(empty.get("observed_start_ms"), Some(&Value::Null));
    assert_eq!(empty.get("sla_percent"), Some(&Value::Null));
    assert_eq!(
        empty.get("total_online_ms").and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(
        empty.get("total_offline_ms").and_then(Value::as_u64),
        Some(0)
    );

    let clamped = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=999"),
        &cookie,
    ));
    assert_eq!(body_json(&clamped).get("days"), Some(&Value::from(30u64)));

    let invalid = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/online-history",
        Some("days=abc"),
        &cookie,
    ));
    assert_error(&invalid, 400, "bad_request");
}

#[test]
fn public_services_aggregate_latest_daily_and_uptime() {
    let harness = harness(None);
    harness
        .store
        .upsert_service_target(&ServiceTarget {
            id: "svc-example".to_owned(),
            name: "Example".to_owned(),
            kind: "https".to_owned(),
            target: "https://example.com".to_owned(),
            interval_seconds: 60,
            timeout_ms: 3000,
            enabled: true,
            groups: Vec::new(),
            agents: Vec::new(),
            created_ms: 1_000,
            updated_ms: 1_000,
        })
        .expect("store the example target");
    harness
        .store
        .save_service_results(
            "example-agent-01",
            &[
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(20),
                    checked_ms: START_MS - 2_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: false,
                    latency_ms: None,
                    checked_ms: START_MS - 1_000,
                },
            ],
        )
        .expect("store the example results");

    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    let json = body_json(&response);
    assert_eq!(json.get("revision"), Some(&Value::from(0u64)));
    let service = json
        .get("services")
        .and_then(Value::as_array)
        .and_then(|services| services.first())
        .expect("service entry");
    assert!(service.get("target").is_none());
    let latest = service
        .get("latest")
        .and_then(Value::as_array)
        .expect("latest array");
    assert_eq!(latest.len(), 1);
    assert_eq!(latest[0].get("ok"), Some(&Value::Bool(false)));
    let daily = service
        .get("daily")
        .and_then(Value::as_array)
        .expect("daily array");
    assert_eq!(daily.len(), 30);
    let today = daily.last().expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));
    assert_eq!(today.get("down").and_then(Value::as_u64), Some(1));
    assert_eq!(
        today.get("avg_latency_ms").and_then(Value::as_u64),
        Some(20)
    );
    assert_eq!(
        service.get("uptime_percent_30d").and_then(Value::as_f64),
        Some(50.0)
    );
}

#[test]
fn hidden_services_are_visible_to_sessions_and_include_minute_series() {
    let harness = harness(Some(ADMIN_PASSWORD));
    harness
        .store
        .upsert_agent_metadata(
            "example-agent-01",
            &lanx_db::AgentMetadataInput {
                hide_for_guest: true,
                ..Default::default()
            },
        )
        .expect("hide the example agent from guests");
    harness
        .store
        .upsert_service_target(&ServiceTarget {
            id: "svc-example".to_owned(),
            name: "Example HTTPS".to_owned(),
            kind: "https".to_owned(),
            target: "https://example.com".to_owned(),
            interval_seconds: 60,
            timeout_ms: 3000,
            enabled: true,
            groups: Vec::new(),
            agents: Vec::new(),
            created_ms: 1_000,
            updated_ms: 1_000,
        })
        .expect("store the example target");
    let older_bucket = (START_MS / 60_000 - 2) * 60_000;
    let recent_bucket = (START_MS / 60_000 - 1) * 60_000;
    harness
        .store
        .save_service_results(
            "example-agent-01",
            &[
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(20),
                    checked_ms: older_bucket + 10_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: false,
                    latency_ms: None,
                    checked_ms: older_bucket + 20_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(40),
                    checked_ms: recent_bucket + 5_000,
                },
                lanx_db::ServiceResultRow {
                    service_id: "svc-example".to_owned(),
                    agent_id: "example-agent-01".to_owned(),
                    ok: true,
                    latency_ms: Some(60),
                    checked_ms: recent_bucket + 6_000,
                },
            ],
        )
        .expect("store the example results");

    let public_list = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public_list["services"][0]["latest"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    let public_series = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-agent-01/service-series",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&public_series, 404, "not_found");
    let unauth_private =
        harness
            .app
            .handle(&request("GET", "/api/v1/services", None, &[], b"", false));
    assert_error(&unauth_private, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let private_list = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/services",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    )));
    assert_eq!(
        private_list["services"][0]["latest"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let private_series = harness.app.handle(&request(
        "GET",
        "/api/v1/agents/example-agent-01/service-series",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(private_series.status, 200);
    let json = body_json(&private_series);
    assert_eq!(json["bucket_ms"].as_u64(), Some(60_000));
    assert_eq!(json["range_ms"].as_u64(), Some(86_400_000));
    let service = &json["services"][0];
    assert_eq!(service["name"].as_str(), Some("Example HTTPS"));
    let points = service["points"].as_array().expect("series points");
    assert_eq!(points.len(), 2);
    assert_eq!(points[0]["created_at"].as_u64(), Some(older_bucket));
    assert_eq!(points[0]["avg_delay"].as_f64(), Some(20.0));
    assert_eq!(points[0]["failure_rate"].as_f64(), Some(50.0));
    assert_eq!(points[1]["created_at"].as_u64(), Some(recent_bucket));
    assert_eq!(points[1]["avg_delay"].as_f64(), Some(50.0));
    assert_eq!(points[1]["failure_rate"].as_f64(), Some(0.0));
}

#[test]
fn public_config_decodes_stored_settings() {
    let harness = harness(None);
    let mut settings = std::collections::BTreeMap::new();
    settings.insert("site_title".to_owned(), "Example".to_owned());
    settings.insert("show_flag".to_owned(), "true".to_owned());
    settings.insert("fetch_interval_ms".to_owned(), "5000".to_owned());
    settings.insert(
        "links".to_owned(),
        "[{\"name\":\"Example\",\"url\":\"https://example.com\"}]".to_owned(),
    );
    harness
        .store
        .set_settings(&settings, START_MS)
        .expect("store the example settings");

    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    let config = body_json(&response)
        .get("config")
        .cloned()
        .expect("config object");
    assert_eq!(
        config.get("site_title").and_then(Value::as_str),
        Some("Example")
    );
    assert_eq!(config.get("show_flag"), Some(&Value::Bool(true)));
    assert_eq!(config.get("fetch_interval_ms"), Some(&Value::from(5_000)));
    assert_eq!(
        config.get("links").and_then(Value::as_array).map(Vec::len),
        Some(1)
    );
}

#[test]
fn admin_settings_validate_and_merge_values() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let initial = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/settings", None, &cookie));
    assert_eq!(initial.status, 200);
    assert_eq!(
        body_json(&initial).get("settings"),
        Some(&serde_json::json!({
            "disable_cartoon": true,
            "show_online_periods": false,
            "show_version": true,
            "offline_after_seconds": OFFLINE_AFTER_SECONDS,
            "web_listen": "",
            "http_listen": "",
            "ws_listen": "",
            "tcp_listen": "",
            "web_tls_cert": "",
            "web_tls_key": "",
            "http_tls_cert": "",
            "http_tls_key": "",
            "ws_tls_cert": "",
            "ws_tls_key": "",
            "tls_reload_interval_seconds": super::DEFAULT_TLS_RELOAD_INTERVAL_SECONDS
        }))
    );

    let invalid_offline = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"offline_after_seconds\":4}}",
    ));
    assert_error(&invalid_offline, 400, "bad_request");
    let updated_offline = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"offline_after_seconds\":240}}",
    ));
    assert_eq!(updated_offline.status, 200);
    assert_eq!(
        body_json(&updated_offline)
            .get("settings")
            .and_then(|s| s.get("offline_after_seconds"))
            .and_then(Value::as_u64),
        Some(240)
    );
    assert_eq!(harness.app.effective_offline_after_seconds(), 240);
    let public_cfg = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    )));
    assert!(
        public_cfg
            .get("config")
            .and_then(|c| c.get("offline_after_seconds"))
            .is_none()
    );

    let response = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"site_title\":\"Example\",\"theme_color\":\"#AABBCC\",\"fetch_interval_ms\":5000}}",
        ));
    assert_eq!(response.status, 200);
    let settings = body_json(&response)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("site_title").and_then(Value::as_str),
        Some("Example")
    );
    assert_eq!(
        settings.get("theme_color").and_then(Value::as_str),
        Some("#aabbcc")
    );
    assert_eq!(settings.get("fetch_interval_ms"), Some(&Value::from(5_000)));

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"font_family\":\"\",\"theme_color\":\"\"}}",
    ));
    assert_eq!(cleared.status, 200);
    let settings = body_json(&cleared)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("font_family"),
        Some(&Value::String(String::new()))
    );
    assert_eq!(
        settings.get("theme_color"),
        Some(&Value::String(String::new()))
    );
    let public = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    let public_config = body_json(&public)
        .get("config")
        .cloned()
        .expect("public config object");
    assert_eq!(
        public_config.get("font_family"),
        Some(&Value::String(String::new()))
    );
    assert_eq!(
        public_config.get("theme_color"),
        Some(&Value::String(String::new()))
    );

    for body in [
        "{\"settings\":{\"unknown\":\"x\"}}",
        "{\"settings\":{\"theme_color\":\"blue\"}}",
        "{\"settings\":{\"fetch_interval_ms\":999}}",
        "{\"settings\":{\"show_flag\":\"true\"}}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
    let no_type = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/settings",
        None,
        &[("cookie", cookie.as_str())],
        b"{\"settings\":{}}",
        false,
    ));
    assert_error(&no_type, 415, "bad_request");
}

#[test]
fn admin_settings_accept_report_urls_without_exposing_to_public_config() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let update = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"report_http_url\":\"https://example.com:9529\",\"report_ws_url\":\"wss://example.com:9530\",\"report_tcp_url\":\"tcp://example.com:9531\"}}",
        ));
    assert_eq!(update.status, 200);

    let fetched = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/settings", None, &cookie));
    assert_eq!(fetched.status, 200);
    let settings = body_json(&fetched)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("report_http_url").and_then(Value::as_str),
        Some("https://example.com:9529")
    );
    assert_eq!(
        settings.get("report_ws_url").and_then(Value::as_str),
        Some("wss://example.com:9530")
    );
    assert_eq!(
        settings.get("report_tcp_url").and_then(Value::as_str),
        Some("tcp://example.com:9531")
    );

    let public = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(public.status, 200);
    let public_config = body_json(&public)
        .get("config")
        .cloned()
        .expect("public config object");
    assert!(public_config.get("report_http_url").is_none());
    assert!(public_config.get("report_ws_url").is_none());
    assert!(public_config.get("report_tcp_url").is_none());

    for body in [
        "{\"settings\":{\"report_http_url\":\"ftp://example.com\"}}",
        "{\"settings\":{\"report_ws_url\":\"ws://user:pass@example.com:9530\"}}",
        "{\"settings\":{\"report_tcp_url\":\"tcp://\"}}",
        &format!(
            "{{\"settings\":{{\"report_http_url\":\"https://example.com/{}\"}}}}",
            "a".repeat(250)
        ),
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"report_http_url\":\"\"}}",
    ));
    assert_eq!(cleared.status, 200);

    let channels_update = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"report_channels\":[\"https://primary.example.com:9528\",\"https://backup.example.com:9528\",\"tcp://example.com:9531\"]}}",
        ));
    assert_eq!(channels_update.status, 200);
    let fetched_channels =
        harness
            .app
            .handle(&get_with_cookie("/api/v1/admin/settings", None, &cookie));
    let stored_channels = body_json(&fetched_channels)
        .pointer("/settings/report_channels")
        .cloned()
        .expect("report_channels array");
    assert_eq!(
        stored_channels,
        serde_json::json!([
            "https://primary.example.com:9528",
            "https://backup.example.com:9528",
            "tcp://example.com:9531"
        ])
    );
    let public_after = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert!(
        body_json(&public_after)
            .pointer("/config/report_channels")
            .is_none()
    );
    let too_many_channels = serde_json::json!({
        "settings": {
            "report_channels": (0..=super::MAX_REPORT_CHANNELS)
                .map(|idx| format!("https://node-{idx}.example.com:9528"))
                .collect::<Vec<_>>()
        }
    })
    .to_string();
    for body in [
        "{\"settings\":{\"report_channels\":[\"ftp://example.com\"]}}",
        "{\"settings\":{\"report_channels\":[\"https://user:pass@example.com:9528\"]}}",
        "{\"settings\":{\"report_channels\":[\"\"]}}",
        too_many_channels.as_str(),
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
    let cleared_channels = harness.app.handle(&admin_json_request(
        "/api/v1/admin/settings",
        &cookie,
        "{\"settings\":{\"report_channels\":[]}}",
    ));
    assert_eq!(cleared_channels.status, 200);
}

#[test]
fn admin_services_crud_updates_the_revision() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/services",
        &cookie,
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\"}",
    ));
    assert_eq!(created.status, 200);
    let json = body_json(&created);
    assert_eq!(json.get("revision"), Some(&Value::from(1u64)));
    let service = json.get("service").cloned().expect("service object");
    let id = service
        .get("id")
        .and_then(Value::as_str)
        .expect("service id")
        .to_owned();
    assert!(id.starts_with("svc-"));
    assert_eq!(service.get("interval_seconds"), Some(&Value::from(60)));
    assert_eq!(service.get("timeout_ms"), Some(&Value::from(3000)));
    assert_eq!(service.get("enabled"), Some(&Value::Bool(true)));

    let updated = harness.app.handle(&admin_json_request(
            "/api/v1/admin/services",
            &cookie,
            &format!(
                "{{\"id\":\"{id}\",\"name\":\"Example Updated\",\"kind\":\"tcp\",\"target\":\"example.com:443\",\"interval_seconds\":30}}"
            ),
        ));
    assert_eq!(
        body_json(&updated).get("revision"),
        Some(&Value::from(2u64))
    );

    let listed = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/services", None, &cookie));
    let json = body_json(&listed);
    assert_eq!(json.get("revision"), Some(&Value::from(2u64)));
    assert_eq!(
        json.get("services").and_then(Value::as_array).map(Vec::len),
        Some(1)
    );

    let deleted = harness.app.handle(&admin_json_request(
        &format!("/api/v1/admin/services/{id}/delete"),
        &cookie,
        "{}",
    ));
    let json = body_json(&deleted);
    assert_eq!(json.get("ok"), Some(&Value::Bool(true)));
    assert_eq!(json.get("revision"), Some(&Value::from(3u64)));

    let missing = harness.app.handle(&admin_json_request(
        &format!("/api/v1/admin/services/{id}/delete"),
        &cookie,
        "{}",
    ));
    assert_error(&missing, 404, "not_found");

    let invalid = harness.app.handle(&admin_json_request(
        "/api/v1/admin/services",
        &cookie,
        "{\"name\":\"Example\",\"kind\":\"udp\",\"target\":\"example.com\"}",
    ));
    assert_error(&invalid, 400, "bad_request");
}

#[test]
fn admin_metadata_updates_the_agent_list_and_hides_public_entries() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let response = harness.app.handle(&admin_json_request(
            "/api/v1/admin/agents/example-agent-01/metadata",
            &cookie,
            "{\"display_name\":\"Example Host\",\"tags\":[\"example\"],\"group_name\":\"example-group\",\"display_index\":4,\"hide_for_guest\":true,\"note\":\"example note\",\"public_note\":\"example public note\"}",
        ));
    assert_eq!(response.status, 200);
    let metadata = body_json(&response)
        .get("metadata")
        .cloned()
        .expect("metadata object");
    assert_eq!(
        metadata.get("display_name").and_then(Value::as_str),
        Some("Example Host")
    );
    assert_eq!(metadata.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(metadata.get("hide_for_guest"), Some(&Value::Bool(true)));

    let listed = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    let agent = listed
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| agents.first())
        .expect("admin agent entry");
    assert_eq!(
        agent.get("display_name").and_then(Value::as_str),
        Some("Example Host")
    );
    assert_eq!(agent.get("created_at_ms"), Some(&Value::Null));

    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(public.get("agents"), Some(&Value::Array(Vec::new())));

    let unknown = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-unknown/metadata",
        &cookie,
        "{}",
    ));
    assert_error(&unknown, 404, "not_found");

    let too_many_tags = serde_json::json!({
        "tags": vec!["example"; super::MAX_AGENT_TAGS + 1],
    })
    .to_string();
    let invalid = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        &too_many_tags,
    ));
    assert_error(&invalid, 400, "bad_request");
}

#[test]
fn admin_metadata_rejects_duplicate_display_names() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    save_example_report(&harness.store, "example-agent-02");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let first = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"display_name\":\"Example Host\"}",
    ));
    assert_eq!(first.status, 200);

    let same_agent = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"display_name\":\" Example Host \"}",
    ));
    assert_eq!(same_agent.status, 200);

    let duplicate = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-02/metadata",
        &cookie,
        "{\"display_name\":\"Example Host\"}",
    ));
    assert_error(&duplicate, 409, "duplicate_display_name");

    let other = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-02/metadata",
        &cookie,
        "{\"display_name\":\"Example Host 2\"}",
    ));
    assert_eq!(other.status, 200);
}

#[test]
fn public_api_is_rate_limited_per_ip() {
    let harness = harness(None);
    for index in 0..PUBLIC_RATE_MAX_REQUESTS {
        let response = harness.app.handle(&request(
            "GET",
            "/api/v1/public/agents",
            None,
            &[],
            b"",
            false,
        ));
        assert_eq!(response.status, 200, "{index}");
    }
    let limited = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&limited, 429, "too_many_requests");

    let root = harness
        .app
        .handle(&request("GET", "/", None, &[], b"", false));
    assert_eq!(root.status, 200);

    let mut other = request("GET", "/api/v1/public/agents", None, &[], b"", false);
    other.peer = "192.0.2.20:40000".parse().expect("example peer");
    assert_eq!(harness.app.handle(&other).status, 200);

    harness
        .now
        .store(START_MS + PUBLIC_RATE_WINDOW_MS, Ordering::SeqCst);
    assert_eq!(
        harness
            .app
            .handle(&request(
                "GET",
                "/api/v1/public/agents",
                None,
                &[],
                b"",
                false
            ))
            .status,
        200
    );
}

#[test]
fn settings_reject_unsafe_urls() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    for body in [
        "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"javascript:alert(1)\"}]}}",
        "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"data:text/html,example\"}]}}",
        "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"/relative\"}]}}",
        "{\"settings\":{\"logo_url\":\"javascript:alert(1)\"}}",
        "{\"settings\":{\"logo_url\":\"data:image/png;base64,example\"}}",
        "{\"settings\":{\"logo_url\":\"//example.com/logo.png\"}}",
    ] {
        let response =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/settings", &cookie, body));
        assert_error(&response, 400, "bad_request");
    }

    let accepted = harness.app.handle(&admin_json_request(
            "/api/v1/admin/settings",
            &cookie,
            "{\"settings\":{\"links\":[{\"name\":\"Example\",\"url\":\"https://example.com\"}],\"logo_url\":\"/assets/example.svg\"}}",
        ));
    assert_eq!(accepted.status, 200);
    let settings = body_json(&accepted)
        .get("settings")
        .cloned()
        .expect("settings object");
    assert_eq!(
        settings.get("logo_url").and_then(Value::as_str),
        Some("/assets/example.svg")
    );
    assert_eq!(
        settings
            .get("links")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
}

#[test]
fn admin_metadata_clears_nullable_fields() {
    let harness = harness(Some(ADMIN_PASSWORD));
    save_example_report(&harness.store, "example-agent-01");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let first = harness.app.handle(&admin_json_request(
            "/api/v1/admin/agents/example-agent-01/metadata",
            &cookie,
            "{\"display_name\":\"Example Host\",\"tags\":[\"example\"],\"group_name\":\"example-group\",\"display_index\":4,\"hide_for_guest\":true,\"note\":\"example note\"}",
        ));
    assert_eq!(first.status, 200);

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"display_name\":null,\"group_name\":\"\",\"note\":null,\"public_note\":null}",
    ));
    assert_eq!(cleared.status, 200);
    let metadata = body_json(&cleared)
        .get("metadata")
        .cloned()
        .expect("metadata object");
    assert_eq!(metadata.get("display_name"), Some(&Value::Null));
    assert_eq!(metadata.get("group_name"), Some(&Value::Null));
    assert_eq!(metadata.get("note"), Some(&Value::Null));
    assert_eq!(metadata.get("public_note"), Some(&Value::Null));
    assert_eq!(metadata.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        metadata.get("display_index").and_then(Value::as_i64),
        Some(4)
    );
    assert_eq!(metadata.get("hide_for_guest"), Some(&Value::Bool(true)));

    let preserved = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{}",
    ));
    let metadata = body_json(&preserved)
        .get("metadata")
        .cloned()
        .expect("metadata object");
    assert_eq!(metadata.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        metadata.get("display_index").and_then(Value::as_i64),
        Some(4)
    );
}

#[test]
fn service_targets_reject_userinfo_but_allow_private_hosts() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    for body in [
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://user:pass@example.com\"}",
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://exa mple.com\"}",
        "{\"name\":\"Example\",\"kind\":\"tcp\",\"target\":\"example.com:0\"}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/services", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
    let private = harness.app.handle(&admin_json_request(
            "/api/v1/admin/services",
            &cookie,
            "{\"name\":\"Example Private\",\"kind\":\"https\",\"target\":\"https://127.0.0.1:8443/health\"}",
        ));
    assert_eq!(private.status, 200);
}

#[test]
fn public_services_cache_respects_ttl() {
    let harness = harness(None);
    harness
        .store
        .upsert_service_target(&ServiceTarget {
            id: "svc-example".to_owned(),
            name: "Example".to_owned(),
            kind: "https".to_owned(),
            target: "https://example.com".to_owned(),
            interval_seconds: 60,
            timeout_ms: 3000,
            enabled: true,
            groups: Vec::new(),
            agents: Vec::new(),
            created_ms: 1_000,
            updated_ms: 1_000,
        })
        .expect("store the example target");
    harness
        .store
        .save_service_results(
            "example-agent-01",
            &[lanx_db::ServiceResultRow {
                service_id: "svc-example".to_owned(),
                agent_id: "example-agent-01".to_owned(),
                ok: true,
                latency_ms: Some(10),
                checked_ms: START_MS - 1_000,
            }],
        )
        .expect("store the first result");

    let first = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let today = first["services"][0]["daily"]
        .as_array()
        .and_then(|days| days.last())
        .cloned()
        .expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));

    harness
        .store
        .save_service_results(
            "example-agent-01",
            &[lanx_db::ServiceResultRow {
                service_id: "svc-example".to_owned(),
                agent_id: "example-agent-01".to_owned(),
                ok: false,
                latency_ms: None,
                checked_ms: START_MS - 500,
            }],
        )
        .expect("store the second result");
    let cached = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let today = cached["services"][0]["daily"]
        .as_array()
        .and_then(|days| days.last())
        .cloned()
        .expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));
    assert_eq!(today.get("down").and_then(Value::as_u64), Some(0));

    harness
        .now
        .store(START_MS + PUBLIC_SERVICES_CACHE_TTL_MS, Ordering::SeqCst);
    let refreshed = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let today = refreshed["services"][0]["daily"]
        .as_array()
        .and_then(|days| days.last())
        .cloned()
        .expect("today entry");
    assert_eq!(today.get("up").and_then(Value::as_u64), Some(1));
    assert_eq!(today.get("down").and_then(Value::as_u64), Some(1));
}

#[test]
fn admin_service_changes_invalidate_the_public_cache() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let initial = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        initial
            .get("services")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0)
    );

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/services",
        &cookie,
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\"}",
    ));
    assert_eq!(created.status, 200);

    let refreshed = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        refreshed
            .get("services")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
}

#[test]
fn admin_profile_updates_credentials_and_login() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let profile = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/profile", None, &cookie));
    assert_eq!(profile.status, 200);
    assert_eq!(
        body_json(&profile).get("profile"),
        Some(&serde_json::json!({ "username": ADMIN_USERNAME }))
    );

    let wrong = harness.app.handle(&admin_json_request(
            "/api/v1/admin/profile",
            &cookie,
            "{\"original_password\":\"example-wrong-password\",\"new_password\":\"example-new-password\"}",
        ));
    assert_error(&wrong, 401, "unauthorized");

    for body in [
        "{\"original_password\":\"example-password\"}",
        "{\"original_password\":\"example-password\",\"new_password\":\"short\"}",
        "{\"original_password\":\"example-password\",\"new_username\":\"bad user\"}",
        "{\"original_password\":\"example-password\",\"new_username\":\"\"}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/profile", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }

    let updated = harness.app.handle(&admin_json_request(
            "/api/v1/admin/profile",
            &cookie,
            "{\"original_password\":\"example-password\",\"new_username\":\"example-admin\",\"new_password\":\"example-new-password\"}",
        ));
    assert_eq!(updated.status, 200);
    assert_eq!(
        body_json(&updated).get("profile"),
        Some(&serde_json::json!({ "username": "example-admin" }))
    );

    let old_login = login(&harness.app, ADMIN_PASSWORD, false);
    assert_error(&old_login, 401, "unauthorized");
    let new_login = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        b"{\"username\":\"example-admin\",\"password\":\"example-new-password\"}",
        false,
    ));
    assert_eq!(new_login.status, 200);
    let session = harness
        .app
        .handle(&get_with_cookie("/api/v1/agents", None, &cookie));
    assert_eq!(session.status, 200);

    let settings = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/settings",
        None,
        &cookie,
    )));
    assert_eq!(
        settings.get("settings"),
        Some(&serde_json::json!({
            "disable_cartoon": true,
            "show_online_periods": false,
            "show_version": true,
            "offline_after_seconds": OFFLINE_AFTER_SECONDS,
            "web_listen": "",
            "http_listen": "",
            "ws_listen": "",
            "tcp_listen": "",
            "web_tls_cert": "",
            "web_tls_key": "",
            "http_tls_cert": "",
            "http_tls_key": "",
            "ws_tls_cert": "",
            "ws_tls_key": "",
            "tls_reload_interval_seconds": super::DEFAULT_TLS_RELOAD_INTERVAL_SECONDS
        }))
    );
    assert_eq!(
        harness
            .store
            .setting(super::ADMIN_USERNAME_SETTING_KEY)
            .expect("stored username"),
        Some("example-admin".to_owned())
    );
    assert!(
        harness
            .store
            .setting(super::ADMIN_PASSWORD_HASH_SETTING_KEY)
            .expect("stored password hash")
            .is_some()
    );
}

#[test]
fn database_profile_overrides_configured_credentials() {
    let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
    store.migrate().expect("migrate the in-memory store");
    let hash =
        crate::session::hash_admin_password("example-db-password").expect("example Argon2 hash");
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        super::ADMIN_USERNAME_SETTING_KEY.to_owned(),
        "example-db-admin".to_owned(),
    );
    settings.insert(super::ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(), hash);
    store
        .set_settings(&settings, 1_000)
        .expect("store settings");
    let harness = harness_with_store(store, Some(ADMIN_PASSWORD));
    assert_error(
        &login(&harness.app, ADMIN_PASSWORD, false),
        401,
        "unauthorized",
    );
    let response = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        b"{\"username\":\"example-db-admin\",\"password\":\"example-db-password\"}",
        false,
    ));
    assert_eq!(response.status, 200);
}

#[test]
fn admin_install_returns_config_and_database_tokens() {
    let harness = harness_with_config_agents(&["example-config"]);
    let unauthorized = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents/example-config/install",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unauthorized, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let config = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-config/install",
        None,
        &cookie,
    ));
    assert_eq!(config.status, 409);

    let created = body_json(&harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents",
        &cookie,
        "{}",
    )));
    let agent_id = created
        .get("agent_id")
        .and_then(Value::as_str)
        .expect("agent id")
        .to_owned();
    let token = created
        .get("token")
        .and_then(Value::as_str)
        .expect("token")
        .to_owned();
    let install = harness.app.handle(&get_with_cookie(
        &format!("/api/v1/admin/agents/{agent_id}/install"),
        None,
        &cookie,
    ));
    assert_eq!(install.status, 200);
    assert_eq!(
        body_json(&install).get("token").and_then(Value::as_str),
        Some(token.as_str())
    );

    harness
        .store
        .upsert_agent_credential("example-legacy", &[0x11; 32], 1_000)
        .expect("store the legacy credential");
    let legacy = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-legacy/install",
        None,
        &cookie,
    ));
    assert_error(&legacy, 409, "token_unavailable");
    let unknown = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-unknown/install",
        None,
        &cookie,
    ));
    assert_error(&unknown, 404, "not_found");
}

#[test]
fn admin_groups_manage_members_and_preserve_metadata() {
    let harness = harness_with_config_agents(&["example-config", "example-other"]);
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let tagged = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-config/metadata",
        &cookie,
        "{\"tags\":[\"example\"],\"note\":\"example note\"}",
    ));
    assert_eq!(tagged.status, 200);

    let created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/groups",
        &cookie,
        "{\"name\":\"example-group\",\"agents\":[\"example-config\"]}",
    ));
    assert_eq!(created.status, 200);
    let json = body_json(&created);
    assert_eq!(
        json.get("groups"),
        Some(&serde_json::json!([{
            "name": "example-group",
            "agents": ["example-config"],
            "count": 1
        }]))
    );
    let listed = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    let agent = listed
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| {
            agents.iter().find(|agent| {
                agent.get("agent_id").and_then(Value::as_str) == Some("example-config")
            })
        })
        .expect("example-config entry");
    assert_eq!(
        agent.get("group_name").and_then(Value::as_str),
        Some("example-group")
    );
    assert_eq!(agent.get("tags"), Some(&serde_json::json!(["example"])));
    assert_eq!(
        agent.get("note").and_then(Value::as_str),
        Some("example note")
    );

    let reassigned = body_json(&harness.app.handle(&admin_json_request(
        "/api/v1/admin/groups",
        &cookie,
        "{\"name\":\"example-group\",\"agents\":[\"example-other\"]}",
    )));
    assert_eq!(
        reassigned.get("groups"),
        Some(&serde_json::json!([{
            "name": "example-group",
            "agents": ["example-other"],
            "count": 1
        }]))
    );
    let cleared = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    let first = cleared
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|agents| {
            agents.iter().find(|agent| {
                agent.get("agent_id").and_then(Value::as_str) == Some("example-config")
            })
        })
        .expect("example-config entry");
    assert_eq!(first.get("group_name"), Some(&Value::Null));
    assert_eq!(first.get("tags"), Some(&serde_json::json!(["example"])));

    let deleted = harness.app.handle(&admin_json_request(
        "/api/v1/admin/groups/delete",
        &cookie,
        "{\"name\":\"example-group\"}",
    ));
    assert_eq!(deleted.status, 200);
    assert_eq!(
        body_json(&deleted).get("groups"),
        Some(&Value::Array(Vec::new()))
    );

    for body in [
        "{\"name\":\"\",\"agents\":[]}",
        "{\"name\":\"example-group\",\"agents\":[\"example-unknown\"]}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/groups", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
}

#[test]
fn metadata_region_override_wins_in_all_views() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let mut report = sample_report("example-agent-01", START_MS);
    report.region = Some("US".to_owned());
    harness
        .store
        .save_report(&report, START_MS)
        .expect("save the example report");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let updated = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"region\":\"CN\"}",
    ));
    assert_eq!(updated.status, 200);
    assert_eq!(
        body_json(&updated)
            .get("metadata")
            .and_then(|metadata| metadata.get("region"))
            .and_then(Value::as_str),
        Some("CN")
    );

    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public["agents"][0].get("region").and_then(Value::as_str),
        Some("CN")
    );
    let admin = body_json(&harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents",
        None,
        &cookie,
    )));
    assert_eq!(
        admin["agents"][0].get("region").and_then(Value::as_str),
        Some("CN")
    );
    let private = body_json(
        &harness
            .app
            .handle(&get_with_cookie("/api/v1/agents", None, &cookie)),
    );
    assert_eq!(
        private["agents"][0].get("region").and_then(Value::as_str),
        Some("CN")
    );
    let report_region = harness
        .store
        .latest_report("example-agent-01")
        .expect("latest report")
        .and_then(|report| report.region);
    assert_eq!(report_region.as_deref(), Some("US"));

    let cleared = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"region\":\"\"}",
    ));
    assert_eq!(cleared.status, 200);
    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    )));
    assert_eq!(
        public["agents"][0].get("region").and_then(Value::as_str),
        Some("US")
    );

    for body in [
        "{\"region\":\"cn\"}",
        "{\"region\":\"C\"}",
        "{\"region\":\"C1C1C1C1C\"}",
    ] {
        let invalid = harness.app.handle(&admin_json_request(
            "/api/v1/admin/agents/example-agent-01/metadata",
            &cookie,
            body,
        ));
        assert_error(&invalid, 400, "bad_request");
    }
}

#[test]
fn service_coverage_validates_and_filters_public_results() {
    let harness = harness_with_config_agents(&["example-agent-01", "example-other"]);
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let grouped = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent-01/metadata",
        &cookie,
        "{\"group_name\":\"example-group\"}",
    ));
    assert_eq!(grouped.status, 200);

    let created = harness.app.handle(&admin_json_request(
            "/api/v1/admin/services",
            &cookie,
            "{\"name\":\"Example Group Service\",\"kind\":\"https\",\"target\":\"https://example.com\",\"groups\":[\"example-group\"]}",
        ));
    assert_eq!(created.status, 200);
    let json = body_json(&created);
    let service = json.get("service").cloned().expect("service object");
    assert_eq!(
        service.get("groups"),
        Some(&serde_json::json!(["example-group"]))
    );
    assert_eq!(service.get("agents"), Some(&serde_json::json!([])));
    let service_id = service
        .get("id")
        .and_then(Value::as_str)
        .expect("service id")
        .to_owned();

    harness
        .store
        .save_service_results(
            "example-other",
            &[lanx_db::ServiceResultRow {
                service_id: service_id.clone(),
                agent_id: "example-other".to_owned(),
                ok: false,
                latency_ms: None,
                checked_ms: START_MS - 1_000,
            }],
        )
        .expect("store an uncovered result");
    let public = body_json(&harness.app.handle(&request(
        "GET",
        "/api/v1/public/services",
        None,
        &[],
        b"",
        false,
    )));
    let entry = &public["services"][0];
    assert_eq!(entry.get("target"), None);
    assert_eq!(
        entry.get("latest").and_then(Value::as_array).map(Vec::len),
        Some(0)
    );

    for body in [
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\",\"groups\":[\"example-missing\"]}",
        "{\"name\":\"Example\",\"kind\":\"https\",\"target\":\"https://example.com\",\"agents\":[\"example-missing\"]}",
    ] {
        let invalid =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/services", &cookie, body));
        assert_error(&invalid, 400, "bad_request");
    }
}

#[test]
fn public_config_defaults_disable_cartoon_to_true() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(response.status, 200);
    assert_eq!(
        body_json(&response)
            .get("config")
            .and_then(|c| c.get("disable_cartoon"))
            .and_then(Value::as_bool),
        Some(true)
    );
}

#[test]
fn version_display_setting_withholds_version_data_server_side() {
    let harness = harness_with_homepage(Some(ADMIN_PASSWORD), true);
    let report = sample_report("example-agent-01", START_MS);
    harness
        .store
        .save_report(&report, START_MS)
        .expect("save report");
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let enabled_response = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(
        body_json(&enabled_response)
            .pointer("/config/server_version")
            .and_then(Value::as_str),
        Some(lanx_proto::version())
    );
    let enabled_session = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(
        body_json(&enabled_session)
            .get("server_version")
            .and_then(Value::as_str),
        Some(lanx_proto::version())
    );

    let mut settings = std::collections::BTreeMap::new();
    settings.insert("show_version".to_owned(), "false".to_owned());
    harness
        .store
        .set_settings(&settings, START_MS)
        .expect("store the version display setting");

    let public_config = harness.app.handle(&request(
        "GET",
        "/api/v1/public/config",
        None,
        &[],
        b"",
        false,
    ));
    assert!(
        body_json(&public_config)
            .pointer("/config/server_version")
            .is_none()
    );
    let disabled_session = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/session",
        None,
        &[],
        b"",
        false,
    ));
    assert!(body_json(&disabled_session).get("server_version").is_none());

    let auth_session = harness
        .app
        .handle(&get_with_cookie("/api/v1/auth/session", None, &cookie));
    assert_eq!(
        body_json(&auth_session)
            .get("server_version")
            .and_then(Value::as_str),
        Some(lanx_proto::version())
    );

    let public_agents = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    let public_agent = body_json(&public_agents)
        .get("agents")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .cloned()
        .expect("one public agent");
    assert!(
        public_agent.get("agent_version").is_none(),
        "/api/v1/public/agents leaked a version"
    );

    let public_history = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents/example-agent-01/history",
        None,
        &[],
        b"",
        false,
    ));
    let public_entries = body_json(&public_history)
        .get("history")
        .and_then(Value::as_array)
        .cloned()
        .expect("public history array");
    assert!(!public_entries.is_empty());
    for entry in public_entries {
        assert!(entry.get("agent_version").is_none());
    }

    for path in ["/api/v1/agents", "/api/v1/admin/agents"] {
        let response = harness.app.handle(&get_with_cookie(path, None, &cookie));
        let body = body_json(&response);
        let agent = body
            .get("agents")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .expect("one agent");
        assert_eq!(
            agent.get("agent_version").and_then(Value::as_str),
            Some("0.1.0"),
            "{path} should expose agent_version to authenticated users"
        );
    }

    let detail = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/agents/example-agent-01/detail",
        None,
        &cookie,
    ));
    assert_eq!(
        body_json(&detail)
            .pointer("/agent/agent_version")
            .and_then(Value::as_str),
        Some("0.1.0")
    );

    let history = harness.app.handle(&get_with_cookie(
        "/api/v1/agents/example-agent-01/history",
        None,
        &cookie,
    ));
    let entries = body_json(&history)
        .get("history")
        .and_then(Value::as_array)
        .cloned()
        .expect("history array");
    assert!(!entries.is_empty());
    for entry in entries {
        assert_eq!(
            entry.get("agent_version").and_then(Value::as_str),
            Some("0.1.0")
        );
    }
}

#[test]
fn admin_agent_detail_returns_sensitive_info_and_public_endpoints_exclude_it() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let mut report = sample_report("example-agent-01", START_MS);
    report.egress_ipv4 = Some("192.0.2.42".to_owned());
    report.egress_ipv6 = Some("2001:db8::42".to_owned());
    report.metrics.networks = vec![NetworkMetrics {
        interface: "eth0".to_owned(),
        rx_bytes: 100,
        tx_bytes: 200,
        rx_bytes_per_sec: 1.0,
        tx_bytes_per_sec: 2.0,
        mac_address: Some("00:11:22:33:44:55".to_owned()),
        ipv4_addrs: vec!["192.0.2.42".to_owned()],
        ipv6_addrs: vec!["2001:db8::42".to_owned()],
    }];
    harness
        .store
        .save_report(&report, START_MS)
        .expect("save report");
    harness
        .store
        .upsert_agent_credential("example-agent-01", &[0x11; 32], 1_000)
        .expect("store the example credential");

    let unauth = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents/example-agent-01/detail",
        None,
        &[],
        b"",
        false,
    ));
    assert_error(&unauth, 401, "unauthorized");

    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    let detail_resp = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/agents/example-agent-01/detail",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(detail_resp.status, 200);
    let detail_json = body_json(&detail_resp);
    let agent = detail_json.get("agent").expect("agent");
    assert_eq!(
        agent.get("created_at_ms").and_then(Value::as_u64),
        Some(1_000)
    );
    assert_eq!(
        agent.get("egress_ipv4").and_then(Value::as_str),
        Some("192.0.2.42")
    );
    assert_eq!(
        agent.get("egress_ipv6").and_then(Value::as_str),
        Some("2001:db8::42")
    );
    let iface = agent
        .get("interfaces")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .expect("iface");
    assert_eq!(
        iface.get("mac_address").and_then(Value::as_str),
        Some("00:11:22:33:44:55")
    );

    let public_agents = harness.app.handle(&request(
        "GET",
        "/api/v1/public/agents",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(public_agents.status, 200);
    let public_agents_text = String::from_utf8_lossy(&public_agents.body);
    for sensitive in [
        "egress_ipv4",
        "egress_ipv6",
        "mac_address",
        "ipv4_addrs",
        "ipv6_addrs",
        "192.0.2.42",
        "2001:db8::42",
        "00:11:22:33:44:55",
    ] {
        assert!(
            !public_agents_text.contains(sensitive),
            "public agents leaked {sensitive}"
        );
    }
}

#[test]
fn admin_ddns_profiles_redact_credentials_and_keep_secrets_on_update() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let providers = harness.app.handle(&get_with_cookie(
        "/api/v1/admin/ddns/providers",
        None,
        &cookie,
    ));
    assert_eq!(providers.status, 200);
    assert_eq!(
        body_json(&providers).get("providers"),
        Some(&Value::from(vec![
            "webhook",
            "cloudflare",
            "tencentcloud",
            "he"
        ]))
    );

    let created = harness.app.handle(&admin_json_request(
            "/api/v1/admin/ddns",
            &cookie,
            r#"{"name":"Example DDNS","provider":"cloudflare","enable_ipv4":true,"enable_ipv6":true,"max_retries":3,"domains":["HOME.example.com.","home.example.com"],"access_secret":"example-cloudflare-token"}"#,
        ));
    assert_eq!(created.status, 200);
    let created_text = String::from_utf8_lossy(&created.body);
    assert!(!created_text.contains("example-cloudflare-token"));
    let created_json = body_json(&created);
    let id = created_json["profile"]["id"]
        .as_str()
        .expect("created profile id")
        .to_owned();
    assert!(id.starts_with("ddns-"));
    assert_eq!(
        created_json["profile"]["domains"],
        Value::from(vec!["home.example.com"])
    );
    assert_eq!(
        created_json["profile"]["access_secret"],
        Value::String(String::new())
    );
    assert_eq!(created_json["profile"]["provider"], "cloudflare");
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].access_secret, "example-cloudflare-token");
    assert_eq!(stored[0].created_ms, START_MS);

    let list = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/ddns", None, &cookie));
    assert_eq!(list.status, 200);
    let list_text = String::from_utf8_lossy(&list.body);
    assert!(!list_text.contains("example-cloudflare-token"));
    let list_json = body_json(&list);
    assert_eq!(list_json["profiles"][0]["id"], Value::String(id.clone()));

    let update_body = format!(
        r#"{{"id":"{id}","name":"Example Renamed","provider":"cloudflare","access_secret":""}}"#
    );
    let updated = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        &update_body,
    ));
    assert_eq!(updated.status, 200);
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    assert_eq!(stored[0].name, "Example Renamed");
    assert_eq!(stored[0].access_secret, "example-cloudflare-token");
    assert_eq!(stored[0].created_ms, START_MS);
    assert!(stored[0].updated_ms > START_MS);
    assert!(stored[0].updated_ms > stored[0].created_ms);

    let bad_switch =
        format!(r#"{{"id":"{id}","name":"Example Renamed","provider":"tencentcloud"}}"#);
    let switched = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        &bad_switch,
    ));
    assert_error(&switched, 400, "bad_request");
    assert_eq!(
        harness.store.list_ddns_profiles().expect("list profiles")[0].provider,
        "cloudflare"
    );

    for body in [
        r#"{"name":"Example","provider":"bogus"}"#,
        r#"{"name":"Example","provider":"cloudflare","access_secret":"example-token","max_retries":0}"#,
        r#"{"name":"Example","provider":"cloudflare","access_secret":"example-token","max_retries":11}"#,
        r#"{"name":"Example","provider":"cloudflare","access_secret":"example-token","domains":["bad domain"]}"#,
        r#"{"name":"Example","provider":"webhook"}"#,
        r#"{"name":"Example","provider":"webhook","webhook_url":"ftp://example.com/update"}"#,
        r#"{"name":"","provider":"cloudflare","access_secret":"example-token"}"#,
    ] {
        let response = harness
            .app
            .handle(&admin_json_request("/api/v1/admin/ddns", &cookie, body));
        assert_error(&response, 400, "bad_request");
    }
    assert_eq!(
        harness
            .store
            .list_ddns_profiles()
            .expect("list profiles")
            .len(),
        1
    );

    let webhook_body = r##"{"name":"Example Webhook","provider":"webhook","enable_ipv4":true,"webhook_url":"https://ddns.example.com/update?token=#access_secret#","webhook_method":2,"webhook_request_type":1,"webhook_headers":"{\"Authorization\":\"Bearer #access_secret#\"}","webhook_request_body":"{\"ip\":\"#ip#\"}","access_secret":"example-webhook-secret"}"##;
    let webhook_created = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        webhook_body,
    ));
    assert_eq!(webhook_created.status, 200);
    let webhook_text = String::from_utf8_lossy(&webhook_created.body);
    for secret in [
        "example-webhook-secret",
        "ddns.example.com",
        "Bearer #access_secret#",
        "\"ip\":\"#ip#\"",
    ] {
        assert!(!webhook_text.contains(secret), "leaked {secret}");
    }
    let webhook_json = body_json(&webhook_created);
    let webhook_id = webhook_json["profile"]["id"]
        .as_str()
        .expect("webhook profile id")
        .to_owned();
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    let stored_webhook = stored
        .iter()
        .find(|profile| profile.id == webhook_id)
        .expect("stored webhook profile");
    assert_eq!(
        stored_webhook.webhook_url,
        "https://ddns.example.com/update?token=#access_secret#"
    );
    assert_eq!(stored_webhook.webhook_request_body, r##"{"ip":"#ip#"}"##);
    assert_eq!(
        stored_webhook.webhook_headers,
        r##"{"Authorization":"Bearer #access_secret#"}"##
    );
    assert_eq!(stored_webhook.access_secret, "example-webhook-secret");

    let webhook_update = format!(
        r#"{{"id":"{webhook_id}","name":"Example Webhook Renamed","provider":"webhook","access_secret":"","webhook_url":"","webhook_request_body":"","webhook_headers":""}}"#
    );
    let webhook_updated = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns",
        &cookie,
        &webhook_update,
    ));
    assert_eq!(webhook_updated.status, 200);
    let stored = harness.store.list_ddns_profiles().expect("list profiles");
    let stored_webhook = stored
        .iter()
        .find(|profile| profile.id == webhook_id)
        .expect("stored webhook profile");
    assert_eq!(stored_webhook.name, "Example Webhook Renamed");
    assert_eq!(
        stored_webhook.webhook_url,
        "https://ddns.example.com/update?token=#access_secret#"
    );
    assert_eq!(stored_webhook.access_secret, "example-webhook-secret");

    let batch = format!(r#"{{"ids":["{id}","{webhook_id}","ddns-missing"]}}"#);
    let deleted = harness.app.handle(&admin_json_request(
        "/api/v1/admin/ddns/batch-delete",
        &cookie,
        &batch,
    ));
    assert_eq!(deleted.status, 200);
    assert_eq!(body_json(&deleted)["deleted"], 2);
    assert!(
        harness
            .store
            .list_ddns_profiles()
            .expect("list profiles")
            .is_empty()
    );
}

#[test]
fn admin_agent_metadata_binds_ddns_profiles_and_deletion_cleans_bindings() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    save_example_report(&harness.store, "example-agent");

    let mut ids = Vec::new();
    for name in ["Example First", "Example Second"] {
        let body = format!(
            r#"{{"name":"{name}","provider":"cloudflare","access_secret":"example-token","domains":["home.example.com"]}}"#
        );
        let response =
            harness
                .app
                .handle(&admin_json_request("/api/v1/admin/ddns", &cookie, &body));
        assert_eq!(response.status, 200);
        ids.push(
            body_json(&response)["profile"]["id"]
                .as_str()
                .expect("profile id")
                .to_owned(),
        );
    }
    let first = ids[0].clone();
    let second = ids[1].clone();
    let metadata_body =
        format!(r#"{{"enable_ddns":true,"ddns_profiles":["{second}","{first}","{second}"]}}"#);
    let metadata = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent/metadata",
        &cookie,
        &metadata_body,
    ));
    assert_eq!(metadata.status, 200);
    let metadata_json = body_json(&metadata);
    assert_eq!(metadata_json["metadata"]["enable_ddns"], true);
    assert_eq!(
        metadata_json["metadata"]["ddns_profiles"],
        Value::from(vec![second.as_str(), first.as_str()])
    );

    let agents = harness
        .app
        .handle(&get_with_cookie("/api/v1/admin/agents", None, &cookie));
    assert_eq!(agents.status, 200);
    let agents_json = body_json(&agents);
    let agent = agents_json["agents"]
        .as_array()
        .expect("agents array")
        .iter()
        .find(|agent| agent["agent_id"] == "example-agent")
        .expect("example agent");
    assert_eq!(agent["enable_ddns"], true);
    assert_eq!(
        agent["ddns_profiles"],
        Value::from(vec![second.as_str(), first.as_str()])
    );

    let unknown_body = r#"{"ddns_profiles":["ddns-example-missing"]}"#;
    let unknown = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent/metadata",
        &cookie,
        unknown_body,
    ));
    assert_error(&unknown, 400, "bad_request");

    let delete_body = "{}";
    let deleted = harness.app.handle(&admin_json_request(
        &format!("/api/v1/admin/ddns/{second}/delete"),
        &cookie,
        delete_body,
    ));
    assert_eq!(deleted.status, 200);
    let metadata = harness
        .store
        .list_agent_metadata()
        .expect("list metadata")
        .into_iter()
        .find(|(agent_id, _)| agent_id == "example-agent")
        .map(|(_, metadata)| metadata)
        .expect("example metadata");
    assert!(metadata.enable_ddns);
    assert_eq!(metadata.ddns_profiles, vec![first]);

    let clear = harness.app.handle(&admin_json_request(
        "/api/v1/admin/agents/example-agent/metadata",
        &cookie,
        r#"{"enable_ddns":false,"ddns_profiles":[]}"#,
    ));
    assert_eq!(clear.status, 200);
    let clear_json = body_json(&clear);
    assert_eq!(clear_json["metadata"]["enable_ddns"], false);
    assert_eq!(
        clear_json["metadata"]["ddns_profiles"],
        Value::from(Vec::<String>::new())
    );
}

#[test]
fn admin_ddns_endpoints_require_session_and_reject_wrong_methods() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    for request in [
        request("GET", "/api/v1/admin/ddns", None, &[], b"", false),
        request("POST", "/api/v1/admin/ddns", None, &[], b"{}", false),
        request(
            "POST",
            "/api/v1/admin/ddns/batch-delete",
            None,
            &[],
            b"{\"ids\":[]}",
            false,
        ),
        request(
            "POST",
            "/api/v1/admin/ddns/example/delete",
            None,
            &[],
            b"{}",
            false,
        ),
    ] {
        assert_error(&harness.app.handle(&request), 401, "unauthorized");
    }
    let providers = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/ddns/providers",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(providers.status, 200);
    let wrong_provider_method = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/ddns/providers",
        None,
        &[("cookie", cookie.as_str())],
        b"{}",
        false,
    ));
    assert_error(&wrong_provider_method, 405, "method_not_allowed");
    let wrong_batch_method = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/ddns/batch-delete",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_error(&wrong_batch_method, 405, "method_not_allowed");
}

#[test]
fn admin_notification_crud_endpoints_work() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);

    let created_ch = harness.app.handle(&admin_json_request(
            "/api/v1/admin/notifications/channels",
            &cookie,
            "{\"id\":\"ch-1\",\"name\":\"Example Bark\",\"kind\":\"bark\",\"config\":{\"url\":\"https://example.com\",\"device_key\":\"example-key\"}}",
        ));
    assert_eq!(created_ch.status, 200);

    let list_ch = harness.app.handle(&request(
        "GET",
        "/api/v1/admin/notifications/channels",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(list_ch.status, 200);
    assert_eq!(
        body_json(&list_ch)
            .get("channels")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    let created_grp = harness.app.handle(&admin_json_request(
        "/api/v1/admin/notifications/groups",
        &cookie,
        "{\"id\":\"grp-1\",\"name\":\"Example Ops\",\"channel_ids\":[\"ch-1\"]}",
    ));
    assert_eq!(created_grp.status, 200);

    let created_rule = harness.app.handle(&admin_json_request(
            "/api/v1/admin/notifications/rules",
            &cookie,
            "{\"id\":\"rule-1\",\"name\":\"Offline\",\"rule_type\":\"agent_offline\",\"notification_group_id\":\"grp-1\"}",
        ));
    assert_eq!(created_rule.status, 200);

    let del_rule = harness.app.handle(&request(
        "DELETE",
        "/api/v1/admin/notifications/rules/rule-1",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(del_rule.status, 200);

    let del_grp = harness.app.handle(&request(
        "DELETE",
        "/api/v1/admin/notifications/groups/grp-1",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(del_grp.status, 200);

    let del_ch = harness.app.handle(&request(
        "DELETE",
        "/api/v1/admin/notifications/channels/ch-1",
        None,
        &[("cookie", cookie.as_str())],
        b"",
        false,
    ));
    assert_eq!(del_ch.status, 200);
}

#[test]
fn mfa_totp_setup_policy_and_login_enforcement() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let methods = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/methods",
        None,
        &[],
        b"",
        false,
    ));
    assert_eq!(methods.status, 200);
    let methods_json: Value = serde_json::from_slice(&methods.body).unwrap();
    assert_eq!(methods_json["require_password"], Value::Bool(true));
    assert_eq!(methods_json["require_totp"], Value::Bool(false));
    assert_eq!(methods_json["totp_enabled"], Value::Bool(false));

    let login_res = login(&harness.app, ADMIN_PASSWORD, false);
    assert_eq!(login_res.status, 200);
    let cookie = cookie_pair(&login_res);

    let setup_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/totp/setup",
        &cookie,
        "{}",
    ));
    assert_eq!(setup_res.status, 200);
    let setup_json: Value = serde_json::from_slice(&setup_res.body).unwrap();
    let secret = setup_json["secret"].as_str().unwrap().to_owned();
    let secret_bytes = crate::mfa::base32_decode(&secret).unwrap();
    let step = (START_MS / 1000) / 30;
    let code = crate::mfa::compute_totp_at_step(&secret_bytes, step);

    let enable_body = serde_json::json!({ "code": code }).to_string();
    let enable_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/totp/enable",
        &cookie,
        &enable_body,
    ));
    assert_eq!(enable_res.status, 200);

    let policy_body = serde_json::json!({
        "require_password": true,
        "require_totp": true,
        "require_passkey": false
    })
    .to_string();
    let policy_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/policy",
        &cookie,
        &policy_body,
    ));
    assert_eq!(policy_res.status, 200);

    // 缺少 TOTP 验证码时登录被拒绝
    // Login without TOTP code is rejected
    let missing_totp = login(&harness.app, ADMIN_PASSWORD, false);
    assert_eq!(missing_totp.status, 401);

    // 提供有效 TOTP 验证码时登录成功
    // Login with valid TOTP code succeeds
    let full_login_body = serde_json::to_vec(&serde_json::json!({
        "username": ADMIN_USERNAME,
        "password": ADMIN_PASSWORD,
        "totp_code": code
    }))
    .unwrap();
    let full_login = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login",
        None,
        &[("content-type", "application/json")],
        &full_login_body,
        false,
    ));
    assert_eq!(full_login.status, 200);

    // 禁用 TOTP 后策略自动回退为仅口令
    // Disabling TOTP resets policy back to password-only
    let disable_body = serde_json::json!({ "password": ADMIN_PASSWORD }).to_string();
    let disable_res = harness.app.handle(&admin_json_request(
        "/api/v1/admin/security/totp/disable",
        &cookie,
        &disable_body,
    ));
    assert_eq!(disable_res.status, 200);

    let methods_after = harness.app.handle(&request(
        "GET",
        "/api/v1/auth/methods",
        None,
        &[],
        b"",
        false,
    ));
    let methods_after_json: Value = serde_json::from_slice(&methods_after.body).unwrap();
    assert_eq!(methods_after_json["totp_enabled"], Value::Bool(false));
    assert_eq!(methods_after_json["require_totp"], Value::Bool(false));
    assert_eq!(methods_after_json["require_password"], Value::Bool(true));
}

#[test]
fn staged_login_enforces_ordered_factors_and_token_binding() {
    let harness = harness(Some(ADMIN_PASSWORD));
    crate::mfa::save_auth_policy(
        harness.store.as_ref(),
        crate::mfa::AuthPolicy {
            require_password: true,
            require_totp: true,
            require_passkey: true,
        },
        START_MS,
    )
    .expect("store the all-factor auth policy");

    let password_body = serde_json::json!({
        "username": ADMIN_USERNAME,
        "password": ADMIN_PASSWORD,
    })
    .to_string();
    let password_step = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/password",
        None,
        &[("content-type", "application/json")],
        password_body.as_bytes(),
        false,
    ));
    assert_eq!(password_step.status, 200);
    assert!(response_header(&password_step, "Set-Cookie").is_none());
    let password_json = body_json(&password_step);
    assert_eq!(password_json["next"], Value::String("passkey".to_owned()));
    let token = password_json["login_token"]
        .as_str()
        .expect("the password step should return a login token")
        .to_owned();

    // 账密之后直接提交 TOTP 会被拒绝，必须先完成通行密钥
    // Submitting TOTP right after the password step is rejected until Passkey is verified
    let totp_before_passkey = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/totp",
        None,
        &[("content-type", "application/json")],
        serde_json::json!({"login_token": token, "totp_code": "000000"})
            .to_string()
            .as_bytes(),
        false,
    ));
    assert_error(&totp_before_passkey, 401, "invalid_login_token");

    // 缺少通行密钥断言时不会进入下一阶段
    // A Passkey step without an assertion does not advance to the next factor
    let missing_assertion = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/passkey",
        None,
        &[("content-type", "application/json")],
        serde_json::json!({"login_token": token})
            .to_string()
            .as_bytes(),
        false,
    ));
    assert_error(&missing_assertion, 401, "passkey_required");

    // 未完成账密阶段时不接受空令牌的通行密钥请求
    // A Passkey request without a token is rejected before the password stage completes
    let missing_token = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/login/passkey",
        None,
        &[("content-type", "application/json")],
        b"{}",
        false,
    ));
    assert_error(&missing_token, 401, "invalid_login_token");
}

#[test]
fn staged_totp_login_preserves_the_password_step_and_clears_the_token() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let secret = "JBSWY3DPEHPK3PXP".to_owned();
    let mut settings = std::collections::BTreeMap::new();
    settings.insert(
        crate::mfa::TOTP_SECRET_SETTING_KEY.to_owned(),
        secret.clone(),
    );
    settings.insert(
        crate::mfa::TOTP_ENABLED_SETTING_KEY.to_owned(),
        "true".to_owned(),
    );
    harness
        .store
        .set_settings(&settings, START_MS)
        .expect("store the TOTP secret");
    crate::mfa::save_auth_policy(
        harness.store.as_ref(),
        crate::mfa::AuthPolicy {
            require_password: true,
            require_totp: true,
            require_passkey: false,
        },
        START_MS,
    )
    .expect("store the password and TOTP policy");
    let secret_bytes = crate::mfa::base32_decode(&secret).expect("decode the TOTP secret");
    let step = (START_MS / 1000) / 30;
    let code = crate::mfa::compute_totp_at_step(&secret_bytes, step);
    let valid_codes = [step.saturating_sub(1), step, step + 1]
        .into_iter()
        .map(|candidate| crate::mfa::compute_totp_at_step(&secret_bytes, candidate))
        .collect::<Vec<_>>();
    let wrong_code = (0..1_000_000u32)
        .map(|value| format!("{value:06}"))
        .find(|candidate| !valid_codes.contains(candidate))
        .expect("find a code outside the accepted TOTP window");

    let post_auth = |path: &str, body: &str| {
        harness.app.handle(&request(
            "POST",
            path,
            None,
            &[("content-type", "application/json")],
            body.as_bytes(),
            false,
        ))
    };
    let password_body = serde_json::json!({
        "username": ADMIN_USERNAME,
        "password": ADMIN_PASSWORD,
    })
    .to_string();
    let password_step = post_auth("/api/v1/auth/login/password", &password_body);
    assert_eq!(password_step.status, 200);
    assert!(response_header(&password_step, "Set-Cookie").is_none());
    let password_json = body_json(&password_step);
    assert_eq!(password_json["next"], Value::String("totp".to_owned()));
    let token = password_json["login_token"]
        .as_str()
        .expect("the password step should return a login token")
        .to_owned();

    let no_token = post_auth(
        "/api/v1/auth/login/totp",
        &serde_json::json!({"totp_code": code}).to_string(),
    );
    assert_error(&no_token, 401, "invalid_login_token");

    let wrong_totp = post_auth(
        "/api/v1/auth/login/totp",
        &serde_json::json!({"login_token": token, "totp_code": wrong_code}).to_string(),
    );
    assert_error(&wrong_totp, 401, "invalid_totp");
    assert!(response_header(&wrong_totp, "Set-Cookie").is_none());

    let success_body = serde_json::json!({"login_token": token, "totp_code": code}).to_string();
    let success = post_auth("/api/v1/auth/login/totp", &success_body);
    assert_eq!(success.status, 200);
    let success_json = body_json(&success);
    assert_eq!(
        success_json["expires_in_seconds"],
        Value::from(SESSION_TTL_SECONDS)
    );
    let cookie = cookie_pair(&success);
    let session = harness
        .app
        .handle(&get_with_cookie("/api/v1/auth/session", None, &cookie));
    assert_eq!(body_json(&session)["authenticated"], Value::Bool(true));

    let replay = post_auth("/api/v1/auth/login/totp", &success_body);
    assert_error(&replay, 401, "invalid_login_token");
}

#[test]
fn passkey_start_endpoints_return_webauthn_options_and_use_forwarded_host() {
    let harness = harness(Some(ADMIN_PASSWORD));
    let cookie = login_cookie(&harness.app, ADMIN_PASSWORD, false);
    crate::mfa::save_passkeys(
        harness.store.as_ref(),
        &[crate::mfa::StoredPasskey {
            id: "pk-example".to_owned(),
            name: "Example Key".to_owned(),
            credential_id_b64: "example-credential-id".to_owned(),
            public_key_b64: "example-public-key".to_owned(),
            sign_count: 0,
            created_at_ms: START_MS,
            last_used_at_ms: None,
        }],
        START_MS,
    )
    .expect("store the example passkey");

    let register = harness.app.handle(&request(
        "POST",
        "/api/v1/admin/security/passkey/register/start",
        None,
        &[
            ("content-type", "application/json"),
            ("cookie", cookie.as_str()),
            ("host", "lanx.example.com"),
            ("x-forwarded-host", "lanx.example.com:8443"),
        ],
        br#"{"name":"Example Key"}"#,
        false,
    ));
    assert_eq!(register.status, 200);
    let register_json = body_json(&register);
    assert_eq!(register_json["rp"]["id"], "lanx.example.com");
    assert_eq!(register_json["user"]["displayName"], ADMIN_USERNAME);
    assert_eq!(
        register_json["pubKeyCredParams"],
        serde_json::json!([{"type": "public-key", "alg": -7}])
    );
    assert_eq!(
        register_json["excludeCredentials"],
        serde_json::json!([{"id": "example-credential-id", "type": "public-key"}])
    );
    assert!(register_json["authenticatorSelection"].is_object());
    assert_eq!(register_json["attestation"], "none");
    assert!(register_json["challenge"].as_str().is_some());

    let login_start = harness.app.handle(&request(
        "POST",
        "/api/v1/auth/passkey/start",
        None,
        &[
            ("content-type", "application/json"),
            ("host", "lanx.example.com"),
        ],
        b"{}",
        false,
    ));
    assert_eq!(login_start.status, 200);
    let login_json = body_json(&login_start);
    assert_eq!(login_json["rpId"], "lanx.example.com");
    assert_eq!(
        login_json["allowCredentials"],
        serde_json::json!([{"id": "example-credential-id", "type": "public-key"}])
    );
    assert!(login_json["challenge"].as_str().is_some());
}
