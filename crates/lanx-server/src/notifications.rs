//! 通知渠道投递与告警规则评估引擎
//!
//! Notification channel delivery and alert rule evaluation engine

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lanx_db::{
    AgentMetadata, AgentSummary, AlertRule, AlertState, NotificationChannel, NotificationGroup,
    ServiceTarget, Store,
};
use lanx_proto::AgentReport;
use serde::{Deserialize, Serialize};

const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HTTP_RESPONSE_BYTES: usize = 64 * 1024;
const EVALUATOR_INTERVAL_SECS: u64 = 20;

/// 通知投递负载
/// Notification delivery payload
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotificationPayload {
    pub title: String,
    pub body: String,
    pub rule_name: String,
    pub target: String,
    pub event: String,
    pub value: String,
    pub timestamp: u64,
}

/// 通知投递结果
/// Notification delivery result
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeliveryResult {
    pub ok: bool,
    pub status: Option<u16>,
    pub message: String,
}

/// Bark 渠道配置
/// Bark channel configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BarkConfig {
    pub url: String,
    pub device_key: String,
    #[serde(default)]
    pub sound: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub level: Option<String>,
}

/// Webhook 渠道配置
/// Webhook channel configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WebhookConfig {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub body_template: Option<String>,
}

/// 解析后的 HTTP(S) URL
/// Parsed HTTP(S) URL
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub is_tls: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

/// 校验并解析 HTTP 或 HTTPS URL
/// Validate and parse an HTTP or HTTPS URL
pub fn validate_http_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b' ' || b == b'\r' || b == b'\n')
    {
        return Err("invalid_url".to_owned());
    }
    let (is_tls, rest) = if let Some(rest) = trimmed.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        (false, rest)
    } else {
        return Err("unsupported_url_scheme".to_owned());
    };
    let (authority, path_and_query) = match rest.find(['/', '?']) {
        Some(idx) => {
            let (auth, tail) = rest.split_at(idx);
            let path = if tail.starts_with('?') {
                format!("/{tail}")
            } else {
                tail.to_owned()
            };
            (auth, path)
        }
        None => (rest, "/".to_owned()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("invalid_url_authority".to_owned());
    }
    let (host, port) = if let Some(bracket_end) = authority
        .strip_prefix('[')
        .and_then(|s| s.find(']').map(|end| (&s[..end], &s[end + 1..])))
    {
        let (ipv6_host, port_part) = bracket_end;
        if ipv6_host.is_empty() {
            return Err("invalid_url_host".to_owned());
        }
        let port = parse_optional_port(port_part, is_tls)?;
        (ipv6_host.to_owned(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        if h.is_empty() {
            return Err("invalid_url_host".to_owned());
        }
        let port = p
            .parse::<u16>()
            .map_err(|_| "invalid_url_port".to_owned())?;
        (h.to_owned(), port)
    } else {
        (authority.to_owned(), if is_tls { 443 } else { 80 })
    };
    Ok(ParsedUrl {
        is_tls,
        host,
        port,
        path_and_query,
    })
}

fn parse_optional_port(port_part: &str, is_tls: bool) -> Result<u16, String> {
    if port_part.is_empty() {
        Ok(if is_tls { 443 } else { 80 })
    } else if let Some(p) = port_part.strip_prefix(':') {
        p.parse::<u16>().map_err(|_| "invalid_url_port".to_owned())
    } else {
        Err("invalid_url_port".to_owned())
    }
}

/// 校验渠道配置是否合法
/// Validate channel configuration JSON for a given kind
pub fn validate_channel_config(kind: &str, config_json: &str) -> Result<(), String> {
    match kind {
        "bark" => {
            let cfg: BarkConfig =
                serde_json::from_str(config_json).map_err(|_| "invalid_bark_config".to_owned())?;
            validate_http_url(&cfg.url)?;
            if cfg.device_key.trim().is_empty() {
                return Err("missing_device_key".to_owned());
            }
            Ok(())
        }
        "webhook" => {
            let cfg: WebhookConfig = serde_json::from_str(config_json)
                .map_err(|_| "invalid_webhook_config".to_owned())?;
            validate_http_url(&cfg.url)?;
            if let Some(method) = cfg.method.as_deref() {
                let upper = method.trim().to_ascii_uppercase();
                if !matches!(upper.as_str(), "POST" | "GET" | "PUT") {
                    return Err("unsupported_webhook_method".to_owned());
                }
            }
            Ok(())
        }
        _ => Err("unsupported_channel_kind".to_owned()),
    }
}

/// 构造 Bark 请求 URL 与 JSON 请求体
/// Build Bark request URL and JSON body
pub fn format_bark_request(
    cfg: &BarkConfig,
    payload: &NotificationPayload,
) -> Result<(String, String), String> {
    validate_http_url(&cfg.url)?;
    let trimmed_url = cfg.url.trim().trim_end_matches('/');
    let target_url = if trimmed_url.ends_with("/push") {
        trimmed_url.to_owned()
    } else {
        format!("{trimmed_url}/push")
    };
    let mut body = serde_json::Map::new();
    body.insert(
        "device_key".to_owned(),
        serde_json::Value::String(cfg.device_key.clone()),
    );
    body.insert(
        "title".to_owned(),
        serde_json::Value::String(payload.title.clone()),
    );
    body.insert(
        "body".to_owned(),
        serde_json::Value::String(payload.body.clone()),
    );
    if let Some(sound) = cfg.sound.as_ref().filter(|s| !s.trim().is_empty()) {
        body.insert("sound".to_owned(), serde_json::Value::String(sound.clone()));
    }
    if let Some(group) = cfg.group.as_ref().filter(|s| !s.trim().is_empty()) {
        body.insert("group".to_owned(), serde_json::Value::String(group.clone()));
    }
    if let Some(icon) = cfg.icon.as_ref().filter(|s| !s.trim().is_empty()) {
        body.insert("icon".to_owned(), serde_json::Value::String(icon.clone()));
    }
    if let Some(level) = cfg.level.as_ref().filter(|s| !s.trim().is_empty()) {
        body.insert("level".to_owned(), serde_json::Value::String(level.clone()));
    }
    Ok((target_url, serde_json::Value::Object(body).to_string()))
}

/// 渲染 Webhook 模板字符串
/// Render a Webhook body template with payload placeholders
pub fn render_webhook_template(template: &str, payload: &NotificationPayload) -> String {
    template
        .replace("{{title}}", &payload.title)
        .replace("{{body}}", &payload.body)
        .replace("{{rule_name}}", &payload.rule_name)
        .replace("{{target}}", &payload.target)
        .replace("{{event}}", &payload.event)
        .replace("{{value}}", &payload.value)
        .replace("{{timestamp}}", &payload.timestamp.to_string())
}

/// 构造 Webhook 请求参数
/// Build Webhook request method, headers, and optional body
#[allow(clippy::type_complexity)]
pub fn format_webhook_request(
    cfg: &WebhookConfig,
    payload: &NotificationPayload,
) -> Result<(String, BTreeMap<String, String>, Option<String>), String> {
    validate_http_url(&cfg.url)?;
    let method = cfg
        .method
        .as_deref()
        .unwrap_or("POST")
        .trim()
        .to_ascii_uppercase();
    if !matches!(method.as_str(), "POST" | "GET" | "PUT") {
        return Err("unsupported_webhook_method".to_owned());
    }
    let headers = cfg.headers.clone().unwrap_or_default();
    let body = if method == "GET" {
        None
    } else if let Some(tpl) = cfg.body_template.as_ref().filter(|s| !s.trim().is_empty()) {
        Some(render_webhook_template(tpl, payload))
    } else {
        Some(serde_json::to_string(payload).map_err(|_| "serialize_failed".to_owned())?)
    };
    Ok((method, headers, body))
}

/// 向单个通知渠道发送测试消息
/// Send a test notification to a single channel
pub fn test_channel(channel: &NotificationChannel) -> DeliveryResult {
    let payload = NotificationPayload {
        title: "Lanx Test Notification".to_owned(),
        body: format!("Test notification from channel {}", channel.name),
        rule_name: "test".to_owned(),
        target: "server".to_owned(),
        event: "test".to_owned(),
        value: "ok".to_owned(),
        timestamp: current_unix_ms(),
    };
    send_channel_notification(channel, &payload)
}

/// 向单个通知渠道投递通知
/// Deliver a notification to a single channel
pub fn send_channel_notification(
    channel: &NotificationChannel,
    payload: &NotificationPayload,
) -> DeliveryResult {
    match channel.kind.as_str() {
        "bark" => {
            let cfg: BarkConfig = match serde_json::from_str(&channel.config_json) {
                Ok(cfg) => cfg,
                Err(_) => {
                    return DeliveryResult {
                        ok: false,
                        status: None,
                        message: "invalid_bark_config".to_owned(),
                    };
                }
            };
            let (url, body) = match format_bark_request(&cfg, payload) {
                Ok(pair) => pair,
                Err(err) => {
                    return DeliveryResult {
                        ok: false,
                        status: None,
                        message: err,
                    };
                }
            };
            let mut headers = BTreeMap::new();
            headers.insert("Content-Type".to_owned(), "application/json".to_owned());
            send_http_request(&url, "POST", &headers, Some(&body))
        }
        "webhook" => {
            let cfg: WebhookConfig = match serde_json::from_str(&channel.config_json) {
                Ok(cfg) => cfg,
                Err(_) => {
                    return DeliveryResult {
                        ok: false,
                        status: None,
                        message: "invalid_webhook_config".to_owned(),
                    };
                }
            };
            let (method, mut headers, body) = match format_webhook_request(&cfg, payload) {
                Ok(tuple) => tuple,
                Err(err) => {
                    return DeliveryResult {
                        ok: false,
                        status: None,
                        message: err,
                    };
                }
            };
            if body.is_some()
                && !headers
                    .keys()
                    .any(|k| k.eq_ignore_ascii_case("content-type"))
            {
                headers.insert("Content-Type".to_owned(), "application/json".to_owned());
            }
            send_http_request(&cfg.url, &method, &headers, body.as_deref())
        }
        _ => DeliveryResult {
            ok: false,
            status: None,
            message: "unsupported_channel_kind".to_owned(),
        },
    }
}

fn send_http_request(
    url: &str,
    method: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&str>,
) -> DeliveryResult {
    match send_http_request_raw(url, method, headers, body.map(str::as_bytes)) {
        Ok(response) if (200..300).contains(&response.status) => DeliveryResult {
            ok: true,
            status: Some(response.status),
            message: "ok".to_owned(),
        },
        Ok(response) => DeliveryResult {
            ok: false,
            status: Some(response.status),
            message: format!("http_status_{}", response.status),
        },
        Err(err) => DeliveryResult {
            ok: false,
            status: None,
            message: err,
        },
    }
}

/// 出站 HTTP 响应的状态码与正文
/// Status code and body of one outbound HTTP response
pub(crate) struct HttpResponseData {
    /// HTTP 状态码
    /// HTTP status code
    pub(crate) status: u16,
    /// 响应正文，最多读取固定上限
    /// Response body, read up to the fixed limit
    pub(crate) body: Vec<u8>,
}

/// 发送一次出站 HTTP 请求，超时、响应上限与 URL 校验策略与通知投递一致
/// Send one outbound HTTP request using the same timeout, response limit and URL validation policy as notification delivery
pub(crate) fn send_http_request_raw(
    url: &str,
    method: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&[u8]>,
) -> Result<HttpResponseData, String> {
    let parsed = validate_http_url(url)?;
    let mut request = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: lanx-server/0.1\r\n",
        method,
        parsed.path_and_query,
        format_host_header(&parsed.host, parsed.port, parsed.is_tls),
    );
    for (k, v) in headers {
        if k.contains(['\r', '\n']) || v.contains(['\r', '\n']) {
            continue;
        }
        // 这些请求头由底层连接统一写入，忽略用户模板中的同名项以避免重复与请求走私
        // These headers are written by the transport; ignore same-name template entries to avoid duplicates and request smuggling
        if ["host", "connection", "content-length", "transfer-encoding"]
            .iter()
            .any(|name| k.eq_ignore_ascii_case(name))
        {
            continue;
        }
        request.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(body_bytes) = body {
        request.push_str(&format!("Content-Length: {}\r\n\r\n", body_bytes.len()));
    } else {
        request.push_str("\r\n");
    }
    let mut request_bytes = request.into_bytes();
    if let Some(body_bytes) = body {
        request_bytes.extend_from_slice(body_bytes);
    }

    let addr_str = format!("{}:{}", parsed.host, parsed.port);
    let mut addrs = addr_str
        .to_socket_addrs()
        .map_err(|_| "dns_resolution_failed".to_owned())?;
    let addr = addrs.next().ok_or("dns_resolution_empty")?;
    let stream = TcpStream::connect_timeout(&addr, HTTP_TIMEOUT)
        .map_err(|err| format!("connect_failed: {err}"))?;
    let _ = stream.set_read_timeout(Some(HTTP_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HTTP_TIMEOUT));

    let response_bytes = if parsed.is_tls {
        send_over_tls(stream, &parsed.host, &request_bytes)?
    } else {
        send_over_plain(stream, &request_bytes)?
    };

    let status = parse_http_status(&response_bytes).ok_or("invalid_http_response")?;
    let body = extract_http_body(&response_bytes)?;
    Ok(HttpResponseData { status, body })
}

/// 从原始 HTTP 响应中提取正文，支持 Content-Length 与 chunked 传输编码
/// Extract the body from a raw HTTP response, supporting Content-Length and chunked transfer encoding
fn extract_http_body(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let Some(header_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err("invalid_http_response".to_owned());
    };
    let header_text = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| "invalid_http_response".to_owned())?;
    let chunked = header_text.lines().any(|line| {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        name.trim().eq_ignore_ascii_case("transfer-encoding")
            && value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("chunked"))
    });
    let body = &bytes[header_end + 4..];
    if !chunked {
        return Ok(body.to_vec());
    }
    let mut output = Vec::new();
    let mut remaining = body;
    loop {
        let Some(line_end) = remaining.windows(2).position(|window| window == b"\r\n") else {
            return Err("invalid_http_response".to_owned());
        };
        let line = std::str::from_utf8(&remaining[..line_end])
            .map_err(|_| "invalid_http_response".to_owned())?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size =
            usize::from_str_radix(size_text, 16).map_err(|_| "invalid_http_response".to_owned())?;
        remaining = &remaining[line_end + 2..];
        if size == 0 {
            break;
        }
        if remaining.len() < size + 2 || !remaining[size..].starts_with(b"\r\n") {
            return Err("invalid_http_response".to_owned());
        }
        output.extend_from_slice(&remaining[..size]);
        remaining = &remaining[size + 2..];
    }
    Ok(output)
}

fn format_host_header(host: &str, port: u16, is_tls: bool) -> String {
    let default_port = if is_tls { 443 } else { 80 };
    let formatted_host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    if port == default_port {
        formatted_host
    } else {
        format!("{formatted_host}:{port}")
    }
}

fn send_over_plain(mut stream: TcpStream, req: &[u8]) -> Result<Vec<u8>, String> {
    stream
        .write_all(req)
        .map_err(|e| format!("write_failed: {e}"))?;
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    while buf.len() < MAX_HTTP_RESPONSE_BYTES {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut
                    || ((e.kind() == std::io::ErrorKind::UnexpectedEof
                        || e.kind() == std::io::ErrorKind::ConnectionReset)
                        && !buf.is_empty()) =>
            {
                break;
            }
            Err(e) => return Err(format!("read_failed: {e}")),
        }
    }
    Ok(buf)
}

#[cfg(feature = "tls")]
fn send_over_tls(mut stream: TcpStream, host: &str, req: &[u8]) -> Result<Vec<u8>, String> {
    use std::sync::OnceLock;
    static CONFIG: OnceLock<Result<Arc<rustls::ClientConfig>, String>> = OnceLock::new();
    let config = CONFIG
        .get_or_init(|| {
            let mut root_store = rustls::RootCertStore::empty();
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("tls_init_failed: {e}"))
            .map(|builder| {
                Arc::new(
                    builder
                        .with_root_certificates(root_store)
                        .with_no_client_auth(),
                )
            })
        })
        .clone()?;
    let server_name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| "invalid_tls_server_name".to_owned())?;
    let mut conn = rustls::ClientConnection::new(config, server_name)
        .map_err(|e| format!("tls_init_failed: {e}"))?;
    let mut tls = rustls::Stream::new(&mut conn, &mut stream);
    tls.write_all(req)
        .map_err(|e| format!("tls_write_failed: {e}"))?;
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 4096];
    while buf.len() < MAX_HTTP_RESPONSE_BYTES {
        match tls.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut
                    || ((e.kind() == std::io::ErrorKind::UnexpectedEof
                        || e.kind() == std::io::ErrorKind::ConnectionReset)
                        && !buf.is_empty()) =>
            {
                break;
            }
            Err(e) => return Err(format!("tls_read_failed: {e}")),
        }
    }
    Ok(buf)
}

#[cfg(not(feature = "tls"))]
fn send_over_tls(_stream: TcpStream, _host: &str, _req: &[u8]) -> Result<Vec<u8>, String> {
    Err("tls_feature_disabled".to_owned())
}

fn parse_http_status(bytes: &[u8]) -> Option<u16> {
    let line_end = bytes.iter().position(|&b| b == b'\n')?;
    let line = std::str::from_utf8(&bytes[..line_end]).ok()?.trim();
    let mut parts = line.split_whitespace();
    let _version = parts.next()?;
    let code = parts.next()?;
    code.parse::<u16>().ok()
}

/// 后台告警评估租约名称与有效期
/// Lease name and TTL for the background alert evaluator
const ALERT_LEASE_NAME: &str = "alert_evaluator";
const ALERT_LEASE_TTL_MS: u64 = 30_000;

/// 生成当前进程唯一的后台租约持有者标识（加入随机后缀，避免 K8s 容器内 PID 均为 1 时冲突）
/// Build a unique worker lease owner ID with a random suffix to avoid PID 1 collisions in containers
pub fn lease_owner_id() -> Result<String, &'static str> {
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(|_| "system random generator unavailable")?;
    let hex: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("pid-{}-{hex}", std::process::id()))
}

/// 在执行耗时后台任务期间按 `ttl_ms / 3` 周期续租，避免任务超时后多副本并发抢占
/// Renew a worker lease every `ttl_ms / 3` while a potentially slow tick runs to avoid overlapping replicas
pub(crate) fn run_with_lease_renewal<F: FnOnce()>(
    store: Arc<dyn Store>,
    lease_name: &'static str,
    owner_id: &str,
    ttl_ms: u64,
    now_fn: fn() -> u64,
    work: F,
) {
    struct HeartbeatGuard {
        stop: Option<std::sync::mpsc::Sender<()>>,
        handle: Option<JoinHandle<()>>,
    }
    impl Drop for HeartbeatGuard {
        fn drop(&mut self) {
            drop(self.stop.take());
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let owner = owner_id.to_owned();
    let renew_every = Duration::from_millis((ttl_ms / 3).max(50));
    let handle = thread::spawn(move || {
        while matches!(
            stop_rx.recv_timeout(renew_every),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            if matches!(
                store.try_acquire_lease(lease_name, &owner, now_fn(), ttl_ms),
                Ok(false)
            ) {
                break;
            }
        }
    });
    let _guard = HeartbeatGuard {
        stop: Some(stop_tx),
        handle: Some(handle),
    };
    work();
}

/// 启动后台告警规则评估线程（通过 `worker_leases` 租约保证多副本下同一时刻只有一个 Leader 执行）
/// Spawn the background alert rule evaluation thread guarded by `worker_leases` so only one replica runs per tick
pub fn spawn_alert_evaluator(
    store: Arc<dyn Store>,
    offline_after_seconds: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let owner_id = match lease_owner_id() {
            Ok(id) => id,
            Err(error) => {
                eprintln!(
                    "lanx-server: alert evaluator disabled because lease owner id failed: {error}"
                );
                return;
            }
        };
        while !shutdown.load(Ordering::Relaxed) {
            let now_ms = current_unix_ms();
            if store
                .try_acquire_lease(ALERT_LEASE_NAME, &owner_id, now_ms, ALERT_LEASE_TTL_MS)
                .unwrap_or(false)
            {
                run_with_lease_renewal(
                    Arc::clone(&store),
                    ALERT_LEASE_NAME,
                    &owner_id,
                    ALERT_LEASE_TTL_MS,
                    current_unix_ms,
                    || {
                        evaluate_alert_rules(
                            store.as_ref(),
                            offline_after_seconds.load(Ordering::Relaxed),
                            now_ms,
                        );
                    },
                );
            }
            for _ in 0..EVALUATOR_INTERVAL_SECS {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
        let _ = store.release_lease(ALERT_LEASE_NAME, &owner_id);
    })
}

/// 评估全部已启用的告警规则并更新状态
/// Evaluate all enabled alert rules and persist state transitions
pub fn evaluate_alert_rules(store: &dyn Store, offline_after_seconds: u64, now_ms: u64) {
    let Ok(rules) = store.list_alert_rules() else {
        return;
    };
    if rules.is_empty() {
        return;
    }
    let groups: BTreeMap<String, NotificationGroup> = store
        .list_notification_groups()
        .unwrap_or_default()
        .into_iter()
        .map(|g| (g.id.clone(), g))
        .collect();
    let channels: BTreeMap<String, NotificationChannel> = store
        .list_notification_channels()
        .unwrap_or_default()
        .into_iter()
        .map(|c| (c.id.clone(), c))
        .collect();
    let agents = store.list_agents().unwrap_or_default();
    let metadata: BTreeMap<String, AgentMetadata> = store
        .list_agent_metadata()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let services = store.list_service_targets().unwrap_or_default();

    for rule in rules.into_iter().filter(|r| r.enabled) {
        let params: serde_json::Value =
            serde_json::from_str(&rule.params_json).unwrap_or(serde_json::Value::Null);
        match rule.rule_type.as_str() {
            "agent_offline" | "cpu_usage" | "memory_usage" | "disk_usage" | "load_average"
            | "agent_sla" | "egress_ip_change" => {
                for agent in &agents {
                    if !agent_matches_scope(&rule, agent, metadata.get(&agent.agent_id)) {
                        continue;
                    }
                    let target_key = format!("agent:{}", agent.agent_id);
                    let latest = store.latest_report(&agent.agent_id).ok().flatten();
                    let eval = evaluate_agent_rule(
                        store,
                        &rule,
                        &params,
                        agent,
                        latest.as_ref(),
                        offline_after_seconds,
                        now_ms,
                    );
                    if let Some(outcome) = eval {
                        apply_alert_outcome(
                            store,
                            &rule,
                            &target_key,
                            &agent.agent_id,
                            outcome,
                            now_ms,
                            &groups,
                            &channels,
                        );
                    }
                }
            }
            "service_down" | "service_sla" | "service_packet_loss" => {
                for service in &services {
                    if !service_matches_scope(&rule, service) {
                        continue;
                    }
                    let target_key = format!("service:{}", service.id);
                    let eval = evaluate_service_rule(store, &rule, &params, service, now_ms);
                    if let Some(outcome) = eval {
                        apply_alert_outcome(
                            store,
                            &rule,
                            &target_key,
                            &service.name,
                            outcome,
                            now_ms,
                            &groups,
                            &channels,
                        );
                    }
                }
            }
            "composite" => {
                let Some(conditions) = params.get("conditions").and_then(|v| v.as_array()) else {
                    continue;
                };
                if conditions.is_empty() {
                    continue;
                }
                let use_or = params
                    .get("logic")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("or"));
                let has_agent_cond = conditions.iter().any(|c| {
                    c.get("type")
                        .and_then(|v| v.as_str())
                        .is_some_and(is_agent_rule_type)
                });
                let has_service_cond = conditions.iter().any(|c| {
                    c.get("type")
                        .and_then(|v| v.as_str())
                        .is_some_and(is_service_rule_type)
                });

                if has_agent_cond {
                    for agent in &agents {
                        if !agent_matches_scope(&rule, agent, metadata.get(&agent.agent_id)) {
                            continue;
                        }
                        let target_key = format!("agent:{}", agent.agent_id);
                        let latest = store.latest_report(&agent.agent_id).ok().flatten();
                        let outcomes: Vec<Option<EvalOutcome>> = conditions
                            .iter()
                            .filter_map(|cond| {
                                let cond_type = cond.get("type").and_then(|v| v.as_str())?;
                                if !is_agent_rule_type(cond_type) {
                                    return None;
                                }
                                Some(evaluate_agent_condition(
                                    store,
                                    &rule.id,
                                    cond_type,
                                    cond,
                                    agent,
                                    latest.as_ref(),
                                    offline_after_seconds,
                                    now_ms,
                                ))
                            })
                            .collect();
                        if let Some(outcome) = combine_composite_outcomes(&outcomes, use_or) {
                            apply_alert_outcome(
                                store,
                                &rule,
                                &target_key,
                                &agent.agent_id,
                                outcome,
                                now_ms,
                                &groups,
                                &channels,
                            );
                        }
                    }
                }

                if has_service_cond {
                    for service in &services {
                        if !service_matches_scope(&rule, service) {
                            continue;
                        }
                        let target_key = format!("service:{}", service.id);
                        let outcomes: Vec<Option<EvalOutcome>> = conditions
                            .iter()
                            .filter_map(|cond| {
                                let cond_type = cond.get("type").and_then(|v| v.as_str())?;
                                if !is_service_rule_type(cond_type) {
                                    return None;
                                }
                                Some(evaluate_service_condition(
                                    store, cond_type, cond, service, now_ms,
                                ))
                            })
                            .collect();
                        if let Some(outcome) = combine_composite_outcomes(&outcomes, use_or) {
                            apply_alert_outcome(
                                store,
                                &rule,
                                &target_key,
                                &service.name,
                                outcome,
                                now_ms,
                                &groups,
                                &channels,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

struct EvalOutcome {
    triggered: bool,
    value_label: String,
    state_value_json: Option<String>,
    edge_only: bool,
}

fn agent_matches_scope(
    rule: &AlertRule,
    agent: &AgentSummary,
    meta: Option<&AgentMetadata>,
) -> bool {
    if !rule.scope_agents.is_empty() && !rule.scope_agents.iter().any(|id| id == &agent.agent_id) {
        return false;
    }
    if !rule.scope_groups.is_empty() {
        let Some(group_name) = meta.and_then(|m| m.group_name.as_deref()) else {
            return false;
        };
        if !rule.scope_groups.iter().any(|g| g == group_name) {
            return false;
        }
    }
    true
}

fn service_matches_scope(rule: &AlertRule, service: &ServiceTarget) -> bool {
    if rule.scope_services.is_empty() {
        return true;
    }
    rule.scope_services.iter().any(|id| id == &service.id)
}

fn is_agent_rule_type(rule_type: &str) -> bool {
    matches!(
        rule_type,
        "agent_offline"
            | "cpu_usage"
            | "memory_usage"
            | "disk_usage"
            | "load_average"
            | "agent_sla"
            | "egress_ip_change"
    )
}

fn is_service_rule_type(rule_type: &str) -> bool {
    matches!(
        rule_type,
        "service_down" | "service_sla" | "service_packet_loss"
    )
}

fn combine_composite_outcomes(
    outcomes: &[Option<EvalOutcome>],
    use_or: bool,
) -> Option<EvalOutcome> {
    if outcomes.is_empty() {
        return None;
    }
    let evaluated: Vec<&EvalOutcome> = outcomes.iter().filter_map(|o| o.as_ref()).collect();
    if evaluated.is_empty() {
        return None;
    }
    let triggered = if use_or {
        evaluated.iter().any(|o| o.triggered)
    } else {
        outcomes.len() == evaluated.len() && evaluated.iter().all(|o| o.triggered)
    };
    let value_label = evaluated
        .iter()
        .map(|o| o.value_label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Some(EvalOutcome {
        triggered,
        value_label,
        state_value_json: None,
        edge_only: false,
    })
}

fn evaluate_agent_rule(
    store: &dyn Store,
    rule: &AlertRule,
    params: &serde_json::Value,
    agent: &AgentSummary,
    latest: Option<&AgentReport>,
    offline_after_seconds: u64,
    now_ms: u64,
) -> Option<EvalOutcome> {
    evaluate_agent_condition(
        store,
        &rule.id,
        &rule.rule_type,
        params,
        agent,
        latest,
        offline_after_seconds,
        now_ms,
    )
}

#[allow(clippy::too_many_arguments)]
fn evaluate_agent_condition(
    store: &dyn Store,
    rule_id: &str,
    rule_type: &str,
    params: &serde_json::Value,
    agent: &AgentSummary,
    latest: Option<&AgentReport>,
    offline_after_seconds: u64,
    now_ms: u64,
) -> Option<EvalOutcome> {
    match rule_type {
        "agent_offline" => {
            let offline_after_ms = offline_after_seconds.saturating_mul(1000);
            let is_offline = now_ms.saturating_sub(agent.last_seen_ms) > offline_after_ms;
            Some(EvalOutcome {
                triggered: is_offline,
                value_label: if is_offline {
                    "offline".to_owned()
                } else {
                    "online".to_owned()
                },
                state_value_json: None,
                edge_only: false,
            })
        }
        "cpu_usage" => {
            let report = latest?;
            let threshold = params.get("threshold")?.as_f64()?;
            let usage = report.metrics.cpu.usage_percent;
            Some(EvalOutcome {
                triggered: usage >= threshold,
                value_label: format!("{usage:.1}%"),
                state_value_json: None,
                edge_only: false,
            })
        }
        "memory_usage" => {
            let report = latest?;
            let threshold = params.get("threshold")?.as_f64()?;
            if report.metrics.memory.total_bytes == 0 {
                return None;
            }
            let pct = (report.metrics.memory.used_bytes as f64
                / report.metrics.memory.total_bytes as f64)
                * 100.0;
            Some(EvalOutcome {
                triggered: pct >= threshold,
                value_label: format!("{pct:.1}%"),
                state_value_json: None,
                edge_only: false,
            })
        }
        "disk_usage" => {
            let report = latest?;
            let threshold = params.get("threshold")?.as_f64()?;
            let max_pct = report
                .metrics
                .disks
                .iter()
                .filter(|d| d.total_bytes > 0)
                .map(|d| (d.used_bytes as f64 / d.total_bytes as f64) * 100.0)
                .fold(0.0_f64, f64::max);
            Some(EvalOutcome {
                triggered: max_pct >= threshold,
                value_label: format!("{max_pct:.1}%"),
                state_value_json: None,
                edge_only: false,
            })
        }
        "load_average" => {
            let report = latest?;
            let threshold = params.get("threshold")?.as_f64()?;
            let load = report.metrics.load.as_ref()?;
            let max_load = load.one.max(load.five).max(load.fifteen);
            Some(EvalOutcome {
                triggered: max_load >= threshold,
                value_label: format!("{max_load:.2}"),
                state_value_json: None,
                edge_only: false,
            })
        }
        "agent_sla" => {
            let threshold = params.get("threshold")?.as_f64()?;
            let window_days = params
                .get("window_days")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, 30);
            let window_ms = window_days.saturating_mul(86_400_000);
            let from_ms = now_ms.saturating_sub(window_ms);
            let online_window_ms = offline_after_seconds.saturating_mul(1000);
            let history = store
                .online_history(&agent.agent_id, from_ms, now_ms, now_ms, online_window_ms)
                .ok()?;
            let total_ms: u64 = history.daily.iter().map(|d| d.online_ms).sum();
            let sla = (total_ms as f64 / window_ms as f64) * 100.0;
            Some(EvalOutcome {
                triggered: sla < threshold,
                value_label: format!("{sla:.2}%"),
                state_value_json: None,
                edge_only: false,
            })
        }
        "egress_ip_change" => {
            let report = latest?;
            let family = params
                .get("ip_family")
                .and_then(|v| v.as_str())
                .unwrap_or("any");
            let current = match family {
                "ipv4" => serde_json::json!({ "ipv4": report.egress_ipv4 }),
                "ipv6" => serde_json::json!({ "ipv6": report.egress_ipv6 }),
                _ => serde_json::json!({
                    "ipv4": report.egress_ipv4,
                    "ipv6": report.egress_ipv6,
                }),
            };
            let current_json = current.to_string();
            let target_key = format!("agent:{}", agent.agent_id);
            let prev_json = store
                .alert_state(rule_id, &target_key)
                .ok()
                .flatten()
                .and_then(|s| s.last_value_json);
            let changed = match prev_json {
                Some(prev) => prev != current_json,
                None => false,
            };
            Some(EvalOutcome {
                triggered: changed,
                value_label: current_json.clone(),
                state_value_json: Some(current_json),
                edge_only: true,
            })
        }
        _ => None,
    }
}

fn evaluate_service_rule(
    store: &dyn Store,
    rule: &AlertRule,
    params: &serde_json::Value,
    service: &ServiceTarget,
    now_ms: u64,
) -> Option<EvalOutcome> {
    evaluate_service_condition(store, &rule.rule_type, params, service, now_ms)
}

fn evaluate_service_condition(
    store: &dyn Store,
    rule_type: &str,
    params: &serde_json::Value,
    service: &ServiceTarget,
    now_ms: u64,
) -> Option<EvalOutcome> {
    match rule_type {
        "service_down" => {
            let consecutive = params
                .get("consecutive_failures")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, 100) as usize;
            let mut probes: Vec<_> = store
                .service_results_since(0, 10_000)
                .ok()?
                .into_iter()
                .filter(|p| p.service_id == service.id)
                .collect();
            if probes.len() < consecutive {
                return None;
            }
            probes.sort_by_key(|p| std::cmp::Reverse(p.checked_ms));
            let all_failed = probes.iter().take(consecutive).all(|p| !p.ok);
            Some(EvalOutcome {
                triggered: all_failed,
                value_label: if all_failed {
                    format!("{consecutive} failed")
                } else {
                    "ok".to_owned()
                },
                state_value_json: None,
                edge_only: false,
            })
        }
        "service_sla" => {
            let threshold = params.get("threshold")?.as_f64()?;
            let window_hours = params
                .get("window_hours")
                .and_then(|v| v.as_u64())
                .unwrap_or(24)
                .max(1);
            let since_ms = now_ms.saturating_sub(window_hours.saturating_mul(3_600_000));
            let probes: Vec<_> = store
                .service_results_since(since_ms, 10_000)
                .ok()?
                .into_iter()
                .filter(|p| p.service_id == service.id)
                .collect();
            if probes.is_empty() {
                return None;
            }
            let ok_count = probes.iter().filter(|p| p.ok).count();
            let sla = (ok_count as f64 / probes.len() as f64) * 100.0;
            Some(EvalOutcome {
                triggered: sla < threshold,
                value_label: format!("{sla:.2}%"),
                state_value_json: None,
                edge_only: false,
            })
        }
        "service_packet_loss" => {
            let threshold = params.get("threshold")?.as_f64()?;
            let window_minutes = params
                .get("window_minutes")
                .and_then(|v| v.as_u64())
                .unwrap_or(10)
                .max(1);
            let since_ms = now_ms.saturating_sub(window_minutes.saturating_mul(60_000));
            let probes: Vec<_> = store
                .service_results_since(since_ms, 10_000)
                .ok()?
                .into_iter()
                .filter(|p| p.service_id == service.id)
                .collect();
            if probes.is_empty() {
                return None;
            }
            let fail_count = probes.iter().filter(|p| !p.ok).count();
            let loss = (fail_count as f64 / probes.len() as f64) * 100.0;
            Some(EvalOutcome {
                triggered: loss >= threshold,
                value_label: format!("{loss:.1}%"),
                state_value_json: None,
                edge_only: false,
            })
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_alert_outcome(
    store: &dyn Store,
    rule: &AlertRule,
    target_key: &str,
    target_label: &str,
    outcome: EvalOutcome,
    now_ms: u64,
    groups: &BTreeMap<String, NotificationGroup>,
    channels: &BTreeMap<String, NotificationChannel>,
) {
    let prev = store
        .alert_state(&rule.id, target_key)
        .ok()
        .flatten()
        .unwrap_or(AlertState {
            rule_id: rule.id.clone(),
            target_key: target_key.to_owned(),
            firing: false,
            last_triggered_at_ms: None,
            last_recovered_at_ms: None,
            last_value_json: None,
        });

    let cooldown_ms = u64::from(rule.cooldown_seconds).saturating_mul(1000);
    let mut next = prev.clone();
    if let Some(val_json) = outcome.state_value_json {
        next.last_value_json = Some(val_json);
    }

    if outcome.triggered {
        let can_notify = if outcome.edge_only || !prev.firing {
            true
        } else {
            prev.last_triggered_at_ms
                .map(|ts| now_ms.saturating_sub(ts) >= cooldown_ms)
                .unwrap_or(true)
        };
        next.firing = !outcome.edge_only;
        if can_notify {
            next.last_triggered_at_ms = Some(now_ms);
            let payload = NotificationPayload {
                title: format!("[Alert] {}", rule.name),
                body: format!(
                    "Rule '{}' triggered on {} (value: {})",
                    rule.name, target_label, outcome.value_label
                ),
                rule_name: rule.name.clone(),
                target: target_label.to_owned(),
                event: "firing".to_owned(),
                value: outcome.value_label,
                timestamp: now_ms,
            };
            dispatch_to_group(&rule.notification_group_id, &payload, groups, channels);
        }
    } else if prev.firing {
        next.firing = false;
        next.last_recovered_at_ms = Some(now_ms);
        if rule.notify_recovery {
            let payload = NotificationPayload {
                title: format!("[Recovered] {}", rule.name),
                body: format!(
                    "Rule '{}' recovered on {} (value: {})",
                    rule.name, target_label, outcome.value_label
                ),
                rule_name: rule.name.clone(),
                target: target_label.to_owned(),
                event: "recovered".to_owned(),
                value: outcome.value_label,
                timestamp: now_ms,
            };
            dispatch_to_group(&rule.notification_group_id, &payload, groups, channels);
        }
    }

    if let Err(error) = store.upsert_alert_state(&next) {
        eprintln!(
            "lanx-server: failed to persist alert state ({})",
            crate::ingest::db_error_category(&error)
        );
    }
}

/// 向指定通知组内所有已启用的渠道投递一次通知
/// Deliver one notification to every enabled channel in the named group
pub fn send_notification_to_group(
    store: &dyn Store,
    group_id: &str,
    payload: &NotificationPayload,
) {
    if group_id.trim().is_empty() {
        return;
    }
    let Ok(groups) = store.list_notification_groups() else {
        return;
    };
    let Ok(channels) = store.list_notification_channels() else {
        return;
    };
    let group_map: BTreeMap<String, NotificationGroup> =
        groups.into_iter().map(|g| (g.id.clone(), g)).collect();
    let channel_map: BTreeMap<String, NotificationChannel> =
        channels.into_iter().map(|c| (c.id.clone(), c)).collect();
    dispatch_to_group(group_id, payload, &group_map, &channel_map);
}

fn dispatch_to_group(
    group_id: &str,
    payload: &NotificationPayload,
    groups: &BTreeMap<String, NotificationGroup>,
    channels: &BTreeMap<String, NotificationChannel>,
) {
    let Some(group) = groups.get(group_id) else {
        return;
    };
    let mut seen = BTreeSet::new();
    for channel_id in &group.channel_ids {
        if !seen.insert(channel_id) {
            continue;
        }
        let Some(channel) = channels.get(channel_id) else {
            continue;
        };
        if !channel.enabled {
            continue;
        }
        let _ = send_channel_notification(channel, payload);
    }
}

fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanx_db::ServiceResultRow;
    use lanx_proto::{CpuMetrics, MemoryMetrics, Metrics, NetworkMetrics, SCHEMA_VERSION};

    fn memory_store() -> Arc<dyn Store> {
        let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
        store.migrate().expect("migrate");
        store
    }

    fn sample_report(agent_id: &str, timestamp_ms: u64) -> AgentReport {
        AgentReport {
            schema_version: SCHEMA_VERSION,
            agent_id: agent_id.to_owned(),
            hostname: "example-host".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            agent_version: "0.1.0".to_owned(),
            os_name: Some("ExampleOS".to_owned()),
            os_version: Some("1.0".to_owned()),
            cpu_model: Some("Example CPU".to_owned()),
            region: Some("EX".to_owned()),
            public_ip: None,
            egress_ipv4: Some("192.0.2.10".to_owned()),
            egress_ipv6: Some("2001:db8::10".to_owned()),
            timestamp_ms,
            metrics: Metrics {
                cpu: CpuMetrics {
                    usage_percent: 25.0,
                    per_core_percent: vec![25.0],
                },
                memory: MemoryMetrics {
                    total_bytes: 1000,
                    used_bytes: 500,
                    available_bytes: 500,
                    swap_total_bytes: 0,
                    swap_used_bytes: 0,
                },
                disks: Vec::new(),
                networks: vec![NetworkMetrics {
                    interface: "eth0".to_owned(),
                    rx_bytes: 100,
                    tx_bytes: 200,
                    rx_bytes_per_sec: 1.0,
                    tx_bytes_per_sec: 2.0,
                    mac_address: Some("00:11:22:33:44:55".to_owned()),
                    ipv4_addrs: vec!["192.0.2.10".to_owned()],
                    ipv6_addrs: vec!["2001:db8::10".to_owned()],
                }],
                load: None,
                uptime_seconds: 100,
                processes: None,
                connections: None,
            },
            service_results: Vec::new(),
        }
    }

    #[test]
    fn url_validation_accepts_http_and_https_and_rejects_others() {
        assert!(validate_http_url("https://example.com/hook").is_ok());
        assert!(validate_http_url("http://127.0.0.1:8080/push").is_ok());
        assert!(validate_http_url("ftp://example.com/file").is_err());
        assert!(validate_http_url("https://example.com/\r\nbad").is_err());
    }

    #[test]
    fn outbound_response_body_extracts_content_length_and_chunks() {
        assert_eq!(
            extract_http_body(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .expect("content-length body"),
            b"{}"
        );
        assert_eq!(
            extract_http_body(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n"
            )
            .expect("chunked body"),
            b"{}"
        );
        assert!(extract_http_body(b"HTTP/1.1 200 OK\r\n").is_err());
        assert!(
            extract_http_body(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n{}\r\n0\r\n\r\n"
            )
            .is_err()
        );
    }

    #[test]
    fn bark_and_webhook_formatting_work() {
        let payload = NotificationPayload {
            title: "Alert".to_owned(),
            body: "CPU high".to_owned(),
            rule_name: "cpu-rule".to_owned(),
            target: "example-agent".to_owned(),
            event: "firing".to_owned(),
            value: "95.0%".to_owned(),
            timestamp: 123456,
        };
        let bark = BarkConfig {
            url: "https://example.com".to_owned(),
            device_key: "example-key".to_owned(),
            sound: Some("alarm".to_owned()),
            group: Some("ops".to_owned()),
            icon: None,
            level: Some("timeSensitive".to_owned()),
        };
        let (url, body) = format_bark_request(&bark, &payload).expect("bark");
        assert_eq!(url, "https://example.com/push");
        assert!(body.contains("example-key"));
        assert!(body.contains("CPU high"));

        let webhook = WebhookConfig {
            url: "https://example.com/webhook".to_owned(),
            method: Some("POST".to_owned()),
            headers: None,
            body_template: Some(
                "{\"rule\":\"{{rule_name}}\",\"target\":\"{{target}}\",\"val\":\"{{value}}\"}"
                    .to_owned(),
            ),
        };
        let (method, _, wh_body) = format_webhook_request(&webhook, &payload).expect("webhook");
        assert_eq!(method, "POST");
        assert_eq!(
            wh_body.as_deref(),
            Some("{\"rule\":\"cpu-rule\",\"target\":\"example-agent\",\"val\":\"95.0%\"}")
        );
    }

    #[test]
    fn alert_evaluation_handles_offline_and_egress_ip_change() {
        let store = memory_store();
        store
            .save_report(&sample_report("example-1", 1_000), 1_000)
            .expect("save report");

        let offline_rule = AlertRule {
            id: "rule-offline".to_owned(),
            name: "Offline".to_owned(),
            enabled: true,
            rule_type: "agent_offline".to_owned(),
            params_json: "{}".to_owned(),
            scope_groups: Vec::new(),
            scope_agents: Vec::new(),
            scope_services: Vec::new(),
            notification_group_id: "grp-1".to_owned(),
            cooldown_seconds: 60,
            notify_recovery: true,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        let ip_rule = AlertRule {
            id: "rule-ip".to_owned(),
            name: "IP Change".to_owned(),
            enabled: true,
            rule_type: "egress_ip_change".to_owned(),
            params_json: "{\"ip_family\":\"ipv4\"}".to_owned(),
            scope_groups: Vec::new(),
            scope_agents: Vec::new(),
            scope_services: Vec::new(),
            notification_group_id: "grp-1".to_owned(),
            cooldown_seconds: 60,
            notify_recovery: false,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        store
            .upsert_alert_rule(&offline_rule)
            .expect("upsert offline");
        store.upsert_alert_rule(&ip_rule).expect("upsert ip");

        // 首次评估：agent 离线（100_000 - 1_000 > 30_000），IP 仅记录基线不触发
        // First evaluation: agent is offline, IP change only records baseline
        evaluate_alert_rules(store.as_ref(), 30, 100_000);
        let offline_state = store
            .alert_state("rule-offline", "agent:example-1")
            .expect("state")
            .expect("present");
        assert!(offline_state.firing);

        let ip_state = store
            .alert_state("rule-ip", "agent:example-1")
            .expect("state")
            .expect("present");
        assert_eq!(
            ip_state.last_triggered_at_ms, None,
            "baseline should not trigger"
        );

        // 上报新 IP：agent 恢复在线，IP 变化触发
        // Report new IP: agent recovers online and IP change triggers
        let mut updated = sample_report("example-1", 105_000);
        updated.egress_ipv4 = Some("198.51.100.2".to_owned());
        store.save_report(&updated, 105_000).expect("save updated");

        evaluate_alert_rules(store.as_ref(), 30, 110_000);
        let offline_state = store
            .alert_state("rule-offline", "agent:example-1")
            .expect("state")
            .expect("present");
        assert!(!offline_state.firing);
        assert_eq!(offline_state.last_recovered_at_ms, Some(110_000));

        let ip_state = store
            .alert_state("rule-ip", "agent:example-1")
            .expect("state")
            .expect("present");
        assert_eq!(ip_state.last_triggered_at_ms, Some(110_000));
    }

    #[test]
    fn alert_evaluation_handles_service_down_sla_and_packet_loss() {
        let store = memory_store();
        let target = ServiceTarget {
            id: "svc-1".to_owned(),
            name: "Example Service".to_owned(),
            kind: "tcp".to_owned(),
            target: "example.com:80".to_owned(),
            interval_seconds: 60,
            timeout_ms: 3000,
            enabled: true,
            groups: Vec::new(),
            agents: Vec::new(),
            created_ms: 1_000,
            updated_ms: 1_000,
        };
        store
            .upsert_service_target(&target)
            .expect("upsert service");
        store
            .save_service_results(
                "example-1",
                &[
                    ServiceResultRow {
                        service_id: "svc-1".to_owned(),
                        agent_id: "example-1".to_owned(),
                        checked_ms: 90_000,
                        ok: true,
                        latency_ms: Some(10),
                    },
                    ServiceResultRow {
                        service_id: "svc-1".to_owned(),
                        agent_id: "example-1".to_owned(),
                        checked_ms: 95_000,
                        ok: false,
                        latency_ms: None,
                    },
                    ServiceResultRow {
                        service_id: "svc-1".to_owned(),
                        agent_id: "example-1".to_owned(),
                        checked_ms: 99_000,
                        ok: false,
                        latency_ms: None,
                    },
                ],
            )
            .expect("save results");

        let down_rule = AlertRule {
            id: "rule-svc-down".to_owned(),
            name: "Service Down".to_owned(),
            enabled: true,
            rule_type: "service_down".to_owned(),
            params_json: "{\"consecutive_failures\":2}".to_owned(),
            scope_groups: Vec::new(),
            scope_agents: Vec::new(),
            scope_services: Vec::new(),
            notification_group_id: "grp-1".to_owned(),
            cooldown_seconds: 60,
            notify_recovery: true,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        let loss_rule = AlertRule {
            id: "rule-svc-loss".to_owned(),
            name: "Packet Loss".to_owned(),
            enabled: true,
            rule_type: "service_packet_loss".to_owned(),
            params_json: "{\"threshold\":50,\"window_minutes\":10}".to_owned(),
            scope_groups: Vec::new(),
            scope_agents: Vec::new(),
            scope_services: Vec::new(),
            notification_group_id: "grp-1".to_owned(),
            cooldown_seconds: 60,
            notify_recovery: true,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        store.upsert_alert_rule(&down_rule).expect("upsert down");
        store.upsert_alert_rule(&loss_rule).expect("upsert loss");

        evaluate_alert_rules(store.as_ref(), 30, 100_000);
        assert!(
            store
                .alert_state("rule-svc-down", "service:svc-1")
                .expect("state")
                .expect("present")
                .firing
        );
        assert!(
            store
                .alert_state("rule-svc-loss", "service:svc-1")
                .expect("state")
                .expect("present")
                .firing
        );
    }

    #[test]
    fn composite_and_or_rules_evaluate_conditions() {
        let store = memory_store();
        let mut report = sample_report("example-1", 100_000);
        report.metrics.cpu.usage_percent = 90.0;
        report.metrics.memory.total_bytes = 1000;
        report.metrics.memory.used_bytes = 500;
        store.save_report(&report, 100_000).expect("ingest");

        let and_rule = AlertRule {
            id: "rule-comp-and".to_owned(),
            name: "CPU and Mem".to_owned(),
            enabled: true,
            rule_type: "composite".to_owned(),
            params_json: r#"{"logic":"and","conditions":[{"type":"cpu_usage","threshold":80},{"type":"memory_usage","threshold":80}]}"#.to_owned(),
            scope_groups: Vec::new(),
            scope_agents: Vec::new(),
            scope_services: Vec::new(),
            notification_group_id: "grp-1".to_owned(),
            cooldown_seconds: 60,
            notify_recovery: true,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        let or_rule = AlertRule {
            id: "rule-comp-or".to_owned(),
            name: "CPU or Mem".to_owned(),
            enabled: true,
            rule_type: "composite".to_owned(),
            params_json: r#"{"logic":"or","conditions":[{"type":"cpu_usage","threshold":80},{"type":"memory_usage","threshold":80}]}"#.to_owned(),
            scope_groups: Vec::new(),
            scope_agents: Vec::new(),
            scope_services: Vec::new(),
            notification_group_id: "grp-1".to_owned(),
            cooldown_seconds: 60,
            notify_recovery: true,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
        };
        store.upsert_alert_rule(&and_rule).expect("upsert and");
        store.upsert_alert_rule(&or_rule).expect("upsert or");

        evaluate_alert_rules(store.as_ref(), 30, 100_000);
        assert!(
            !store
                .alert_state("rule-comp-and", "agent:example-1")
                .expect("state")
                .expect("present")
                .firing
        );
        assert!(
            store
                .alert_state("rule-comp-or", "agent:example-1")
                .expect("state")
                .expect("present")
                .firing
        );
    }

    #[test]
    fn lease_owner_id_produces_unique_values() {
        let a = lease_owner_id().expect("owner a");
        let b = lease_owner_id().expect("owner b");
        assert!(a.starts_with("pid-"));
        assert_ne!(a, b);
    }

    #[test]
    fn run_with_lease_renewal_keeps_lease_alive_past_initial_ttl() {
        let store = lanx_db::open("sqlite://:memory:").expect("store");
        store.migrate().expect("migrate");
        let now = current_unix_ms();
        assert!(
            store
                .try_acquire_lease("example-lease", "owner-a", now, 150)
                .expect("initial acquire")
        );
        run_with_lease_renewal(
            Arc::clone(&store),
            "example-lease",
            "owner-a",
            150,
            current_unix_ms,
            || {
                thread::sleep(Duration::from_millis(260));
                assert!(
                    !store
                        .try_acquire_lease("example-lease", "owner-b", current_unix_ms(), 150)
                        .expect("competing acquire"),
                    "renewed lease must block competing owner"
                );
            },
        );
    }
}
