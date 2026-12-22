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

    fn record_server_shutdown(&self, _ts_ms: u64) -> lanx_db::Result<()> {
        Ok(())
    }

    fn record_server_startup(&self, _ts_ms: u64) -> lanx_db::Result<()> {
        Ok(())
    }

    fn list_server_downtime_periods(
        &self,
        _from_ms: u64,
        _to_ms: u64,
    ) -> lanx_db::Result<Vec<(u64, u64)>> {
        Ok(Vec::new())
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

mod admin_agents;
mod admin_settings;
mod ddns_notifications_mfa;
mod public_and_traffic;

use admin_agents::{admin_json_request, save_example_report};
