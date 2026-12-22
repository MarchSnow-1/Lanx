//! 服务端监听与连接处理：明文端口自动识别 HTTP、WebSocket 与 TCP 帧，TLS 端口只处理 HTTPS 与 WSS
//! Server listener and connection handling: the plain port auto-detects HTTP, WebSocket and TCP frames, while the TLS port handles only HTTPS and WSS

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use lanx_proto::{
    AGENT_ID_HEADER, Ack, AgentReport, ClientMessage, HEALTH_PATH, REPORT_PATH, ServerMessage,
};

use crate::async_io::AsyncConn;
use crate::budget::{InflightBudget, InflightGuard};
use crate::client::ReportAck;
use crate::error::ConnectError;
use crate::frame::{self, FrameError};
pub use crate::http::HttpResponse;
use crate::http::{self, HeadError, RequestHead};
use crate::transport::{ConnIo, Stream, TimedTcp, deadline_after};
use crate::ws::{self, ServerHandshakeError, WsError, WsMessage, WsMessageReader};
use crate::{
    DEFAULT_MAX_INFLIGHT_BYTES, DEFAULT_MAX_MESSAGE_BYTES, HARD_MAX_INFLIGHT_BYTES,
    HARD_MAX_MESSAGE_BYTES, MAX_HTTP_HEADER_BYTES, PRE_AUTH_MAX_MESSAGE_BYTES, now_ms,
};

/// 鉴权回调，参数依次为 agent_id 与 token，返回 true 表示认证通过
/// Authentication callback receiving agent_id and token, returning true when authentication succeeds
pub type AuthFn = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// 上报回调，成功时返回携带动作列表与修订号的确认，返回 Err 时服务端只向客户端回通用拒绝信息
/// Report callback; on success it returns the acknowledgement carrying actions and revision, and on Err the server only sends a generic rejection to the client
pub type ReportFn = Arc<dyn Fn(&AgentReport) -> Result<ReportAck, String> + Send + Sync>;

/// HTTP App 回调收到的只读请求
/// Read-only request received by the HTTP app callback
#[derive(Debug, Clone)]
pub struct HttpRequest {
    /// 方法名，当前支持 GET、POST 与 DELETE
    /// Method name; GET, POST and DELETE are currently supported
    pub method: String,
    /// 不含查询串的原始路径
    /// Raw path without the query string
    pub path: String,
    /// 不含问号的原始查询串
    /// Raw query string without the leading question mark
    pub query: Option<String>,
    /// 名称为小写的全部请求头，保留重复项
    /// All request headers with lowercase names, keeping duplicates
    pub headers: Vec<(String, String)>,
    /// 已完整读取的请求体
    /// Fully read request body
    pub body: Vec<u8>,
    /// 对端地址
    /// Peer address
    pub peer: SocketAddr,
    /// 是否通过 TLS 监听收到
    /// Whether the request arrived through the TLS listener
    pub is_tls: bool,
}

impl HttpRequest {
    /// 按名称不区分大小写返回首个匹配的请求头值
    /// Return the first matching request header value, matching the name case-insensitively
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(entry_name, _)| entry_name.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// HTTP App 回调类型，负责处理健康检查与上报之外的 GET/POST 请求
/// HTTP app callback type handling GET and POST requests other than the health check and reports
pub type HttpAppFn = Arc<dyn Fn(&HttpRequest) -> HttpResponse + Send + Sync>;

/// 每个连接线程的栈大小（512 KiB），小于标准库默认值以控制并发内存
/// Stack size of each connection thread (512 KiB), smaller than the standard default to bound concurrent memory
const CONNECTION_STACK_BYTES: usize = 512 * 1024;

/// 不支持的方法统一返回的 JSON 正文
/// JSON body returned for unsupported methods
const METHOD_NOT_ALLOWED_BODY: &str = "{\"ok\":false,\"error\":\"method_not_allowed\"}";

/// 失败限速窗口长度
/// Length of the failure rate limiting window
const FAILURE_WINDOW: Duration = Duration::from_secs(60);

/// 单个 (IP, agent_id) 键在一个窗口内允许的认证失败次数
/// Authentication failures allowed per (IP, agent_id) key within one window
const MAX_FAILURES_PER_WINDOW: usize = 10;

/// 失败限速表最多跟踪的 (IP, agent_id) 键数量
/// Maximum number of (IP, agent_id) keys tracked by the failure limiter
const MAX_TRACKED_AUTH_KEYS: usize = 8192;

/// HTTP 401 响应后允许继续丢弃的最大请求体字节数
/// Maximum request body bytes discarded after an HTTP 401 response
const DRAIN_MAX_BYTES: usize = 16 * 1024;

/// HTTP 401 响应后继续丢弃请求体的总时间预算
/// Total time budget for discarding the request body after an HTTP 401 response
const DRAIN_BUDGET: Duration = Duration::from_millis(200);

/// accept 遇到文件描述符或缓冲区耗尽时的初始退避时长
/// Initial backoff when accept runs out of file descriptors or buffers
const ACCEPT_BACKOFF_MIN: Duration = Duration::from_millis(10);

/// accept 瞬时错误退避的上限
/// Upper bound of the accept transient error backoff
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_millis(100);

/// 服务端连接选项，连接层把 max_message_bytes 与 max_inflight_bytes 压到各自硬上限
/// Server connection options; the connection layer clamps max_message_bytes and max_inflight_bytes to their hard caps
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// 每个 serve 调用内允许的并发连接数
    /// Concurrent connections allowed within one serve call
    pub max_connections: usize,
    /// 从 accept 起的绝对截止时间，覆盖 HTTP 头、WS 握手与首条预认证 Auth 消息
    /// Absolute deadline from accept, covering the HTTP head, the WS handshake and the first pre-authentication Auth message
    pub handshake_timeout: Duration,
    /// 认证通过后单条 HTTP 正文、单条 WS 消息或单条 TCP 帧读取的绝对截止时间
    /// Absolute deadline for reading one HTTP body, one WS message or one TCP frame after authentication
    pub idle_timeout: Duration,
    /// 认证通过后单条 TCP 帧、WebSocket 消息或 HTTP 正文的长度上限
    /// Length limit for one TCP frame, WebSocket message or HTTP body after authentication
    pub max_message_bytes: usize,
    /// 所有连接共享的在途正文读取字节预算
    /// In-flight body read byte budget shared by all connections
    pub max_inflight_bytes: usize,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            max_connections: 1024,
            handshake_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(120),
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            max_inflight_bytes: DEFAULT_MAX_INFLIGHT_BYTES,
        }
    }
}

/// 认证失败的限速键：对端 IP 与 agent_id
/// Rate limiting key for authentication failures: peer IP and agent_id
type FailureKey = (IpAddr, String);

/// 认证失败限速表，按 (对端 IP, agent_id) 使用 60 秒滑动窗口并限制总键数
/// Authentication failure limiter using a 60-second sliding window per (peer IP, agent_id) and bounded total keys
struct FailureLimiter {
    window: Duration,
    max_failures: usize,
    max_keys: usize,
    failures: Mutex<HashMap<FailureKey, VecDeque<Instant>>>,
}

impl FailureLimiter {
    /// 使用默认窗口、失败次数与键数上限创建限速表
    /// Create a limiter with the default window, failure count and key capacity
    fn new() -> Self {
        Self {
            window: FAILURE_WINDOW,
            max_failures: MAX_FAILURES_PER_WINDOW,
            max_keys: MAX_TRACKED_AUTH_KEYS,
            failures: Mutex::new(HashMap::new()),
        }
    }

    /// 取得限速表锁，锁中毒时继续使用内部数据
    /// Acquire the limiter lock, continuing with the inner data if the lock was poisoned
    fn lock(&self) -> MutexGuard<'_, HashMap<FailureKey, VecDeque<Instant>>> {
        self.failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 清理队列中已超出窗口的过期失败记录
    /// Remove failure records older than the window from a queue
    fn prune(queue: &mut VecDeque<Instant>, now: Instant, window: Duration) {
        while let Some(oldest) = queue.front().copied() {
            if now.duration_since(oldest) >= window {
                queue.pop_front();
            } else {
                break;
            }
        }
    }

    /// 清理单个键的过期记录，结束后该键不存在或队列非空
    /// Prune expired records of one key so that afterwards the key is either absent or its queue is non-empty
    fn prune_key(
        failures: &mut HashMap<FailureKey, VecDeque<Instant>>,
        key: &FailureKey,
        now: Instant,
        window: Duration,
    ) {
        if let Some(queue) = failures.get_mut(key) {
            Self::prune(queue, now, window);
            if queue.is_empty() {
                failures.remove(key);
            }
        }
    }

    /// 在持有锁的前提下记录一次失败；键表满且无过期项时不为新键建立记录，也不淘汰旧键
    /// Record one failure while holding the lock; when the key table is full with no expired entries, no record is created for a new key and no old key is evicted
    fn record_locked(
        &self,
        failures: &mut HashMap<FailureKey, VecDeque<Instant>>,
        key: FailureKey,
        now: Instant,
    ) {
        if !failures.contains_key(&key) && failures.len() >= self.max_keys {
            failures.retain(|_, queue| {
                Self::prune(queue, now, self.window);
                !queue.is_empty()
            });
            if failures.len() >= self.max_keys {
                return;
            }
        }
        let queue = failures.entry(key).or_default();
        Self::prune(queue, now, self.window);
        queue.push_back(now);
        while queue.len() > self.max_failures {
            queue.pop_front();
        }
    }

    /// 检查新键是否有可用表项；键表已满时只清理过期键，不为新键淘汰未过期键
    /// Check whether a new key has a free table slot; when the table is full only expired keys are pruned and no unexpired key is evicted for a new key
    fn has_room_for(
        &self,
        failures: &mut HashMap<FailureKey, VecDeque<Instant>>,
        key: &FailureKey,
        now: Instant,
    ) -> bool {
        if failures.contains_key(key) || failures.len() < self.max_keys {
            return true;
        }
        failures.retain(|_, queue| {
            Self::prune(queue, now, self.window);
            !queue.is_empty()
        });
        failures.len() < self.max_keys
    }

    /// 在同一个临界区内完成封禁检查、鉴权调用与失败记录或成功重置，使并发尝试无法越过阈值
    /// Perform the block check, the authentication call and failure recording or success reset inside one critical section so concurrent attempts cannot pass the threshold
    fn attempt(&self, ip: IpAddr, agent_id: &str, token: &str, auth: &AuthFn) -> bool {
        let now = Instant::now();
        let key = (ip, agent_id.to_owned());
        let mut failures = self.lock();
        Self::prune_key(&mut failures, &key, now, self.window);
        if failures
            .get(&key)
            .is_some_and(|queue| queue.len() >= self.max_failures)
        {
            return false;
        }
        if !self.has_room_for(&mut failures, &key, now) {
            return false;
        }
        if (auth)(agent_id, token) {
            failures.remove(&key);
            return true;
        }
        self.record_locked(&mut failures, key, now);
        false
    }

    /// 在同一个临界区内完成封禁检查与一次不调用鉴权回调的失败记录，用于鉴权头缺失或格式非法
    /// Perform the block check and one failure record without invoking the authentication callback inside one critical section, used when auth headers are missing or malformed
    fn reject(&self, ip: IpAddr, agent_id: &str) {
        let now = Instant::now();
        let key = (ip, agent_id.to_owned());
        let mut failures = self.lock();
        Self::prune_key(&mut failures, &key, now, self.window);
        if failures
            .get(&key)
            .is_some_and(|queue| queue.len() >= self.max_failures)
        {
            return;
        }
        if !self.has_room_for(&mut failures, &key, now) {
            return;
        }
        self.record_locked(&mut failures, key, now);
    }
}

/// 所有连接线程共享的服务端状态
/// Server state shared by all connection threads
struct ServerShared {
    options: ServerOptions,
    auth: AuthFn,
    on_report: ReportFn,
    app: Option<HttpAppFn>,
    active: AtomicUsize,
    budget: Arc<InflightBudget>,
    limiter: FailureLimiter,
}

impl ServerShared {
    /// 用规范化后的选项与可选 HTTP App 创建共享状态
    /// Create shared state from normalized options and an optional HTTP app
    fn new(
        options: ServerOptions,
        auth: AuthFn,
        on_report: ReportFn,
        app: Option<HttpAppFn>,
    ) -> Self {
        let budget = InflightBudget::new(options.max_inflight_bytes);
        Self {
            options,
            auth,
            on_report,
            app,
            active: AtomicUsize::new(0),
            budget,
            limiter: FailureLimiter::new(),
        }
    }
}

/// 连接计数守卫，线程退出或闭包被丢弃时释放名额
/// Connection count guard releasing its slot when the thread exits or the closure is dropped
struct ConnGuard {
    shared: Arc<ServerShared>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.shared.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// TLS 监听配置包装
/// TLS listener configuration wrapper
#[cfg(feature = "tls")]
#[derive(Clone)]
struct TlsServer(Arc<rustls::ServerConfig>);

/// TLS 监听配置包装，未启用 tls 特性时的占位类型
/// TLS listener configuration wrapper used as a placeholder when the tls feature is disabled
#[cfg(not(feature = "tls"))]
#[derive(Clone)]
struct TlsServer;

/// 校验并规范化服务端选项，超时为零时拒绝，消息与在途预算上限被压到硬上限
/// Validate and normalize server options; zero timeouts are rejected and message and in-flight limits are capped at their hard limits
fn normalize_options(options: ServerOptions) -> Result<ServerOptions, ConnectError> {
    if options.handshake_timeout.is_zero() {
        return Err(ConnectError::InvalidOptions(
            "handshake_timeout must be greater than zero",
        ));
    }
    if options.idle_timeout.is_zero() {
        return Err(ConnectError::InvalidOptions(
            "idle_timeout must be greater than zero",
        ));
    }
    Ok(ServerOptions {
        max_message_bytes: options.max_message_bytes.min(HARD_MAX_MESSAGE_BYTES),
        max_inflight_bytes: options.max_inflight_bytes.min(HARD_MAX_INFLIGHT_BYTES),
        ..options
    })
}

/// 在明文端口上提供 TCP 帧、HTTP 上报/健康检查与 WebSocket 服务，自动识别同一端口上的三类客户端
/// Serve TCP frames, HTTP reports/health checks and WebSocket on a plain port, auto-detecting the three client kinds on the same port
pub fn serve_plain(
    listener: TcpListener,
    options: ServerOptions,
    auth: AuthFn,
    on_report: ReportFn,
) -> Result<(), ConnectError> {
    serve_plain_inner(listener, options, auth, on_report, None, None)
}

/// 在明文端口上运行与 `serve_plain` 相同的服务，并在 `shutdown` 变为 true 时退出接受循环
/// Run the same plain-port service as `serve_plain` and exit the accept loop when `shutdown` becomes true
pub fn serve_plain_until(
    listener: TcpListener,
    options: ServerOptions,
    auth: AuthFn,
    on_report: ReportFn,
    shutdown: Arc<AtomicBool>,
) -> Result<(), ConnectError> {
    serve_plain_inner(listener, options, auth, on_report, None, Some(shutdown))
}

/// 在明文端口上提供与 `serve_plain` 相同的服务，并把健康检查与上报之外的 GET/POST/DELETE 请求交给 app
/// Serve the same plain-port services as `serve_plain` and hand GET/POST/DELETE requests other than the health check and reports to the app
pub fn serve_plain_with_app(
    listener: TcpListener,
    options: ServerOptions,
    auth: AuthFn,
    on_report: ReportFn,
    app: HttpAppFn,
) -> Result<(), ConnectError> {
    serve_plain_inner(listener, options, auth, on_report, Some(app), None)
}

/// 规范化选项并启动明文监听，app 为 None 时未匹配的路由返回 404
/// Normalize options and start the plain listener; when app is None unmatched routes return 404
fn serve_plain_inner(
    listener: TcpListener,
    options: ServerOptions,
    auth: AuthFn,
    on_report: ReportFn,
    app: Option<HttpAppFn>,
    shutdown: Option<Arc<AtomicBool>>,
) -> Result<(), ConnectError> {
    let options = normalize_options(options)?;
    let shared = Arc::new(ServerShared::new(options, auth, on_report, app));
    serve_loop(listener, shared, None, shutdown)
}

/// 在 TLS 端口上提供 HTTPS 上报/健康检查与 WSS 服务，证书与私钥从 PEM 字节加载
/// Serve HTTPS reports/health checks and WSS on a TLS port, loading the certificate and private key from PEM bytes
#[cfg(feature = "tls")]
pub fn serve_tls(
    listener: TcpListener,
    options: ServerOptions,
    cert_pem: Vec<u8>,
    key_pem: Vec<u8>,
    auth: AuthFn,
    on_report: ReportFn,
) -> Result<(), ConnectError> {
    serve_tls_inner(
        listener, options, cert_pem, key_pem, auth, on_report, None, None,
    )
}

/// 在 TLS 端口上运行与 `serve_tls` 相同的服务，并在 `shutdown` 变为 true 时退出接受循环
/// Run the same TLS-port service as `serve_tls` and exit the accept loop when `shutdown` becomes true
#[cfg(feature = "tls")]
pub fn serve_tls_until(
    listener: TcpListener,
    options: ServerOptions,
    cert_pem: Vec<u8>,
    key_pem: Vec<u8>,
    auth: AuthFn,
    on_report: ReportFn,
    shutdown: Arc<AtomicBool>,
) -> Result<(), ConnectError> {
    serve_tls_inner(
        listener,
        options,
        cert_pem,
        key_pem,
        auth,
        on_report,
        None,
        Some(shutdown),
    )
}

/// 在 TLS 端口上提供与 `serve_tls` 相同的服务，并把健康检查与上报之外的 GET/POST/DELETE 请求交给 app
/// Serve the same TLS-port services as `serve_tls` and hand GET/POST/DELETE requests other than the health check and reports to the app
#[cfg(feature = "tls")]
pub fn serve_tls_with_app(
    listener: TcpListener,
    options: ServerOptions,
    cert_pem: Vec<u8>,
    key_pem: Vec<u8>,
    auth: AuthFn,
    on_report: ReportFn,
    app: HttpAppFn,
) -> Result<(), ConnectError> {
    serve_tls_inner(
        listener,
        options,
        cert_pem,
        key_pem,
        auth,
        on_report,
        Some(app),
        None,
    )
}

/// 在 TLS 端口上使用热加载证书解析器运行服务，并在 `shutdown` 变为 true 时退出
/// Serve a TLS port backed by a reloadable certificate resolver and exit when `shutdown` becomes true
#[cfg(feature = "tls")]
pub fn serve_tls_with_resolver_until(
    listener: TcpListener,
    options: ServerOptions,
    resolver: Arc<crate::tls::ReloadableCertResolver>,
    auth: AuthFn,
    on_report: ReportFn,
    shutdown: Arc<AtomicBool>,
) -> Result<(), ConnectError> {
    let options = normalize_options(options)?;
    let config = crate::tls::server_config_from_resolver(resolver)?;
    let shared = Arc::new(ServerShared::new(options, auth, on_report, None));
    serve_loop(listener, shared, Some(TlsServer(config)), Some(shutdown))
}

/// 在 TLS 端口上使用热加载证书解析器运行带 Web 应用的服务
/// Serve a TLS port with the web app backed by a reloadable certificate resolver
#[cfg(feature = "tls")]
pub fn serve_tls_with_app_resolver(
    listener: TcpListener,
    options: ServerOptions,
    resolver: Arc<crate::tls::ReloadableCertResolver>,
    auth: AuthFn,
    on_report: ReportFn,
    app: HttpAppFn,
) -> Result<(), ConnectError> {
    let options = normalize_options(options)?;
    let config = crate::tls::server_config_from_resolver(resolver)?;
    let shared = Arc::new(ServerShared::new(options, auth, on_report, Some(app)));
    serve_loop(listener, shared, Some(TlsServer(config)), None)
}

/// 加载 TLS 材料并启动 TLS 监听，app 为 None 时未匹配的路由返回 404
/// Load TLS material and start the TLS listener; when app is None unmatched routes return 404
#[cfg(feature = "tls")]
#[allow(clippy::too_many_arguments)]
fn serve_tls_inner(
    listener: TcpListener,
    options: ServerOptions,
    cert_pem: Vec<u8>,
    key_pem: Vec<u8>,
    auth: AuthFn,
    on_report: ReportFn,
    app: Option<HttpAppFn>,
    shutdown: Option<Arc<AtomicBool>>,
) -> Result<(), ConnectError> {
    let options = normalize_options(options)?;
    let config = crate::tls::server_config(&cert_pem, &key_pem)?;
    let shared = Arc::new(ServerShared::new(options, auth, on_report, app));
    serve_loop(listener, shared, Some(TlsServer(config)), shutdown)
}

const SHUTDOWN_ACCEPT_POLL: Duration = Duration::from_millis(50);

/// 异步接受连接循环：使用 tokio 多线程事件循环（Linux epoll / Windows IOCP）托管全部连接，
/// 消除每连接创建/销毁 OS 线程带来的开销与 musl 堆内存驻留，同时通过 `select!` 避免非阻塞 `WouldBlock` 死睡
/// Async accept loop backed by tokio multi-thread reactor (epoll/IOCP), avoiding per-connection OS thread churn
/// and musl heap retention, while using `select!` to avoid `WouldBlock` sleep stalls
fn serve_loop(
    listener: TcpListener,
    shared: Arc<ServerShared>,
    tls: Option<TlsServer>,
    shutdown: Option<Arc<AtomicBool>>,
) -> Result<(), ConnectError> {
    listener
        .set_nonblocking(true)
        .map_err(|_| ConnectError::Io("failed to configure listener"))?;
    let worker_threads = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 16);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_io()
        .enable_time()
        .worker_threads(worker_threads)
        .thread_name("lanx-io")
        .build()
        .map_err(|_| ConnectError::Io("failed to start async runtime"))?;
    let result = runtime.block_on(serve_loop_async(listener, shared, tls, shutdown));
    runtime.shutdown_timeout(Duration::from_secs(2));
    result
}

async fn serve_loop_async(
    listener: TcpListener,
    shared: Arc<ServerShared>,
    tls: Option<TlsServer>,
    shutdown: Option<Arc<AtomicBool>>,
) -> Result<(), ConnectError> {
    let listener = tokio::net::TcpListener::from_std(listener)
        .map_err(|_| ConnectError::Io("failed to register listener"))?;
    let mut accept_backoff = ACCEPT_BACKOFF_MIN;
    let mut shutdown_tick = tokio::time::interval(SHUTDOWN_ACCEPT_POLL);
    shutdown_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        if shutdown
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Ok(());
        }
        let accepted = if let Some(ref flag) = shutdown {
            tokio::select! {
                res = listener.accept() => res,
                _ = shutdown_tick.tick() => {
                    if flag.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    continue;
                }
            }
        } else {
            listener.accept().await
        };
        let (tcp, peer) = match accepted {
            Ok(pair) => {
                accept_backoff = ACCEPT_BACKOFF_MIN;
                pair
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if is_transient_accept_error(&error) => {
                tokio::time::sleep(accept_backoff).await;
                accept_backoff = (accept_backoff * 2).min(ACCEPT_BACKOFF_MAX);
                continue;
            }
            Err(_) => return Err(ConnectError::Io("failed to accept a connection")),
        };
        let handshake_deadline = deadline_after(shared.options.handshake_timeout);
        let Some(guard) = try_acquire(&shared) else {
            drop(tcp);
            continue;
        };
        let task_shared = Arc::clone(&shared);
        let task_tls = tls.clone();
        tokio::spawn(async move {
            let _guard = guard;
            handle_accepted_async(tcp, peer, task_shared, task_tls, handshake_deadline).await;
        });
    }
}

async fn write_ack_error_async(
    io: &mut AsyncConn,
    status: u16,
    message: &'static str,
    extra_headers: &[(&str, &str)],
) -> io::Result<()> {
    let ack = Ack::err(now_ms(), message);
    let body = serde_json::to_vec(&ack).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    let head = http::format_http_response_head(status, body.len(), extra_headers);
    io.write_all_and_flush(head.as_bytes(), &body).await
}

async fn handle_accepted_async(
    tcp: tokio::net::TcpStream,
    peer: SocketAddr,
    shared: Arc<ServerShared>,
    tls: Option<TlsServer>,
    handshake_deadline: Instant,
) {
    let _ = tcp.set_nodelay(true);
    let tok_deadline = tokio::time::Instant::from_std(handshake_deadline);

    #[cfg(feature = "tls")]
    let (mut io, is_tls) = if let Some(tls) = tls {
        match tokio::time::timeout_at(tok_deadline, AsyncConn::accept_tls(tcp, tls.0)).await {
            Ok(Ok(conn)) => (conn, true),
            _ => return,
        }
    } else {
        (AsyncConn::plain(tcp), false)
    };
    #[cfg(not(feature = "tls"))]
    let (mut io, is_tls) = {
        let _ = tls;
        (AsyncConn::plain(tcp), false)
    };

    let prefix = match tokio::time::timeout_at(tok_deadline, io.read_prefix()).await {
        Ok(Ok(Some(prefix))) => prefix,
        _ => return,
    };

    if looks_like_frame_prefix(prefix) {
        if is_tls {
            return;
        }
        if let Ok(mut blocking) = io.into_blocking() {
            blocking.set_deadline(Some(handshake_deadline));
            let _ = tokio::task::spawn_blocking(move || {
                handle_tcp(blocking, prefix, shared, peer);
            })
            .await;
        }
        return;
    }

    let head = match tokio::time::timeout_at(
        tok_deadline,
        io.read_http_head(&prefix, MAX_HTTP_HEADER_BYTES),
    )
    .await
    {
        Ok(Ok(head)) => head,
        Ok(Err(HeadError::TooLarge)) => {
            let _ = tokio::time::timeout(
                shared.options.handshake_timeout,
                write_ack_error_async(&mut io, 431, "request header fields too large", &[]),
            )
            .await;
            return;
        }
        _ => return,
    };

    let request = match http::parse_request_head(&head) {
        Ok(request) => request,
        Err(http::ParseError::VersionNotSupported) => {
            let _ = tokio::time::timeout(
                shared.options.handshake_timeout,
                write_ack_error_async(&mut io, 505, "http version not supported", &[]),
            )
            .await;
            return;
        }
        Err(_) => {
            let _ = tokio::time::timeout(
                shared.options.handshake_timeout,
                write_ack_error_async(&mut io, 400, "bad request", &[]),
            )
            .await;
            return;
        }
    };

    let is_ws_upgrade =
        request.method == "GET" && request.headers.contains_token("upgrade", "websocket");
    let hs_timeout = shared.options.handshake_timeout;

    for name in [
        "authorization",
        AGENT_ID_HEADER,
        "content-length",
        "host",
        "upgrade",
        "connection",
    ] {
        if request.headers.count(name) > 1 {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(&mut io, 400, "bad request", &[]),
            )
            .await;
            return;
        }
    }
    if request.headers.count("host") != 1 || request.headers.count("transfer-encoding") > 0 {
        let _ = tokio::time::timeout(
            hs_timeout,
            write_ack_error_async(&mut io, 400, "bad request", &[]),
        )
        .await;
        return;
    }

    let content_length_count = request.headers.count("content-length");
    let content_length = if content_length_count == 0 {
        0
    } else {
        let Some(value) = request.headers.first("content-length") else {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(&mut io, 400, "bad request", &[]),
            )
            .await;
            return;
        };
        match http::parse_content_length(value) {
            Some(length) => length,
            None => {
                let _ = tokio::time::timeout(
                    hs_timeout,
                    write_ack_error_async(&mut io, 400, "bad request", &[]),
                )
                .await;
                return;
            }
        }
    };

    if content_length > shared.options.max_message_bytes as u64 {
        let _ = tokio::time::timeout(
            hs_timeout,
            write_ack_error_async(&mut io, 413, "payload too large", &[]),
        )
        .await;
        return;
    }

    if is_ws_upgrade {
        if let Ok(mut blocking) = io.into_blocking() {
            blocking.set_deadline(Some(deadline_after(hs_timeout)));
            let _ = tokio::task::spawn_blocking(move || {
                handle_ws_upgrade(blocking, &request, shared, peer);
            })
            .await;
        }
        return;
    }

    // 健康检查快路径：纯异步零阻塞、不进 spawn_blocking、保持 Connection: close
    if request.path == HEALTH_PATH {
        if request.query.is_some() {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(&mut io, 400, "bad request", &[]),
            )
            .await;
            return;
        }
        if request.method != "GET" {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(&mut io, 405, "method not allowed", &[("Allow", "GET")]),
            )
            .await;
            return;
        }
        if content_length != 0 {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(&mut io, 400, "bad request", &[]),
            )
            .await;
            return;
        }
        let body = http::HEALTH_BODY.as_bytes();
        let head = http::format_http_response_head(200, body.len(), &[]);
        let _ =
            tokio::time::timeout(hs_timeout, io.write_all_and_flush(head.as_bytes(), body)).await;
        return;
    }

    if request.path == REPORT_PATH {
        if request.query.is_some() {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(&mut io, 400, "bad request", &[]),
            )
            .await;
            return;
        }
        if request.method != "POST" {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(&mut io, 405, "method not allowed", &[("Allow", "POST")]),
            )
            .await;
            return;
        }
        handle_http_report_async(
            &mut io,
            &request,
            content_length,
            content_length_count,
            &shared,
            peer,
        )
        .await;
        return;
    }

    match shared.app.clone() {
        Some(app)
            if request.method == "GET"
                || request.method == "POST"
                || request.method == "DELETE" =>
        {
            handle_http_app_async(
                &mut io,
                &request,
                content_length,
                &shared,
                peer,
                is_tls,
                app,
            )
            .await;
        }
        Some(_) => {
            let body = METHOD_NOT_ALLOWED_BODY.as_bytes();
            let head =
                http::format_http_response_head(405, body.len(), &[("Allow", "GET, POST, DELETE")]);
            let _ = tokio::time::timeout(hs_timeout, io.write_all_and_flush(head.as_bytes(), body))
                .await;
        }
        None => {
            let (status, msg) = if request.query.is_some() {
                (400, "bad request")
            } else {
                (404, "not found")
            };
            let _ =
                tokio::time::timeout(hs_timeout, write_ack_error_async(&mut io, status, msg, &[]))
                    .await;
        }
    }
}

async fn handle_http_report_async(
    io: &mut AsyncConn,
    request: &RequestHead,
    content_length: u64,
    content_length_count: usize,
    shared: &Arc<ServerShared>,
    peer: SocketAddr,
) {
    let authorization: Vec<&str> = request.headers.values("authorization").collect();
    let agent_ids: Vec<&str> = request.headers.values(AGENT_ID_HEADER).collect();
    let hs_timeout = shared.options.handshake_timeout;
    let agent_id = match agent_ids.as_slice() {
        [single] if lanx_proto::is_valid_agent_id(single) => (*single).to_owned(),
        _ => {
            let _ = tokio::time::timeout(
                hs_timeout,
                write_ack_error_async(io, 401, "unauthorized", &[]),
            )
            .await;
            io.drain_body(content_length).await;
            return;
        }
    };
    let token = match authorization.as_slice() {
        [single] => lanx_proto::parse_bearer_header_value(single)
            .filter(|t| lanx_proto::is_valid_token(t))
            .map(str::to_owned),
        _ => None,
    };
    let authenticated = match token {
        Some(token) => {
            let s = Arc::clone(shared);
            let id = agent_id.clone();
            let ip = peer.ip();
            tokio::task::spawn_blocking(move || authenticate(&s, ip, &id, &token))
                .await
                .unwrap_or(false)
        }
        None => {
            shared.limiter.reject(peer.ip(), &agent_id);
            false
        }
    };
    if !authenticated {
        let _ = tokio::time::timeout(
            hs_timeout,
            write_ack_error_async(io, 401, "unauthorized", &[]),
        )
        .await;
        io.drain_body(content_length).await;
        return;
    }
    if content_length_count == 0 {
        let _ = tokio::time::timeout(
            hs_timeout,
            write_ack_error_async(io, 411, "length required", &[]),
        )
        .await;
        return;
    }
    let Ok(length) = usize::try_from(content_length) else {
        let _ = tokio::time::timeout(
            shared.options.idle_timeout,
            write_ack_error_async(io, 413, "payload too large", &[]),
        )
        .await;
        return;
    };
    let Some(_guard) = reserve_for(length, &shared.budget) else {
        let _ = tokio::time::timeout(
            shared.options.idle_timeout,
            write_ack_error_async(io, 503, "server busy", &[]),
        )
        .await;
        io.drain_body(content_length).await;
        return;
    };
    let mut body = vec![0u8; length];
    if length > 0
        && !matches!(
            tokio::time::timeout(shared.options.idle_timeout, io.read_exact(&mut body)).await,
            Ok(Ok(()))
        )
    {
        return;
    }
    let report: AgentReport = match serde_json::from_slice(&body) {
        Ok(report) => report,
        Err(_) => {
            let _ = tokio::time::timeout(
                shared.options.idle_timeout,
                write_ack_error_async(io, 400, "bad request", &[]),
            )
            .await;
            return;
        }
    };
    if report.validate().is_err() || report.agent_id != agent_id {
        let _ = tokio::time::timeout(
            shared.options.idle_timeout,
            write_ack_error_async(io, 400, "report rejected", &[]),
        )
        .await;
        return;
    }
    let s = Arc::clone(shared);
    let report_res = tokio::task::spawn_blocking(move || (s.on_report)(&report)).await;
    match report_res {
        Ok(Ok(report_ack)) => match report_ack_to_proto(report_ack) {
            Some(ack) => {
                let ack_body =
                    serde_json::to_vec(&ack).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
                let head = http::format_http_response_head(200, ack_body.len(), &[]);
                let _ = tokio::time::timeout(
                    shared.options.idle_timeout,
                    io.write_all_and_flush(head.as_bytes(), &ack_body),
                )
                .await;
            }
            None => {
                let _ = tokio::time::timeout(
                    shared.options.idle_timeout,
                    write_ack_error_async(io, 500, "report rejected", &[]),
                )
                .await;
            }
        },
        _ => {
            let _ = tokio::time::timeout(
                shared.options.idle_timeout,
                write_ack_error_async(io, 500, "report rejected", &[]),
            )
            .await;
        }
    }
}

async fn handle_http_app_async(
    io: &mut AsyncConn,
    request: &RequestHead,
    content_length: u64,
    shared: &Arc<ServerShared>,
    peer: SocketAddr,
    is_tls: bool,
    app: HttpAppFn,
) {
    let idle = shared.options.idle_timeout;
    if request.method == "GET" && content_length != 0 {
        let _ =
            tokio::time::timeout(idle, write_ack_error_async(io, 400, "bad request", &[])).await;
        return;
    }
    let Ok(length) = usize::try_from(content_length) else {
        let _ = tokio::time::timeout(
            idle,
            write_ack_error_async(io, 413, "payload too large", &[]),
        )
        .await;
        return;
    };
    let Some(guard) = reserve_for(length, &shared.budget) else {
        let _ =
            tokio::time::timeout(idle, write_ack_error_async(io, 503, "server busy", &[])).await;
        io.drain_body(content_length).await;
        return;
    };
    let mut body = vec![0u8; length];
    if length > 0
        && !matches!(
            tokio::time::timeout(idle, io.read_exact(&mut body)).await,
            Ok(Ok(()))
        )
    {
        return;
    }
    let http_request = HttpRequest {
        method: request.method.clone(),
        path: request.path.clone(),
        query: request.query.clone(),
        headers: request
            .headers
            .entries()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect(),
        body,
        peer,
        is_tls,
    };
    let Ok(response) = tokio::task::spawn_blocking(move || (app)(&http_request)).await else {
        drop(guard);
        return;
    };
    let (status, content_type, headers, resp_body, release) = response.into_parts();
    let _release = http::ReleaseOnDrop::new(release);
    let head = http::format_app_response_head(status, &content_type, &headers, resp_body.len());
    let _ = tokio::time::timeout(idle, io.write_all_and_flush(head.as_bytes(), &resp_body)).await;
    drop(_release);
    drop(guard);
}

/// 判断 accept 错误是否属于文件描述符或缓冲区耗尽的瞬时错误，判断依据为平台原始错误码
/// Tell whether an accept error is a transient file descriptor or buffer exhaustion error, judged by the platform raw error code
fn is_transient_accept_error(error: &io::Error) -> bool {
    let Some(code) = error.raw_os_error() else {
        return false;
    };
    #[cfg(windows)]
    {
        matches!(code, 10024 | 10055)
    }
    #[cfg(target_os = "linux")]
    {
        matches!(code, 24 | 23 | 105)
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ))]
    {
        matches!(code, 24 | 23 | 55)
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        ))
    ))]
    {
        matches!(code, 24 | 23)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = code;
        false
    }
}

/// 尝试占用一个连接名额，达到 max_connections 时返回 None
/// Try to take a connection slot, returning None once max_connections is reached
fn try_acquire(shared: &Arc<ServerShared>) -> Option<ConnGuard> {
    let mut current = shared.active.load(Ordering::Acquire);
    loop {
        if current >= shared.options.max_connections {
            return None;
        }
        match shared.active.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                return Some(ConnGuard {
                    shared: Arc::clone(shared),
                });
            }
            Err(actual) => current = actual,
        }
    }
}

/// 处理一条新接受的连接：从 accept 时刻起以 handshake_timeout 为绝对截止时间，TLS 端口先完成握手，再按端口类型分派
/// Handle one newly accepted connection: the absolute deadline is handshake_timeout from the accept moment, the TLS port completes its handshake first, then dispatch by port kind
fn handle_accepted(
    tcp: TcpStream,
    peer: SocketAddr,
    shared: Arc<ServerShared>,
    tls: Option<TlsServer>,
    handshake_deadline: Instant,
) {
    let _ = tcp.set_nodelay(true);
    let mut timed = TimedTcp::new(tcp);
    timed.set_deadline(Some(handshake_deadline));
    #[cfg(feature = "tls")]
    if let Some(tls) = tls {
        match crate::tls::accept(timed, tls.0) {
            Ok(stream) => serve_http_only(ConnIo::new(stream), shared, peer),
            Err(_) => return,
        }
        return;
    }
    #[cfg(not(feature = "tls"))]
    let _ = (tls, peer);
    #[cfg(feature = "tls")]
    let _ = peer;
    serve_plain_stream(ConnIo::new(Stream::plain_timed(timed)), shared, peer);
}

/// 读取连接最前面的 4 个字节，用于区分 HTTP 与 TCP 帧；对端关闭时返回 None
/// Read the first 4 bytes of a connection to distinguish HTTP from TCP frames; returns None when the peer closes
fn read_prefix<R: Read>(reader: &mut R) -> io::Result<Option<[u8; 4]>> {
    let mut prefix = [0u8; 4];
    let mut filled = 0;
    while filled < 4 {
        match reader.read(&mut prefix[filled..]) {
            Ok(0) => return Ok(None),
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(Some(prefix))
}

/// 判断前 4 字节是否可能是 TCP 帧长度前缀：不超过硬上限的声明按帧处理，其余按 HTTP 处理
/// Decide whether the first 4 bytes can be a TCP frame length prefix: declarations within the hard limit are frames, everything else is HTTP
fn looks_like_frame_prefix(prefix: [u8; 4]) -> bool {
    u64::from(u32::from_be_bytes(prefix)) <= HARD_MAX_MESSAGE_BYTES as u64
}

/// 处理明文连接：按前 4 字节分派到 TCP 帧或 HTTP/WebSocket
/// Handle a plain connection: dispatch to TCP frames or HTTP/WebSocket based on the first 4 bytes
fn serve_plain_stream(mut io: ConnIo, shared: Arc<ServerShared>, peer: SocketAddr) {
    let prefix = match read_prefix(&mut io) {
        Ok(Some(prefix)) => prefix,
        _ => return,
    };
    if looks_like_frame_prefix(prefix) {
        handle_tcp(io, prefix, shared, peer);
    } else {
        handle_http(io, &prefix, shared, peer, false);
    }
}

/// 处理 TLS 连接：TLS 端口只接受 HTTP 请求与 WebSocket 升级，其它前缀直接断开
/// Handle a TLS connection: the TLS port accepts only HTTP requests and WebSocket upgrades and closes on other prefixes
#[cfg(feature = "tls")]
fn serve_http_only(mut io: ConnIo, shared: Arc<ServerShared>, peer: SocketAddr) {
    let prefix = match read_prefix(&mut io) {
        Ok(Some(prefix)) => prefix,
        _ => return,
    };
    if looks_like_frame_prefix(prefix) {
        return;
    }
    handle_http(io, &prefix, shared, peer, true);
}

/// 写入通用 JSON 错误响应，错误体只含静态文案和当前时间
/// Write a generic JSON error response whose body holds only static text and the current time
fn write_ack_error<W: Write>(
    writer: &mut W,
    status: u16,
    message: &'static str,
    extra_headers: &[(&str, &str)],
) -> io::Result<()> {
    let ack = Ack::err(now_ms(), message);
    let body = serde_json::to_vec(&ack).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    http::write_http_response(writer, status, &body, extra_headers)
}

/// 处理一个已解析的 HTTP 请求：健康检查、方法/路径路由、WebSocket 升级、鉴权上报或交给 HTTP App
/// Handle one parsed HTTP request: health check, method/path routing, WebSocket upgrade, authenticated reporting or the HTTP app
fn handle_http(
    mut io: ConnIo,
    prefix: &[u8; 4],
    shared: Arc<ServerShared>,
    peer: SocketAddr,
    is_tls: bool,
) {
    let head = match http::read_head(&mut io, prefix, MAX_HTTP_HEADER_BYTES) {
        Ok(head) => head,
        Err(HeadError::TooLarge) => {
            io.set_deadline(Some(deadline_after(shared.options.handshake_timeout)));
            let _ = write_ack_error(&mut io, 431, "request header fields too large", &[]);
            return;
        }
        Err(_) => return,
    };
    let request = match http::parse_request_head(&head) {
        Ok(request) => request,
        Err(http::ParseError::VersionNotSupported) => {
            io.set_deadline(Some(deadline_after(shared.options.handshake_timeout)));
            let _ = write_ack_error(&mut io, 505, "http version not supported", &[]);
            return;
        }
        Err(_) => {
            io.set_deadline(Some(deadline_after(shared.options.handshake_timeout)));
            let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            return;
        }
    };
    let is_ws_upgrade =
        request.method == "GET" && request.headers.contains_token("upgrade", "websocket");
    if !is_ws_upgrade {
        // 请求头已在握手截止时间内读完，后续普通 HTTP 响应与正文读取从新阶段重新计时
        // Headers have been read within the handshake deadline; later plain HTTP responses and body reads start a new timing stage
        io.set_deadline(Some(deadline_after(shared.options.handshake_timeout)));
    }
    for name in [
        "authorization",
        AGENT_ID_HEADER,
        "content-length",
        "host",
        "upgrade",
        "connection",
    ] {
        if request.headers.count(name) > 1 {
            let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            return;
        }
    }
    if request.headers.count("host") != 1 {
        let _ = write_ack_error(&mut io, 400, "bad request", &[]);
        return;
    }
    if request.headers.count("transfer-encoding") > 0 {
        let _ = write_ack_error(&mut io, 400, "bad request", &[]);
        return;
    }
    let content_length_count = request.headers.count("content-length");
    let content_length = if content_length_count == 0 {
        0
    } else {
        let Some(value) = request.headers.first("content-length") else {
            let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            return;
        };
        match http::parse_content_length(value) {
            Some(length) => length,
            None => {
                let _ = write_ack_error(&mut io, 400, "bad request", &[]);
                return;
            }
        }
    };
    if content_length > shared.options.max_message_bytes as u64 {
        let _ = write_ack_error(&mut io, 413, "payload too large", &[]);
        return;
    }
    if is_ws_upgrade {
        handle_ws_upgrade(io, &request, shared, peer);
        return;
    }
    if request.path == HEALTH_PATH {
        if request.query.is_some() {
            let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            return;
        }
        if request.method != "GET" {
            let _ = write_ack_error(&mut io, 405, "method not allowed", &[("Allow", "GET")]);
            return;
        }
        if content_length != 0 {
            let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            return;
        }
        let _ = http::write_http_response(&mut io, 200, http::HEALTH_BODY.as_bytes(), &[]);
        return;
    }
    if request.path == REPORT_PATH {
        if request.query.is_some() {
            let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            return;
        }
        if request.method != "POST" {
            let _ = write_ack_error(&mut io, 405, "method not allowed", &[("Allow", "POST")]);
            return;
        }
        handle_http_report(
            &mut io,
            &request,
            content_length,
            content_length_count,
            &shared,
            peer,
        );
        return;
    }
    match shared.app.as_ref() {
        Some(app)
            if request.method == "GET"
                || request.method == "POST"
                || request.method == "DELETE" =>
        {
            handle_http_app(
                &mut io,
                &request,
                content_length,
                &shared,
                peer,
                is_tls,
                app,
            );
        }
        Some(_) => {
            let _ = http::write_http_response(
                &mut io,
                405,
                METHOD_NOT_ALLOWED_BODY.as_bytes(),
                &[("Allow", "GET, POST, DELETE")],
            );
        }
        None => {
            // 未配置 app 时保持旧行为：带查询串的未知路由按格式错误返回 400
            // Without an app the legacy behavior is kept: unknown routes with a query string return 400 as a format error
            if request.query.is_some() {
                let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            } else {
                let _ = write_ack_error(&mut io, 404, "not found", &[]);
            }
        }
    }
}

/// 读取 HTTP App 请求正文并在途预算守卫下调用 app、写出响应
/// Read the HTTP app request body, call the app while holding the in-flight budget guard and write the response
fn handle_http_app(
    io: &mut ConnIo,
    request: &RequestHead,
    content_length: u64,
    shared: &Arc<ServerShared>,
    peer: SocketAddr,
    is_tls: bool,
    app: &HttpAppFn,
) {
    if request.method == "GET" && content_length != 0 {
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let _ = write_ack_error(io, 400, "bad request", &[]);
        return;
    }
    let Ok(length) = usize::try_from(content_length) else {
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let _ = write_ack_error(io, 413, "payload too large", &[]);
        return;
    };
    // 单个请求正文从开始读取起的 idle_timeout 内必须完成，预算守卫覆盖读取、调用 app 与写响应
    // One request body must complete within idle_timeout from the start of reading; the budget guard covers reading, the app call and writing the response
    io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
    let Some(guard) = reserve_for(length, &shared.budget) else {
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let _ = write_ack_error(io, 503, "server busy", &[]);
        // 预算不足时写完 503 后按有界预算丢弃剩余请求体，降低直接关闭触发 RST 的概率
        // After writing the 503 on an insufficient budget, discard the remaining request body within a bounded budget to reduce the chance of an RST from closing immediately
        drain_request_body(io, content_length);
        return;
    };
    let mut body = vec![0u8; length];
    if length > 0 && io.read_exact(&mut body).is_err() {
        return;
    }
    let http_request = HttpRequest {
        method: request.method.clone(),
        path: request.path.clone(),
        query: request.query.clone(),
        headers: request
            .headers
            .entries()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect(),
        body,
        peer,
        is_tls,
    };
    let response = (app)(&http_request);
    io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
    // 响应按值交给写出函数，释放回调在响应写完或写失败后随响应释放
    // Hand the response to the writer by value; the release callback drops with the response after the write finishes or fails
    let _ = http::write_app_response(io, response);
    drop(guard);
}

/// 认证失败后写出并刷新完整 401 响应，再在预算内丢弃少量请求体后关闭
/// After an authentication failure, write and flush the complete 401 response, then discard a bounded amount of request body before closing
fn finish_http_unauthorized(io: &mut ConnIo, declared_length: u64) {
    let _ = write_ack_error(io, 401, "unauthorized", &[]);
    drain_request_body(io, declared_length);
}

/// 在 16 KiB 与 200 ms 预算内丢弃请求体，降低直接关闭触发 RST 导致 401 不可达的概率
/// Discard the request body within a 16 KiB and 200 ms budget to reduce the chance that closing immediately sends an RST that makes the 401 unreachable
fn drain_request_body(io: &mut ConnIo, declared_length: u64) {
    if declared_length == 0 {
        return;
    }
    let target =
        usize::try_from(declared_length.min(DRAIN_MAX_BYTES as u64)).unwrap_or(DRAIN_MAX_BYTES);
    io.set_deadline(Some(deadline_after(DRAIN_BUDGET)));
    let mut remaining = target;
    let mut buffer = [0u8; 4096];
    while remaining > 0 {
        let want = remaining.min(buffer.len());
        match io.read(&mut buffer[..want]) {
            Ok(0) => break,
            Ok(read) => remaining -= read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

/// 在 HTTP 上报路径上先鉴权再读正文：校验鉴权头与 agent 头，读取并验证正文后转交上报回调
/// On the HTTP report path, authenticate before reading the body: validate the auth and agent headers, read and validate the body, then hand it to the report callback
fn handle_http_report(
    io: &mut ConnIo,
    request: &RequestHead,
    content_length: u64,
    content_length_count: usize,
    shared: &Arc<ServerShared>,
    peer: SocketAddr,
) {
    let authorization: Vec<&str> = request.headers.values("authorization").collect();
    let agent_ids: Vec<&str> = request.headers.values(AGENT_ID_HEADER).collect();
    let agent_id = match agent_ids.as_slice() {
        [single] if lanx_proto::is_valid_agent_id(single) => *single,
        _ => {
            finish_http_unauthorized(io, content_length);
            return;
        }
    };
    let token = match authorization.as_slice() {
        [single] => lanx_proto::parse_bearer_header_value(single)
            .filter(|token| lanx_proto::is_valid_token(token)),
        _ => None,
    };
    let authenticated = match token {
        Some(token) => authenticate(shared, peer.ip(), agent_id, token),
        None => {
            shared.limiter.reject(peer.ip(), agent_id);
            false
        }
    };
    if !authenticated {
        finish_http_unauthorized(io, content_length);
        return;
    }
    if content_length_count == 0 {
        let _ = write_ack_error(io, 411, "length required", &[]);
        return;
    }
    let Ok(length) = usize::try_from(content_length) else {
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let _ = write_ack_error(io, 413, "payload too large", &[]);
        return;
    };
    // 单个 HTTP 正文从开始读取起的 idle_timeout 内必须完成，期间不重置期限
    // One HTTP body must complete within idle_timeout from the start of reading without resetting the deadline during the read
    io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
    let Some(_guard) = reserve_for(length, &shared.budget) else {
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let _ = write_ack_error(io, 503, "server busy", &[]);
        // 预算不足时写完 503 后按有界预算丢弃剩余请求体，降低直接关闭触发 RST 的概率
        // After writing the 503 on an insufficient budget, discard the remaining request body within a bounded budget to reduce the chance of an RST from closing immediately
        drain_request_body(io, content_length);
        return;
    };
    let mut body = vec![0u8; length];
    if length > 0 && io.read_exact(&mut body).is_err() {
        return;
    }
    let report: AgentReport = match serde_json::from_slice(&body) {
        Ok(report) => report,
        Err(_) => {
            io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
            let _ = write_ack_error(io, 400, "bad request", &[]);
            return;
        }
    };
    if report.validate().is_err() {
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let _ = write_ack_error(io, 400, "report rejected", &[]);
        return;
    }
    if report.agent_id != agent_id {
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let _ = write_ack_error(io, 400, "report rejected", &[]);
        return;
    }
    match (shared.on_report)(&report) {
        Ok(report_ack) => {
            io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
            match report_ack_to_proto(report_ack) {
                Some(ack) => {
                    let body =
                        serde_json::to_vec(&ack).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
                    let _ = http::write_http_response(io, 200, &body, &[]);
                }
                None => {
                    let _ = write_ack_error(io, 500, "report rejected", &[]);
                }
            }
        }
        Err(_) => {
            io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
            let _ = write_ack_error(io, 500, "report rejected", &[]);
        }
    }
}

/// 完成 WebSocket 握手并在同一连接上处理后续消息
/// Complete the WebSocket handshake and handle subsequent messages on the same connection
fn handle_ws_upgrade(
    mut io: ConnIo,
    request: &RequestHead,
    shared: Arc<ServerShared>,
    peer: SocketAddr,
) {
    let accept = match ws::server_handshake_accept(request) {
        Ok(accept) => accept,
        Err(ServerHandshakeError::VersionUnsupported) => {
            let _ = write_ack_error(
                &mut io,
                426,
                "upgrade required",
                &[("Sec-WebSocket-Version", "13")],
            );
            return;
        }
        Err(ServerHandshakeError::BadRequest) => {
            let _ = write_ack_error(&mut io, 400, "bad request", &[]);
            return;
        }
    };
    if ws::write_server_handshake(&mut io, &accept).is_err() {
        return;
    }
    serve_websocket(io, shared, peer);
}

/// 按声明长度占用在途预算：长度为声明长度两倍加 64 KiB 固定开销
/// Reserve in-flight budget for a declared length: twice the length plus a fixed 64 KiB overhead
fn reserve_for(declared_len: usize, budget: &Arc<InflightBudget>) -> Option<InflightGuard> {
    let bytes = InflightBudget::reservation_for(declared_len)?;
    budget.try_reserve(bytes)
}

/// 在限速器的同一临界区内完成封禁检查、鉴权调用与失败或成功计数
/// Complete the block check, authentication call and failure or success accounting inside one critical section of the limiter
fn authenticate(shared: &ServerShared, ip: IpAddr, agent_id: &str, token: &str) -> bool {
    shared.limiter.attempt(ip, agent_id, token, &shared.auth)
}

/// 已认证连接上一份上报的处理结果
/// Outcome of handling one report on an authenticated connection
enum ReportDecision {
    /// 回执后保持连接，用于成功与上报回调返回 Err 的情况
    /// Keep the connection after the acknowledgement, used for success and for a report callback returning Err
    KeepConnection(Ack),
    /// 数据校验失败或 agent_id 不一致，按协议违规回执后断开
    /// Validation failed or agent_id did not match; acknowledge as a protocol violation and then disconnect
    RejectAndClose(Ack),
}

/// 在已认证连接上处理一份上报：先校验数据范围，再校验 agent_id 等于已认证值，最后调用上报回调
/// Handle one report on an authenticated connection: validate ranges first, then check that agent_id equals the authenticated value, and finally call the report callback
fn process_report(
    report: AgentReport,
    authenticated_agent_id: &str,
    shared: &ServerShared,
) -> ReportDecision {
    if report.validate().is_err() {
        return ReportDecision::RejectAndClose(Ack::err(now_ms(), "report rejected"));
    }
    if report.agent_id != authenticated_agent_id {
        return ReportDecision::RejectAndClose(Ack::err(now_ms(), "report rejected"));
    }
    match (shared.on_report)(&report) {
        Ok(report_ack) => ReportDecision::KeepConnection(
            report_ack_to_proto(report_ack)
                .unwrap_or_else(|| Ack::err(now_ms(), "report rejected")),
        ),
        Err(_) => ReportDecision::KeepConnection(Ack::err(now_ms(), "report rejected")),
    }
}

/// 把上报回调返回的确认内容转换为协议确认并校验动作列表，动作不合法时返回 None
/// Convert the report callback acknowledgement into a protocol acknowledgement and validate its action list; returns None when the actions are invalid
fn report_ack_to_proto(report_ack: ReportAck) -> Option<Ack> {
    let ack = Ack::ok_with_actions(
        report_ack.server_time_ms,
        report_ack.actions,
        report_ack.actions_revision,
    )
    .with_report_interval(report_ack.report_interval_seconds)
    .with_next_report_delay(report_ack.next_report_delay_ms);
    ack.validate().ok().map(|()| ack)
}

/// 在 TCP 长连接上写出一帧服务端消息
/// Write one server message frame on a TCP long connection
fn send_server_message_tcp(io: &mut ConnIo, message: &ServerMessage) -> Result<(), ConnectError> {
    let payload = frame::encode_server_message(message, HARD_MAX_MESSAGE_BYTES)?;
    frame::write_frame(io, &payload, HARD_MAX_MESSAGE_BYTES)
}

/// 在 WebSocket 连接上写出一条服务端文本消息
/// Write one server text message on a WebSocket connection
fn send_server_message_ws(io: &mut ConnIo, message: &ServerMessage) -> Result<(), ConnectError> {
    let payload = frame::encode_server_message(message, HARD_MAX_MESSAGE_BYTES)?;
    ws::write_ws_frame(io, true, ws::opcode::TEXT, &payload, false)
        .map_err(|error| error.into_connect_error("failed to write a websocket frame"))
}

/// 预算化帧读取的结果
/// Result of a budgeted frame read
enum FrameRead {
    /// 读取成功，预算守卫随载荷返回
    /// Read succeeded, with the budget guard returned alongside the payload
    Payload(Vec<u8>, InflightGuard),
    /// 声明长度超过上限
    /// Declared length exceeds the limit
    TooLarge,
    /// 在途预算不足
    /// In-flight budget is insufficient
    OverBudget,
    /// 对端关闭、超时或 I/O 失败
    /// Peer closed, timed out or I/O failed
    Closed,
}

/// 读取一帧：先校验长度上限，再按声明长度两倍加 64 KiB 占用在途预算，预算守卫由调用方持有到处理结束
/// Read one frame: validate the length limit first, reserve twice the declared length plus a 64 KiB overhead, and leave the budget guard with the caller until processing ends
fn read_frame_budgeted<R: Read>(
    reader: &mut R,
    prefix: Option<[u8; 4]>,
    max: usize,
    budget: &Arc<InflightBudget>,
) -> FrameRead {
    let length = match frame::read_frame_header(reader, prefix, max) {
        Ok(length) => length,
        Err(FrameError::TooLarge) => return FrameRead::TooLarge,
        Err(FrameError::Io(_)) | Err(FrameError::Eof) => return FrameRead::Closed,
    };
    let Some(guard) = reserve_for(length, budget) else {
        return FrameRead::OverBudget;
    };
    match frame::read_frame_payload(reader, length) {
        Ok(payload) => FrameRead::Payload(payload, guard),
        Err(_) => FrameRead::Closed,
    }
}

/// 处理明文 TCP 长连接：预认证单帧上限 16 KiB，认证成功后切换到 max_message_bytes 与空闲超时
/// Handle a plain TCP long connection: pre-authentication frames are limited to 16 KiB, and after authentication the limit switches to max_message_bytes with the idle timeout applied
fn handle_tcp(mut io: ConnIo, prefix: [u8; 4], shared: Arc<ServerShared>, peer: SocketAddr) {
    let (first, first_guard) = match read_frame_budgeted(
        &mut io,
        Some(prefix),
        PRE_AUTH_MAX_MESSAGE_BYTES,
        &shared.budget,
    ) {
        FrameRead::Payload(payload, guard) => (payload, guard),
        _ => return,
    };
    let agent_id = match frame::decode_client_message(&first) {
        Ok(ClientMessage::Auth {
            agent_id, token, ..
        }) => {
            if !lanx_proto::is_valid_agent_id(&agent_id) {
                let _ = send_server_message_tcp(
                    &mut io,
                    &ServerMessage::Auth(Ack::err(now_ms(), "unauthorized")),
                );
                return;
            }
            if authenticate(&shared, peer.ip(), &agent_id, &token) {
                if send_server_message_tcp(&mut io, &ServerMessage::Auth(Ack::ok(now_ms())))
                    .is_err()
                {
                    return;
                }
                agent_id
            } else {
                let _ = send_server_message_tcp(
                    &mut io,
                    &ServerMessage::Auth(Ack::err(now_ms(), "unauthorized")),
                );
                return;
            }
        }
        Ok(_) => {
            let _ = send_server_message_tcp(
                &mut io,
                &ServerMessage::Error {
                    message: "authentication required".to_owned(),
                },
            );
            return;
        }
        Err(_) => {
            let _ = send_server_message_tcp(
                &mut io,
                &ServerMessage::Error {
                    message: "protocol error".to_owned(),
                },
            );
            return;
        }
    };
    drop(first_guard);
    loop {
        // 单条 TCP 帧从开始读取起以 idle_timeout 为绝对截止时间，读完一条后再为下一条重新计时
        // One TCP frame must complete within idle_timeout from the start of reading; the next frame gets a fresh deadline after this one finishes
        io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        let (payload, _guard) = match read_frame_budgeted(
            &mut io,
            None,
            shared.options.max_message_bytes,
            &shared.budget,
        ) {
            FrameRead::Payload(payload, guard) => (payload, guard),
            FrameRead::TooLarge => {
                let _ = send_server_message_tcp(
                    &mut io,
                    &ServerMessage::Error {
                        message: "message too large".to_owned(),
                    },
                );
                return;
            }
            FrameRead::OverBudget => {
                // 超预算的帧体可能尚未读取，直接关闭连接以避免在未读数据上触发 RST
                // The over-budget frame body may still be unread, so close the connection directly to avoid an RST on unread data
                return;
            }
            FrameRead::Closed => return,
        };
        match frame::decode_client_message(&payload) {
            Ok(ClientMessage::Report { report }) => {
                match process_report(report, &agent_id, &shared) {
                    ReportDecision::KeepConnection(ack) => {
                        if send_server_message_tcp(&mut io, &ServerMessage::Ack(ack)).is_err() {
                            return;
                        }
                    }
                    ReportDecision::RejectAndClose(ack) => {
                        let _ = send_server_message_tcp(&mut io, &ServerMessage::Ack(ack));
                        return;
                    }
                }
            }
            Ok(ClientMessage::Auth { .. }) => {
                let _ = send_server_message_tcp(
                    &mut io,
                    &ServerMessage::Error {
                        message: "protocol error".to_owned(),
                    },
                );
                return;
            }
            Err(_) => {
                let _ = send_server_message_tcp(
                    &mut io,
                    &ServerMessage::Error {
                        message: "protocol error".to_owned(),
                    },
                );
                return;
            }
        }
    }
}

/// 处理 WebSocket 连接：预认证消息上限 16 KiB，先完成 Auth 再切换到 max_message_bytes 与空闲超时
/// Handle a WebSocket connection: pre-authentication messages are limited to 16 KiB, Auth completes first, then the limit switches to max_message_bytes with the idle timeout applied
fn serve_websocket(mut io: ConnIo, shared: Arc<ServerShared>, peer: SocketAddr) {
    let mut reader = WsMessageReader::new(PRE_AUTH_MAX_MESSAGE_BYTES);
    let mut authenticated: Option<String> = None;
    loop {
        if authenticated.is_some() && !reader.is_message_in_progress() {
            // 单条 WS 消息从开始读取起以 idle_timeout 为绝对截止时间；分片与穿插控制帧不重置该期限
            // One WS message must complete within idle_timeout from the start of reading; fragments and interleaved control frames do not reset that deadline
            io.set_deadline(Some(deadline_after(shared.options.idle_timeout)));
        }
        let (message, guard) = match reader.read_message(&mut io, true, Some(&shared.budget)) {
            Ok(pair) => pair,
            Err(WsError::TooLarge) => {
                ws::send_close(&mut io, 1009, false);
                return;
            }
            Err(WsError::InvalidUtf8) => {
                ws::send_close(&mut io, 1007, false);
                return;
            }
            Err(WsError::BinaryNotSupported) => {
                ws::send_close(&mut io, 1003, false);
                return;
            }
            Err(WsError::Protocol(_)) => {
                ws::send_close(&mut io, 1002, false);
                return;
            }
            Err(WsError::OverBudget) => {
                // 超预算的消息体可能尚未读取，直接关闭连接以避免在未读数据上触发 RST
                // The over-budget message body may still be unread, so close the connection directly to avoid an RST on unread data
                return;
            }
            Err(_) => return,
        };
        let _guard = guard;
        match message {
            WsMessage::Ping(payload) => {
                if ws::write_ws_frame(&mut io, true, ws::opcode::PONG, &payload, false).is_err() {
                    return;
                }
            }
            WsMessage::Pong(_) => {}
            WsMessage::Close(payload) => {
                let reply: Vec<u8> = if payload.len() >= 2 {
                    payload[..2].to_vec()
                } else {
                    Vec::new()
                };
                let _ = ws::write_ws_frame(&mut io, true, ws::opcode::CLOSE, &reply, false);
                return;
            }
            WsMessage::Text(data) => {
                let message = match frame::decode_client_message(&data) {
                    Ok(message) => message,
                    Err(_) => {
                        let _ = send_server_message_ws(
                            &mut io,
                            &ServerMessage::Error {
                                message: "protocol error".to_owned(),
                            },
                        );
                        return;
                    }
                };
                match message {
                    ClientMessage::Auth {
                        agent_id, token, ..
                    } => {
                        if authenticated.is_some() {
                            let _ = send_server_message_ws(
                                &mut io,
                                &ServerMessage::Error {
                                    message: "protocol error".to_owned(),
                                },
                            );
                            return;
                        }
                        if !lanx_proto::is_valid_agent_id(&agent_id) {
                            let _ = send_server_message_ws(
                                &mut io,
                                &ServerMessage::Auth(Ack::err(now_ms(), "unauthorized")),
                            );
                            return;
                        }
                        if authenticate(&shared, peer.ip(), &agent_id, &token) {
                            let ack = ServerMessage::Auth(Ack::ok(now_ms()));
                            if send_server_message_ws(&mut io, &ack).is_err() {
                                return;
                            }
                            authenticated = Some(agent_id);
                            reader = WsMessageReader::new(shared.options.max_message_bytes);
                        } else {
                            let ack = ServerMessage::Auth(Ack::err(now_ms(), "unauthorized"));
                            let _ = send_server_message_ws(&mut io, &ack);
                            return;
                        }
                    }
                    ClientMessage::Report { report } => {
                        let Some(agent_id) = authenticated.as_deref() else {
                            let _ = send_server_message_ws(
                                &mut io,
                                &ServerMessage::Error {
                                    message: "authentication required".to_owned(),
                                },
                            );
                            return;
                        };
                        match process_report(report, agent_id, &shared) {
                            ReportDecision::KeepConnection(ack) => {
                                if send_server_message_ws(&mut io, &ServerMessage::Ack(ack))
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            ReportDecision::RejectAndClose(ack) => {
                                let _ = send_server_message_ws(&mut io, &ServerMessage::Ack(ack));
                                return;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
