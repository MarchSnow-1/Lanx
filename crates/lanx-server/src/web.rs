//! Web 处理器：后台登录与会话 API、只读数据 API 与静态资源转发
//! 所有后台响应都不缓存，错误只返回固定代号，内部错误细节只按类别写入日志
//!
//! Web handler: dashboard login and session API, read-only data API and static asset forwarding
//! Every dashboard response is non-cacheable, errors only return fixed codes, and internal error details are only logged by category

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use lanx_connect::{HttpAppFn, HttpRequest, HttpResponse};
use lanx_db::{AgentMetadata, AgentMetadataInput, AgentSummary, DdnsProfile, ServiceTarget, Store};
use lanx_proto::{
    MAX_INTERFACE_LEN, Metrics, is_valid_agent_id, is_valid_service_id, token_digest,
};
use serde::{Deserialize, Serialize};

use crate::budget::{MAX_WEB_RESPONSE_BYTES, ResponseBudget};
use crate::config::is_valid_admin_username;
use crate::day::{MILLIS_PER_DAY, format_day, inclusive_days, parse_day, shift_day, utc_day};
use crate::ingest::{db_error_category, server_now_ms};
use crate::mfa::{
    AuthPolicy, ChallengeKind, ChallengeStore, StoredPasskey, TOTP_ENABLED_SETTING_KEY,
    TOTP_SECRET_SETTING_KEY, base64url_decode, base64url_encode, build_otpauth_uri,
    generate_totp_secret, load_auth_policy, load_passkeys, load_totp_enabled, load_totp_secret,
    save_auth_policy, save_passkeys, verify_passkey_assertion, verify_passkey_registration,
    verify_totp_code,
};
use crate::random::random_hex;
use crate::rate_limit::RequestLimiter;
use crate::services::{actions_revision, bump_actions_revision, service_applies};
use crate::session::{
    AdminCredentials, LoginLimiter, LoginOutcome, PendingLoginStore, SessionStore,
    clear_cookie_value, extract_session_id, generate_login_token, generate_session_id,
    hash_admin_password, is_valid_admin_password_hash, remaining_seconds, session_cookie_value,
};
use crate::static_files::{StaticServer, decode_component};

/// 后台 API 的路径前缀
/// Path prefix of the dashboard API
pub const API_PREFIX: &str = "/api/v1";

/// 登录与退出请求体的字节上限
/// Byte limit of login and logout request bodies
pub const MAX_AUTH_BODY_BYTES: usize = 4096;

/// 管理 API 请求体的字节上限
/// Byte limit of admin API request bodies
pub const MAX_ADMIN_BODY_BYTES: usize = 64 * 1024;

/// 历史查询的默认条数
/// Default entry count of a history query
pub const DEFAULT_HISTORY_LIMIT: usize = 120;

/// 历史查询允许的最大条数
/// Maximum entry count allowed in a history query
pub const MAX_HISTORY_LIMIT: usize = 1000;

/// API JSON 响应正文的硬上限（8 MiB），history 超限时截断较旧条目
/// Hard byte limit of an API JSON response body (8 MiB); history truncates older entries when it is exceeded
pub const MAX_API_JSON_BYTES: usize = 8 * 1024 * 1024;

/// 公开历史响应在数据库读取侧的字节上限（2 MiB）
/// Byte limit on the database read side of a public history response (2 MiB)
pub const MAX_PUBLIC_HISTORY_BYTES: usize = 2 * 1024 * 1024;

/// 保留的设置键：管理员用户名，不通过 settings API 暴露
/// Reserved settings key for the admin username, not exposed through the settings API
pub const ADMIN_USERNAME_SETTING_KEY: &str = "admin_username";

/// 保留的设置键：管理员口令哈希，不通过 settings API 暴露
/// Reserved settings key for the admin password hash, not exposed through the settings API
pub const ADMIN_PASSWORD_HASH_SETTING_KEY: &str = "admin_password_hash";

/// 公开 API 限速窗口长度（60 秒）
/// Length of the public API rate limit window (60 seconds)
pub const PUBLIC_RATE_WINDOW_MS: u64 = 60_000;

/// 单个 IP 在一个窗口内允许的公开 API 请求数
/// Requests allowed from one IP within one window
pub const PUBLIC_RATE_MAX_REQUESTS: u32 = 120;

/// 公开服务状态缓存的存活时间（2 秒）
/// Lifetime of the public service status cache (2 seconds)
pub const PUBLIC_SERVICES_CACHE_TTL_MS: u64 = 2_000;

/// 公开 API 限速表的条目上限
/// Entry cap of the public API rate limit table
const PUBLIC_RATE_MAX_ENTRIES: usize = 4096;

/// 登录请求中口令的最大字节数
/// Maximum byte length of the password in a login request
pub const MAX_LOGIN_PASSWORD_BYTES: usize = 1024;

/// 流量查询允许的最大跨度天数（含首尾）
/// Maximum day span of a traffic query, including both ends
pub const MAX_TRAFFIC_SPAN_DAYS: u64 = 366;

/// 新 agent id 中随机部分的字节数，十六进制后为 16 个字符
/// Random bytes in a new agent id, giving 16 hexadecimal characters
const ADMIN_AGENT_ID_BYTES: usize = 8;

/// 新 agent token 的随机字节数，十六进制后为 64 个字符
/// Random bytes in a new agent token, giving 64 hexadecimal characters
const ADMIN_AGENT_TOKEN_BYTES: usize = 32;

/// 生成 agent id 时的碰撞重试次数
/// Number of collision retries when generating an agent id
const ADMIN_AGENT_ID_ATTEMPTS: usize = 8;

/// 服务状态汇总覆盖的 UTC 天数
/// Number of UTC days covered by the service status summary
const SERVICE_SUMMARY_DAYS: u64 = 30;

/// 服务状态汇总一次读取的最大结果行数
/// Maximum result rows read at once by the service status summary
const MAX_SERVICE_RESULT_ROWS: usize = 100_000;

/// 服务延迟时序覆盖的时间窗口（24 小时）
/// Time window covered by the service latency series (24 hours)
const SERVICE_SERIES_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;

/// 服务延迟时序的聚合桶大小（1 分钟）
/// Aggregation bucket size of the service latency series (1 minute)
const SERVICE_SERIES_BUCKET_MS: u64 = 60 * 1000;

/// 允许配置的服务目标数量上限
/// Maximum number of configured service targets
const MAX_SERVICE_TARGETS: usize = 256;

/// 单个服务目标允许覆盖的分组数上限
/// Maximum number of groups covered by one service target
const MAX_SERVICE_GROUPS: usize = 64;

/// 单个服务目标允许覆盖的 agent 数上限
/// Maximum number of agents covered by one service target
const MAX_SERVICE_AGENTS: usize = 1024;

/// 单个 agent 允许的标签数量上限
/// Maximum number of tags for one agent
const MAX_AGENT_TAGS: usize = 16;

/// 单个标签的最大字节数
/// Maximum byte length of one tag
const MAX_AGENT_TAG_LEN: usize = 32;

/// 分组名称的最大字节数
/// Maximum byte length of a group name
const MAX_AGENT_GROUP_LEN: usize = 64;

/// 备注的最大字节数
/// Maximum byte length of a note
const MAX_AGENT_NOTE_LEN: usize = 256;

/// 链接列表允许的最大条目数
/// Maximum number of entries in the links list
const MAX_LINKS: usize = 32;
const MAX_REPORT_CHANNELS: usize = 16;
pub const DEFAULT_TLS_RELOAD_INTERVAL_SECONDS: u64 = 3600;

/// 单个分组允许的成员数上限
/// Maximum number of members in one group
const MAX_GROUP_AGENTS: usize = 1024;

/// 单个 agent 允许绑定的 DDNS 配置数量上限
/// Maximum number of DDNS profiles bound to one agent
const MAX_AGENT_DDNS_PROFILES: usize = 32;

/// 一次批量删除允许的 DDNS 配置数量上限
/// Maximum number of DDNS profiles in one batch deletion
const MAX_DDNS_BATCH_DELETE: usize = 256;

type ClockFn = Arc<dyn Fn() -> u64 + Send + Sync>;

/// 后台 Web 应用的全部运行状态
/// All runtime state of the dashboard web application
pub struct WebApp {
    store: Arc<dyn Store>,
    static_server: StaticServer,
    admin: RwLock<AdminCredentials>,
    sessions: SessionStore,
    limiter: LoginLimiter,
    offline_after_seconds: Arc<AtomicU64>,
    default_web_listen: RwLock<Option<std::net::SocketAddr>>,
    default_web_tls_cert: RwLock<Option<String>>,
    default_web_tls_key: RwLock<Option<String>>,
    default_report_listen: RwLock<ReportListenAddrs>,
    reload_report_listeners: RwLock<Option<ReloadReportListenersFn>>,
    restart_server: RwLock<Option<RestartServerFn>>,
    session_ttl_seconds: u64,
    public_homepage: bool,
    online_retention_days: u64,
    revision_lock: Mutex<()>,
    public_limiter: RequestLimiter,
    public_services_cache: Mutex<Option<PublicServicesCache>>,
    clock: ClockFn,
    budget: Arc<ResponseBudget>,
    json_limit: usize,
    pending_logins: PendingLoginStore,
    mfa_challenges: ChallengeStore,
    pending_totp_secret: Mutex<Option<String>>,
}

/// 动态重载 HTTP/WS/TCP 上报监听端口的目标地址（None 表示关闭对应额外监听）
/// Target addresses for dynamically reloading HTTP/WS/TCP report listeners (None disables the listener)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReportListenAddrs {
    pub http: Option<std::net::SocketAddr>,
    pub ws: Option<std::net::SocketAddr>,
    pub tcp: Option<std::net::SocketAddr>,
}

/// 额外上报监听的可选独立 TLS 路径与热加载间隔（None 表示留空复用 WebUI TLS）
/// Optional per-listener TLS paths and reload interval for extra report listeners (None reuses WebUI TLS)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportTlsConfig {
    pub http_cert: Option<String>,
    pub http_key: Option<String>,
    pub ws_cert: Option<String>,
    pub ws_key: Option<String>,
    pub reload_interval_seconds: u64,
}

impl Default for ReportTlsConfig {
    fn default() -> Self {
        Self {
            http_cert: None,
            http_key: None,
            ws_cert: None,
            ws_key: None,
            reload_interval_seconds: DEFAULT_TLS_RELOAD_INTERVAL_SECONDS,
        }
    }
}

/// 上报监听地址重载回调，返回 Err(error_code) 时设置不落库并直接返回错误给管理端
/// Report listener reload callback; returning Err(error_code) rejects the update before persisting settings
pub type ReloadReportListenersFn =
    Arc<dyn Fn(ReportListenAddrs, ReportTlsConfig) -> Result<(), &'static str> + Send + Sync>;

/// 服务端重启回调，仅通知主循环触发优雅退出以便守护进程拉起
/// Server restart callback that notifies the main loop to exit gracefully so a supervisor can restart it
pub type RestartServerFn = Arc<dyn Fn() + Send + Sync>;

impl fmt::Debug for WebApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebApp")
            .field("admin", &self.admin)
            .field(
                "offline_after_seconds",
                &self.effective_offline_after_seconds(),
            )
            .field("session_ttl_seconds", &self.session_ttl_seconds)
            .field("public_homepage", &self.public_homepage)
            .field("online_retention_days", &self.online_retention_days)
            .field("budget", &self.budget)
            .field("json_limit", &self.json_limit)
            .finish_non_exhaustive()
    }
}

impl WebApp {
    /// 使用存储、静态服务、管理员凭据与时间参数创建 Web 应用
    /// Create the web application from the store, static server, admin credentials and timing settings
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<dyn Store>,
        static_server: StaticServer,
        admin_username: Option<&str>,
        admin_password_hash: Option<&str>,
        offline_after_seconds: u64,
        session_ttl_seconds: u64,
        public_homepage: bool,
        online_retention_days: u64,
    ) -> Self {
        Self::with_clock(
            store,
            static_server,
            admin_username,
            admin_password_hash,
            offline_after_seconds,
            session_ttl_seconds,
            public_homepage,
            online_retention_days,
            Arc::new(server_now_ms),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with_clock(
        store: Arc<dyn Store>,
        static_server: StaticServer,
        admin_username: Option<&str>,
        admin_password_hash: Option<&str>,
        offline_after_seconds: u64,
        session_ttl_seconds: u64,
        public_homepage: bool,
        online_retention_days: u64,
        clock: ClockFn,
    ) -> Self {
        Self::with_limits(
            store,
            static_server,
            admin_username,
            admin_password_hash,
            offline_after_seconds,
            session_ttl_seconds,
            clock,
            Arc::new(ResponseBudget::new(MAX_WEB_RESPONSE_BYTES)),
            MAX_API_JSON_BYTES,
            public_homepage,
            online_retention_days,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with_limits(
        store: Arc<dyn Store>,
        static_server: StaticServer,
        admin_username: Option<&str>,
        admin_password_hash: Option<&str>,
        offline_after_seconds: u64,
        session_ttl_seconds: u64,
        clock: ClockFn,
        budget: Arc<ResponseBudget>,
        json_limit: usize,
        public_homepage: bool,
        online_retention_days: u64,
    ) -> Self {
        let (admin_username, admin_password_hash) =
            resolve_admin_credentials(store.as_ref(), admin_username, admin_password_hash);
        // 若后台已手动保存过离线等待期，则启动时优先沿用该值
        // Prefer the dashboard-saved offline grace window on startup when present and valid
        let effective_offline_after = store
            .setting("offline_after_seconds")
            .ok()
            .flatten()
            .and_then(|raw| raw.parse::<u64>().ok())
            .filter(|seconds| (5..=3600).contains(seconds))
            .unwrap_or(offline_after_seconds);
        Self {
            store,
            static_server,
            admin: RwLock::new(AdminCredentials::from_config(
                admin_username.as_deref(),
                admin_password_hash.as_deref(),
            )),
            sessions: SessionStore::new(session_ttl_seconds),
            limiter: LoginLimiter::new(),
            offline_after_seconds: Arc::new(AtomicU64::new(effective_offline_after)),
            default_web_listen: RwLock::new(None),
            default_web_tls_cert: RwLock::new(None),
            default_web_tls_key: RwLock::new(None),
            default_report_listen: RwLock::new(ReportListenAddrs::default()),
            reload_report_listeners: RwLock::new(None),
            restart_server: RwLock::new(None),
            session_ttl_seconds,
            public_homepage,
            online_retention_days,
            revision_lock: Mutex::new(()),
            public_limiter: RequestLimiter::new(
                PUBLIC_RATE_WINDOW_MS,
                PUBLIC_RATE_MAX_REQUESTS,
                PUBLIC_RATE_MAX_ENTRIES,
            ),
            public_services_cache: Mutex::new(None),
            clock,
            budget,
            json_limit,
            pending_logins: PendingLoginStore::new(),
            mfa_challenges: ChallengeStore::new(),
            pending_totp_secret: Mutex::new(None),
        }
    }

    /// 返回可共享的离线等待期句柄，供摄入器与告警评估线程实时读取
    /// Return the shared offline grace window handle so ingest and alert evaluation read live updates
    pub fn offline_after_seconds_handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.offline_after_seconds)
    }

    /// 设置默认 WebUI 监听地址，仅在数据库未保存 web_listen 时用于展示
    /// Set the default WebUI listen address used for display when web_listen is not saved in the database
    pub fn set_default_web_listen(&self, address: Option<std::net::SocketAddr>) {
        if let Ok(mut guard) = self.default_web_listen.write() {
            *guard = address;
        }
    }

    /// 设置默认 WebUI TLS 证书与私钥路径，仅在数据库未保存时用于展示
    /// Set the default WebUI TLS certificate and key paths used for display when not saved in the database
    pub fn set_default_web_tls(&self, cert: Option<&str>, key: Option<&str>) {
        if let Ok(mut guard) = self.default_web_tls_cert.write() {
            *guard = cert.map(str::to_owned);
        }
        if let Ok(mut guard) = self.default_web_tls_key.write() {
            *guard = key.map(str::to_owned);
        }
    }

    /// 注册管理端触发服务端优雅退出重启的回调
    /// Register the callback invoked when the admin requests a graceful exit restart
    pub fn set_restart_callback(&self, callback: RestartServerFn) {
        if let Ok(mut guard) = self.restart_server.write() {
            *guard = Some(callback);
        }
    }

    /// 注册 HTTP/WS/TCP 上报监听动态重载回调及默认地址
    /// Register the dynamic reload callback and default addresses for HTTP/WS/TCP report listeners
    pub fn set_report_listener_reloader(
        &self,
        defaults: ReportListenAddrs,
        reloader: ReloadReportListenersFn,
    ) {
        if let Ok(mut guard) = self.default_report_listen.write() {
            *guard = defaults;
        }
        if let Ok(mut guard) = self.reload_report_listeners.write() {
            *guard = Some(reloader);
        }
    }

    fn effective_offline_after_seconds(&self) -> u64 {
        self.offline_after_seconds.load(Ordering::Relaxed)
    }

    // 版本显示开关未显式配置时默认开启，读取失败时保持开启以免误隐藏版本
    // The version display switch defaults to on when unset; a read failure keeps it on so version data is not hidden by accident
    fn show_version_enabled(&self) -> bool {
        match self.store.setting("show_version") {
            Ok(Some(value)) => value == "true",
            Ok(None) => true,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read the version display setting ({})",
                    db_error_category(&error)
                );
                true
            }
        }
    }

    /// 把自身转换为连接层使用的 HTTP App 回调
    /// Convert this app into the HTTP app callback used by the connection layer
    pub fn into_app_fn(self: Arc<Self>) -> HttpAppFn {
        Arc::new(move |request: &HttpRequest| self.handle(request))
    }

    /// 处理一个进入 App 层的 GET、POST 或 DELETE 请求，按路径前缀区分 API 与静态资源
    /// Handle one GET, POST or DELETE request reaching the app layer, separating API and static assets by path prefix
    pub fn handle(&self, request: &HttpRequest) -> HttpResponse {
        if is_api_path(&request.path) {
            self.handle_api(request)
        } else {
            self.handle_static(request)
        }
    }

    fn handle_static(&self, request: &HttpRequest) -> HttpResponse {
        let served =
            self.static_server
                .handle_with_budget(&request.method, &request.path, &self.budget);
        let mut http = HttpResponse::new(
            served.response.status,
            served.response.content_type,
            served.response.body,
        );
        http.headers = served.response.headers;
        match served.guard {
            Some(guard) => http.with_release(move || drop(guard)),
            None => http,
        }
    }

    fn handle_api(&self, request: &HttpRequest) -> HttpResponse {
        if request.path == "/api/v1/public" || request.path.starts_with("/api/v1/public/") {
            let now = (self.clock)();
            if !self.public_limiter.check(request.peer.ip(), now) {
                return self.api_error(429, "too_many_requests");
            }
        }
        match request.path.as_str() {
            "/api/v1/auth/login" => self.login(request),
            "/api/v1/auth/login/password" => self.login_password_step(request),
            "/api/v1/auth/login/passkey" => self.login_passkey_step(request),
            "/api/v1/auth/login/totp" => self.login_totp_step(request),
            "/api/v1/auth/logout" => self.logout(request),
            "/api/v1/auth/session" => self.session_status(request),
            "/api/v1/auth/methods" => self.auth_methods(request),
            "/api/v1/auth/passkey/start" => self.auth_passkey_start(request),
            #[cfg(feature = "dev-quick-login")]
            "/api/v1/dev/quick-login" => self.dev_quick_login(request),
            "/api/v1/public/agents" => {
                if !self.public_homepage {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.public_agents()
            }
            path if path.starts_with("/api/v1/public/agents/") => {
                if !self.public_homepage {
                    return self.api_error(401, "unauthorized");
                }
                self.handle_public_agent_subpath(request)
            }
            "/api/v1/public/services" => {
                if !self.public_homepage {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.public_services()
            }
            "/api/v1/public/config" => {
                if !self.public_homepage {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.public_config()
            }
            path if path.starts_with("/api/v1/public/") => self.api_error(404, "not_found"),
            "/api/v1/admin/agents" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                match request.method.as_str() {
                    "GET" => self.admin_agents(),
                    "POST" => self.admin_create_agent(request),
                    _ => self.api_error(405, "method_not_allowed"),
                }
            }
            path if path.starts_with("/api/v1/admin/agents/") => {
                self.handle_admin_agent_subpath(request)
            }
            "/api/v1/admin/services" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                match request.method.as_str() {
                    "GET" => self.admin_services(),
                    "POST" => self.admin_upsert_service(request),
                    _ => self.api_error(405, "method_not_allowed"),
                }
            }
            path if path.starts_with("/api/v1/admin/services/") => {
                self.handle_admin_service_subpath(request)
            }
            "/api/v1/admin/ddns" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                match request.method.as_str() {
                    "GET" => self.admin_ddns_profiles(),
                    "POST" => self.admin_upsert_ddns_profile(request),
                    _ => self.api_error(405, "method_not_allowed"),
                }
            }
            path if path.starts_with("/api/v1/admin/ddns/") => {
                self.handle_admin_ddns_subpath(request)
            }
            "/api/v1/admin/settings" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                match request.method.as_str() {
                    "GET" => self.admin_settings(),
                    "POST" => self.admin_update_settings(request),
                    _ => self.api_error(405, "method_not_allowed"),
                }
            }
            path if path.starts_with("/api/v1/admin/notifications/") => {
                self.handle_admin_notifications(request)
            }
            "/api/v1/admin/profile" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                match request.method.as_str() {
                    "GET" => self.admin_profile(),
                    "POST" => self.admin_update_profile(request),
                    _ => self.api_error(405, "method_not_allowed"),
                }
            }
            "/api/v1/admin/security" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_security()
            }
            "/api/v1/admin/security/totp/setup" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_security_totp_setup()
            }
            "/api/v1/admin/security/totp/enable" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_security_totp_enable(request)
            }
            "/api/v1/admin/security/totp/disable" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_security_totp_disable(request)
            }
            "/api/v1/admin/security/passkey/register/start" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_security_passkey_register_start(request)
            }
            "/api/v1/admin/security/passkey/register/finish" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_security_passkey_register_finish(request)
            }
            path if path.starts_with("/api/v1/admin/security/passkey/") => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "DELETE" {
                    return self.api_error(405, "method_not_allowed");
                }
                let id = &path["/api/v1/admin/security/passkey/".len()..];
                self.admin_security_passkey_delete(id)
            }
            "/api/v1/admin/security/policy" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_security_policy(request)
            }
            "/api/v1/admin/server/restart" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_restart_server()
            }
            "/api/v1/admin/groups" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                match request.method.as_str() {
                    "GET" => self.admin_groups(),
                    "POST" => self.admin_upsert_group(request),
                    _ => self.api_error(405, "method_not_allowed"),
                }
            }
            "/api/v1/admin/groups/delete" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_delete_group(request)
            }
            "/api/v1/agents" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.list_agents()
            }
            "/api/v1/services" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.private_services()
            }
            path if path.starts_with("/api/v1/agents/") => self.handle_agent_subpath(request),
            _ => self.api_error(404, "not_found"),
        }
    }

    fn handle_agent_subpath(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/agents/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        let (Some(raw_agent_id), Some(resource), None) = shape else {
            return self.api_error(404, "not_found");
        };
        match (resource, request.method.as_str()) {
            ("history", "GET") => self.history(request, raw_agent_id),
            ("online-history", "GET") => match decode_component(raw_agent_id) {
                Some(agent_id) if is_valid_agent_id(&agent_id) => {
                    self.online_history(request, &agent_id, true)
                }
                _ => self.api_error(400, "bad_request"),
            },
            ("traffic", "GET") => self.traffic(request, raw_agent_id),
            ("service-series", "GET") => match decode_component(raw_agent_id) {
                Some(agent_id) if is_valid_agent_id(&agent_id) => self.service_series(&agent_id),
                _ => self.api_error(400, "bad_request"),
            },
            ("history" | "online-history" | "traffic" | "service-series", _) => {
                self.api_error(405, "method_not_allowed")
            }
            _ => self.api_error(404, "not_found"),
        }
    }

    fn handle_admin_agent_subpath(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/admin/agents/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        let (Some(raw_agent_id), Some(action), None) = shape else {
            return self.api_error(404, "not_found");
        };
        let Some(agent_id) = decode_component(raw_agent_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_agent_id(&agent_id) {
            return self.api_error(400, "bad_request");
        }
        match action {
            "detail" => {
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_agent_detail(&agent_id)
            }
            "install" => {
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_install_agent(&agent_id)
            }
            "rotate" => {
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                if let Err(response) = self.parse_admin_body(request) {
                    return response;
                }
                self.admin_rotate_agent(&agent_id)
            }
            "delete" => {
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                if let Err(response) = self.parse_admin_body(request) {
                    return response;
                }
                self.admin_delete_agent(&agent_id)
            }
            "metadata" => {
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_update_metadata(request, &agent_id)
            }
            _ => self.api_error(404, "not_found"),
        }
    }

    fn login(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !admin.is_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        if request.body.len() > MAX_AUTH_BODY_BYTES {
            return self.api_error(413, "payload_too_large");
        }
        if !content_type_is_json(request) {
            return self.api_error(415, "bad_request");
        }
        let Ok(body) = serde_json::from_slice::<LoginRequestBody>(&request.body) else {
            return self.api_error(400, "bad_request");
        };
        let policy = load_auth_policy(self.store.as_ref());
        let now = (self.clock)();

        if policy.require_password {
            if let Err((status, code)) = self.check_login_password(
                &admin,
                request,
                body.username.as_deref(),
                body.password.as_deref(),
                now,
            ) {
                return self.api_error(status, code);
            }
        } else if !self.public_limiter.check(request.peer.ip(), now) {
            return self.api_error(429, "rate_limited");
        }

        if policy.require_totp
            && let Err((status, code)) = self.verify_login_totp(body.totp_code.as_deref(), now)
        {
            return self.api_error(status, code);
        }

        if policy.require_passkey {
            let Some(passkey_req) = body.passkey.as_ref() else {
                return self.api_error(401, "passkey_required");
            };
            if let Err((status, code)) = self.verify_login_passkey(passkey_req, now) {
                return self.api_error(status, code);
            }
        }
        self.complete_login_response(request, now)
    }

    fn check_login_password(
        &self,
        admin: &AdminCredentials,
        request: &HttpRequest,
        username: Option<&str>,
        password: Option<&str>,
        now_ms: u64,
    ) -> Result<(), (u16, &'static str)> {
        let (Some(username), Some(password)) = (username, password) else {
            return Err((400, "bad_request"));
        };
        if username.is_empty() || password.is_empty() || password.len() > MAX_LOGIN_PASSWORD_BYTES {
            return Err((400, "bad_request"));
        }
        match self
            .limiter
            .attempt(admin, request.peer.ip(), now_ms, username, password)
        {
            LoginOutcome::Accepted => Ok(()),
            LoginOutcome::Rejected => Err((401, "unauthorized")),
            LoginOutcome::RateLimited => Err((429, "rate_limited")),
        }
    }

    fn verify_login_totp(
        &self,
        totp_code: Option<&str>,
        now_ms: u64,
    ) -> Result<(), (u16, &'static str)> {
        let Some(totp_code) = totp_code else {
            return Err((401, "totp_required"));
        };
        let Some(secret) = load_totp_secret(self.store.as_ref()) else {
            return Err((503, "totp_not_configured"));
        };
        if !verify_totp_code(&secret, totp_code, now_ms / 1000) {
            return Err((401, "invalid_totp"));
        }
        Ok(())
    }

    fn verify_login_passkey(
        &self,
        passkey_req: &PasskeyAssertionRequest,
        now_ms: u64,
    ) -> Result<(), (u16, &'static str)> {
        let Some(challenge) = extract_challenge_from_client_data(&passkey_req.client_data_json)
        else {
            return Err((400, "bad_request"));
        };
        let Some(rp_id) = self
            .mfa_challenges
            .consume(&challenge, ChallengeKind::Login, now_ms)
        else {
            return Err((401, "invalid_challenge"));
        };
        let mut passkeys = load_passkeys(self.store.as_ref());
        let Some(pk_idx) = passkeys
            .iter()
            .position(|p| p.credential_id_b64 == passkey_req.credential_id)
        else {
            return Err((401, "unknown_passkey"));
        };
        let Some(pub_key_bytes) = base64url_decode(&passkeys[pk_idx].public_key_b64) else {
            return Err((500, "internal_error"));
        };
        let Ok(new_sign_count) = verify_passkey_assertion(
            &passkey_req.client_data_json,
            &passkey_req.authenticator_data,
            &passkey_req.signature,
            &challenge,
            &rp_id,
            &pub_key_bytes,
        ) else {
            return Err((401, "invalid_passkey_signature"));
        };
        passkeys[pk_idx].sign_count = new_sign_count;
        passkeys[pk_idx].last_used_at_ms = Some(now_ms);
        if save_passkeys(self.store.as_ref(), &passkeys, now_ms).is_err() {
            return Err((500, "internal_error"));
        }
        Ok(())
    }

    fn complete_login_response(&self, request: &HttpRequest, now_ms: u64) -> HttpResponse {
        let Ok(session_id) = generate_session_id() else {
            return self.api_error(500, "internal_error");
        };
        if self.sessions.create(&session_id, now_ms).is_err() {
            return self.api_error(503, "internal_error");
        }
        self.json_response(
            200,
            &LoginBody {
                ok: true,
                expires_in_seconds: self.session_ttl_seconds,
            },
        )
        .with_header(
            "Set-Cookie",
            session_cookie_value(&session_id, self.session_ttl_seconds, request.is_tls),
        )
    }

    fn auth_configured(&self) -> bool {
        self.admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_configured()
    }

    fn parse_auth_json<T: serde::de::DeserializeOwned>(
        &self,
        request: &HttpRequest,
    ) -> Result<T, HttpResponse> {
        if request.body.len() > MAX_AUTH_BODY_BYTES {
            return Err(self.api_error(413, "payload_too_large"));
        }
        if !content_type_is_json(request) {
            return Err(self.api_error(415, "bad_request"));
        }
        serde_json::from_slice::<T>(&request.body).map_err(|_| self.api_error(400, "bad_request"))
    }

    fn issue_pending_login(
        &self,
        request: &HttpRequest,
        now_ms: u64,
        passkey_verified: bool,
    ) -> Result<String, HttpResponse> {
        let Ok(token) = generate_login_token() else {
            return Err(self.api_error(500, "internal_error"));
        };
        if self
            .pending_logins
            .create(&token, request.peer.ip(), now_ms, passkey_verified)
            .is_err()
        {
            return Err(self.api_error(503, "internal_error"));
        }
        Ok(token)
    }

    fn pending_login_step(
        &self,
        request: &HttpRequest,
        now_ms: u64,
        passkey_verified: bool,
        next: &'static str,
    ) -> HttpResponse {
        match self.issue_pending_login(request, now_ms, passkey_verified) {
            Ok(token) => self.json_response(
                200,
                &LoginStepBody {
                    ok: true,
                    next,
                    login_token: token,
                },
            ),
            Err(response) => response,
        }
    }

    fn login_password_step(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !admin.is_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let body: LoginPasswordStepRequest = match self.parse_auth_json(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let policy = load_auth_policy(self.store.as_ref());
        if !policy.require_password {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        if let Err((status, code)) = self.check_login_password(
            &admin,
            request,
            body.username.as_deref(),
            body.password.as_deref(),
            now,
        ) {
            return self.api_error(status, code);
        }
        if policy.require_passkey {
            return self.pending_login_step(request, now, false, "passkey");
        }
        if policy.require_totp {
            return self.pending_login_step(request, now, false, "totp");
        }
        self.complete_login_response(request, now)
    }

    fn login_passkey_step(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        if !self.auth_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let body: LoginPasskeyStepRequest = match self.parse_auth_json(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let policy = load_auth_policy(self.store.as_ref());
        if !policy.require_passkey {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        if !policy.require_password && !self.public_limiter.check(request.peer.ip(), now) {
            return self.api_error(429, "rate_limited");
        }
        let token = match body.login_token.as_deref() {
            Some(token) => {
                let Some(state) = self.pending_logins.lookup(token, request.peer.ip(), now) else {
                    return self.api_error(401, "invalid_login_token");
                };
                if state.passkey_verified {
                    return self.api_error(401, "invalid_login_token");
                }
                Some(token.to_owned())
            }
            None => {
                if policy.require_password {
                    return self.api_error(401, "invalid_login_token");
                }
                None
            }
        };
        let Some(passkey_req) = body.passkey.as_ref() else {
            return self.api_error(401, "passkey_required");
        };
        if let Err((status, code)) = self.verify_login_passkey(passkey_req, now) {
            return self.api_error(status, code);
        }
        if policy.require_totp {
            let token = match token {
                Some(token) => {
                    if !self
                        .pending_logins
                        .mark_passkey_verified(&token, request.peer.ip(), now)
                    {
                        return self.api_error(401, "invalid_login_token");
                    }
                    token
                }
                None => match self.issue_pending_login(request, now, true) {
                    Ok(token) => token,
                    Err(response) => return response,
                },
            };
            return self.json_response(
                200,
                &LoginStepBody {
                    ok: true,
                    next: "totp",
                    login_token: token,
                },
            );
        }
        if let Some(token) = token.as_deref() {
            self.pending_logins.remove(token);
        }
        self.complete_login_response(request, now)
    }

    fn login_totp_step(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        if !self.auth_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let body: LoginTotpStepRequest = match self.parse_auth_json(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let policy = load_auth_policy(self.store.as_ref());
        if !policy.require_totp {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        if !policy.require_password && !self.public_limiter.check(request.peer.ip(), now) {
            return self.api_error(429, "rate_limited");
        }
        let token = match body.login_token.as_deref() {
            Some(token) => {
                let Some(state) = self.pending_logins.lookup(token, request.peer.ip(), now) else {
                    return self.api_error(401, "invalid_login_token");
                };
                if policy.require_passkey && !state.passkey_verified {
                    return self.api_error(401, "invalid_login_token");
                }
                Some(token.to_owned())
            }
            None => {
                if policy.require_password || policy.require_passkey {
                    return self.api_error(401, "invalid_login_token");
                }
                None
            }
        };
        if let Err((status, code)) = self.verify_login_totp(body.totp_code.as_deref(), now) {
            return self.api_error(status, code);
        }
        if let Some(token) = token.as_deref() {
            self.pending_logins.remove(token);
        }
        self.complete_login_response(request, now)
    }

    fn auth_methods(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "GET" {
            return self.api_error(405, "method_not_allowed");
        }
        let policy = load_auth_policy(self.store.as_ref());
        let totp_enabled = load_totp_enabled(self.store.as_ref());
        let has_passkey = !load_passkeys(self.store.as_ref()).is_empty();
        self.json_response(
            200,
            &AuthMethodsBody {
                ok: true,
                require_password: policy.require_password,
                require_totp: policy.require_totp,
                require_passkey: policy.require_passkey,
                totp_enabled,
                has_passkey,
            },
        )
    }

    fn auth_passkey_start(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let now = (self.clock)();
        let rp_id = request_rp_id(request);
        let Ok(challenge) = self.mfa_challenges.issue(ChallengeKind::Login, &rp_id, now) else {
            return self.api_error(500, "internal_error");
        };
        let allow_credentials = load_passkeys(self.store.as_ref())
            .into_iter()
            .map(|p| PasskeyCredentialDescriptor {
                id: p.credential_id_b64,
                kind: "public-key",
            })
            .collect();
        self.json_response(
            200,
            &PasskeyStartBody {
                ok: true,
                challenge,
                rp_id,
                allow_credentials,
            },
        )
    }

    fn admin_security(&self) -> HttpResponse {
        let totp_enabled = load_totp_enabled(self.store.as_ref());
        let passkeys = load_passkeys(self.store.as_ref())
            .into_iter()
            .map(|p| PasskeySummary {
                id: p.id,
                name: p.name,
                created_at_ms: p.created_at_ms,
                last_used_at_ms: p.last_used_at_ms,
            })
            .collect();
        let auth_policy = load_auth_policy(self.store.as_ref());
        self.json_response(
            200,
            &AdminSecurityBody {
                ok: true,
                totp_enabled,
                passkeys,
                auth_policy,
            },
        )
    }

    fn admin_security_totp_setup(&self) -> HttpResponse {
        let Ok(secret) = generate_totp_secret() else {
            return self.api_error(500, "internal_error");
        };
        let username = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .username()
            .unwrap_or("admin")
            .to_owned();
        let otpauth_uri = build_otpauth_uri(&username, &secret);
        *self
            .pending_totp_secret
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(secret.clone());
        self.json_response(
            200,
            &TotpSetupBody {
                ok: true,
                secret,
                otpauth_uri,
            },
        )
    }

    fn admin_security_totp_enable(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<TotpEnableRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let pending = self
            .pending_totp_secret
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let Some(secret) = pending else {
            return self.api_error(400, "totp_setup_required");
        };
        let now = (self.clock)();
        if !verify_totp_code(&secret, &body.code, now / 1000) {
            return self.api_error(400, "invalid_totp");
        }
        let mut settings = BTreeMap::new();
        settings.insert(TOTP_SECRET_SETTING_KEY.to_owned(), secret);
        settings.insert(TOTP_ENABLED_SETTING_KEY.to_owned(), "true".to_owned());
        if self.store.set_settings(&settings, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        *self
            .pending_totp_secret
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        self.json_response(200, &OkBody { ok: true })
    }

    fn admin_security_totp_disable(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<TotpDisableRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(username) = admin.username() else {
            return self.api_error(503, "auth_not_configured");
        };
        if !admin.verify(username, &body.password) {
            return self.api_error(400, "invalid_credentials");
        }
        drop(admin);
        let now = (self.clock)();
        let mut policy = load_auth_policy(self.store.as_ref());
        if policy.require_totp && !policy.require_password && !policy.require_passkey {
            return self.api_error(400, "at_least_one_factor_required");
        }
        let mut settings = BTreeMap::new();
        settings.insert(TOTP_ENABLED_SETTING_KEY.to_owned(), "false".to_owned());
        settings.insert(TOTP_SECRET_SETTING_KEY.to_owned(), String::new());
        if self.store.set_settings(&settings, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        policy.require_totp = false;
        if save_auth_policy(self.store.as_ref(), policy, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(200, &OkBody { ok: true })
    }

    fn admin_security_passkey_register_start(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<PasskeyRegisterStartRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let _name = body.name.trim();
        let now = (self.clock)();
        let rp_id = request_rp_id(request);
        let Ok(challenge) = self
            .mfa_challenges
            .issue(ChallengeKind::Register, &rp_id, now)
        else {
            return self.api_error(500, "internal_error");
        };
        let username = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .username()
            .unwrap_or("admin")
            .to_owned();
        let user_id = base64url_encode(username.as_bytes());
        let exclude_credentials = load_passkeys(self.store.as_ref())
            .into_iter()
            .map(|p| PasskeyCredentialDescriptor {
                id: p.credential_id_b64,
                kind: "public-key",
            })
            .collect();
        self.json_response(
            200,
            &PasskeyRegisterStartBody {
                ok: true,
                challenge,
                rp: PasskeyRp {
                    id: rp_id,
                    name: "Lanx".to_owned(),
                },
                user: PasskeyUser {
                    id: user_id,
                    name: username.clone(),
                    display_name: username,
                },
                pub_key_cred_params: vec![PasskeyCredentialParam {
                    kind: "public-key",
                    alg: -7,
                }],
                timeout: 60_000,
                exclude_credentials,
                authenticator_selection: PasskeyAuthenticatorSelection {
                    resident_key: "preferred",
                    user_verification: "preferred",
                },
                attestation: "none",
            },
        )
    }

    fn admin_security_passkey_register_finish(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<PasskeyRegisterFinishRequest>(value) else {
            return self.api_error(400, "bad_request");
        };
        let name = body.name.trim();
        if name.is_empty() || name.len() > 64 {
            return self.api_error(400, "bad_request");
        }
        let Some(challenge) = extract_challenge_from_client_data(&body.client_data_json) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        let Some(rp_id) = self
            .mfa_challenges
            .consume(&challenge, ChallengeKind::Register, now)
        else {
            return self.api_error(400, "invalid_challenge");
        };
        let Ok((credential_id, public_key, sign_count)) = verify_passkey_registration(
            &body.client_data_json,
            &body.attestation_object,
            &challenge,
            &rp_id,
        ) else {
            return self.api_error(400, "invalid_passkey_registration");
        };
        let credential_id_b64 = base64url_encode(&credential_id);
        let public_key_b64 = base64url_encode(&public_key);
        let mut passkeys = load_passkeys(self.store.as_ref());
        if passkeys
            .iter()
            .any(|p| p.credential_id_b64 == credential_id_b64)
        {
            return self.api_error(409, "passkey_already_exists");
        }
        let id = random_hex(8).unwrap_or_else(|| format!("pk_{now}"));
        passkeys.push(StoredPasskey {
            id: id.clone(),
            name: name.to_owned(),
            credential_id_b64,
            public_key_b64,
            sign_count,
            created_at_ms: now,
            last_used_at_ms: None,
        });
        if save_passkeys(self.store.as_ref(), &passkeys, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &PasskeyRegisterFinishBody {
                ok: true,
                passkey: PasskeySummary {
                    id,
                    name: name.to_owned(),
                    created_at_ms: now,
                    last_used_at_ms: None,
                },
            },
        )
    }

    fn admin_security_passkey_delete(&self, id: &str) -> HttpResponse {
        let Some(decoded_id) = decode_component(id) else {
            return self.api_error(400, "bad_request");
        };
        let mut passkeys = load_passkeys(self.store.as_ref());
        let Some(pos) = passkeys.iter().position(|p| p.id == decoded_id) else {
            return self.api_error(404, "not_found");
        };
        let policy = load_auth_policy(self.store.as_ref());
        if policy.require_passkey && passkeys.len() <= 1 {
            return self.api_error(400, "cannot_delete_last_required_passkey");
        }
        let now = (self.clock)();
        passkeys.remove(pos);
        if save_passkeys(self.store.as_ref(), &passkeys, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(200, &OkBody { ok: true })
    }

    fn admin_security_policy(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(policy) = serde_json::from_value::<AuthPolicy>(value) else {
            return self.api_error(400, "bad_request");
        };
        let totp_enabled = load_totp_enabled(self.store.as_ref());
        let passkey_count = load_passkeys(self.store.as_ref()).len();
        if let Err(code) = policy.validate(totp_enabled, passkey_count) {
            return self.api_error(400, code);
        }
        let now = (self.clock)();
        if save_auth_policy(self.store.as_ref(), policy, now).is_err() {
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &AuthPolicyBody {
                ok: true,
                auth_policy: policy,
            },
        )
    }

    /// 仅开发构建开关（dev-quick-login）启用时的 GET 302 快捷登录入口
    /// Dev-only GET 302 quick-login endpoint compiled only when the dev-quick-login feature is enabled
    #[cfg(feature = "dev-quick-login")]
    fn dev_quick_login(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "GET" {
            return self.api_error(405, "method_not_allowed");
        }
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !admin.is_configured() {
            return self.api_error(503, "auth_not_configured");
        }
        let query = request.query.as_deref().unwrap_or("");
        let mut username: Option<String> = None;
        let mut password: Option<String> = None;
        let mut next: Option<String> = None;
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let decoded = Self::decode_query_value(v);
                match k {
                    "u" | "username" => username = Some(decoded),
                    "p" | "password" => password = Some(decoded),
                    "next" => next = Some(decoded),
                    _ => {}
                }
            }
        }
        let (Some(username), Some(password)) = (username, password) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        match self
            .limiter
            .attempt(&admin, request.peer.ip(), now, &username, &password)
        {
            LoginOutcome::Accepted => {}
            LoginOutcome::Rejected => return self.api_error(401, "unauthorized"),
            LoginOutcome::RateLimited => return self.api_error(429, "rate_limited"),
        }
        let Ok(session_id) = generate_session_id() else {
            return self.api_error(500, "internal_error");
        };
        if self.sessions.create(&session_id, now).is_err() {
            return self.api_error(503, "internal_error");
        }
        let location = next
            .filter(|p| p.starts_with('/') && !p.starts_with("//") && !p.contains(['\r', '\n']))
            .unwrap_or_else(|| "/admin".to_owned());
        HttpResponse::new(302, "text/plain; charset=utf-8", Vec::new())
            .with_header("Location", location)
            .with_header("Cache-Control", "no-store")
            .with_header(
                "Set-Cookie",
                session_cookie_value(&session_id, self.session_ttl_seconds, request.is_tls),
            )
    }

    #[cfg(feature = "dev-quick-login")]
    fn decode_query_value(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                    && let Ok(val) = u8::from_str_radix(hex, 16)
                {
                    out.push(val);
                    i += 3;
                    continue;
                }
            } else if bytes[i] == b'+' {
                out.push(b' ');
                i += 1;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn logout(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        if request.body.len() > MAX_AUTH_BODY_BYTES {
            return self.api_error(413, "payload_too_large");
        }
        if !content_type_is_json(request) {
            return self.api_error(415, "bad_request");
        }
        if let Some(session_id) = session_cookie(request) {
            self.sessions.remove(session_id);
        }
        self.json_response(200, &OkBody { ok: true })
            .with_header("Set-Cookie", clear_cookie_value(request.is_tls))
    }

    fn session_status(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "GET" {
            return self.api_error(405, "method_not_allowed");
        }
        let now = (self.clock)();
        match self.authenticate_at(request, now) {
            Some(expires_at_ms) => self.json_response(
                200,
                &SessionBody {
                    ok: true,
                    authenticated: true,
                    expires_in_seconds: Some(remaining_seconds(expires_at_ms, now)),
                    server_version: Some(lanx_proto::version()),
                },
            ),
            None => self.json_response(
                200,
                &SessionBody {
                    ok: true,
                    authenticated: false,
                    expires_in_seconds: None,
                    server_version: self.show_version_enabled().then(lanx_proto::version),
                },
            ),
        }
    }

    fn list_agents(&self) -> HttpResponse {
        let now = (self.clock)();
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let agents = match self.store.list_agents() {
            Ok(agents) => agents,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let offline_after_seconds = self.effective_offline_after_seconds();
        let offline_after_ms = offline_after_seconds.saturating_mul(1000);
        let items: Vec<AgentView<'_>> = agents
            .iter()
            .map(|agent| {
                let online = now.saturating_sub(agent.last_seen_ms) <= offline_after_ms;
                let metadata = metadata.get(&agent.agent_id);
                AgentView {
                    agent_id: &agent.agent_id,
                    hostname: &agent.hostname,
                    os: &agent.os,
                    arch: &agent.arch,
                    agent_version: Some(agent.agent_version.as_str()),
                    os_name: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.os_name.as_deref()),
                    os_version: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.os_version.as_deref()),
                    cpu_model: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.cpu_model.as_deref()),
                    region: metadata.and_then(|entry| entry.region.clone()).or_else(|| {
                        agent
                            .latest
                            .as_ref()
                            .and_then(|report| report.region.clone())
                    }),
                    public_ip: agent
                        .latest
                        .as_ref()
                        .and_then(|report| report.public_ip.as_deref()),
                    last_seen_ms: agent.last_seen_ms,
                    online,
                    display_name: metadata.and_then(|entry| entry.display_name.clone()),
                    tags: metadata.map(|entry| entry.tags.clone()).unwrap_or_default(),
                    group_name: metadata.and_then(|entry| entry.group_name.clone()),
                    display_index: metadata.map(|entry| entry.display_index).unwrap_or(0),
                    hide_for_guest: metadata.map(|entry| entry.hide_for_guest).unwrap_or(false),
                    note: metadata.and_then(|entry| entry.note.clone()),
                    public_note: metadata.and_then(|entry| entry.public_note.clone()),
                    latest: &agent.latest,
                }
            })
            .collect();
        self.json_response(
            200,
            &AgentsBody {
                ok: true,
                server_time_ms: now,
                offline_after_seconds,
                agents: items,
            },
        )
    }

    fn public_agents(&self) -> HttpResponse {
        let now = (self.clock)();
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let agents = match self.store.list_agents() {
            Ok(agents) => agents,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let offline_after_seconds = self.effective_offline_after_seconds();
        let offline_after_ms = offline_after_seconds.saturating_mul(1000);
        let show_version = self.show_version_enabled();
        let items: Vec<PublicAgentView<'_>> = agents
            .iter()
            .filter(|agent| {
                !metadata
                    .get(&agent.agent_id)
                    .is_some_and(|entry| entry.hide_for_guest)
            })
            .map(|agent| {
                let online = now.saturating_sub(agent.last_seen_ms) <= offline_after_ms;
                public_agent_view(agent, online, metadata.get(&agent.agent_id), show_version)
            })
            .collect();
        self.json_response(
            200,
            &PublicAgentsBody {
                ok: true,
                server_time_ms: now,
                offline_after_seconds,
                agents: items,
            },
        )
    }

    fn handle_public_agent_subpath(&self, request: &HttpRequest) -> HttpResponse {
        let rest = request
            .path
            .strip_prefix("/api/v1/public/agents/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        let (Some(raw_agent_id), resource, None) = shape else {
            return self.api_error(404, "not_found");
        };
        let Some(agent_id) = decode_component(raw_agent_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_agent_id(&agent_id) {
            return self.api_error(400, "bad_request");
        }
        match resource {
            None
            | Some("history")
            | Some("online-history")
            | Some("traffic")
            | Some("service-series") => {
                if request.method != "GET" {
                    return self.api_error(405, "method_not_allowed");
                }
            }
            _ => return self.api_error(404, "not_found"),
        }
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let entry = metadata.get(&agent_id);
        if entry.is_some_and(|metadata| metadata.hide_for_guest) {
            return self.api_error(404, "not_found");
        }
        let agent = match self.store.find_agent(&agent_id) {
            Ok(agent) => agent,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to find an agent ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let Some(agent) = agent else {
            return self.api_error(404, "not_found");
        };
        match resource {
            None => self.public_agent_detail(&agent, entry),
            Some("history") => {
                let Some(limit) = parse_history_limit(request.query.as_deref()) else {
                    return self.api_error(400, "bad_request");
                };
                match self
                    .store
                    .report_history_bounded(&agent_id, limit, MAX_PUBLIC_HISTORY_BYTES)
                {
                    Ok(history) => {
                        self.history_response(&agent_id, &history, self.show_version_enabled())
                    }
                    Err(error) => {
                        eprintln!(
                            "lanx-server: failed to read report history ({})",
                            db_error_category(&error)
                        );
                        self.api_error(500, "internal_error")
                    }
                }
            }
            Some("online-history") => self.online_history(request, &agent_id, false),
            Some("traffic") => self.traffic_for_agent(request, &agent_id),
            Some("service-series") => self.service_series(&agent_id),
            _ => self.api_error(404, "not_found"),
        }
    }

    fn public_agent_detail(
        &self,
        agent: &AgentSummary,
        metadata: Option<&AgentMetadata>,
    ) -> HttpResponse {
        let now = (self.clock)();
        let offline_after_seconds = self.effective_offline_after_seconds();
        let offline_after_ms = offline_after_seconds.saturating_mul(1000);
        let online = now.saturating_sub(agent.last_seen_ms) <= offline_after_ms;
        let summary = public_agent_view(agent, online, metadata, self.show_version_enabled());
        let latest = agent.latest.as_ref().map(|report| PublicLatest {
            timestamp_ms: report.timestamp_ms,
            metrics: &report.metrics,
        });
        self.json_response(
            200,
            &PublicAgentDetailBody {
                ok: true,
                server_time_ms: now,
                offline_after_seconds,
                agent: PublicAgentDetail { summary, latest },
            },
        )
    }

    fn online_history(
        &self,
        request: &HttpRequest,
        agent_id: &str,
        authenticated: bool,
    ) -> HttpResponse {
        let Some(days) = parse_days_param(request.query.as_deref(), 7, self.online_retention_days)
        else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        let window_ms = days.saturating_mul(MILLIS_PER_DAY);
        let window_start_ms = now.saturating_sub(window_ms);
        let offline_after_ms = self.effective_offline_after_seconds().saturating_mul(1000);
        let data =
            match self
                .store
                .online_history(agent_id, window_start_ms, now, now, offline_after_ms)
            {
                Ok(data) => data,
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to read online history ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            };
        let first_seen_ms = match self.store.find_agent(agent_id) {
            Ok(agent) => agent.map(|summary| summary.first_seen_ms),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read agent summary ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let show_online_periods = self
            .store
            .setting("show_online_periods")
            .ok()
            .flatten()
            .is_some_and(|raw| raw == "true");
        let periods_visible = authenticated && show_online_periods;
        let total_online_ms = data
            .daily
            .iter()
            .fold(0u64, |sum, day| sum.saturating_add(day.online_ms));
        let currently_online = data.periods.iter().any(|period| period.ongoing);
        // 以首次有效上报与最早会话起点的较早值作为观测起点，避免把创建前的无数据期计入离线与 SLA 分母
        // Anchor the observation window at the earlier of first_seen_ms and the earliest session so pre-creation time is not counted as offline or in the SLA denominator
        let earliest_period_start = data.periods.first().map(|period| period.start_ms);
        let raw_start = match (first_seen_ms, earliest_period_start) {
            (Some(first), Some(earliest)) => Some(first.min(earliest)),
            (Some(first), None) => Some(first),
            (None, Some(earliest)) => Some(earliest),
            (None, None) => None,
        };
        let observed_start_ms = raw_start.map(|start| start.max(window_start_ms));
        let (total_offline_ms, sla_percent) = match observed_start_ms {
            Some(start) if now > start => {
                let observed_ms = now.saturating_sub(start);
                let offline_ms = observed_ms.saturating_sub(total_online_ms);
                let sla = (total_online_ms as f64 / observed_ms as f64 * 100.0).clamp(0.0, 100.0);
                (offline_ms, Some(sla))
            }
            _ => (0, None),
        };
        let periods: Vec<OnlinePeriodView> = if periods_visible {
            data.periods
                .iter()
                .map(|period| OnlinePeriodView {
                    start_ms: period.start_ms,
                    end_ms: period.end_ms,
                    ongoing: period.ongoing,
                })
                .collect()
        } else {
            Vec::new()
        };
        let daily: Vec<OnlineDayView> = data
            .daily
            .iter()
            .map(|day| OnlineDayView {
                day: day.day.clone(),
                online_ms: day.online_ms,
            })
            .collect();
        self.json_response(
            200,
            &OnlineHistoryBody {
                ok: true,
                agent_id,
                days,
                max_days: self.online_retention_days,
                timezone: "UTC",
                window_start_ms,
                window_end_ms: now,
                observed_start_ms,
                total_online_ms,
                total_offline_ms,
                sla_percent,
                currently_online,
                periods_visible,
                periods,
                daily,
            },
        )
    }

    fn public_services(&self) -> HttpResponse {
        self.services_status(false, true)
    }

    fn private_services(&self) -> HttpResponse {
        self.services_status(true, false)
    }

    fn services_status(&self, include_hidden_agents: bool, use_cache: bool) -> HttpResponse {
        let now = (self.clock)();
        // 短 TTL 缓存吸收公开轮询；服务目标 CRUD 主动失效，报告更新最多滞后一个 TTL
        // A short TTL cache absorbs public polling; service target CRUD invalidates it and report updates lag by at most one TTL
        if use_cache {
            let cache = self
                .public_services_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cache) = cache.as_ref()
                && now < cache.expires_ms
            {
                return self.json_response(
                    200,
                    &PublicServicesBody {
                        ok: true,
                        server_time_ms: now,
                        revision: cache.revision,
                        services: cache.services.clone(),
                    },
                );
            }
        }
        let revision = match actions_revision(self.store.as_ref()) {
            Ok(revision) => revision,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read the action revision ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let targets = match self.store.list_service_targets() {
            Ok(targets) => targets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list service targets ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let today = utc_day(now);
        let Some(start_day) = shift_day(&today, -(SERVICE_SUMMARY_DAYS as i64 - 1)) else {
            return self.api_error(500, "internal_error");
        };
        let Some(start_days) = parse_day(&start_day) else {
            return self.api_error(500, "internal_error");
        };
        let since_ms = u64::try_from(start_days)
            .unwrap_or(0)
            .saturating_mul(MILLIS_PER_DAY);
        let rows = match self
            .store
            .service_results_since(since_ms, MAX_SERVICE_RESULT_ROWS)
        {
            Ok(rows) => rows,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read service results ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };

        let targets_by_id: HashMap<&str, &ServiceTarget> = targets
            .iter()
            .map(|target| (target.id.as_str(), target))
            .collect();
        let mut aggregates: HashMap<String, ServiceAggregate> = HashMap::new();
        for row in rows {
            if !include_hidden_agents
                && metadata
                    .get(&row.agent_id)
                    .is_some_and(|entry| entry.hide_for_guest)
            {
                continue;
            }
            let Some(target) = targets_by_id.get(row.service_id.as_str()) else {
                continue;
            };
            let group = metadata
                .get(&row.agent_id)
                .and_then(|entry| entry.group_name.as_deref());
            if !service_applies(target, &row.agent_id, group) {
                continue;
            }
            let aggregate = aggregates.entry(row.service_id.clone()).or_default();
            aggregate
                .latest
                .entry(row.agent_id.clone())
                .or_insert(LatestServiceView {
                    agent_id: row.agent_id.clone(),
                    ok: row.ok,
                    latency_ms: row.latency_ms,
                    checked_ms: row.checked_ms,
                });
            let day = utc_day(row.checked_ms);
            if day >= start_day && day <= today {
                let entry = aggregate.days.entry(day.clone()).or_default();
                if row.ok {
                    entry.up = entry.up.saturating_add(1);
                } else {
                    entry.down = entry.down.saturating_add(1);
                }
                if let Some(latency) = row.latency_ms {
                    entry.latency_sum = entry.latency_sum.saturating_add(latency);
                    entry.latency_count = entry.latency_count.saturating_add(1);
                }
                if row.ok {
                    aggregate.up = aggregate.up.saturating_add(1);
                } else {
                    aggregate.down = aggregate.down.saturating_add(1);
                }
            }
        }

        let services: Vec<ServiceStatusView> = targets
            .iter()
            .map(|target| {
                let aggregate = aggregates.get(&target.id);
                let latest = aggregate
                    .map(|entry| entry.latest.values().cloned().collect())
                    .unwrap_or_default();
                let daily = (0..SERVICE_SUMMARY_DAYS)
                    .map(|offset| {
                        let day = format_day(start_days + i64::try_from(offset).unwrap_or(0));
                        let entry = aggregate.and_then(|entry| entry.days.get(&day));
                        ServiceDayView {
                            day,
                            up: entry.map(|entry| entry.up).unwrap_or(0),
                            down: entry.map(|entry| entry.down).unwrap_or(0),
                            avg_latency_ms: entry
                                .map(|entry| {
                                    entry
                                        .latency_sum
                                        .checked_div(entry.latency_count)
                                        .unwrap_or(0)
                                })
                                .unwrap_or(0),
                        }
                    })
                    .collect();
                let (up, down) = aggregate
                    .map(|entry| (entry.up, entry.down))
                    .unwrap_or((0, 0));
                let total = up.saturating_add(down);
                let uptime_percent_30d = if total == 0 {
                    0.0
                } else {
                    up as f64 / total as f64 * 100.0
                };
                ServiceStatusView {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    kind: target.kind.clone(),
                    enabled: target.enabled,
                    latest,
                    daily,
                    uptime_percent_30d,
                }
            })
            .collect();
        if use_cache {
            let mut cache = self
                .public_services_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *cache = Some(PublicServicesCache {
                expires_ms: now.saturating_add(PUBLIC_SERVICES_CACHE_TTL_MS),
                revision,
                services: services.clone(),
            });
        }
        self.json_response(
            200,
            &PublicServicesBody {
                ok: true,
                server_time_ms: now,
                revision,
                services,
            },
        )
    }

    fn service_series(&self, agent_id: &str) -> HttpResponse {
        let now = (self.clock)();
        let since_ms = now.saturating_sub(SERVICE_SERIES_WINDOW_MS);
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let targets = match self.store.list_service_targets() {
            Ok(targets) => targets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list service targets ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let buckets = match self.store.service_result_buckets_for_agent(
            agent_id,
            since_ms,
            SERVICE_SERIES_BUCKET_MS,
        ) {
            Ok(buckets) => buckets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read service series ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let targets_by_id: HashMap<&str, &ServiceTarget> = targets
            .iter()
            .map(|target| (target.id.as_str(), target))
            .collect();
        let group_name = metadata
            .get(agent_id)
            .and_then(|entry| entry.group_name.as_deref());
        let mut points_by_service: HashMap<String, Vec<ServiceSeriesPointView>> = HashMap::new();
        for bucket in buckets {
            let Some(target) = targets_by_id.get(bucket.service_id.as_str()) else {
                continue;
            };
            if !target.enabled || !service_applies(target, agent_id, group_name) {
                continue;
            }
            let total = bucket.up.saturating_add(bucket.down);
            let avg_delay = if bucket.latency_count == 0 {
                None
            } else {
                Some(bucket.latency_sum as f64 / bucket.latency_count as f64)
            };
            let failure_rate = if total == 0 {
                None
            } else {
                Some(bucket.down as f64 / total as f64 * 100.0)
            };
            points_by_service
                .entry(target.id.clone())
                .or_default()
                .push(ServiceSeriesPointView {
                    created_at: bucket.bucket_ms,
                    avg_delay,
                    failure_rate,
                });
        }
        let services: Vec<ServiceSeriesView> = targets
            .iter()
            .filter_map(|target| {
                if !target.enabled || !service_applies(target, agent_id, group_name) {
                    return None;
                }
                let mut points = points_by_service.remove(&target.id).unwrap_or_default();
                if points.is_empty() {
                    return None;
                }
                points.sort_by_key(|point| point.created_at);
                Some(ServiceSeriesView {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    kind: target.kind.clone(),
                    points,
                })
            })
            .collect();
        self.json_response(
            200,
            &AgentServiceSeriesBody {
                ok: true,
                server_time_ms: now,
                agent_id: agent_id.to_owned(),
                bucket_ms: SERVICE_SERIES_BUCKET_MS,
                range_ms: SERVICE_SERIES_WINDOW_MS,
                services,
            },
        )
    }

    fn public_config(&self) -> HttpResponse {
        match self.store.all_settings() {
            Ok(raw) => {
                let mut config = decode_settings(&raw, false);
                // 仅在版本显示开启时下发服务端版本，关闭时字段整体省略
                // Send the server version only when version display is enabled and omit the field entirely otherwise
                if show_version_setting(&raw) {
                    config.insert(
                        "server_version".to_owned(),
                        serde_json::Value::String(lanx_proto::version().to_owned()),
                    );
                }
                self.json_response(200, &PublicConfigBody { ok: true, config })
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read settings ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn history(&self, request: &HttpRequest, raw_agent_id: &str) -> HttpResponse {
        let Some(agent_id) = decode_component(raw_agent_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_agent_id(&agent_id) {
            return self.api_error(400, "bad_request");
        }
        let Some(limit) = parse_history_limit(request.query.as_deref()) else {
            return self.api_error(400, "bad_request");
        };
        let history = match self
            .store
            .report_history_bounded(&agent_id, limit, MAX_API_JSON_BYTES)
        {
            Ok(history) => history,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read report history ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if history.is_empty() {
            let exists = match self.store.find_agent(&agent_id) {
                Ok(agent) => agent.is_some(),
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to find an agent ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            };
            if !exists {
                return self.api_error(404, "not_found");
            }
        }
        self.history_response(&agent_id, &history, true)
    }

    fn admin_agents(&self) -> HttpResponse {
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let credentials = match self.store.list_agent_credentials() {
            Ok(credentials) => credentials,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent credentials ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let summaries = match self.store.list_agents() {
            Ok(summaries) => summaries,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };

        let now = (self.clock)();
        let offline_after_ms = self.effective_offline_after_seconds().saturating_mul(1000);
        let mut views: BTreeMap<String, AdminAgentView> = BTreeMap::new();
        for credential in &credentials {
            match views.get_mut(&credential.agent_id) {
                Some(view) => {
                    if view.source == "webui" {
                        view.created_at_ms = Some(credential.created_at_ms);
                    }
                }
                None => {
                    views.insert(
                        credential.agent_id.clone(),
                        AdminAgentView::empty(
                            &credential.agent_id,
                            "webui",
                            Some(credential.created_at_ms),
                        ),
                    );
                }
            }
        }
        for summary in &summaries {
            let view = views
                .entry(summary.agent_id.clone())
                .or_insert_with(|| AdminAgentView::empty(&summary.agent_id, "webui", None));
            view.hostname = Some(summary.hostname.clone());
            view.os = Some(summary.os.clone());
            view.arch = Some(summary.arch.clone());
            view.agent_version = Some(summary.agent_version.clone());
            view.last_seen_ms = Some(summary.last_seen_ms);
            view.online = now.saturating_sub(summary.last_seen_ms) <= offline_after_ms;
            if let Some(latest) = summary.latest.as_ref() {
                view.region = latest.region.clone();
                view.os_name = latest.os_name.clone();
                view.os_version = latest.os_version.clone();
                view.cpu_model = latest.cpu_model.clone();
                view.public_ip = latest
                    .egress_ipv4
                    .clone()
                    .or_else(|| latest.public_ip.clone().filter(|ip| !ip.contains(':')))
                    .or_else(|| latest.egress_ipv6.clone())
                    .or_else(|| latest.public_ip.clone());
            }
        }
        for view in views.values_mut() {
            if let Some(entry) = metadata.get(&view.agent_id) {
                view.display_name = entry.display_name.clone();
                view.tags = entry.tags.clone();
                view.group_name = entry.group_name.clone();
                view.display_index = entry.display_index;
                view.hide_for_guest = entry.hide_for_guest;
                view.note = entry.note.clone();
                view.public_note = entry.public_note.clone();
                view.enable_ddns = entry.enable_ddns;
                view.ddns_profiles = entry.ddns_profiles.clone();
                if entry.region.is_some() {
                    view.region = entry.region.clone();
                }
            }
        }
        let agents: Vec<AdminAgentView> = views.into_values().collect();
        self.json_response(200, &AdminAgentsBody { ok: true, agents })
    }

    fn admin_create_agent(&self, request: &HttpRequest) -> HttpResponse {
        if let Err(response) = self.parse_admin_body(request) {
            return response;
        }
        let existing = match self.all_agent_ids() {
            Ok(existing) => existing,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agents ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let now = (self.clock)();
        for _ in 0..ADMIN_AGENT_ID_ATTEMPTS {
            let Some(agent_id) = generate_agent_id() else {
                return self.api_error(500, "internal_error");
            };
            if existing.contains(&agent_id) {
                continue;
            }
            let Some(token) = generate_agent_token() else {
                return self.api_error(500, "internal_error");
            };
            if let Err(error) = self.store.upsert_agent_credential_with_token(
                &agent_id,
                &token_digest(&token),
                &token,
                now,
            ) {
                eprintln!(
                    "lanx-server: failed to store an agent credential ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
            return self.json_response(
                200,
                &AgentCredentialBody {
                    ok: true,
                    agent_id: &agent_id,
                    token: &token,
                },
            );
        }
        self.api_error(500, "internal_error")
    }

    fn admin_rotate_agent(&self, agent_id: &str) -> HttpResponse {
        match self.store.agent_credential_digest(agent_id) {
            Ok(Some(_)) => {}
            Ok(None) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read an agent credential ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        let Some(token) = generate_agent_token() else {
            return self.api_error(500, "internal_error");
        };
        let now = (self.clock)();
        if let Err(error) = self.store.upsert_agent_credential_with_token(
            agent_id,
            &token_digest(&token),
            &token,
            now,
        ) {
            eprintln!(
                "lanx-server: failed to rotate an agent credential ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &AgentCredentialBody {
                ok: true,
                agent_id,
                token: &token,
            },
        )
    }

    fn admin_delete_agent(&self, agent_id: &str) -> HttpResponse {
        match self.store.delete_agent_data(agent_id) {
            Ok(true) => {
                self.invalidate_public_services_cache();
                self.json_response(200, &OkBody { ok: true })
            }
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete agent data ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_agent_detail(&self, agent_id: &str) -> HttpResponse {
        let summary = match self.store.find_agent(agent_id) {
            Ok(Some(summary)) => summary,
            Ok(None) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to find agent detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let latest = match self.store.latest_report(agent_id) {
            Ok(report) => report,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read latest report for detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let created_at_ms = match self.store.list_agent_credentials() {
            Ok(credentials) => credentials
                .into_iter()
                .filter(|credential| credential.agent_id == agent_id)
                .map(|credential| credential.created_at_ms)
                .min(),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent credentials for detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let metadata = match self.metadata_map() {
            Ok(map) => map.get(agent_id).cloned(),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read metadata for detail ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };

        let now = (self.clock)();
        let offline_after_ms = self.effective_offline_after_seconds().saturating_mul(1000);
        let online = now.saturating_sub(summary.last_seen_ms) <= offline_after_ms;
        let report = latest.as_ref();
        let interfaces = report
            .map(|r| {
                r.metrics
                    .networks
                    .iter()
                    .map(|nic| AdminNetworkInterfaceDetail {
                        name: nic.interface.clone(),
                        mac_address: nic.mac_address.clone(),
                        ipv4_addrs: nic.ipv4_addrs.clone(),
                        ipv6_addrs: nic.ipv6_addrs.clone(),
                        rx_bytes: nic.rx_bytes,
                        tx_bytes: nic.tx_bytes,
                    })
                    .collect()
            })
            .unwrap_or_default();

        let detail = AdminAgentDetail {
            agent_id: summary.agent_id,
            hostname: summary.hostname,
            display_name: metadata.and_then(|m| m.display_name),
            os: summary.os,
            os_name: report.and_then(|r| r.os_name.clone()),
            os_version: report.and_then(|r| r.os_version.clone()),
            arch: summary.arch,
            cpu_model: report.and_then(|r| r.cpu_model.clone()),
            agent_version: report.map(|r| r.agent_version.clone()),
            region: report.and_then(|r| r.region.clone()),
            online,
            last_seen_ms: summary.last_seen_ms,
            created_at_ms,
            egress_ipv4: report.and_then(|r| r.egress_ipv4.clone()),
            egress_ipv6: report.and_then(|r| r.egress_ipv6.clone()),
            interfaces,
        };

        self.json_response(
            200,
            &AdminAgentDetailBody {
                ok: true,
                agent: detail,
            },
        )
    }

    fn handle_admin_notifications(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/admin/notifications/")
            .unwrap_or_default();
        let parts: Vec<&str> = rest.split('/').collect();
        match (parts.as_slice(), request.method.as_str()) {
            (["channels"], "GET") => self.admin_list_notification_channels(),
            (["channels"], "POST") => self.admin_upsert_notification_channel(request),
            (["channels", raw_id], "DELETE") => self.admin_delete_notification_channel(raw_id),
            (["channels", raw_id, "test"], "POST") => self.admin_test_notification_channel(raw_id),
            (["groups"], "GET") => self.admin_list_notification_groups(),
            (["groups"], "POST") => self.admin_upsert_notification_group(request),
            (["groups", raw_id], "DELETE") => self.admin_delete_notification_group(raw_id),
            (["rules"], "GET") => self.admin_list_alert_rules(),
            (["rules"], "POST") => self.admin_upsert_alert_rule(request),
            (["rules", raw_id], "DELETE") => self.admin_delete_alert_rule(raw_id),
            (["channels"] | ["groups"] | ["rules"], _) => self.api_error(405, "method_not_allowed"),
            (["channels", _] | ["groups", _] | ["rules", _], _) => {
                self.api_error(405, "method_not_allowed")
            }
            (["channels", _, "test"], _) => self.api_error(405, "method_not_allowed"),
            _ => self.api_error(404, "not_found"),
        }
    }

    fn admin_list_notification_channels(&self) -> HttpResponse {
        match self.store.list_notification_channels() {
            Ok(channels) => {
                let views: Vec<NotificationChannelView> = channels
                    .into_iter()
                    .map(NotificationChannelView::from)
                    .collect();
                self.json_response(
                    200,
                    &NotificationChannelsBody {
                        ok: true,
                        channels: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list notification channels ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_upsert_notification_channel(&self, request: &HttpRequest) -> HttpResponse {
        let body = match self.parse_admin_body(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let Ok(input) = serde_json::from_value::<NotificationChannelInput>(body) else {
            return self.api_error(400, "bad_request");
        };
        let name = input.name.trim().to_owned();
        if name.is_empty() || name.len() > 128 {
            return self.api_error(400, "bad_request");
        }
        let kind = input.kind.trim().to_owned();
        let config_json = match input.config {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        if crate::notifications::validate_channel_config(&kind, &config_json).is_err() {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("ch_{}", random_hex(8).unwrap_or_else(|| now.to_string())));
        let existing_created = self
            .store
            .list_notification_channels()
            .ok()
            .and_then(|list| list.into_iter().find(|c| c.id == id))
            .map(|c| c.created_at_ms);
        let channel = lanx_db::NotificationChannel {
            id: id.clone(),
            name,
            kind,
            enabled: input.enabled.unwrap_or(true),
            config_json,
            created_at_ms: existing_created.unwrap_or(now),
            updated_at_ms: now,
        };
        if let Err(error) = self.store.upsert_notification_channel(&channel) {
            eprintln!(
                "lanx-server: failed to upsert notification channel ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &NotificationChannelBody {
                ok: true,
                channel: NotificationChannelView::from(channel),
            },
        )
    }

    fn admin_delete_notification_channel(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        match self.store.delete_notification_channel(&id) {
            Ok(true) => self.json_response(200, &OkBody { ok: true }),
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete notification channel ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_test_notification_channel(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        let channels = match self.store.list_notification_channels() {
            Ok(list) => list,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read notification channel ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let Some(channel) = channels.into_iter().find(|c| c.id == id) else {
            return self.api_error(404, "not_found");
        };
        let result = crate::notifications::test_channel(&channel);
        self.json_response(200, &result)
    }

    fn admin_list_notification_groups(&self) -> HttpResponse {
        match self.store.list_notification_groups() {
            Ok(groups) => {
                let views: Vec<NotificationGroupView> = groups
                    .into_iter()
                    .map(NotificationGroupView::from)
                    .collect();
                self.json_response(
                    200,
                    &NotificationGroupsBody {
                        ok: true,
                        groups: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list notification groups ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_upsert_notification_group(&self, request: &HttpRequest) -> HttpResponse {
        let body = match self.parse_admin_body(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let Ok(input) = serde_json::from_value::<NotificationGroupInput>(body) else {
            return self.api_error(400, "bad_request");
        };
        let name = input.name.trim().to_owned();
        if name.is_empty() || name.len() > 128 {
            return self.api_error(400, "bad_request");
        }
        let now = (self.clock)();
        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("grp_{}", random_hex(8).unwrap_or_else(|| now.to_string())));
        let existing_created = self
            .store
            .list_notification_groups()
            .ok()
            .and_then(|list| list.into_iter().find(|g| g.id == id))
            .map(|g| g.created_at_ms);
        let group = lanx_db::NotificationGroup {
            id,
            name,
            channel_ids: input.channel_ids,
            created_at_ms: existing_created.unwrap_or(now),
            updated_at_ms: now,
        };
        if let Err(error) = self.store.upsert_notification_group(&group) {
            eprintln!(
                "lanx-server: failed to upsert notification group ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &NotificationGroupBody {
                ok: true,
                group: NotificationGroupView::from(group),
            },
        )
    }

    fn admin_delete_notification_group(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        match self.store.delete_notification_group(&id) {
            Ok(true) => self.json_response(200, &OkBody { ok: true }),
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete notification group ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_list_alert_rules(&self) -> HttpResponse {
        match self.store.list_alert_rules() {
            Ok(rules) => {
                let views: Vec<AlertRuleView> =
                    rules.into_iter().map(AlertRuleView::from).collect();
                self.json_response(
                    200,
                    &AlertRulesBody {
                        ok: true,
                        rules: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list alert rules ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_upsert_alert_rule(&self, request: &HttpRequest) -> HttpResponse {
        let body = match self.parse_admin_body(request) {
            Ok(body) => body,
            Err(response) => return response,
        };
        let Ok(input) = serde_json::from_value::<AlertRuleInput>(body) else {
            return self.api_error(400, "bad_request");
        };
        let name = input.name.trim().to_owned();
        if name.is_empty() || name.len() > 128 {
            return self.api_error(400, "bad_request");
        }
        let rule_type = input.rule_type.trim().to_owned();
        if !matches!(
            rule_type.as_str(),
            "agent_offline"
                | "cpu_usage"
                | "memory_usage"
                | "disk_usage"
                | "load_average"
                | "agent_sla"
                | "service_down"
                | "service_sla"
                | "service_packet_loss"
                | "egress_ip_change"
                | "composite"
        ) {
            return self.api_error(400, "bad_request");
        }
        let params_json = match input.params {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        let now = (self.clock)();
        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                format!("rule_{}", random_hex(8).unwrap_or_else(|| now.to_string()))
            });
        let existing_created = self
            .store
            .list_alert_rules()
            .ok()
            .and_then(|list| list.into_iter().find(|r| r.id == id))
            .map(|r| r.created_at_ms);
        let rule = lanx_db::AlertRule {
            id,
            name,
            enabled: input.enabled.unwrap_or(true),
            rule_type,
            params_json,
            scope_groups: input.scope_groups.unwrap_or_default(),
            scope_agents: input.scope_agents.unwrap_or_default(),
            scope_services: input.scope_services.unwrap_or_default(),
            notification_group_id: input.notification_group_id,
            cooldown_seconds: input.cooldown_seconds.unwrap_or(300),
            notify_recovery: input.notify_recovery.unwrap_or(true),
            created_at_ms: existing_created.unwrap_or(now),
            updated_at_ms: now,
        };
        if let Err(error) = self.store.upsert_alert_rule(&rule) {
            eprintln!(
                "lanx-server: failed to upsert alert rule ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &AlertRuleBody {
                ok: true,
                rule: AlertRuleView::from(rule),
            },
        )
    }

    fn admin_delete_alert_rule(&self, raw_id: &str) -> HttpResponse {
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        match self.store.delete_alert_rule(&id) {
            Ok(true) => {
                let _ = self.store.delete_alert_states_by_rule(&id);
                self.json_response(200, &OkBody { ok: true })
            }
            Ok(false) => self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete alert rule ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_install_agent(&self, agent_id: &str) -> HttpResponse {
        match self.store.agent_credential_digest(agent_id) {
            Ok(Some(_)) => {}
            Ok(None) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read an agent credential ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        match self.store.agent_credential_token(agent_id) {
            Ok(Some(token)) => self.json_response(
                200,
                &AgentCredentialBody {
                    ok: true,
                    agent_id,
                    token: &token,
                },
            ),
            Ok(None) => self.api_error(409, "token_unavailable"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read an agent token ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_profile(&self) -> HttpResponse {
        let admin = self
            .admin
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.json_response(
            200,
            &ProfileBody {
                ok: true,
                profile: ProfileView {
                    username: admin.username().map(str::to_owned),
                },
            },
        )
    }

    fn admin_update_profile(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<ProfileUpdateBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        // 读锁在校验后立即释放，随后再获取写锁更新凭据，避免同一线程同时持有读写锁导致死锁
        // Release the read guard right after verification, then take the write guard to update credentials, avoiding one thread holding both locks at once
        let (current_username, current_password_hash) = {
            let admin = self
                .admin
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !admin.is_configured() {
                return self.api_error(503, "auth_not_configured");
            }
            let username = admin.username().unwrap_or_default().to_owned();
            match self.limiter.attempt(
                &admin,
                request.peer.ip(),
                now,
                &username,
                &body.original_password,
            ) {
                LoginOutcome::Accepted => {}
                LoginOutcome::Rejected => return self.api_error(401, "unauthorized"),
                LoginOutcome::RateLimited => return self.api_error(429, "rate_limited"),
            }
            (
                username,
                admin.password_hash().map(str::to_owned).unwrap_or_default(),
            )
        };
        let requested_username = body.new_username.filter(|value| !value.is_empty());
        let requested_password = body.new_password.filter(|value| !value.is_empty());
        if requested_username.is_none() && requested_password.is_none() {
            return self.api_error(400, "bad_request");
        }
        let new_username = match requested_username {
            Some(username) => {
                if !is_valid_admin_username(&username) {
                    return self.api_error(400, "bad_request");
                }
                username
            }
            None => current_username,
        };
        let new_password_hash = match requested_password {
            Some(password) => {
                if !is_valid_new_password(&password) {
                    return self.api_error(400, "bad_request");
                }
                match hash_admin_password(&password) {
                    Some(hash) => hash,
                    None => return self.api_error(500, "internal_error"),
                }
            }
            None => current_password_hash,
        };
        let mut settings = BTreeMap::new();
        settings.insert(ADMIN_USERNAME_SETTING_KEY.to_owned(), new_username.clone());
        settings.insert(
            ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(),
            new_password_hash.clone(),
        );
        if let Err(error) = self.store.set_settings(&settings, now) {
            eprintln!(
                "lanx-server: failed to store admin profile ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        // 已有会话继续有效，登录凭据立即切换到新值；会话过期时间不受影响
        // Existing sessions stay valid and login credentials switch immediately; session expiry is unchanged
        let mut admin = self
            .admin
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *admin = AdminCredentials::from_config(Some(&new_username), Some(&new_password_hash));
        self.json_response(
            200,
            &ProfileBody {
                ok: true,
                profile: ProfileView {
                    username: Some(new_username),
                },
            },
        )
    }

    fn admin_groups(&self) -> HttpResponse {
        match self.groups_view() {
            Ok(groups) => self.json_response(200, &GroupsBody { ok: true, groups }),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent groups ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn groups_view(&self) -> lanx_db::Result<Vec<GroupView>> {
        let mut names: BTreeSet<String> = self.store.list_agent_groups()?.into_iter().collect();
        let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (agent_id, metadata) in self.store.list_agent_metadata()? {
            if let Some(group) = metadata.group_name.filter(|value| !value.is_empty()) {
                names.insert(group.clone());
                members.entry(group).or_default().push(agent_id);
            }
        }
        Ok(names
            .into_iter()
            .map(|name| {
                let mut agents = members.remove(&name).unwrap_or_default();
                agents.sort();
                let count = agents.len();
                GroupView {
                    name,
                    agents,
                    count,
                }
            })
            .collect())
    }

    fn admin_upsert_group(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<GroupUpsertBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        if !is_safe_admin_text(&body.name, MAX_AGENT_GROUP_LEN, false) {
            return self.api_error(400, "bad_request");
        }
        if body.agents.len() > MAX_GROUP_AGENTS {
            return self.api_error(400, "bad_request");
        }
        let mut listed = Vec::new();
        let mut seen = HashSet::new();
        for agent_id in &body.agents {
            if !seen.insert(agent_id.clone()) {
                continue;
            }
            match self.agent_exists(agent_id) {
                Ok(true) => listed.push(agent_id.clone()),
                Ok(false) => return self.api_error(400, "bad_request"),
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to check an agent ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            }
        }
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let now = (self.clock)();
        let listed_set: HashSet<&str> = listed.iter().map(String::as_str).collect();
        let mut updates: Vec<(String, AgentMetadataInput)> = Vec::new();
        for (agent_id, entry) in &metadata {
            if entry.group_name.as_deref() == Some(body.name.as_str())
                && !listed_set.contains(agent_id.as_str())
            {
                let mut input = metadata_to_input(entry);
                input.group_name = None;
                updates.push((agent_id.clone(), input));
            }
        }
        for agent_id in &listed {
            let mut input = metadata
                .get(agent_id)
                .map(metadata_to_input)
                .unwrap_or_default();
            input.group_name = Some(body.name.clone());
            updates.push((agent_id.clone(), input));
        }
        for (agent_id, input) in &updates {
            if let Err(error) = self.store.upsert_agent_metadata(agent_id, input) {
                eprintln!(
                    "lanx-server: failed to store agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        if let Err(error) = self.store.upsert_agent_group(&body.name, now) {
            eprintln!(
                "lanx-server: failed to store an agent group ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.invalidate_public_services_cache();
        self.admin_groups()
    }

    fn admin_delete_group(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<GroupDeleteBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        if !is_safe_admin_text(&body.name, MAX_AGENT_GROUP_LEN, false) {
            return self.api_error(400, "bad_request");
        }
        let metadata = match self.metadata_map() {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        for (agent_id, entry) in &metadata {
            if entry.group_name.as_deref() == Some(body.name.as_str()) {
                let mut input = metadata_to_input(entry);
                input.group_name = None;
                if let Err(error) = self.store.upsert_agent_metadata(agent_id, &input) {
                    eprintln!(
                        "lanx-server: failed to store agent metadata ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            }
        }
        if let Err(error) = self.store.delete_agent_group(&body.name) {
            eprintln!(
                "lanx-server: failed to delete an agent group ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.invalidate_public_services_cache();
        self.admin_groups()
    }

    fn admin_update_metadata(&self, request: &HttpRequest, agent_id: &str) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<MetadataUpdateBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        match self.agent_exists(agent_id) {
            Ok(true) => {}
            Ok(false) => return self.api_error(404, "not_found"),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to check an agent ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        }
        let _metadata_guard = self
            .revision_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let all_metadata = match self.store.list_agent_metadata() {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let existing = all_metadata
            .iter()
            .find(|(id, _)| id == agent_id)
            .map(|(_, metadata)| metadata.clone());
        let mut input = AgentMetadataInput {
            display_name: existing
                .as_ref()
                .and_then(|entry| entry.display_name.clone()),
            tags: existing
                .as_ref()
                .map(|entry| entry.tags.clone())
                .unwrap_or_default(),
            group_name: existing.as_ref().and_then(|entry| entry.group_name.clone()),
            display_index: existing
                .as_ref()
                .map(|entry| entry.display_index)
                .unwrap_or(0),
            hide_for_guest: existing
                .as_ref()
                .map(|entry| entry.hide_for_guest)
                .unwrap_or(false),
            note: existing.as_ref().and_then(|entry| entry.note.clone()),
            public_note: existing
                .as_ref()
                .and_then(|entry| entry.public_note.clone()),
            region: existing.as_ref().and_then(|entry| entry.region.clone()),
            enable_ddns: existing.as_ref().is_some_and(|entry| entry.enable_ddns),
            ddns_profiles: existing
                .as_ref()
                .map(|entry| entry.ddns_profiles.clone())
                .unwrap_or_default(),
        };
        if let Some(display_name) = body.display_name {
            input.display_name = match display_name {
                Some(value) if !value.trim().is_empty() => {
                    let trimmed = value.trim().to_owned();
                    if !is_safe_admin_text(&trimmed, 128, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(trimmed)
                }
                _ => None,
            };
        }
        if let Some(name) = input.display_name.as_deref() {
            let normalized = name.trim();
            if all_metadata.iter().any(|(other_id, metadata)| {
                other_id != agent_id
                    && metadata
                        .display_name
                        .as_deref()
                        .is_some_and(|other| other.trim() == normalized)
            }) {
                return self.api_error(409, "duplicate_display_name");
            }
        }
        if let Some(tags) = body.tags {
            if tags.len() > MAX_AGENT_TAGS
                || tags
                    .iter()
                    .any(|tag| !is_safe_admin_text(tag, MAX_AGENT_TAG_LEN, false))
            {
                return self.api_error(400, "bad_request");
            }
            input.tags = tags;
        }
        if let Some(group_name) = body.group_name {
            input.group_name = match group_name {
                Some(value) if !value.is_empty() => {
                    if !is_safe_admin_text(&value, MAX_AGENT_GROUP_LEN, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(display_index) = body.display_index {
            input.display_index = display_index;
        }
        if let Some(hide_for_guest) = body.hide_for_guest {
            input.hide_for_guest = hide_for_guest;
        }
        if let Some(note) = body.note {
            input.note = match note {
                Some(value) if !value.is_empty() => {
                    if !is_safe_admin_text(&value, MAX_AGENT_NOTE_LEN, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(public_note) = body.public_note {
            input.public_note = match public_note {
                Some(value) if !value.is_empty() => {
                    if !is_safe_admin_text(&value, MAX_AGENT_NOTE_LEN, false) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(region) = body.region {
            input.region = match region {
                Some(value) if !value.is_empty() => {
                    if !is_valid_region(&value) {
                        return self.api_error(400, "bad_request");
                    }
                    Some(value)
                }
                _ => None,
            };
        }
        if let Some(enable_ddns) = body.enable_ddns {
            input.enable_ddns = enable_ddns;
        }
        if let Some(profiles) = body.ddns_profiles {
            let mut unique: Vec<String> = Vec::with_capacity(profiles.len());
            for id in profiles {
                if !crate::ddns::is_valid_profile_id(&id) {
                    return self.api_error(400, "bad_request");
                }
                if unique.contains(&id) {
                    continue;
                }
                unique.push(id);
            }
            if unique.len() > MAX_AGENT_DDNS_PROFILES {
                return self.api_error(400, "bad_request");
            }
            if !unique.is_empty() {
                let known = match self.store.list_ddns_profiles() {
                    Ok(profiles) => profiles,
                    Err(error) => {
                        eprintln!(
                            "lanx-server: failed to list DDNS profiles ({})",
                            db_error_category(&error)
                        );
                        return self.api_error(500, "internal_error");
                    }
                };
                if unique
                    .iter()
                    .any(|id| !known.iter().any(|profile| &profile.id == id))
                {
                    return self.api_error(400, "bad_request");
                }
            }
            input.ddns_profiles = unique;
        }
        let metadata = match self.store.upsert_agent_metadata(agent_id, &input) {
            Ok(metadata) => metadata,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to store agent metadata ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        drop(_metadata_guard);
        self.invalidate_public_services_cache();
        self.json_response(
            200,
            &MetadataBody {
                ok: true,
                agent_id,
                metadata: MetadataView::from(&metadata),
            },
        )
    }

    fn admin_services(&self) -> HttpResponse {
        let targets = match self.store.list_service_targets() {
            Ok(targets) => targets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list service targets ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let revision = match actions_revision(self.store.as_ref()) {
            Ok(revision) => revision,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read the action revision ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let services: Vec<ServiceView> = targets.iter().map(ServiceView::from).collect();
        self.json_response(
            200,
            &AdminServicesBody {
                ok: true,
                revision,
                services,
            },
        )
    }

    fn admin_upsert_service(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<ServiceUpsertBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let now = (self.clock)();
        let targets = match self.store.list_service_targets() {
            Ok(targets) => targets,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list service targets ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let existing = body
            .id
            .as_ref()
            .and_then(|id| targets.iter().find(|target| &target.id == id));
        if existing.is_none() && targets.len() >= MAX_SERVICE_TARGETS {
            return self.api_error(400, "bad_request");
        }
        if !is_safe_admin_text(&body.name, lanx_proto::MAX_SERVICE_NAME_LEN, false) {
            return self.api_error(400, "bad_request");
        }
        if !matches!(body.kind.as_str(), "http" | "https" | "tcp" | "icmp") {
            return self.api_error(400, "bad_request");
        }
        if !is_safe_service_target(&body.kind, &body.target) {
            return self.api_error(400, "bad_request");
        }
        let interval_seconds = body.interval_seconds.unwrap_or(60);
        if !(lanx_proto::MIN_SERVICE_INTERVAL_SECONDS..=lanx_proto::MAX_SERVICE_INTERVAL_SECONDS)
            .contains(&interval_seconds)
        {
            return self.api_error(400, "bad_request");
        }
        let timeout_ms = body.timeout_ms.unwrap_or(3000);
        if !(lanx_proto::MIN_SERVICE_TIMEOUT_MS..=lanx_proto::MAX_SERVICE_TIMEOUT_MS)
            .contains(&timeout_ms)
        {
            return self.api_error(400, "bad_request");
        }
        let groups = body.groups.unwrap_or_default();
        let agents = body.agents.unwrap_or_default();
        if groups.len() > MAX_SERVICE_GROUPS || agents.len() > MAX_SERVICE_AGENTS {
            return self.api_error(400, "bad_request");
        }
        let known_groups = match self.known_group_names() {
            Ok(groups) => groups,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent groups ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if groups.iter().any(|group| !known_groups.contains(group)) {
            return self.api_error(400, "bad_request");
        }
        for agent in &agents {
            match self.agent_exists(agent) {
                Ok(true) => {}
                Ok(false) => return self.api_error(400, "bad_request"),
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to check an agent ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            }
        }
        let id = match body.id {
            Some(id) => {
                if !is_valid_service_id(&id) {
                    return self.api_error(400, "bad_request");
                }
                id
            }
            None => match generate_service_id(&targets) {
                Some(id) => id,
                None => return self.api_error(500, "internal_error"),
            },
        };
        let target = ServiceTarget {
            id,
            name: body.name,
            kind: body.kind,
            target: body.target,
            interval_seconds,
            timeout_ms,
            enabled: body.enabled.unwrap_or(true),
            groups,
            agents,
            created_ms: existing.map(|entry| entry.created_ms).unwrap_or(now),
            updated_ms: now,
        };
        if let Err(error) = self.store.upsert_service_target(&target) {
            eprintln!(
                "lanx-server: failed to store a service target ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.invalidate_public_services_cache();
        let revision = match bump_actions_revision(self.store.as_ref(), &self.revision_lock, now) {
            Ok(revision) => revision,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to bump the action revision ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        self.json_response(
            200,
            &AdminServiceBody {
                ok: true,
                revision,
                service: ServiceView::from(&target),
            },
        )
    }

    fn handle_admin_service_subpath(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/admin/services/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        let (Some(raw_id), Some("delete"), None) = shape else {
            return self.api_error(404, "not_found");
        };
        if request.method != "POST" {
            return self.api_error(405, "method_not_allowed");
        }
        let Some(id) = decode_component(raw_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_service_id(&id) {
            return self.api_error(400, "bad_request");
        }
        if let Err(response) = self.parse_admin_body(request) {
            return response;
        }
        self.admin_delete_service(&id)
    }

    fn admin_delete_service(&self, id: &str) -> HttpResponse {
        let deleted = match self.store.delete_service_target(id) {
            Ok(deleted) => deleted,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete a service target ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if !deleted {
            return self.api_error(404, "not_found");
        }
        self.invalidate_public_services_cache();
        let now = (self.clock)();
        match bump_actions_revision(self.store.as_ref(), &self.revision_lock, now) {
            Ok(revision) => self.json_response(200, &AdminRevisionBody { ok: true, revision }),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to bump the action revision ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_ddns_profiles(&self) -> HttpResponse {
        match self.store.list_ddns_profiles() {
            Ok(profiles) => {
                let views: Vec<DdnsProfileView> =
                    profiles.iter().map(DdnsProfileView::from).collect();
                self.json_response(
                    200,
                    &DdnsProfilesBody {
                        ok: true,
                        profiles: views,
                    },
                )
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list DDNS profiles ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_ddns_providers(&self) -> HttpResponse {
        self.json_response(
            200,
            &DdnsProvidersBody {
                ok: true,
                providers: crate::ddns::PROVIDERS,
            },
        )
    }

    fn admin_upsert_ddns_profile(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<DdnsProfileUpsertBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let profiles = match self.store.list_ddns_profiles() {
            Ok(profiles) => profiles,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list DDNS profiles ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        let existing = match body.id.as_deref() {
            Some(raw_id) => {
                if !crate::ddns::is_valid_profile_id(raw_id) {
                    return self.api_error(400, "bad_request");
                }
                match profiles.iter().find(|profile| profile.id == raw_id) {
                    Some(profile) => Some(profile.clone()),
                    None => return self.api_error(404, "not_found"),
                }
            }
            None => None,
        };
        let now = (self.clock)();
        let id = match &existing {
            Some(profile) => profile.id.clone(),
            None => match generate_ddns_profile_id(&profiles) {
                Some(id) => id,
                None => return self.api_error(500, "internal_error"),
            },
        };
        let provider = body.provider.trim().to_owned();
        let name = body.name.trim().to_owned();
        let raw_domains = match body.domains {
            Some(domains) => domains,
            None => existing
                .as_ref()
                .map(|profile| profile.domains.clone())
                .unwrap_or_default(),
        };
        let domains = match crate::ddns::normalize_domains(&raw_domains) {
            Ok(domains) => domains,
            Err(_) => return self.api_error(400, "bad_request"),
        };
        let keep_or_set = |incoming: Option<String>, old: Option<&str>| -> String {
            match incoming {
                Some(value) if !value.is_empty() => value,
                _ => old.unwrap_or("").to_owned(),
            }
        };
        let access_id = match body.access_id {
            Some(value) => value,
            None => existing
                .as_ref()
                .map(|profile| profile.access_id.clone())
                .unwrap_or_default(),
        };
        let access_secret = keep_or_set(
            body.access_secret,
            existing
                .as_ref()
                .map(|profile| profile.access_secret.as_str()),
        );
        let webhook_url = match body.webhook_url.map(|url| url.trim().to_owned()) {
            Some(url) if !url.is_empty() => url,
            _ => existing
                .as_ref()
                .map(|profile| profile.webhook_url.clone())
                .unwrap_or_default(),
        };
        let webhook_request_body = keep_or_set(
            body.webhook_request_body,
            existing
                .as_ref()
                .map(|profile| profile.webhook_request_body.as_str()),
        );
        let webhook_headers = keep_or_set(
            body.webhook_headers,
            existing
                .as_ref()
                .map(|profile| profile.webhook_headers.as_str()),
        );
        let profile = DdnsProfile {
            id,
            name,
            provider,
            enable_ipv4: body
                .enable_ipv4
                .or_else(|| existing.as_ref().map(|profile| profile.enable_ipv4))
                .unwrap_or(false),
            enable_ipv6: body
                .enable_ipv6
                .or_else(|| existing.as_ref().map(|profile| profile.enable_ipv6))
                .unwrap_or(false),
            max_retries: body
                .max_retries
                .or_else(|| existing.as_ref().map(|profile| profile.max_retries))
                .unwrap_or(3),
            domains,
            access_id,
            access_secret,
            webhook_url,
            webhook_method: body
                .webhook_method
                .or_else(|| existing.as_ref().map(|profile| profile.webhook_method))
                .unwrap_or(1),
            webhook_request_type: body
                .webhook_request_type
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.webhook_request_type)
                })
                .unwrap_or(1),
            webhook_request_body,
            webhook_headers,
            ipv4_source: body
                .ipv4_source
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| !value.is_empty())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv4_source.clone()))
                .unwrap_or_else(|| "egress".to_owned()),
            ipv4_interface: body
                .ipv4_interface
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.ipv4_interface.clone())
                })
                .unwrap_or_default(),
            ipv4_match: body
                .ipv4_match
                .map(|value| value.trim().to_owned())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv4_match.clone()))
                .unwrap_or_default(),
            ipv6_source: body
                .ipv6_source
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| !value.is_empty())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv6_source.clone()))
                .unwrap_or_else(|| "egress".to_owned()),
            ipv6_interface: body
                .ipv6_interface
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.ipv6_interface.clone())
                })
                .unwrap_or_default(),
            ipv6_match: body
                .ipv6_match
                .map(|value| value.trim().to_owned())
                .or_else(|| existing.as_ref().map(|profile| profile.ipv6_match.clone()))
                .unwrap_or_default(),
            notify_success_group_id: body
                .notify_success_group_id
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.notify_success_group_id.clone())
                })
                .unwrap_or_default(),
            notify_failure_group_id: body
                .notify_failure_group_id
                .map(|value| value.trim().to_owned())
                .or_else(|| {
                    existing
                        .as_ref()
                        .map(|profile| profile.notify_failure_group_id.clone())
                })
                .unwrap_or_default(),
            created_ms: existing
                .as_ref()
                .map(|profile| profile.created_ms)
                .unwrap_or(now),
            updated_ms: match &existing {
                Some(profile) => now.max(profile.updated_ms.saturating_add(1)),
                None => now,
            },
        };
        if crate::ddns::validate_profile(&profile).is_err() {
            return self.api_error(400, "bad_request");
        }
        if let Err(error) = self.store.upsert_ddns_profile(&profile) {
            eprintln!(
                "lanx-server: failed to store a DDNS profile ({})",
                db_error_category(&error)
            );
            return self.api_error(500, "internal_error");
        }
        self.json_response(
            200,
            &DdnsProfileBody {
                ok: true,
                profile: DdnsProfileView::from(&profile),
            },
        )
    }

    fn handle_admin_ddns_subpath(&self, request: &HttpRequest) -> HttpResponse {
        if self.authenticate(request).is_none() {
            return self.api_error(401, "unauthorized");
        }
        let rest = request
            .path
            .strip_prefix("/api/v1/admin/ddns/")
            .unwrap_or_default();
        let mut parts = rest.split('/');
        let shape = (parts.next(), parts.next(), parts.next());
        match (shape, request.method.as_str()) {
            ((Some("providers"), None, None), "GET") => self.admin_ddns_providers(),
            ((Some("providers"), None, None), _) => self.api_error(405, "method_not_allowed"),
            ((Some("batch-delete"), None, None), "POST") => self.admin_batch_delete_ddns(request),
            ((Some("batch-delete"), None, None), _) => self.api_error(405, "method_not_allowed"),
            ((Some(raw_id), Some("delete"), None), "POST") => {
                if let Err(response) = self.parse_admin_body(request) {
                    return response;
                }
                let Some(id) = decode_component(raw_id) else {
                    return self.api_error(400, "bad_request");
                };
                if !crate::ddns::is_valid_profile_id(&id) {
                    return self.api_error(400, "bad_request");
                }
                self.admin_delete_ddns_profiles(&[id])
            }
            ((Some(_raw_id), Some("delete"), None), _) => self.api_error(405, "method_not_allowed"),
            _ => self.api_error(404, "not_found"),
        }
    }

    fn admin_batch_delete_ddns(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<DdnsBatchDeleteBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        if body.ids.is_empty() || body.ids.len() > MAX_DDNS_BATCH_DELETE {
            return self.api_error(400, "bad_request");
        }
        let mut unique: Vec<String> = Vec::with_capacity(body.ids.len());
        for id in body.ids {
            if !crate::ddns::is_valid_profile_id(&id) {
                return self.api_error(400, "bad_request");
            }
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        self.admin_delete_ddns_profiles(&unique)
    }

    fn admin_delete_ddns_profiles(&self, ids: &[String]) -> HttpResponse {
        let deleted = match self.store.delete_ddns_profiles(ids) {
            Ok(deleted) => deleted,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to delete DDNS profiles ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if deleted == 0 {
            return self.api_error(404, "not_found");
        }
        self.remove_ddns_profile_bindings(ids);
        self.json_response(200, &DdnsDeleteBody { ok: true, deleted })
    }

    /// 删除 DDNS 配置后从全部 agent 元数据中移除对应绑定
    /// Remove the deleted DDNS profile identifiers from every agent metadata binding
    fn remove_ddns_profile_bindings(&self, ids: &[String]) {
        let entries = match self.store.list_agent_metadata() {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to list agent metadata for DDNS cleanup ({})",
                    db_error_category(&error)
                );
                return;
            }
        };
        for (agent_id, metadata) in entries {
            if !metadata
                .ddns_profiles
                .iter()
                .any(|id| ids.iter().any(|removed| removed == id))
            {
                continue;
            }
            let mut input = metadata_to_input(&metadata);
            input
                .ddns_profiles
                .retain(|id| !ids.iter().any(|removed| removed == id));
            if let Err(error) = self.store.upsert_agent_metadata(&agent_id, &input) {
                eprintln!(
                    "lanx-server: failed to clear a DDNS binding ({})",
                    db_error_category(&error)
                );
            }
        }
    }

    fn admin_settings(&self) -> HttpResponse {
        match self.store.all_settings() {
            Ok(raw) => {
                let mut settings = decode_settings(&raw, true);
                settings
                    .entry("offline_after_seconds".to_owned())
                    .or_insert_with(|| {
                        serde_json::Value::from(self.effective_offline_after_seconds())
                    });
                let default_web = self.default_web_listen.read().ok().and_then(|guard| *guard);
                let default_web_tls_cert = self
                    .default_web_tls_cert
                    .read()
                    .ok()
                    .and_then(|guard| guard.clone())
                    .unwrap_or_default();
                let default_web_tls_key = self
                    .default_web_tls_key
                    .read()
                    .ok()
                    .and_then(|guard| guard.clone())
                    .unwrap_or_default();
                let default_report = self
                    .default_report_listen
                    .read()
                    .ok()
                    .map(|guard| *guard)
                    .unwrap_or_default();
                for (key, default_addr) in [
                    ("web_listen", default_web),
                    ("http_listen", default_report.http),
                    ("ws_listen", default_report.ws),
                    ("tcp_listen", default_report.tcp),
                ] {
                    settings.entry(key.to_owned()).or_insert_with(|| {
                        serde_json::Value::String(
                            default_addr
                                .map(|addr| addr.to_string())
                                .unwrap_or_default(),
                        )
                    });
                }
                settings
                    .entry("web_tls_cert".to_owned())
                    .or_insert_with(|| serde_json::Value::String(default_web_tls_cert));
                settings
                    .entry("web_tls_key".to_owned())
                    .or_insert_with(|| serde_json::Value::String(default_web_tls_key));
                for key in ["http_tls_cert", "http_tls_key", "ws_tls_cert", "ws_tls_key"] {
                    settings
                        .entry(key.to_owned())
                        .or_insert_with(|| serde_json::Value::String(String::new()));
                }
                settings
                    .entry("tls_reload_interval_seconds".to_owned())
                    .or_insert_with(|| {
                        serde_json::Value::from(DEFAULT_TLS_RELOAD_INTERVAL_SECONDS)
                    });
                self.json_response(200, &SettingsBody { ok: true, settings })
            }
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read settings ({})",
                    db_error_category(&error)
                );
                self.api_error(500, "internal_error")
            }
        }
    }

    fn admin_update_settings(&self, request: &HttpRequest) -> HttpResponse {
        let value = match self.parse_admin_body(request) {
            Ok(value) => value,
            Err(response) => return response,
        };
        let Ok(body) = serde_json::from_value::<SettingsUpdateBody>(value) else {
            return self.api_error(400, "bad_request");
        };
        let mut encoded = BTreeMap::new();
        for (key, value) in &body.settings {
            let Some(stored) = encode_setting(key, value) else {
                return self.api_error(400, "bad_request");
            };
            encoded.insert(key.clone(), stored);
        }
        if !encoded.is_empty() {
            let current_for_tls = if encoded.contains_key("web_tls_cert")
                || encoded.contains_key("web_tls_key")
                || encoded.contains_key("http_tls_cert")
                || encoded.contains_key("http_tls_key")
                || encoded.contains_key("ws_tls_cert")
                || encoded.contains_key("ws_tls_key")
                || encoded.contains_key("tls_reload_interval_seconds")
            {
                self.store.all_settings().unwrap_or_default()
            } else {
                BTreeMap::new()
            };
            for (cert_key, key_key, err_code) in [
                ("web_tls_cert", "web_tls_key", "web_tls_pair_required"),
                ("http_tls_cert", "http_tls_key", "http_tls_pair_required"),
                ("ws_tls_cert", "ws_tls_key", "ws_tls_pair_required"),
            ] {
                if encoded.contains_key(cert_key) || encoded.contains_key(key_key) {
                    let resolve_tls = |key: &str| {
                        encoded
                            .get(key)
                            .or_else(|| current_for_tls.get(key))
                            .map(|raw| raw.trim())
                            .unwrap_or("")
                    };
                    let cert_empty = resolve_tls(cert_key).is_empty();
                    let key_empty = resolve_tls(key_key).is_empty();
                    if cert_empty != key_empty {
                        return self.api_error(400, err_code);
                    }
                }
            }
            let report_listen_changed = encoded.contains_key("http_listen")
                || encoded.contains_key("ws_listen")
                || encoded.contains_key("tcp_listen")
                || encoded.contains_key("http_tls_cert")
                || encoded.contains_key("http_tls_key")
                || encoded.contains_key("ws_tls_cert")
                || encoded.contains_key("ws_tls_key")
                || encoded.contains_key("tls_reload_interval_seconds");
            if report_listen_changed {
                let reloader = self
                    .reload_report_listeners
                    .read()
                    .ok()
                    .and_then(|guard| guard.clone());
                if let Some(reloader) = reloader {
                    let current = self.store.all_settings().unwrap_or_default();
                    let defaults = self
                        .default_report_listen
                        .read()
                        .ok()
                        .map(|guard| *guard)
                        .unwrap_or_default();
                    let resolve = |key: &str, fallback: Option<std::net::SocketAddr>| {
                        if let Some(raw) = encoded.get(key) {
                            parse_setting_socket_addr(raw)
                        } else if let Some(raw) = current.get(key) {
                            parse_setting_socket_addr(raw)
                        } else {
                            fallback
                        }
                    };
                    let resolve_opt_path = |key: &str| {
                        let raw = encoded
                            .get(key)
                            .or_else(|| current.get(key))
                            .map(|v| v.trim())
                            .unwrap_or("");
                        if raw.is_empty() {
                            None
                        } else {
                            Some(raw.to_owned())
                        }
                    };
                    let reload_interval_seconds = encoded
                        .get("tls_reload_interval_seconds")
                        .or_else(|| current.get("tls_reload_interval_seconds"))
                        .and_then(|raw| raw.parse::<u64>().ok())
                        .filter(|secs| (10..=86_400).contains(secs))
                        .unwrap_or(DEFAULT_TLS_RELOAD_INTERVAL_SECONDS);
                    let target = ReportListenAddrs {
                        http: resolve("http_listen", defaults.http),
                        ws: resolve("ws_listen", defaults.ws),
                        tcp: resolve("tcp_listen", defaults.tcp),
                    };
                    let tls_config = ReportTlsConfig {
                        http_cert: resolve_opt_path("http_tls_cert"),
                        http_key: resolve_opt_path("http_tls_key"),
                        ws_cert: resolve_opt_path("ws_tls_cert"),
                        ws_key: resolve_opt_path("ws_tls_key"),
                        reload_interval_seconds,
                    };
                    if let Err(code) = reloader(target, tls_config) {
                        return self.api_error(400, code);
                    }
                }
            }
            let now = (self.clock)();
            if let Err(error) = self.store.set_settings(&encoded, now) {
                eprintln!(
                    "lanx-server: failed to store settings ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
            if let Some(seconds) = encoded
                .get("offline_after_seconds")
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|seconds| (5..=3600).contains(seconds))
            {
                self.offline_after_seconds.store(seconds, Ordering::Relaxed);
            }
        }
        self.admin_settings()
    }

    fn admin_restart_server(&self) -> HttpResponse {
        let callback = self
            .restart_server
            .read()
            .ok()
            .and_then(|guard| guard.clone());
        let Some(callback) = callback else {
            return self.api_error(503, "restart_unavailable");
        };
        callback();
        self.json_response(200, &OkBody { ok: true })
    }

    fn agent_exists(&self, agent_id: &str) -> lanx_db::Result<bool> {
        if self.store.agent_credential_digest(agent_id)?.is_some() {
            return Ok(true);
        }
        Ok(self.store.find_agent(agent_id)?.is_some())
    }

    fn all_agent_ids(&self) -> lanx_db::Result<HashSet<String>> {
        let mut ids = HashSet::new();
        for credential in self.store.list_agent_credentials()? {
            ids.insert(credential.agent_id);
        }
        for summary in self.store.list_agents()? {
            ids.insert(summary.agent_id);
        }
        Ok(ids)
    }

    fn metadata_map(&self) -> lanx_db::Result<HashMap<String, AgentMetadata>> {
        Ok(self.store.list_agent_metadata()?.into_iter().collect())
    }

    fn known_group_names(&self) -> lanx_db::Result<HashSet<String>> {
        let mut names: HashSet<String> = self.store.list_agent_groups()?.into_iter().collect();
        for (_, metadata) in self.store.list_agent_metadata()? {
            if let Some(group) = metadata.group_name {
                names.insert(group);
            }
        }
        Ok(names)
    }

    fn invalidate_public_services_cache(&self) {
        let mut cache = self
            .public_services_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = None;
    }

    fn parse_admin_body(&self, request: &HttpRequest) -> Result<serde_json::Value, HttpResponse> {
        if request.body.len() > MAX_ADMIN_BODY_BYTES {
            return Err(self.api_error(413, "payload_too_large"));
        }
        if !content_type_is_json(request) {
            return Err(self.api_error(415, "bad_request"));
        }
        let value: serde_json::Value = serde_json::from_slice(&request.body)
            .map_err(|_| self.api_error(400, "bad_request"))?;
        if value.is_object() {
            Ok(value)
        } else {
            Err(self.api_error(400, "bad_request"))
        }
    }

    fn history_response(
        &self,
        agent_id: &str,
        history: &[lanx_proto::AgentReport],
        show_version: bool,
    ) -> HttpResponse {
        match build_history_body(agent_id, history, self.json_limit, show_version) {
            Some(body) => self.finish_json(200, body),
            None => self.api_error(503, "internal_error"),
        }
    }

    fn traffic(&self, request: &HttpRequest, raw_agent_id: &str) -> HttpResponse {
        let Some(agent_id) = decode_component(raw_agent_id) else {
            return self.api_error(400, "bad_request");
        };
        if !is_valid_agent_id(&agent_id) {
            return self.api_error(400, "bad_request");
        }
        self.traffic_for_agent(request, &agent_id)
    }

    fn traffic_for_agent(&self, request: &HttpRequest, agent_id: &str) -> HttpResponse {
        let now = (self.clock)();
        let Some(query) = parse_traffic_query(request.query.as_deref(), now) else {
            return self.api_error(400, "bad_request");
        };
        let days = match self.store.traffic_daily(
            agent_id,
            &query.from,
            &query.to,
            query.interface.as_deref(),
        ) {
            Ok(days) => days,
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read daily traffic ({})",
                    db_error_category(&error)
                );
                return self.api_error(500, "internal_error");
            }
        };
        if days.is_empty() {
            let exists = match self.store.find_agent(agent_id) {
                Ok(agent) => agent.is_some(),
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to find an agent ({})",
                        db_error_category(&error)
                    );
                    return self.api_error(500, "internal_error");
                }
            };
            if !exists {
                return self.api_error(404, "not_found");
            }
        }
        self.traffic_response(agent_id, &query, &days)
    }

    fn traffic_response(
        &self,
        agent_id: &str,
        query: &TrafficQuery,
        days: &[lanx_db::TrafficDay],
    ) -> HttpResponse {
        let mut rx_total = 0u64;
        let mut tx_total = 0u64;
        for day in days {
            rx_total = rx_total.saturating_add(day.rx_bytes);
            tx_total = tx_total.saturating_add(day.tx_bytes);
        }
        let views: Vec<TrafficDayView<'_>> = days
            .iter()
            .map(|day| TrafficDayView {
                day: &day.day,
                rx_bytes: day.rx_bytes,
                tx_bytes: day.tx_bytes,
            })
            .collect();
        self.json_response(
            200,
            &TrafficBody {
                ok: true,
                agent_id,
                from: &query.from,
                to: &query.to,
                timezone: "UTC",
                days: views,
                totals: TrafficTotals {
                    rx_bytes: rx_total,
                    tx_bytes: tx_total,
                },
            },
        )
    }

    fn authenticate(&self, request: &HttpRequest) -> Option<u64> {
        self.authenticate_at(request, (self.clock)())
    }

    fn authenticate_at(&self, request: &HttpRequest, now_ms: u64) -> Option<u64> {
        let session_id = session_cookie(request)?;
        self.sessions.lookup(session_id, now_ms)
    }

    fn json_response<T: Serialize>(&self, status: u16, value: &T) -> HttpResponse {
        match serialize_limited(value, self.json_limit) {
            Some(body) => self.finish_json(status, body),
            None => self.api_error(503, "internal_error"),
        }
    }

    fn finish_json(&self, status: u16, body: Vec<u8>) -> HttpResponse {
        match self.budget.try_reserve(body.len()) {
            Some(guard) => HttpResponse::new(status, "application/json", body)
                .with_header("Cache-Control", "no-store")
                .with_release(move || drop(guard)),
            None => {
                drop(body);
                self.api_error(503, "internal_error")
            }
        }
    }

    fn api_error(&self, status: u16, code: &str) -> HttpResponse {
        let body = format!("{{\"ok\":false,\"error\":\"{code}\"}}");
        HttpResponse::new(status, "application/json", body).with_header("Cache-Control", "no-store")
    }
}

#[derive(Serialize)]
struct LoginBody {
    ok: bool,
    expires_in_seconds: u64,
}

#[derive(Serialize)]
struct OkBody {
    ok: bool,
}

#[derive(Serialize)]
struct SessionBody {
    ok: bool,
    authenticated: bool,
    expires_in_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    server_version: Option<&'static str>,
}

#[derive(Serialize)]
struct AgentsBody<'a> {
    ok: bool,
    server_time_ms: u64,
    offline_after_seconds: u64,
    agents: Vec<AgentView<'a>>,
}

#[derive(Serialize)]
struct AgentView<'a> {
    agent_id: &'a str,
    hostname: &'a str,
    os: &'a str,
    arch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_version: Option<&'a str>,
    os_name: Option<&'a str>,
    os_version: Option<&'a str>,
    cpu_model: Option<&'a str>,
    region: Option<String>,
    public_ip: Option<&'a str>,
    last_seen_ms: u64,
    online: bool,
    display_name: Option<String>,
    tags: Vec<String>,
    group_name: Option<String>,
    display_index: i64,
    hide_for_guest: bool,
    note: Option<String>,
    public_note: Option<String>,
    latest: &'a Option<lanx_proto::AgentReport>,
}

#[derive(Serialize)]
struct PublicAgentsBody<'a> {
    ok: bool,
    server_time_ms: u64,
    offline_after_seconds: u64,
    agents: Vec<PublicAgentView<'a>>,
}

#[derive(Serialize)]
struct PublicAgentView<'a> {
    agent_id: &'a str,
    hostname: &'a str,
    os: &'a str,
    arch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_version: Option<&'a str>,
    os_name: Option<&'a str>,
    os_version: Option<&'a str>,
    cpu_model: Option<&'a str>,
    region: Option<String>,
    public_ip: Option<&'a str>,
    last_seen_ms: u64,
    online: bool,
    display_name: Option<String>,
    tags: Vec<String>,
    group_name: Option<String>,
    display_index: i64,
    public_note: Option<String>,
    uptime_seconds: Option<u64>,
    cpu_percent: Option<f64>,
    memory_total_bytes: Option<u64>,
    memory_used_bytes: Option<u64>,
    swap_total_bytes: Option<u64>,
    swap_used_bytes: Option<u64>,
    disk_total_bytes: Option<u64>,
    disk_used_bytes: Option<u64>,
    net_rx_bytes: Option<u64>,
    net_tx_bytes: Option<u64>,
    net_rx_bytes_per_sec: Option<f64>,
    net_tx_bytes_per_sec: Option<f64>,
    load: Option<PublicLoad>,
}

#[derive(Serialize)]
struct PublicLoad {
    one: f64,
    five: f64,
    fifteen: f64,
}

#[derive(Serialize)]
struct PublicAgentDetailBody<'a> {
    ok: bool,
    server_time_ms: u64,
    offline_after_seconds: u64,
    agent: PublicAgentDetail<'a>,
}

#[derive(Serialize)]
struct PublicAgentDetail<'a> {
    #[serde(flatten)]
    summary: PublicAgentView<'a>,
    latest: Option<PublicLatest<'a>>,
}

#[derive(Serialize)]
struct PublicLatest<'a> {
    timestamp_ms: u64,
    metrics: &'a Metrics,
}

#[derive(Deserialize)]
struct NotificationChannelInput {
    id: Option<String>,
    name: String,
    kind: String,
    enabled: Option<bool>,
    config: serde_json::Value,
}

#[derive(Serialize)]
struct NotificationChannelsBody {
    ok: bool,
    channels: Vec<NotificationChannelView>,
}

#[derive(Serialize)]
struct NotificationChannelBody {
    ok: bool,
    channel: NotificationChannelView,
}

#[derive(Serialize)]
struct NotificationChannelView {
    id: String,
    name: String,
    kind: String,
    enabled: bool,
    config: serde_json::Value,
    created_at_ms: u64,
    updated_at_ms: u64,
}

impl From<lanx_db::NotificationChannel> for NotificationChannelView {
    fn from(c: lanx_db::NotificationChannel) -> Self {
        let config = serde_json::from_str(&c.config_json)
            .unwrap_or(serde_json::Value::String(c.config_json));
        Self {
            id: c.id,
            name: c.name,
            kind: c.kind,
            enabled: c.enabled,
            config,
            created_at_ms: c.created_at_ms,
            updated_at_ms: c.updated_at_ms,
        }
    }
}

#[derive(Deserialize)]
struct NotificationGroupInput {
    id: Option<String>,
    name: String,
    channel_ids: Vec<String>,
}

#[derive(Serialize)]
struct NotificationGroupsBody {
    ok: bool,
    groups: Vec<NotificationGroupView>,
}

#[derive(Serialize)]
struct NotificationGroupBody {
    ok: bool,
    group: NotificationGroupView,
}

#[derive(Serialize)]
struct NotificationGroupView {
    id: String,
    name: String,
    channel_ids: Vec<String>,
    created_at_ms: u64,
    updated_at_ms: u64,
}

impl From<lanx_db::NotificationGroup> for NotificationGroupView {
    fn from(g: lanx_db::NotificationGroup) -> Self {
        Self {
            id: g.id,
            name: g.name,
            channel_ids: g.channel_ids,
            created_at_ms: g.created_at_ms,
            updated_at_ms: g.updated_at_ms,
        }
    }
}

#[derive(Deserialize)]
struct AlertRuleInput {
    id: Option<String>,
    name: String,
    enabled: Option<bool>,
    rule_type: String,
    #[serde(default)]
    params: serde_json::Value,
    scope_groups: Option<Vec<String>>,
    scope_agents: Option<Vec<String>>,
    scope_services: Option<Vec<String>>,
    notification_group_id: String,
    cooldown_seconds: Option<u32>,
    notify_recovery: Option<bool>,
}

#[derive(Serialize)]
struct AlertRulesBody {
    ok: bool,
    rules: Vec<AlertRuleView>,
}

#[derive(Serialize)]
struct AlertRuleBody {
    ok: bool,
    rule: AlertRuleView,
}

#[derive(Serialize)]
struct AlertRuleView {
    id: String,
    name: String,
    enabled: bool,
    rule_type: String,
    params: serde_json::Value,
    scope_groups: Vec<String>,
    scope_agents: Vec<String>,
    scope_services: Vec<String>,
    notification_group_id: String,
    cooldown_seconds: u32,
    notify_recovery: bool,
    created_at_ms: u64,
    updated_at_ms: u64,
}

impl From<lanx_db::AlertRule> for AlertRuleView {
    fn from(r: lanx_db::AlertRule) -> Self {
        let params = serde_json::from_str(&r.params_json)
            .unwrap_or(serde_json::Value::String(r.params_json));
        Self {
            id: r.id,
            name: r.name,
            enabled: r.enabled,
            rule_type: r.rule_type,
            params,
            scope_groups: r.scope_groups,
            scope_agents: r.scope_agents,
            scope_services: r.scope_services,
            notification_group_id: r.notification_group_id,
            cooldown_seconds: r.cooldown_seconds,
            notify_recovery: r.notify_recovery,
            created_at_ms: r.created_at_ms,
            updated_at_ms: r.updated_at_ms,
        }
    }
}

#[derive(Serialize)]
struct AdminAgentDetailBody {
    ok: bool,
    agent: AdminAgentDetail,
}

#[derive(Serialize)]
struct AdminAgentDetail {
    agent_id: String,
    hostname: String,
    display_name: Option<String>,
    os: String,
    os_name: Option<String>,
    os_version: Option<String>,
    arch: String,
    cpu_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_version: Option<String>,
    region: Option<String>,
    online: bool,
    last_seen_ms: u64,
    created_at_ms: Option<u64>,
    egress_ipv4: Option<String>,
    egress_ipv6: Option<String>,
    interfaces: Vec<AdminNetworkInterfaceDetail>,
}

#[derive(Serialize)]
struct AdminNetworkInterfaceDetail {
    name: String,
    mac_address: Option<String>,
    ipv4_addrs: Vec<String>,
    ipv6_addrs: Vec<String>,
    rx_bytes: u64,
    tx_bytes: u64,
}

#[derive(Serialize)]
struct AdminAgentsBody {
    ok: bool,
    agents: Vec<AdminAgentView>,
}

#[derive(Serialize)]
struct AdminAgentView {
    agent_id: String,
    source: &'static str,
    online: bool,
    last_seen_ms: Option<u64>,
    hostname: Option<String>,
    os: Option<String>,
    arch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_version: Option<String>,
    created_at_ms: Option<u64>,
    region: Option<String>,
    os_name: Option<String>,
    os_version: Option<String>,
    cpu_model: Option<String>,
    public_ip: Option<String>,
    display_name: Option<String>,
    tags: Vec<String>,
    group_name: Option<String>,
    display_index: i64,
    hide_for_guest: bool,
    note: Option<String>,
    public_note: Option<String>,
    enable_ddns: bool,
    ddns_profiles: Vec<String>,
}

impl AdminAgentView {
    fn empty(agent_id: &str, source: &'static str, created_at_ms: Option<u64>) -> Self {
        Self {
            agent_id: agent_id.to_owned(),
            source,
            online: false,
            last_seen_ms: None,
            hostname: None,
            os: None,
            arch: None,
            agent_version: None,
            created_at_ms,
            region: None,
            os_name: None,
            os_version: None,
            cpu_model: None,
            public_ip: None,
            display_name: None,
            tags: Vec::new(),
            group_name: None,
            display_index: 0,
            hide_for_guest: false,
            note: None,
            public_note: None,
            enable_ddns: false,
            ddns_profiles: Vec::new(),
        }
    }
}

#[derive(Serialize)]
struct AgentCredentialBody<'a> {
    ok: bool,
    agent_id: &'a str,
    token: &'a str,
}

#[derive(Serialize)]
struct ProfileBody {
    ok: bool,
    profile: ProfileView,
}

#[derive(Serialize)]
struct ProfileView {
    username: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileUpdateBody {
    original_password: String,
    new_username: Option<String>,
    new_password: Option<String>,
}

#[derive(Serialize)]
struct GroupsBody {
    ok: bool,
    groups: Vec<GroupView>,
}

#[derive(Serialize)]
struct GroupView {
    name: String,
    agents: Vec<String>,
    count: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupUpsertBody {
    name: String,
    agents: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupDeleteBody {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetadataUpdateBody {
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    display_name: Option<Option<String>>,
    tags: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    group_name: Option<Option<String>>,
    display_index: Option<i64>,
    hide_for_guest: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    note: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    public_note: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    region: Option<Option<String>>,
    enable_ddns: Option<bool>,
    ddns_profiles: Option<Vec<String>>,
}

/// 区分字段省略与显式 null：省略得到 None，null 得到 Some(None)，字符串得到 Some(Some(value))
/// Distinguish an omitted field from an explicit null: omission gives None, null gives Some(None) and a string gives Some(Some(value))
fn deserialize_nullable_string<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Serialize)]
struct MetadataBody<'a> {
    ok: bool,
    agent_id: &'a str,
    metadata: MetadataView,
}

#[derive(Serialize)]
struct MetadataView {
    display_name: Option<String>,
    tags: Vec<String>,
    group_name: Option<String>,
    display_index: i64,
    hide_for_guest: bool,
    note: Option<String>,
    public_note: Option<String>,
    region: Option<String>,
    enable_ddns: bool,
    ddns_profiles: Vec<String>,
    updated_ms: u64,
}

impl MetadataView {
    fn from(metadata: &AgentMetadata) -> Self {
        Self {
            display_name: metadata.display_name.clone(),
            tags: metadata.tags.clone(),
            group_name: metadata.group_name.clone(),
            display_index: metadata.display_index,
            hide_for_guest: metadata.hide_for_guest,
            note: metadata.note.clone(),
            public_note: metadata.public_note.clone(),
            region: metadata.region.clone(),
            enable_ddns: metadata.enable_ddns,
            ddns_profiles: metadata.ddns_profiles.clone(),
            updated_ms: metadata.updated_ms,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceUpsertBody {
    id: Option<String>,
    name: String,
    kind: String,
    target: String,
    interval_seconds: Option<u32>,
    timeout_ms: Option<u32>,
    enabled: Option<bool>,
    groups: Option<Vec<String>>,
    agents: Option<Vec<String>>,
}

#[derive(Serialize)]
struct ServiceView {
    id: String,
    name: String,
    kind: String,
    target: String,
    interval_seconds: u32,
    timeout_ms: u32,
    enabled: bool,
    groups: Vec<String>,
    agents: Vec<String>,
    created_ms: u64,
    updated_ms: u64,
}

impl ServiceView {
    fn from(target: &ServiceTarget) -> Self {
        Self {
            id: target.id.clone(),
            name: target.name.clone(),
            kind: target.kind.clone(),
            target: target.target.clone(),
            interval_seconds: target.interval_seconds,
            timeout_ms: target.timeout_ms,
            enabled: target.enabled,
            groups: target.groups.clone(),
            agents: target.agents.clone(),
            created_ms: target.created_ms,
            updated_ms: target.updated_ms,
        }
    }
}

#[derive(Serialize)]
struct AdminServicesBody {
    ok: bool,
    revision: u64,
    services: Vec<ServiceView>,
}

#[derive(Serialize)]
struct AdminServiceBody {
    ok: bool,
    revision: u64,
    service: ServiceView,
}

#[derive(Serialize)]
struct AdminRevisionBody {
    ok: bool,
    revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DdnsProfileUpsertBody {
    id: Option<String>,
    name: String,
    provider: String,
    enable_ipv4: Option<bool>,
    enable_ipv6: Option<bool>,
    max_retries: Option<u32>,
    domains: Option<Vec<String>>,
    access_id: Option<String>,
    access_secret: Option<String>,
    webhook_url: Option<String>,
    webhook_method: Option<u8>,
    webhook_request_type: Option<u8>,
    webhook_request_body: Option<String>,
    webhook_headers: Option<String>,
    ipv4_source: Option<String>,
    ipv4_interface: Option<String>,
    ipv4_match: Option<String>,
    ipv6_source: Option<String>,
    ipv6_interface: Option<String>,
    ipv6_match: Option<String>,
    notify_success_group_id: Option<String>,
    notify_failure_group_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DdnsBatchDeleteBody {
    ids: Vec<String>,
}

#[derive(Serialize)]
struct DdnsProfilesBody {
    ok: bool,
    profiles: Vec<DdnsProfileView>,
}

#[derive(Serialize)]
struct DdnsProfileBody {
    ok: bool,
    profile: DdnsProfileView,
}

#[derive(Serialize)]
struct DdnsProvidersBody {
    ok: bool,
    providers: &'static [&'static str],
}

#[derive(Serialize)]
struct DdnsDeleteBody {
    ok: bool,
    deleted: u64,
}

/// DDNS 配置的管理视图，写入态凭据不回显
/// Admin view of a DDNS profile without echoing write-only credentials
#[derive(Serialize)]
struct DdnsProfileView {
    id: String,
    name: String,
    provider: String,
    enable_ipv4: bool,
    enable_ipv6: bool,
    max_retries: u32,
    domains: Vec<String>,
    access_id: String,
    access_secret: String,
    webhook_url: String,
    webhook_method: u8,
    webhook_request_type: u8,
    webhook_request_body: String,
    webhook_headers: String,
    ipv4_source: String,
    ipv4_interface: String,
    ipv4_match: String,
    ipv6_source: String,
    ipv6_interface: String,
    ipv6_match: String,
    notify_success_group_id: String,
    notify_failure_group_id: String,
    created_ms: u64,
    updated_ms: u64,
}

impl DdnsProfileView {
    fn from(profile: &DdnsProfile) -> Self {
        Self {
            id: profile.id.clone(),
            name: profile.name.clone(),
            provider: profile.provider.clone(),
            enable_ipv4: profile.enable_ipv4,
            enable_ipv6: profile.enable_ipv6,
            max_retries: profile.max_retries,
            domains: profile.domains.clone(),
            access_id: profile.access_id.clone(),
            // 列表与更新响应都不回显写入态凭据，空值在更新时保留已存值
            // List and update responses omit write-only credentials; an empty value keeps the stored one on update
            access_secret: String::new(),
            webhook_url: String::new(),
            webhook_method: profile.webhook_method,
            webhook_request_type: profile.webhook_request_type,
            webhook_request_body: String::new(),
            webhook_headers: String::new(),
            ipv4_source: profile.ipv4_source.clone(),
            ipv4_interface: profile.ipv4_interface.clone(),
            ipv4_match: profile.ipv4_match.clone(),
            ipv6_source: profile.ipv6_source.clone(),
            ipv6_interface: profile.ipv6_interface.clone(),
            ipv6_match: profile.ipv6_match.clone(),
            notify_success_group_id: profile.notify_success_group_id.clone(),
            notify_failure_group_id: profile.notify_failure_group_id.clone(),
            created_ms: profile.created_ms,
            updated_ms: profile.updated_ms,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsUpdateBody {
    settings: serde_json::Map<String, serde_json::Value>,
}

#[derive(Serialize)]
struct SettingsBody {
    ok: bool,
    settings: serde_json::Map<String, serde_json::Value>,
}

#[derive(Serialize)]
struct PublicConfigBody {
    ok: bool,
    config: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Serialize)]
struct LatestServiceView {
    agent_id: String,
    ok: bool,
    latency_ms: Option<u64>,
    checked_ms: u64,
}

#[derive(Clone, Serialize)]
struct ServiceDayView {
    day: String,
    up: u64,
    down: u64,
    avg_latency_ms: u64,
}

#[derive(Clone, Serialize)]
struct ServiceStatusView {
    id: String,
    name: String,
    kind: String,
    enabled: bool,
    latest: Vec<LatestServiceView>,
    daily: Vec<ServiceDayView>,
    uptime_percent_30d: f64,
}

struct PublicServicesCache {
    expires_ms: u64,
    revision: u64,
    services: Vec<ServiceStatusView>,
}

#[derive(Serialize)]
struct PublicServicesBody {
    ok: bool,
    server_time_ms: u64,
    revision: u64,
    services: Vec<ServiceStatusView>,
}

#[derive(Serialize)]
struct AgentServiceSeriesBody {
    ok: bool,
    server_time_ms: u64,
    agent_id: String,
    bucket_ms: u64,
    range_ms: u64,
    services: Vec<ServiceSeriesView>,
}

#[derive(Serialize)]
struct ServiceSeriesView {
    id: String,
    name: String,
    kind: String,
    points: Vec<ServiceSeriesPointView>,
}

#[derive(Serialize)]
struct ServiceSeriesPointView {
    created_at: u64,
    avg_delay: Option<f64>,
    failure_rate: Option<f64>,
}

#[derive(Default)]
struct ServiceAggregate {
    latest: BTreeMap<String, LatestServiceView>,
    days: BTreeMap<String, ServiceDayAggregate>,
    up: u64,
    down: u64,
}

#[derive(Default)]
struct ServiceDayAggregate {
    up: u64,
    down: u64,
    latency_sum: u64,
    latency_count: u64,
}

fn is_safe_admin_text(value: &str, max_len: usize, allow_empty: bool) -> bool {
    (allow_empty || !value.is_empty())
        && value.len() <= max_len
        && !value.chars().any(char::is_control)
}

/// 新密码要求 8 到 128 字节的可打印 ASCII，避免控制字符进入登录请求
/// A new password must be 8 to 128 bytes of printable ASCII, keeping control characters out of login requests
fn is_valid_new_password(value: &str) -> bool {
    (8..=128).contains(&value.len()) && value.bytes().all(|byte| (0x20..=0x7E).contains(&byte))
}

fn metadata_to_input(entry: &AgentMetadata) -> AgentMetadataInput {
    AgentMetadataInput {
        display_name: entry.display_name.clone(),
        tags: entry.tags.clone(),
        group_name: entry.group_name.clone(),
        display_index: entry.display_index,
        hide_for_guest: entry.hide_for_guest,
        note: entry.note.clone(),
        public_note: entry.public_note.clone(),
        region: entry.region.clone(),
        enable_ddns: entry.enable_ddns,
        ddns_profiles: entry.ddns_profiles.clone(),
    }
}

/// 解析管理员凭据：数据库同时保存用户名与口令哈希时覆盖配置文件，否则回落到配置
/// Resolve admin credentials: a database row holding both a username and a password hash overrides the configuration, otherwise the configuration applies
fn resolve_admin_credentials(
    store: &dyn Store,
    config_username: Option<&str>,
    config_password_hash: Option<&str>,
) -> (Option<String>, Option<String>) {
    let fallback = (
        config_username.map(str::to_owned),
        config_password_hash.map(str::to_owned),
    );
    let Ok(settings) = store.all_settings() else {
        return fallback;
    };
    match (
        settings.get(ADMIN_USERNAME_SETTING_KEY),
        settings.get(ADMIN_PASSWORD_HASH_SETTING_KEY),
    ) {
        (Some(username), Some(hash))
            if is_valid_admin_username(username) && is_valid_admin_password_hash(hash) =>
        {
            (Some(username.clone()), Some(hash.clone()))
        }
        _ => fallback,
    }
}

fn is_valid_region(value: &str) -> bool {
    (2..=lanx_proto::MAX_REGION_LEN).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn is_safe_service_target(kind: &str, target: &str) -> bool {
    if !is_safe_admin_text(target, lanx_proto::MAX_SERVICE_TARGET_LEN, false) {
        return false;
    }
    match kind {
        "http" => is_safe_http_url(target, "http://"),
        "https" => is_safe_http_url(target, "https://"),
        "tcp" => is_safe_tcp_target(target),
        "icmp" => is_safe_icmp_target(target),
        _ => false,
    }
}

/// 校验 http 或 https URL：无 userinfo、无 fragment、无空白，且主机非空
/// Validate an http or https URL: no userinfo, no fragment, no whitespace and a non-empty host
fn is_safe_http_url(value: &str, scheme: &str) -> bool {
    let Some(rest) = value.strip_prefix(scheme) else {
        return false;
    };
    if rest.is_empty() || rest.chars().any(char::is_whitespace) || rest.contains('#') {
        return false;
    }
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        let Some((host, tail)) = stripped.split_once(']') else {
            return false;
        };
        if !tail.is_empty() {
            let Some(port) = tail.strip_prefix(':') else {
                return false;
            };
            if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
                return false;
            }
        }
        host
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => {
                if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
                    return false;
                }
                host
            }
            None => authority,
        }
    };
    !host.is_empty()
        && host.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ':')
        })
}

fn is_safe_tcp_target(target: &str) -> bool {
    if target.chars().any(char::is_whitespace) || target.contains('@') {
        return false;
    }
    match target.rsplit_once(':') {
        Some((host, port)) => !host.is_empty() && port.parse::<u16>().is_ok_and(|port| port > 0),
        None => false,
    }
}

fn is_safe_icmp_target(target: &str) -> bool {
    !target.is_empty()
        && !target.contains("://")
        && !target.contains('@')
        && !target
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        && target.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_' | ':')
        })
}

fn generate_service_id(targets: &[ServiceTarget]) -> Option<String> {
    for _ in 0..ADMIN_AGENT_ID_ATTEMPTS {
        let id = format!("svc-{}", random_hex(6)?);
        if !targets.iter().any(|target| target.id == id) {
            return Some(id);
        }
    }
    None
}

fn generate_ddns_profile_id(profiles: &[DdnsProfile]) -> Option<String> {
    for _ in 0..ADMIN_AGENT_ID_ATTEMPTS {
        let id = format!("ddns-{}", random_hex(6)?);
        if !profiles.iter().any(|profile| profile.id == id) {
            return Some(id);
        }
    }
    None
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginRequestBody {
    username: Option<String>,
    password: Option<String>,
    totp_code: Option<String>,
    passkey: Option<PasskeyAssertionRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginPasswordStepRequest {
    username: Option<String>,
    password: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginPasskeyStepRequest {
    login_token: Option<String>,
    passkey: Option<PasskeyAssertionRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginTotpStepRequest {
    login_token: Option<String>,
    totp_code: Option<String>,
}

#[derive(Debug, Serialize)]
struct LoginStepBody {
    ok: bool,
    next: &'static str,
    login_token: String,
}

#[derive(Debug, Deserialize)]
struct PasskeyAssertionRequest {
    credential_id: String,
    client_data_json: String,
    authenticator_data: String,
    signature: String,
}

#[derive(Debug, Serialize)]
struct AuthMethodsBody {
    ok: bool,
    require_password: bool,
    require_totp: bool,
    require_passkey: bool,
    totp_enabled: bool,
    has_passkey: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PasskeyStartBody {
    ok: bool,
    challenge: String,
    rp_id: String,
    allow_credentials: Vec<PasskeyCredentialDescriptor>,
}

#[derive(Debug, Serialize)]
struct PasskeyCredentialDescriptor {
    id: String,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Debug, Serialize)]
struct PasskeyCredentialParam {
    #[serde(rename = "type")]
    kind: &'static str,
    alg: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PasskeyAuthenticatorSelection {
    resident_key: &'static str,
    user_verification: &'static str,
}

#[derive(Debug, Serialize)]
struct PasskeySummary {
    id: String,
    name: String,
    created_at_ms: u64,
    last_used_at_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
struct AdminSecurityBody {
    ok: bool,
    totp_enabled: bool,
    passkeys: Vec<PasskeySummary>,
    auth_policy: AuthPolicy,
}

#[derive(Debug, Serialize)]
struct TotpSetupBody {
    ok: bool,
    secret: String,
    otpauth_uri: String,
}

#[derive(Debug, Deserialize)]
struct TotpEnableRequest {
    code: String,
}

#[derive(Debug, Deserialize)]
struct TotpDisableRequest {
    password: String,
}

#[derive(Debug, Deserialize)]
struct PasskeyRegisterStartRequest {
    name: String,
}

#[derive(Debug, Serialize)]
struct PasskeyRp {
    id: String,
    name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PasskeyUser {
    id: String,
    name: String,
    display_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PasskeyRegisterStartBody {
    ok: bool,
    challenge: String,
    rp: PasskeyRp,
    user: PasskeyUser,
    pub_key_cred_params: Vec<PasskeyCredentialParam>,
    timeout: u64,
    exclude_credentials: Vec<PasskeyCredentialDescriptor>,
    authenticator_selection: PasskeyAuthenticatorSelection,
    attestation: &'static str,
}

#[derive(Debug, Deserialize)]
struct PasskeyRegisterFinishRequest {
    name: String,
    client_data_json: String,
    attestation_object: String,
}

#[derive(Debug, Serialize)]
struct PasskeyRegisterFinishBody {
    ok: bool,
    passkey: PasskeySummary,
}

#[derive(Debug, Serialize)]
struct AuthPolicyBody {
    ok: bool,
    auth_policy: AuthPolicy,
}

fn request_rp_id(request: &HttpRequest) -> String {
    // 反向代理可用 X-Forwarded-Host 传递对外域名，取首个值并按逗号分隔
    // A reverse proxy may pass the external domain via X-Forwarded-Host; take the first comma-separated value
    let host = request
        .header("x-forwarded-host")
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| request.header("host"));
    let Some(host) = host else {
        return "localhost".to_owned();
    };
    let trimmed = host.trim();
    if trimmed.starts_with('[') {
        trimmed
            .split(']')
            .next()
            .map(|s| s.trim_start_matches('[').to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "localhost".to_owned())
    } else {
        trimmed
            .split(':')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("localhost")
            .to_owned()
    }
}

fn extract_challenge_from_client_data(client_data_b64: &str) -> Option<String> {
    let bytes = base64url_decode(client_data_b64)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("challenge")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
}

enum SettingKind {
    Bool,
    Interval,
    OfflineAfter,
    TlsReloadInterval,
    Locale,
    Links,
    LogoUrl,
    ReportUrl,
    ReportChannels,
    SocketAddr,
    FilePath,
    CustomCode,
    Text(usize),
    Color,
    FontFamily,
    SizeUnit,
    SpeedUnit,
}

fn setting_kind(key: &str) -> Option<SettingKind> {
    match key {
        "site_title" => Some(SettingKind::Text(128)),
        "site_description" => Some(SettingKind::Text(256)),
        "logo_url" => Some(SettingKind::LogoUrl),
        "links" => Some(SettingKind::Links),
        "default_locale" => Some(SettingKind::Locale),
        "show_flag"
        | "disable_cartoon"
        | "reduce_motion"
        | "show_tag"
        | "show_tag_count"
        | "show_net_transfer"
        | "force_use_svg_flag"
        | "fixed_top_server_name"
        | "disable_index"
        | "show_ip_info"
        | "show_server_detail_summary"
        | "show_online_periods"
        | "show_version" => Some(SettingKind::Bool),
        "fetch_interval_ms" => Some(SettingKind::Interval),
        "offline_after_seconds" => Some(SettingKind::OfflineAfter),
        "tls_reload_interval_seconds" => Some(SettingKind::TlsReloadInterval),
        "font_family" => Some(SettingKind::FontFamily),
        "theme_color" => Some(SettingKind::Color),
        "size_unit" => Some(SettingKind::SizeUnit),
        "speed_unit" => Some(SettingKind::SpeedUnit),
        "report_http_url" | "report_ws_url" | "report_tcp_url" => Some(SettingKind::ReportUrl),
        "report_channels" => Some(SettingKind::ReportChannels),
        "web_listen" | "http_listen" | "ws_listen" | "tcp_listen" => Some(SettingKind::SocketAddr),
        "web_tls_cert" | "web_tls_key" | "http_tls_cert" | "http_tls_key" | "ws_tls_cert"
        | "ws_tls_key" => Some(SettingKind::FilePath),
        "custom_css" | "custom_html" => Some(SettingKind::CustomCode),
        _ => None,
    }
}

fn is_valid_report_url(url: &str) -> bool {
    is_safe_admin_text(url, 256, false)
        && ["http://", "https://", "ws://", "wss://", "tcp://"]
            .iter()
            .any(|scheme| is_safe_http_url(url, scheme))
}

fn parse_setting_socket_addr(raw: &str) -> Option<std::net::SocketAddr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        trimmed.parse::<std::net::SocketAddr>().ok()
    }
}

fn encode_setting(key: &str, value: &serde_json::Value) -> Option<String> {
    match setting_kind(key)? {
        SettingKind::Bool => value.as_bool().map(|flag| flag.to_string()),
        SettingKind::Interval => value
            .as_u64()
            .filter(|interval| (1000..=60_000).contains(interval))
            .map(|interval| interval.to_string()),
        SettingKind::OfflineAfter => value
            .as_u64()
            .filter(|seconds| (5..=3600).contains(seconds))
            .map(|seconds| seconds.to_string()),
        SettingKind::TlsReloadInterval => value
            .as_u64()
            .filter(|seconds| (10..=86_400).contains(seconds))
            .map(|seconds| seconds.to_string()),
        SettingKind::Locale => value
            .as_str()
            .filter(|locale| matches!(*locale, "zh-Hans" | "zh-Hant" | "en-US"))
            .map(str::to_owned),
        SettingKind::Links => {
            let links = value.as_array()?;
            if links.len() > MAX_LINKS {
                return None;
            }
            let mut normalized = Vec::with_capacity(links.len());
            for link in links {
                let object = link.as_object()?;
                if object.len() != 2 {
                    return None;
                }
                let name = object.get("name")?.as_str()?;
                let url = object.get("url")?.as_str()?;
                if !is_safe_admin_text(name, 64, false) || !is_safe_admin_text(url, 512, false) {
                    return None;
                }
                if !is_safe_http_url(url, "http://") && !is_safe_http_url(url, "https://") {
                    return None;
                }
                normalized.push(serde_json::json!({ "name": name, "url": url }));
            }
            serde_json::to_string(&normalized).ok()
        }
        SettingKind::LogoUrl => value
            .as_str()
            .filter(|url| is_safe_logo_url(url))
            .map(str::to_owned),
        SettingKind::ReportUrl => value
            .as_str()
            .filter(|url| url.is_empty() || is_valid_report_url(url))
            .map(str::to_owned),
        SettingKind::ReportChannels => {
            let channels = value.as_array()?;
            if channels.len() > MAX_REPORT_CHANNELS {
                return None;
            }
            let mut normalized = Vec::with_capacity(channels.len());
            for entry in channels {
                let url = entry.as_str()?.trim();
                if !is_valid_report_url(url) {
                    return None;
                }
                normalized.push(serde_json::Value::String(url.to_owned()));
            }
            serde_json::to_string(&normalized).ok()
        }
        SettingKind::SocketAddr => value
            .as_str()
            .map(str::trim)
            .filter(|raw| raw.is_empty() || raw.parse::<std::net::SocketAddr>().is_ok())
            .map(str::to_owned),
        SettingKind::FilePath => value
            .as_str()
            .map(str::trim)
            .filter(|raw| raw.is_empty() || is_safe_admin_text(raw, 1024, false))
            .map(str::to_owned),
        SettingKind::CustomCode => value
            .as_str()
            .filter(|raw| raw.len() <= 16_384 && is_safe_custom_code(raw))
            .map(str::to_owned),
        SettingKind::Text(max_len) => value
            .as_str()
            .filter(|text| is_safe_admin_text(text, max_len, true))
            .map(str::to_owned),
        SettingKind::Color => value
            .as_str()
            .filter(|color| color.is_empty() || is_hex_color(color))
            .map(str::to_ascii_lowercase),
        SettingKind::FontFamily => value
            .as_str()
            .filter(|family| family.is_empty() || is_safe_font_family(family))
            .map(str::to_owned),
        SettingKind::SizeUnit => value
            .as_str()
            .filter(|unit| matches!(*unit, "binary" | "decimal"))
            .map(str::to_owned),
        SettingKind::SpeedUnit => value
            .as_str()
            .filter(|unit| matches!(*unit, "bytes" | "bits"))
            .map(str::to_owned),
    }
}

fn decode_settings(
    raw: &BTreeMap<String, String>,
    include_admin_only: bool,
) -> serde_json::Map<String, serde_json::Value> {
    let mut decoded = serde_json::Map::new();
    for (key, stored) in raw {
        let Some(kind) = setting_kind(key) else {
            continue;
        };
        if !include_admin_only
            && matches!(
                kind,
                SettingKind::ReportUrl
                    | SettingKind::ReportChannels
                    | SettingKind::OfflineAfter
                    | SettingKind::TlsReloadInterval
                    | SettingKind::SocketAddr
                    | SettingKind::FilePath
            )
        {
            continue;
        }
        let value = match kind {
            SettingKind::Bool => stored.parse::<bool>().ok().map(serde_json::Value::Bool),
            SettingKind::Interval => stored
                .parse::<u64>()
                .ok()
                .filter(|interval| (1000..=60_000).contains(interval))
                .map(serde_json::Value::from),
            SettingKind::OfflineAfter => stored
                .parse::<u64>()
                .ok()
                .filter(|seconds| (5..=3600).contains(seconds))
                .map(serde_json::Value::from),
            SettingKind::TlsReloadInterval => stored
                .parse::<u64>()
                .ok()
                .filter(|seconds| (10..=86_400).contains(seconds))
                .map(serde_json::Value::from),
            SettingKind::Locale
            | SettingKind::Text(_)
            | SettingKind::Color
            | SettingKind::FontFamily
            | SettingKind::LogoUrl
            | SettingKind::ReportUrl
            | SettingKind::SocketAddr
            | SettingKind::FilePath
            | SettingKind::CustomCode
            | SettingKind::SizeUnit
            | SettingKind::SpeedUnit => Some(serde_json::Value::String(stored.clone())),
            SettingKind::Links | SettingKind::ReportChannels => {
                serde_json::from_str::<serde_json::Value>(stored)
                    .ok()
                    .filter(serde_json::Value::is_array)
            }
        };
        if let Some(value) = value {
            decoded.insert(key.clone(), value);
        }
    }
    // 未显式配置时默认关闭看板娘
    // Default disable_cartoon to true when not explicitly configured
    decoded
        .entry("disable_cartoon".to_owned())
        .or_insert(serde_json::Value::Bool(true));
    decoded
        .entry("show_online_periods".to_owned())
        .or_insert(serde_json::Value::Bool(false));
    decoded
        .entry("show_version".to_owned())
        .or_insert(serde_json::Value::Bool(true));
    decoded
}

// 判断版本显示开关是否开启，未配置时默认开启
// Decide whether the version display switch is on, defaulting to on when unset
fn show_version_setting(raw: &BTreeMap<String, String>) -> bool {
    raw.get("show_version")
        .map(|value| value == "true")
        .unwrap_or(true)
}

// 自定义 CSS/HTML 允许换行与制表符，但拒绝 NUL 与其他控制字符，且长度不超过 16 KiB
// Custom CSS/HTML allows newlines and tabs while rejecting NUL and other control characters, capped at 16 KiB
fn is_safe_custom_code(value: &str) -> bool {
    value
        .chars()
        .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
}

fn is_hex_color(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_safe_font_family(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b',' | b'-' | b'_'))
}

/// 校验 logo 地址：空值表示未设置，站内相对路径不得以 `//` 开头，其余只接受 http 或 https
/// Validate a logo address: an empty value means unset, a site-relative path must not start with `//`, and everything else must be http or https
fn is_safe_logo_url(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    if value.starts_with('/') {
        return !value.starts_with("//")
            && !value
                .chars()
                .any(|character| character.is_control() || character.is_whitespace());
    }
    is_safe_http_url(value, "http://") || is_safe_http_url(value, "https://")
}

fn public_agent_view<'a>(
    agent: &'a AgentSummary,
    online: bool,
    metadata: Option<&AgentMetadata>,
    show_version: bool,
) -> PublicAgentView<'a> {
    let metrics = agent.latest.as_ref().map(|report| &report.metrics);
    PublicAgentView {
        agent_id: &agent.agent_id,
        hostname: &agent.hostname,
        os: &agent.os,
        arch: &agent.arch,
        agent_version: show_version.then_some(agent.agent_version.as_str()),
        os_name: agent
            .latest
            .as_ref()
            .and_then(|report| report.os_name.as_deref()),
        os_version: agent
            .latest
            .as_ref()
            .and_then(|report| report.os_version.as_deref()),
        cpu_model: agent
            .latest
            .as_ref()
            .and_then(|report| report.cpu_model.as_deref()),
        region: metadata.and_then(|entry| entry.region.clone()).or_else(|| {
            agent
                .latest
                .as_ref()
                .and_then(|report| report.region.clone())
        }),
        public_ip: agent
            .latest
            .as_ref()
            .and_then(|report| report.public_ip.as_deref()),
        last_seen_ms: agent.last_seen_ms,
        online,
        display_name: metadata.and_then(|entry| entry.display_name.clone()),
        tags: metadata.map(|entry| entry.tags.clone()).unwrap_or_default(),
        group_name: metadata.and_then(|entry| entry.group_name.clone()),
        display_index: metadata.map(|entry| entry.display_index).unwrap_or(0),
        public_note: metadata.and_then(|entry| entry.public_note.clone()),
        uptime_seconds: metrics.map(|metrics| metrics.uptime_seconds),
        cpu_percent: metrics.map(|metrics| metrics.cpu.usage_percent),
        memory_total_bytes: metrics.map(|metrics| metrics.memory.total_bytes),
        memory_used_bytes: metrics.map(|metrics| metrics.memory.used_bytes),
        swap_total_bytes: metrics.map(|metrics| metrics.memory.swap_total_bytes),
        swap_used_bytes: metrics.map(|metrics| metrics.memory.swap_used_bytes),
        disk_total_bytes: metrics.map(|metrics| {
            metrics
                .disks
                .iter()
                .fold(0u64, |sum, disk| sum.saturating_add(disk.total_bytes))
        }),
        disk_used_bytes: metrics.map(|metrics| {
            metrics
                .disks
                .iter()
                .fold(0u64, |sum, disk| sum.saturating_add(disk.used_bytes))
        }),
        net_rx_bytes: metrics.map(|metrics| {
            physical_networks(&metrics.networks)
                .into_iter()
                .fold(0u64, |sum, network| sum.saturating_add(network.rx_bytes))
        }),
        net_tx_bytes: metrics.map(|metrics| {
            physical_networks(&metrics.networks)
                .into_iter()
                .fold(0u64, |sum, network| sum.saturating_add(network.tx_bytes))
        }),
        net_rx_bytes_per_sec: metrics.map(|metrics| {
            sum_rate(
                physical_networks(&metrics.networks)
                    .into_iter()
                    .map(|network| network.rx_bytes_per_sec),
            )
        }),
        net_tx_bytes_per_sec: metrics.map(|metrics| {
            sum_rate(
                physical_networks(&metrics.networks)
                    .into_iter()
                    .map(|network| network.tx_bytes_per_sec),
            )
        }),
        load: metrics
            .and_then(|metrics| metrics.load.as_ref())
            .map(|load| PublicLoad {
                one: load.one,
                five: load.five,
                fifteen: load.fifteen,
            }),
    }
}

fn is_virtual_or_loopback_interface(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "lo"
        || lower.starts_with("lo:")
        || lower.contains("loopback")
        || lower.starts_with("veth")
        || lower.starts_with("docker")
        || lower.starts_with("br-")
        || lower.starts_with("virbr")
        || lower.starts_with("vmnet")
        || lower.starts_with("tun")
        || lower.starts_with("tap")
        || lower.starts_with("utun")
        || lower.starts_with("wg")
        || lower.contains("tailscale")
        || lower.contains("wintun")
        || lower.contains("clash")
        || lower.contains("mihomo")
        || lower.contains("sing-box")
        || lower.contains("zerotier")
        || lower.contains("vethernet")
        || lower.contains("hyper-v")
        || lower.contains("wsl")
        || lower.contains("teredo")
        || lower.contains("isatap")
        || lower.contains("flannel")
        || lower.contains("cni")
        || lower.contains("kube")
        || lower.contains("virtual")
        || lower.contains("npcap")
        || lower.contains("meta")
        || lower.contains("vpn")
}

/// 过滤掉回环与虚拟/隧道网卡以避免流量双倍统计；若主机全部为虚拟网卡则回退为全部网卡
/// Filter out loopback and virtual/tunnel interfaces to avoid double-counting traffic; fall back to all interfaces if none are physical
fn physical_networks(networks: &[lanx_proto::NetworkMetrics]) -> Vec<&lanx_proto::NetworkMetrics> {
    let physical: Vec<_> = networks
        .iter()
        .filter(|n| !is_virtual_or_loopback_interface(&n.interface))
        .collect();
    if physical.is_empty() {
        networks.iter().collect()
    } else {
        physical
    }
}

fn sum_rate(values: impl Iterator<Item = f64>) -> f64 {
    let total = values.fold(0.0, |sum, value| sum + value);
    if total.is_finite() { total } else { f64::MAX }
}

fn generate_agent_id() -> Option<String> {
    random_hex(ADMIN_AGENT_ID_BYTES).map(|hex| format!("agent-{hex}"))
}

fn generate_agent_token() -> Option<String> {
    random_hex(ADMIN_AGENT_TOKEN_BYTES)
}

struct TrafficQuery {
    from: String,
    to: String,
    interface: Option<String>,
}

#[derive(Serialize)]
struct OnlineHistoryBody<'a> {
    ok: bool,
    agent_id: &'a str,
    days: u64,
    max_days: u64,
    timezone: &'static str,
    window_start_ms: u64,
    window_end_ms: u64,
    observed_start_ms: Option<u64>,
    total_online_ms: u64,
    total_offline_ms: u64,
    sla_percent: Option<f64>,
    currently_online: bool,
    periods_visible: bool,
    periods: Vec<OnlinePeriodView>,
    daily: Vec<OnlineDayView>,
}

#[derive(Serialize)]
struct OnlinePeriodView {
    start_ms: u64,
    end_ms: u64,
    ongoing: bool,
}

#[derive(Serialize)]
struct OnlineDayView {
    day: String,
    online_ms: u64,
}

#[derive(Serialize)]
struct TrafficBody<'a> {
    ok: bool,
    agent_id: &'a str,
    from: &'a str,
    to: &'a str,
    timezone: &'static str,
    days: Vec<TrafficDayView<'a>>,
    totals: TrafficTotals,
}

#[derive(Serialize)]
struct TrafficDayView<'a> {
    day: &'a str,
    rx_bytes: u64,
    tx_bytes: u64,
}

#[derive(Serialize)]
struct TrafficTotals {
    rx_bytes: u64,
    tx_bytes: u64,
}

/// 解析流量查询参数，默认最近 30 个 UTC 日，并校验真实日期、顺序、跨度与接口名
/// Parse traffic query parameters, defaulting to the latest 30 UTC days and validating real dates, order, span and interface name
fn parse_traffic_query(query: Option<&str>, now_ms: u64) -> Option<TrafficQuery> {
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;
    let mut interface: Option<String> = None;
    if let Some(query) = query {
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
            let key = decode_component(raw_key)?;
            let value = decode_component(raw_value)?;
            match key.as_str() {
                "from" => from = Some(value),
                "to" => to = Some(value),
                "interface" => {
                    if value.is_empty() || value.len() > MAX_INTERFACE_LEN {
                        return None;
                    }
                    interface = Some(value);
                }
                _ => {}
            }
        }
    }

    let to = to.unwrap_or_else(|| utc_day(now_ms));
    let from = match from {
        Some(value) => value,
        None => shift_day(&to, -29)?,
    };
    let from_days = parse_day(&from)?;
    let to_days = parse_day(&to)?;
    if from_days > to_days {
        return None;
    }
    if inclusive_days(&from, &to)? > MAX_TRAFFIC_SPAN_DAYS {
        return None;
    }
    Some(TrafficQuery {
        from,
        to,
        interface,
    })
}

/// 解析 `days` 参数，缺省为 `default`，超出范围时夹到 1..=max，非数字或非法编码返回 None
/// Parse the `days` parameter, defaulting to `default` and clamping out-of-range values to 1..=max, returning None for non-numeric or malformed input
fn parse_days_param(query: Option<&str>, default: u64, max: u64) -> Option<u64> {
    let maximum = max.max(1);
    let Some(query) = query else {
        return Some(default.clamp(1, maximum));
    };
    let mut days: Option<u64> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_component(raw_key)?;
        if key != "days" {
            continue;
        }
        let value = decode_component(raw_value)?;
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        days = Some(value.parse::<u64>().unwrap_or(u64::MAX));
    }
    Some(days.unwrap_or(default).clamp(1, maximum))
}

fn is_api_path(path: &str) -> bool {
    path == API_PREFIX || path.starts_with("/api/v1/")
}

fn content_type_is_json(request: &HttpRequest) -> bool {
    request.header("content-type").is_some_and(|value| {
        value
            .split(';')
            .next()
            .map(str::trim)
            .is_some_and(|media| media.eq_ignore_ascii_case("application/json"))
    })
}

fn session_cookie(request: &HttpRequest) -> Option<&str> {
    extract_session_id(
        request
            .headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("cookie"))
            .map(|(_, value)| value.as_str()),
    )
}

/// 解析历史查询的 `limit` 参数，默认 120，超范围夹到 1..=1000，非数字或非法编码返回 None
/// Parse the `limit` query parameter for history, defaulting to 120, clamping out-of-range values to 1..=1000 and returning None for non-numeric or malformed input
fn parse_history_limit(query: Option<&str>) -> Option<usize> {
    let Some(query) = query else {
        return Some(DEFAULT_HISTORY_LIMIT);
    };
    let mut limit: Option<usize> = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_key, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_component(raw_key)?;
        if key != "limit" {
            continue;
        }
        let value = decode_component(raw_value)?;
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let parsed = value.parse::<usize>().unwrap_or(usize::MAX);
        limit = Some(parsed.clamp(1, MAX_HISTORY_LIMIT));
    }
    Some(limit.unwrap_or(DEFAULT_HISTORY_LIMIT))
}

/// 有字节上限的 Vec 写入器，超过上限时返回 I/O 错误而不是继续分配
/// Vec writer with a byte limit that returns an I/O error instead of allocating further when the limit is exceeded
struct LimitedVecWriter {
    buffer: Vec<u8>,
    limit: usize,
}

impl std::io::Write for LimitedVecWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let Some(next) = self.buffer.len().checked_add(data.len()) else {
            return Err(std::io::Error::other("response exceeds the limit"));
        };
        if next > self.limit {
            return Err(std::io::Error::other("response exceeds the limit"));
        }
        self.buffer.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 把值序列化为 JSON，正文超过 `limit` 字节时返回 None
/// Serialize a value as JSON, returning None when the body exceeds `limit` bytes
fn serialize_limited<T: Serialize>(value: &T, limit: usize) -> Option<Vec<u8>> {
    let mut writer = LimitedVecWriter {
        buffer: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut writer, value).ok()?;
    Some(writer.buffer)
}

/// 构造历史响应正文，按最新在前的顺序保留条目，超出 `limit` 字节时截断较旧条目
/// Build the history response body keeping entries newest first and truncating older entries when `limit` bytes would be exceeded
fn build_history_body(
    agent_id: &str,
    history: &[lanx_proto::AgentReport],
    limit: usize,
    include_version: bool,
) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    body.extend_from_slice(b"{\"ok\":true,\"agent_id\":");
    let encoded_id = serialize_limited(&agent_id, limit)?;
    if body.len().checked_add(encoded_id.len())? > limit {
        return None;
    }
    body.extend_from_slice(&encoded_id);
    body.extend_from_slice(b",\"history\":[");
    if body.len() > limit {
        return None;
    }
    let mut first = true;
    for report in history {
        let comma = usize::from(!first);
        // 为逗号与结尾的 "]}" 留出空间，再尝试序列化下一条报告
        // Leave room for the comma and the closing "]}" before serializing the next report
        let Some(max_entry) = limit
            .checked_sub(body.len())
            .and_then(|left| left.checked_sub(comma + 2))
        else {
            break;
        };
        // 版本显示关闭时从历史条目中移除 agent_version，而不是下发空字符串
        // Remove agent_version from history entries when version display is disabled instead of sending an empty string
        let entry = if include_version {
            serialize_limited(report, max_entry)
        } else {
            let mut value = serde_json::to_value(report).ok()?;
            if let Some(object) = value.as_object_mut() {
                object.remove("agent_version");
            }
            serialize_limited(&value, max_entry)
        };
        let Some(entry) = entry else {
            break;
        };
        if comma == 1 {
            body.push(b',');
        }
        body.extend_from_slice(&entry);
        first = false;
    }
    body.extend_from_slice(b"]}");
    if body.len() > limit {
        return None;
    }
    Some(body)
}

#[cfg(test)]
mod tests {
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
        let after_logout =
            harness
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

        fn report_history(
            &self,
            _agent_id: &str,
            _limit: usize,
        ) -> lanx_db::Result<Vec<AgentReport>> {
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
        let with_session =
            harness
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
        let hash = crate::session::hash_admin_password("example-db-password")
            .expect("example Argon2 hash");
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
        let private = body_json(&harness.app.handle(&get_with_cookie(
            "/api/v1/agents",
            None,
            &cookie,
        )));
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

        let auth_session =
            harness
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
            let response =
                harness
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
}
