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

/// 公开节点列表缓存的存活时间（1 秒）
/// Lifetime of the public agents list cache (1 second)
pub const PUBLIC_AGENTS_CACHE_TTL_MS: u64 = 1_000;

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

/// 当数据库中尚不存在任何管理员凭据键且配置提供了完整凭据时，写入数据库并返回 true
/// 任一键已存在或读取出错时跳过写入并返回 false
/// Seed DB admin credentials when neither key exists yet and config provides both, returning true if written
/// Skip without writing and return false when either key already exists or reading fails
pub(crate) fn migrate_admin_credentials_if_empty(
    store: &dyn Store,
    username: Option<&str>,
    password_hash: Option<&str>,
    now_ms: u64,
) -> bool {
    let (Some(username), Some(hash)) = (username, password_hash) else {
        return false;
    };
    match (
        store.setting(ADMIN_USERNAME_SETTING_KEY),
        store.setting(ADMIN_PASSWORD_HASH_SETTING_KEY),
    ) {
        (Ok(None), Ok(None)) => {
            let mut seed = std::collections::BTreeMap::new();
            seed.insert(ADMIN_USERNAME_SETTING_KEY.to_owned(), username.to_owned());
            seed.insert(ADMIN_PASSWORD_HASH_SETTING_KEY.to_owned(), hash.to_owned());
            store.set_settings(&seed, now_ms).is_ok()
        }
        _ => false,
    }
}

/// 当数据库尚未保存 `offline_missed_reports` 时，把旧版 `offline_after_seconds`（优先 DB，其次配置）换算写入并清理旧键
/// 返回 `(生效的连续漏报容忍次数, 是否已确认持久化到数据库)`
/// Migrate legacy `offline_after_seconds` (preferring DB, then config) into `offline_missed_reports` when absent and delete the legacy DB key
/// Returns `(effective_missed_reports, persisted_to_db)`
pub(crate) fn migrate_offline_after_seconds(
    store: &dyn Store,
    config_offline_after: Option<u64>,
    now_ms: u64,
) -> (u64, bool) {
    let default_missed = crate::scheduler::DEFAULT_OFFLINE_MISSED_REPORTS;
    let base_interval = crate::scheduler::DEFAULT_REPORT_INTERVAL_SECONDS;
    let saved_missed = match store.setting("offline_missed_reports") {
        Ok(Some(raw)) => raw.parse::<u64>().ok().filter(|count| {
            (crate::scheduler::MIN_OFFLINE_MISSED_REPORTS
                ..=crate::scheduler::MAX_OFFLINE_MISSED_REPORTS)
                .contains(count)
        }),
        Ok(None) => None,
        Err(_) => return (default_missed, false),
    };
    if let Some(count) = saved_missed {
        let _ = store.delete_setting("offline_after_seconds");
        return (count, true);
    }
    let db_legacy = match store.setting("offline_after_seconds") {
        Ok(Some(raw)) => raw
            .parse::<u64>()
            .ok()
            .filter(|seconds| (5..=3600).contains(seconds)),
        Ok(None) => None,
        Err(_) => return (default_missed, false),
    };
    let legacy = db_legacy.or_else(|| config_offline_after.filter(|s| (5..=3600).contains(s)));
    let Some(legacy_seconds) = legacy else {
        return (default_missed, false);
    };
    let missed = crate::scheduler::missed_reports_from_seconds(legacy_seconds, base_interval);
    let mut seed = std::collections::BTreeMap::new();
    seed.insert("offline_missed_reports".to_owned(), missed.to_string());
    if store.set_settings(&seed, now_ms).is_ok() {
        if db_legacy.is_some() {
            let _ = store.delete_setting("offline_after_seconds");
        }
        (missed, true)
    } else {
        (missed, false)
    }
}

/// 后台 Web 应用的全部运行状态
/// All runtime state of the dashboard web application
pub struct WebApp {
    store: Arc<dyn Store>,
    static_server: StaticServer,
    admin: RwLock<AdminCredentials>,
    migrated_admin_credentials: bool,
    sessions: SessionStore,
    limiter: LoginLimiter,
    offline_after_seconds: Arc<AtomicU64>,
    offline_missed_reports: Arc<AtomicU64>,
    effective_interval_seconds: Arc<AtomicU64>,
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
    public_agents_cache: Mutex<Option<PublicAgentsCache>>,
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
        let migrated_admin_credentials = migrate_admin_credentials_if_empty(
            store.as_ref(),
            admin_username.as_deref(),
            admin_password_hash.as_deref(),
            (clock)(),
        );
        // 若数据库尚未保存连续漏报阈值，则从旧版 offline_after_seconds 自动换算迁移并清理旧键
        // Migrate legacy offline_after_seconds into offline_missed_reports when not yet saved
        let initial_interval = crate::scheduler::DEFAULT_REPORT_INTERVAL_SECONDS;
        let (effective_missed_reports, offline_persisted) =
            migrate_offline_after_seconds(store.as_ref(), None, (clock)());
        let effective_offline_after = if offline_persisted {
            crate::scheduler::offline_window_seconds(initial_interval, effective_missed_reports)
        } else {
            offline_after_seconds
        };
        let session_store = SessionStore::with_store(session_ttl_seconds, Arc::clone(&store));
        Self {
            store,
            static_server,
            admin: RwLock::new(AdminCredentials::from_config(
                admin_username.as_deref(),
                admin_password_hash.as_deref(),
            )),
            migrated_admin_credentials,
            sessions: session_store,
            limiter: LoginLimiter::new(),
            offline_after_seconds: Arc::new(AtomicU64::new(effective_offline_after)),
            offline_missed_reports: Arc::new(AtomicU64::new(effective_missed_reports)),
            effective_interval_seconds: Arc::new(AtomicU64::new(initial_interval)),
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
            public_agents_cache: Mutex::new(None),
            clock,
            budget,
            json_limit,
            pending_logins: PendingLoginStore::new(),
            mfa_challenges: ChallengeStore::new(),
            pending_totp_secret: Mutex::new(None),
        }
    }

    /// 本次启动是否确实把配置中的管理员凭据迁移写入了数据库
    /// Whether this startup actually migrated admin credentials from config into the database
    pub fn migrated_admin_credentials(&self) -> bool {
        self.migrated_admin_credentials
    }

    /// 返回可共享的离线等待期句柄，供摄入器与告警评估线程实时读取
    /// Return the shared offline grace window handle so ingest and alert evaluation read live updates
    pub fn offline_after_seconds_handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.offline_after_seconds)
    }

    /// 返回可共享的连续漏报离线阈值句柄
    /// Return the shared consecutive missed-report offline threshold handle
    pub fn offline_missed_reports_handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.offline_missed_reports)
    }

    /// 返回可共享的当前有效上报间隔句柄，供实时调度器同步动态间隔
    /// Return the shared effective report interval handle so the live scheduler publishes adaptive updates
    pub fn effective_interval_seconds_handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.effective_interval_seconds)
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

    fn effective_offline_missed_reports(&self) -> u64 {
        self.offline_missed_reports.load(Ordering::Relaxed)
    }

    // 版本显示开关按游客/登录态分别控制，未单独配置时回落到旧版 show_version，默认开启
    // Version display is controlled separately for guests and signed-in users, falling back to legacy show_version (default on)
    fn show_version_enabled(&self, authenticated: bool) -> bool {
        let key = if authenticated {
            "show_version_auth"
        } else {
            "show_version_guest"
        };
        match self.store.setting(key) {
            Ok(Some(value)) => value == "true",
            Ok(None) => match self.store.setting("show_version") {
                Ok(Some(legacy)) => legacy == "true",
                Ok(None) => true,
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to read the legacy version display setting ({})",
                        db_error_category(&error)
                    );
                    true
                }
            },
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
                self.public_config(request)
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
            "/api/v1/admin/history/reports/clear" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_clear_reports(request)
            }
            "/api/v1/admin/history/services/clear" => {
                if self.authenticate(request).is_none() {
                    return self.api_error(401, "unauthorized");
                }
                if request.method != "POST" {
                    return self.api_error(405, "method_not_allowed");
                }
                self.admin_clear_service_results(request)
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
        let mut agents_cache = self
            .public_agents_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *agents_cache = None;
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

fn public_agent_view<'a>(
    agent: &'a AgentSummary,
    online: bool,
    metadata: Option<&'a AgentMetadata>,
    show_version: bool,
) -> PublicAgentView<'a> {
    let metrics = agent.latest.as_ref().map(|report| &report.metrics);
    let (
        disk_total_bytes,
        disk_used_bytes,
        net_rx_bytes,
        net_tx_bytes,
        net_rx_bytes_per_sec,
        net_tx_bytes_per_sec,
    ) = match metrics {
        Some(metrics) => {
            let (mut dt, mut du) = (0u64, 0u64);
            for disk in &metrics.disks {
                dt = dt.saturating_add(disk.total_bytes);
                du = du.saturating_add(disk.used_bytes);
            }
            let nets = physical_networks(&metrics.networks);
            let (mut rx, mut tx) = (0u64, 0u64);
            let (mut rx_rate, mut tx_rate) = (0.0f64, 0.0f64);
            let mut rx_ok = true;
            let mut tx_ok = true;
            for net in nets {
                rx = rx.saturating_add(net.rx_bytes);
                tx = tx.saturating_add(net.tx_bytes);
                if net.rx_bytes_per_sec.is_finite() && net.rx_bytes_per_sec >= 0.0 {
                    rx_rate += net.rx_bytes_per_sec;
                } else {
                    rx_ok = false;
                }
                if net.tx_bytes_per_sec.is_finite() && net.tx_bytes_per_sec >= 0.0 {
                    tx_rate += net.tx_bytes_per_sec;
                } else {
                    tx_ok = false;
                }
            }
            (
                Some(dt),
                Some(du),
                Some(rx),
                Some(tx),
                Some(if rx_ok && rx_rate.is_finite() {
                    rx_rate
                } else {
                    0.0
                }),
                Some(if tx_ok && tx_rate.is_finite() {
                    tx_rate
                } else {
                    0.0
                }),
            )
        }
        None => (None, None, None, None, None, None),
    };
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
        region: metadata
            .and_then(|entry| entry.region.as_deref())
            .or_else(|| {
                agent
                    .latest
                    .as_ref()
                    .and_then(|report| report.region.as_deref())
            }),
        public_ip: agent
            .latest
            .as_ref()
            .and_then(|report| report.public_ip.as_deref()),
        last_seen_ms: agent.last_seen_ms,
        online,
        display_name: metadata.and_then(|entry| entry.display_name.as_deref()),
        tags: metadata.map(|entry| entry.tags.as_slice()).unwrap_or(&[]),
        group_name: metadata.and_then(|entry| entry.group_name.as_deref()),
        display_index: metadata.map(|entry| entry.display_index).unwrap_or(0),
        public_note: metadata.and_then(|entry| entry.public_note.as_deref()),
        uptime_seconds: metrics.map(|metrics| metrics.uptime_seconds),
        cpu_percent: metrics.map(|metrics| metrics.cpu.usage_percent),
        memory_total_bytes: metrics.map(|metrics| metrics.memory.total_bytes),
        memory_used_bytes: metrics.map(|metrics| metrics.memory.used_bytes),
        swap_total_bytes: metrics.map(|metrics| metrics.memory.swap_total_bytes),
        swap_used_bytes: metrics.map(|metrics| metrics.memory.swap_used_bytes),
        disk_total_bytes,
        disk_used_bytes,
        net_rx_bytes,
        net_tx_bytes,
        net_rx_bytes_per_sec,
        net_tx_bytes_per_sec,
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
    total_no_data_ms: u64,
    sla_percent: Option<f64>,
    currently_online: bool,
    periods_visible: bool,
    periods: Vec<OnlinePeriodView>,
    no_data_periods: Vec<OnlinePeriodView>,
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

mod admin_agents;
mod auth_types;
mod dto;
mod public;
mod settings_codec;
use auth_types::*;
use dto::*;
use settings_codec::*;
