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

mod admin_notifications;
mod admin_services_ddns;
mod admin_settings;
mod auth;
#[cfg(test)]
mod tests;
