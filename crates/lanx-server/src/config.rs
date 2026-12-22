//! Server 配置文件的路径解析、读取、解析与校验
//! 错误信息只包含字段名、规则与安全位置，不包含 token 或配置行原文
//!
//! Path resolution, reading, parsing and validation of the server configuration file
//! Error messages only contain field names, rules and safe locations; they do not contain tokens or raw configuration lines

use std::ffi::OsStr;
use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lanx_proto::ENV_CONFIG;
use serde::Deserialize;

use crate::files::{PermissionError, ReadError, check_private_permissions, read_limited};
use crate::random::random_hex;
use crate::session::{hash_admin_password, is_valid_admin_password_hash};

/// 配置文件读取上限（4 MiB）
/// Read limit for the configuration file (4 MiB)
pub const MAX_CONFIG_BYTES: usize = 4 * 1024 * 1024;

/// 管理员用户名的最大字节数
/// Maximum byte length of the admin username
const MAX_ADMIN_USERNAME_LEN: usize = 64;

const DEFAULT_IDLE_TIMEOUT_SECONDS: u64 = 120;
const DEFAULT_HANDSHAKE_TIMEOUT_SECONDS: u64 = 10;
const DEFAULT_MAX_CONNECTIONS: u64 = 1024;
const DEFAULT_MAX_MESSAGE_BYTES: u64 = 1024 * 1024;
const DEFAULT_MAX_INFLIGHT_BYTES: u64 = 64 * 1024 * 1024;
const DEFAULT_MIN_REPORT_INTERVAL_MS: u64 = 1000;
const DEFAULT_REPORTS_PER_AGENT: u64 = 1000;
const DEFAULT_REPORTS_MAX_BYTES_PER_AGENT: u64 = 16 * 1024 * 1024;
const DEFAULT_OFFLINE_AFTER_SECONDS: u64 = 180;
const DEFAULT_SESSION_TTL_SECONDS: u64 = 86_400;
const DEFAULT_PUBLIC_HOMEPAGE: bool = true;
const DEFAULT_TRAFFIC_RETENTION_DAYS: u64 = 365;
const DEFAULT_ONLINE_RETENTION_DAYS: u64 = 30;
const DEFAULT_SERVICE_RETENTION_DAYS: u64 = 30;
const MAX_WEB_CSP_BYTES: usize = 2048;

/// 一个 agent 的凭据，Debug 输出把 token 显示为 `<redacted>`
/// Credentials of one agent; the Debug output shows the token as `<redacted>`
#[derive(Clone, PartialEq, Eq)]
pub struct AgentCredential {
    /// agent 的唯一标识
    /// Unique agent identifier
    pub agent_id: String,
    /// 与该 agent 绑定的 token
    /// Token bound to this agent
    pub token: String,
}

impl fmt::Debug for AgentCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentCredential")
            .field("agent_id", &self.agent_id)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// 通过校验的服务端配置
/// Validated server configuration
pub struct ServerConfig {
    /// WebUI 与管理 API 监听地址
    /// WebUI and admin API listener address
    pub web_listen: Option<SocketAddr>,
    /// 是否允许 WebUI 明文监听绑定非回环地址
    /// Whether the WebUI plain listener may bind a non-loopback address
    pub web_allow_insecure: bool,
    /// WebUI TLS 证书 PEM 文件路径
    /// Path of the WebUI TLS certificate PEM file
    pub web_tls_cert: Option<PathBuf>,
    /// WebUI TLS 私钥 PEM 文件路径
    /// Path of the WebUI TLS private key PEM file
    pub web_tls_key: Option<PathBuf>,
    /// Agent 上报监听地址（TCP / WebSocket / HTTP）
    /// Agent reporting listener address (TCP / WebSocket / HTTP)
    pub agent_listen: Option<SocketAddr>,
    /// 是否允许 Agent 明文监听绑定非回环地址
    /// Whether an agent plain listener may bind a non-loopback address
    pub agent_allow_insecure: bool,
    /// Agent TLS 证书 PEM 文件路径
    /// Path of the agent TLS certificate PEM file
    pub agent_tls_cert: Option<PathBuf>,
    /// Agent TLS 私钥 PEM 文件路径
    /// Path of the agent TLS private key PEM file
    pub agent_tls_key: Option<PathBuf>,
    /// 额外的 HTTP/HTTPS 上报监听地址
    /// Extra HTTP/HTTPS ingest listener address
    pub http_listen: Option<SocketAddr>,
    /// 额外的 WebSocket/WSS 上报监听地址
    /// Extra WebSocket/WSS ingest listener address
    pub ws_listen: Option<SocketAddr>,
    /// 额外的 TCP 上报监听地址
    /// Extra TCP ingest listener address
    pub tcp_listen: Option<SocketAddr>,
    /// 旧版平铺配置的独立 TLS 监听地址，承载 HTTPS 与 WSS
    /// Legacy flat-config standalone TLS listener address serving HTTPS and WSS
    pub legacy_tls_listen: Option<SocketAddr>,
    /// 数据库 DSN
    /// Database DSN
    pub database: String,
    /// 已认证连接的空闲超时
    /// Idle timeout of authenticated connections
    pub idle_timeout: Duration,
    /// 握手阶段的读写超时
    /// Read and write timeout during the handshake phase
    pub handshake_timeout: Duration,
    /// 每个监听内的并发连接上限
    /// Concurrent connection limit within one listener
    pub max_connections: usize,
    /// 认证后单条消息或正文的长度上限
    /// Length limit of one message or body after authentication
    pub max_message_bytes: usize,
    /// 所有连接共享的在途字节预算
    /// In-flight byte budget shared by all connections
    pub max_inflight_bytes: usize,
    /// 同一 agent 两次接受上报之间的最小毫秒间隔
    /// Minimum millisecond interval between accepted reports of one agent
    pub min_report_interval_ms: u64,
    /// 每个 agent 保留的报告条数
    /// Number of reports kept per agent
    pub reports_per_agent: usize,
    /// 每个 agent 保留的报告字节数上限
    /// Byte limit of reports kept per agent
    pub reports_max_bytes_per_agent: usize,
    /// 流量日表的保留天数
    /// Retention in days of the daily traffic table
    pub traffic_retention_days: u64,
    /// 在线会话的保留天数
    /// Retention in days of online sessions
    pub online_retention_days: u64,
    /// 服务探测结果的保留天数
    /// Retention in days of service probe results
    pub service_retention_days: u64,
    /// 后台管理员用户名，未配置时为 None
    /// Dashboard admin username, or None when it is not configured
    pub admin_username: Option<String>,
    /// 后台管理员口令的 Argon2id PHC 字符串，未配置时为 None
    /// Argon2id PHC string of the dashboard admin password, or None when it is not configured
    pub admin_password_hash: Option<String>,
    /// 自定义前端静态文件目录，未配置时使用内嵌默认前端
    /// Custom frontend static directory, or the embedded default frontend when unset
    pub web_dir: Option<PathBuf>,
    /// 超过该秒数没有新上报的 agent 视为离线
    /// Agents without a new report for this many seconds count as offline
    pub offline_after_seconds: u64,
    /// 配置文件显式指定的旧版 `offline_after_seconds` 值（用于首次升级自动换算并移除）
    /// Legacy `offline_after_seconds` value explicitly present in the config file for one-time migration
    pub offline_after_seconds_explicit: Option<u64>,
    /// 后台登录会话的有效期，同时作为 Cookie 的 Max-Age
    /// Lifetime of a dashboard login session, also used as the Cookie Max-Age
    pub session_ttl_seconds: u64,
    /// 自定义 CSP 响应头值，未配置时使用默认值
    /// Custom CSP response header value, or the default when unset
    pub web_csp: Option<String>,
    /// 是否允许未登录访问公开主页 API
    /// Whether the public homepage API is reachable without a session
    pub public_homepage: bool,
}

impl fmt::Debug for ServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerConfig")
            .field("web_listen", &self.web_listen)
            .field("web_allow_insecure", &self.web_allow_insecure)
            .field("agent_listen", &self.agent_listen)
            .field("agent_allow_insecure", &self.agent_allow_insecure)
            .field("http_listen", &self.http_listen)
            .field("ws_listen", &self.ws_listen)
            .field("tcp_listen", &self.tcp_listen)
            .field("legacy_tls_listen", &self.legacy_tls_listen)
            .field("idle_timeout", &self.idle_timeout)
            .field("handshake_timeout", &self.handshake_timeout)
            .field("max_connections", &self.max_connections)
            .field("max_message_bytes", &self.max_message_bytes)
            .field("max_inflight_bytes", &self.max_inflight_bytes)
            .field("min_report_interval_ms", &self.min_report_interval_ms)
            .field("reports_per_agent", &self.reports_per_agent)
            .field(
                "reports_max_bytes_per_agent",
                &self.reports_max_bytes_per_agent,
            )
            .field("traffic_retention_days", &self.traffic_retention_days)
            .field("online_retention_days", &self.online_retention_days)
            .field("service_retention_days", &self.service_retention_days)
            .field("admin_username", &self.admin_username)
            .field(
                "admin_password_hash",
                &self.admin_password_hash.as_ref().map(|_| "<redacted>"),
            )
            .field("web_dir", &self.web_dir)
            .field("offline_after_seconds", &self.offline_after_seconds)
            .field("session_ttl_seconds", &self.session_ttl_seconds)
            .field("web_csp", &self.web_csp)
            .field("public_homepage", &self.public_homepage)
            .finish_non_exhaustive()
    }
}

/// 配置加载错误，文案不包含 token、字段值或原始 toml 错误
/// Configuration loading error whose text contains no token, field value or raw toml error
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// 配置文件无法读取
    /// The configuration file cannot be read
    File {
        /// 配置文件路径
        /// Configuration file path
        path: PathBuf,
        /// 读取错误
        /// Read error
        error: ReadError,
    },
    /// 配置文件权限过宽
    /// The configuration file permissions are too open
    Permissions {
        /// 配置文件路径
        /// Configuration file path
        path: PathBuf,
        /// 权限错误
        /// Permission error
        error: PermissionError,
    },
    /// 配置文件不是合法 UTF-8
    /// The configuration file is not valid UTF-8
    NotUtf8 {
        /// 配置文件路径
        /// Configuration file path
        path: PathBuf,
    },
    /// TOML 语法错误或未知字段，只保留行列号
    /// TOML syntax error or unknown field, keeping only the line and column
    Syntax {
        /// 从 1 开始的行列号，无法定位时为 None
        /// One-based line and column, or None when the location is unavailable
        location: Option<(usize, usize)>,
    },
    /// 已知字段的取值违反规则
    /// A known field violates its rule
    Field {
        /// 字段路径，例如 `agents[0].token`
        /// Field path such as `agents[0].token`
        field: String,
        /// 违反的规则说明
        /// Description of the violated rule
        rule: String,
    },
    /// 无法确定可执行文件所在目录
    /// The executable directory cannot be determined
    ExecutablePath,
    /// 无法获取随机字节或生成口令哈希
    /// Random bytes cannot be obtained or the password hash cannot be generated
    Random,
    /// 无法写入自动生成的配置文件
    /// The generated configuration file cannot be written
    Write {
        /// 目标配置文件路径
        /// Target configuration file path
        path: PathBuf,
    },
    /// 配置文件不存在且没有显式请求生成
    /// The configuration file is missing and generation was not requested explicitly
    Missing {
        /// 期望的配置文件路径
        /// Expected configuration file path
        path: PathBuf,
    },
    /// 显式生成时目标文件已经存在
    /// The target file already exists during an explicit generation
    AlreadyExists {
        /// 已存在的配置文件路径
        /// Existing configuration file path
        path: PathBuf,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File { path, error } => {
                write!(f, "configuration file `{}`: {error}", path.display())
            }
            Self::Permissions { path, error } => {
                write!(f, "configuration file `{}` {error}", path.display())
            }
            Self::NotUtf8 { path } => {
                write!(
                    f,
                    "configuration file `{}` is not valid UTF-8",
                    path.display()
                )
            }
            Self::Syntax { location } => match location {
                Some((line, column)) => {
                    write!(
                        f,
                        "invalid configuration syntax at line {line}, column {column}"
                    )
                }
                None => write!(f, "invalid configuration syntax"),
            },
            Self::Field { field, rule } => {
                write!(f, "invalid configuration field `{field}`: {rule}")
            }
            Self::ExecutablePath => write!(f, "cannot determine the executable directory"),
            Self::Random => write!(f, "cannot generate the initial credentials"),
            Self::Write { path } => {
                write!(
                    f,
                    "cannot write the configuration file `{}`",
                    path.display()
                )
            }
            Self::Missing { path } => write!(
                f,
                "configuration file `{}` does not exist; run `lanx-server --init-config` to create one",
                path.display()
            ),
            Self::AlreadyExists { path } => {
                write!(f, "configuration file `{}` already exists", path.display())
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// 从环境变量或默认位置解析配置文件路径，空的环境变量值按未设置处理
/// Resolve the configuration path from the environment variable or the default location; an empty environment value counts as unset
pub fn config_path(env_value: Option<&OsStr>, default_path: &Path) -> PathBuf {
    match env_value {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => default_path.to_path_buf(),
    }
}

/// 当前平台的默认配置文件路径
/// Default configuration file path of the current platform
#[cfg(unix)]
pub fn default_config_path() -> PathBuf {
    PathBuf::from("/etc/lanx/server.toml")
}

/// 当前平台的默认配置文件路径，Windows 下优先使用 `%ProgramData%`
/// Default configuration file path of the current platform, preferring `%ProgramData%` on Windows
#[cfg(windows)]
pub fn default_config_path() -> PathBuf {
    default_config_path_for(std::env::var_os("ProgramData").as_deref())
}

/// 根据给定的 `ProgramData` 值计算 Windows 默认路径，缺失或为空时退回 `C:\ProgramData`
/// Compute the Windows default path from a given `ProgramData` value, falling back to `C:\ProgramData` when it is missing or empty
#[cfg(windows)]
pub fn default_config_path_for(program_data: Option<&OsStr>) -> PathBuf {
    match program_data {
        Some(value) if !value.is_empty() => PathBuf::from(value).join("Lanx").join("server.toml"),
        _ => PathBuf::from(r"C:\ProgramData\Lanx\server.toml"),
    }
}

/// 其他平台的退回路径，仅在既非 Unix 也非 Windows 的目标上使用
/// Fallback path for other platforms, used only on targets that are neither Unix nor Windows
#[cfg(not(any(unix, windows)))]
pub fn default_config_path() -> PathBuf {
    PathBuf::from("lanx-server.toml")
}

/// 配置来源：显式路径、已存在的文件或缺失的路径
/// Configuration source: an explicit path, an existing file or a missing path
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// 由 `LANX_CONFIG` 显式指定
    /// Explicitly selected by `LANX_CONFIG`
    Explicit(PathBuf),
    /// 已经存在的配置文件
    /// An existing configuration file
    Existing(PathBuf),
    /// 不存在的配置文件，启动时直接报错
    /// A missing configuration file, reported as an error at startup
    Missing(PathBuf),
}

/// 选择配置来源：环境变量优先，其次可执行文件旁的 server.toml，再其次平台默认文件，都不存在时报告缺失
/// Choose the configuration source: the environment variable first, then server.toml beside the executable, then the platform default file, reporting a missing path when none exists
pub fn config_source(
    env_value: Option<&OsStr>,
    executable_dir: &Path,
    default_path: &Path,
) -> ConfigSource {
    if let Some(value) = env_value.filter(|value| !value.is_empty()) {
        return ConfigSource::Explicit(PathBuf::from(value));
    }
    let beside_executable = executable_dir.join("server.toml");
    if beside_executable.exists() {
        return ConfigSource::Existing(beside_executable);
    }
    if default_path.exists() {
        return ConfigSource::Existing(default_path.to_path_buf());
    }
    ConfigSource::Missing(beside_executable)
}

/// 首次启动时生成的管理员明文口令，只在生成时打印一次
/// Admin plaintext password generated on the first start, printed only once when it is generated
pub struct GeneratedAdmin {
    /// 随机管理员用户名
    /// Random admin username
    pub username: String,
    /// 随机管理员口令
    /// Random admin password
    pub password: String,
}

impl fmt::Debug for GeneratedAdmin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedAdmin")
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// 返回当前进程生效的配置文件路径（存在时返回 Some）
/// Return the active configuration file path when one exists
pub fn active_config_path() -> Option<PathBuf> {
    let env_value = std::env::var_os(ENV_CONFIG);
    let source = match env_value.as_deref().filter(|value| !value.is_empty()) {
        Some(value) => ConfigSource::Explicit(PathBuf::from(value)),
        None => config_source(None, &executable_dir().ok()?, &default_config_path()),
    };
    match source {
        ConfigSource::Explicit(path) | ConfigSource::Existing(path) => Some(path),
        ConfigSource::Missing(_) => None,
    }
}

/// 按来源加载配置，缺失时返回错误而不写入任何文件；若设置了非空 `LANX_DATABASE_URL` 则覆盖 `database` 字段
/// Load the configuration by source, returning an error without writing any file when it is missing; non-empty `LANX_DATABASE_URL` overrides `database`
pub fn load() -> Result<ServerConfig, ConfigError> {
    let env_value = std::env::var_os(ENV_CONFIG);
    let source = match env_value.as_deref().filter(|value| !value.is_empty()) {
        Some(value) => ConfigSource::Explicit(PathBuf::from(value)),
        None => config_source(None, &executable_dir()?, &default_config_path()),
    };
    let mut config = match source {
        ConfigSource::Explicit(path) | ConfigSource::Existing(path) => load_from(&path)?,
        ConfigSource::Missing(path) => return Err(ConfigError::Missing { path }),
    };
    if let Ok(dsn) = std::env::var("LANX_DATABASE_URL") {
        let trimmed = dsn.trim();
        if !trimmed.is_empty() {
            config.database = trimmed.to_owned();
        }
    }
    Ok(config)
}

/// 管理员密码哈希已确认写入数据库后，尝试以原子替换方式从可写的配置文件中删除 `[admin]` 段内的 `password_hash`（或顶层旧版 `admin_password_hash`）行
/// 只读挂载（例如 K8s ConfigMap）时静默返回 `false`
/// After the admin password hash is persisted in the database, atomically remove `password_hash` inside `[admin]` (or legacy top-level `admin_password_hash`) from a writable config file
/// Returns `false` silently when the file is read-only (for example a K8s ConfigMap mount)
pub fn strip_admin_password_hash_from_config(path: &Path) -> bool {
    let Ok(bytes) = read_limited(path, MAX_CONFIG_BYTES) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return false;
    };
    let mut changed = false;
    let mut section: Option<String> = None;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(header) = parse_toml_table_header(trimmed) {
            section = Some(header.to_owned());
            out.push_str(line);
            continue;
        }
        let is_pw_key = match section.as_deref() {
            Some("admin") => {
                is_toml_key_assignment(trimmed, "password_hash")
                    || is_toml_key_assignment(trimmed, "admin_password_hash")
            }
            None => is_toml_key_assignment(trimmed, "admin_password_hash"),
            Some(_) => false,
        };
        if is_pw_key {
            changed = true;
            continue;
        }
        out.push_str(line);
    }
    if !changed {
        return false;
    }
    write_config_atomically(path, out.as_bytes())
}

/// 迁移完成后，以原子替换方式从可写配置文件中删除 `[agent]` 段内或顶层的旧版 `offline_after_seconds` 行
/// After migration, atomically remove legacy `offline_after_seconds` lines inside `[agent]` or at top level from a writable config file
pub fn strip_offline_after_seconds_from_config(path: &Path) -> bool {
    let Ok(bytes) = read_limited(path, MAX_CONFIG_BYTES) else {
        return false;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return false;
    };
    let mut changed = false;
    let mut section: Option<String> = None;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(header) = parse_toml_table_header(trimmed) {
            section = Some(header.to_owned());
            out.push_str(line);
            continue;
        }
        let is_legacy_key = matches!(section.as_deref(), Some("agent") | None)
            && is_toml_key_assignment(trimmed, "offline_after_seconds");
        if is_legacy_key {
            changed = true;
            continue;
        }
        out.push_str(line);
    }
    if !changed {
        return false;
    }
    write_config_atomically(path, out.as_bytes())
}

fn parse_toml_table_header(trimmed_line: &str) -> Option<&str> {
    let without_open = trimmed_line.strip_prefix('[')?;
    if without_open.starts_with('[') {
        return None;
    }
    let (name, rest) = without_open.split_once(']')?;
    let rest = rest.trim();
    if !rest.is_empty() && !rest.starts_with('#') {
        return None;
    }
    Some(name.trim())
}

fn write_config_atomically(path: &Path, content: &[u8]) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("server.toml");
    let mut nonce = [0u8; 6];
    if getrandom::fill(&mut nonce).is_err() {
        return false;
    }
    let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let tmp_path = parent.join(format!(".{file_name}.{suffix}.tmp"));
    let permissions = std::fs::metadata(path).ok().map(|m| m.permissions());
    let write_res = (|| -> std::io::Result<()> {
        use std::io::Write as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp_path)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        if let Some(perms) = permissions {
            let _ = std::fs::set_permissions(&tmp_path, perms);
        }
        std::fs::rename(&tmp_path, path)
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return false;
    }
    true
}

fn is_toml_key_assignment(trimmed_line: &str, key: &str) -> bool {
    let Some(rest) = trimmed_line.strip_prefix(key) else {
        return false;
    };
    rest.trim_start().starts_with('=')
}

/// 显式生成配置后要打印的提示，包含路径、明文凭据与使用说明
/// Notice printed after an explicit generation, containing the path, plaintext credentials and usage instructions
fn generation_notice(path: &Path, admin: &GeneratedAdmin) -> String {
    format!(
        "lanx-server: generated configuration at {}\nlanx-server: admin username: {}\nlanx-server: admin password: {}\nlanx-server: the password is printed once and only its Argon2id hash is stored",
        path.display(),
        admin.username,
        admin.password
    )
}

fn executable_dir() -> Result<PathBuf, ConfigError> {
    let executable = std::env::current_exe().map_err(|_| ConfigError::ExecutablePath)?;
    executable
        .parent()
        .map(Path::to_path_buf)
        .ok_or(ConfigError::ExecutablePath)
}

/// 计算 `--init-config` 的目标路径：参数优先，其次非空 `LANX_CONFIG`，最后平台默认路径
/// Compute the `--init-config` target path: the argument first, then a non-empty `LANX_CONFIG`, then the platform default
pub fn init_config_path(argument: Option<&OsStr>) -> PathBuf {
    init_config_path_from(
        argument,
        std::env::var_os(ENV_CONFIG).as_deref(),
        &default_config_path(),
    )
}

/// 从注入的参数、环境值与默认路径计算 `--init-config` 的目标路径，便于单元测试
/// Compute the `--init-config` target path from injected arguments, environment value and default path for unit testing
pub fn init_config_path_from(
    argument: Option<&OsStr>,
    env_value: Option<&OsStr>,
    default_path: &Path,
) -> PathBuf {
    match argument {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => config_path(env_value, default_path),
    }
}

/// 显式生成配置并打印一次凭据，目标已存在时返回错误
/// Generate the configuration explicitly and print the credentials once, returning an error when the target exists
pub fn initialize_config(path: &Path) -> Result<(), ConfigError> {
    match bootstrap_config(path)? {
        Some(admin) => {
            println!("{}", generation_notice(path, &admin));
            Ok(())
        }
        None => Err(ConfigError::AlreadyExists {
            path: path.to_path_buf(),
        }),
    }
}

/// 在给定路径生成最小配置并返回明文管理员凭据，文件已存在时返回 None
/// Generate a minimal configuration at the given path and return the plaintext admin credentials, returning None when the file already exists
pub fn bootstrap_config(path: &Path) -> Result<Option<GeneratedAdmin>, ConfigError> {
    if path.exists() {
        return Ok(None);
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|_| ConfigError::Write {
            path: path.to_path_buf(),
        })?;
    }
    let username = format!("admin-{}", random_hex(4).ok_or(ConfigError::Random)?);
    let password = random_hex(24).ok_or(ConfigError::Random)?;
    let password_hash = hash_admin_password(&password).ok_or(ConfigError::Random)?;
    let contents = render_template(path, &username, &password_hash);

    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let temp_path = directory.join(format!(
        ".server.toml.tmp-{}-{}",
        std::process::id(),
        random_hex(8).ok_or(ConfigError::Random)?
    ));
    write_private_temp(&temp_path, path, contents.as_bytes())?;

    let published = match std::fs::hard_link(&temp_path, path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(_) => {
            if path.exists() {
                false
            } else {
                std::fs::rename(&temp_path, path).map_err(|_| ConfigError::Write {
                    path: path.to_path_buf(),
                })?;
                true
            }
        }
    };
    let _ = std::fs::remove_file(&temp_path);
    if published {
        Ok(Some(GeneratedAdmin { username, password }))
    } else {
        Ok(None)
    }
}

/// 以 0600 和独占创建写入同目录临时文件，失败时删除残留
/// Write a temporary file in the same directory with 0600 and exclusive creation, removing the residue on failure
fn write_private_temp(
    temp_path: &Path,
    final_path: &Path,
    contents: &[u8],
) -> Result<(), ConfigError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(temp_path).map_err(|_| ConfigError::Write {
        path: final_path.to_path_buf(),
    })?;
    let written = (|| -> std::io::Result<()> {
        file.write_all(contents)?;
        file.flush()?;
        file.sync_all()
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(temp_path);
        return Err(ConfigError::Write {
            path: final_path.to_path_buf(),
        });
    }
    Ok(())
}

/// 渲染自动生成的最小配置，每段注释先写整段中文再写整段英文
/// Render the generated minimal configuration with one Chinese paragraph followed by one English paragraph per comment block
fn render_template(path: &Path, username: &str, password_hash: &str) -> String {
    let database = database_dsn_beside(path);
    format!(
        "# Lanx 服务端最小配置，由 `lanx-server --init-config` 显式生成
        # 修改后重启服务生效；删除该文件后需重新运行 `lanx-server --init-config`，启动时不会自动生成配置
        # 首次启动后管理员 password_hash 会自动迁移写入数据库，并从可写配置文件中移除；重置密码请运行 `lanx-server --reset-password --username <USER>`
        # 支持 `sqlite://...` 或 `mysql://user:pass@host:3306/db`，也可用环境变量 `LANX_DATABASE_URL` 覆盖
        #
        # Minimal Lanx server configuration created explicitly by `lanx-server --init-config`
        # Edit the file and restart to apply changes; after deleting it, run `lanx-server --init-config` again because startup does not create a configuration
        # On first startup the admin password_hash is migrated into the database and removed if this file is writable; reset via `lanx-server --reset-password --username <USER>`
        # Supports `sqlite://...` or `mysql://user:pass@host:3306/db`, and can be overridden with `LANX_DATABASE_URL`

[web]
listen = \"127.0.0.1:9528\"

[agent]
listen = \"127.0.0.1:9529\"

[storage]
database = \"{}\"

[admin]
username = \"{}\"
password_hash = \"{}\"
",
        toml_escape(&database),
        toml_escape(username),
        toml_escape(password_hash),
    )
}

/// 把可执行文件旁的 lanx.db 转为 DSN，路径统一用正斜杠
/// Turn lanx.db beside the executable into a DSN, using forward slashes in the path
fn database_dsn_beside(config_path: &Path) -> String {
    let directory = config_path.parent().unwrap_or_else(|| Path::new("."));
    let database = directory.join("lanx.db");
    format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"))
}

/// 转义 TOML 基本字符串中的反斜杠、引号与控制字符
/// Escape backslashes, quotes and control characters for a TOML basic string
fn toml_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            control if control.is_control() => {
                use std::fmt::Write as _;
                let _ = write!(escaped, "\\u{:04X}", u32::from(control));
            }
            other => escaped.push(other),
        }
    }
    escaped
}

/// 从指定路径加载并校验配置，读取上限为 4 MiB
/// Load and validate the configuration from one path with a 4 MiB read limit
pub fn load_from(path: &Path) -> Result<ServerConfig, ConfigError> {
    let bytes = read_limited(path, MAX_CONFIG_BYTES).map_err(|error| ConfigError::File {
        path: path.to_path_buf(),
        error,
    })?;
    check_private_permissions(path).map_err(|error| ConfigError::Permissions {
        path: path.to_path_buf(),
        error,
    })?;
    let text = std::str::from_utf8(&bytes).map_err(|_| ConfigError::NotUtf8 {
        path: path.to_path_buf(),
    })?;
    parse_str(text)
}

/// 解析 TOML 文本并校验字段，错误只保留行列号而不回显原文
/// Parse TOML text and validate fields, keeping only the line and column instead of echoing the source
fn parse_str(text: &str) -> Result<ServerConfig, ConfigError> {
    let raw: RawConfig = toml::from_str(text).map_err(|error| ConfigError::Syntax {
        location: error.span().map(|span| line_col(text, span.start)),
    })?;
    validate(raw)
}

/// 把字节偏移换算为从 1 开始的行列号，偏移越界时定位到文本末尾
/// Convert a byte offset into a one-based line and column, clamping an out-of-range offset to the end of the text
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let prefix = text.get(..offset).unwrap_or(text);
    let mut line = 1;
    let mut column = 1;
    for character in prefix.chars() {
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawTlsConfig {
    cert: Option<String>,
    key: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawWebConfig {
    listen: Option<String>,
    allow_insecure: Option<bool>,
    public_homepage: Option<bool>,
    session_ttl_seconds: Option<u64>,
    web_dir: Option<String>,
    web_csp: Option<String>,
    tls: Option<RawTlsConfig>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawAgentConfig {
    listen: Option<String>,
    http_listen: Option<String>,
    ws_listen: Option<String>,
    tcp_listen: Option<String>,
    allow_insecure: Option<bool>,
    offline_after_seconds: Option<u64>,
    tls: Option<RawTlsConfig>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawStorageConfig {
    database: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawAdminConfig {
    username: Option<String>,
    password_hash: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawRetentionConfig {
    traffic_retention_days: Option<u64>,
    online_retention_days: Option<u64>,
    service_retention_days: Option<u64>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawLimitsConfig {
    idle_timeout_seconds: Option<u64>,
    handshake_timeout_seconds: Option<u64>,
    max_connections: Option<u64>,
    max_message_bytes: Option<u64>,
    max_inflight_bytes: Option<u64>,
    min_report_interval_ms: Option<u64>,
    reports_per_agent: Option<u64>,
    reports_max_bytes_per_agent: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    // 新版分组配置
    // New sectioned configuration
    web: Option<RawWebConfig>,
    agent: Option<RawAgentConfig>,
    storage: Option<RawStorageConfig>,
    admin: Option<RawAdminConfig>,
    retention: Option<RawRetentionConfig>,
    limits: Option<RawLimitsConfig>,
    // 旧版平铺配置（向后兼容）
    // Legacy flat configuration (backward compatibility)
    listen: Option<String>,
    #[serde(default)]
    http_listen: Option<String>,
    #[serde(default)]
    ws_listen: Option<String>,
    #[serde(default)]
    tcp_listen: Option<String>,
    tls_listen: Option<String>,
    tls_cert: Option<String>,
    tls_key: Option<String>,
    database: Option<String>,
    allow_insecure: Option<bool>,
    idle_timeout_seconds: Option<u64>,
    handshake_timeout_seconds: Option<u64>,
    max_connections: Option<u64>,
    max_message_bytes: Option<u64>,
    max_inflight_bytes: Option<u64>,
    min_report_interval_ms: Option<u64>,
    reports_per_agent: Option<u64>,
    reports_max_bytes_per_agent: Option<u64>,
    traffic_retention_days: Option<u64>,
    online_retention_days: Option<u64>,
    service_retention_days: Option<u64>,
    admin_username: Option<String>,
    admin_password_hash: Option<String>,
    web_dir: Option<String>,
    offline_after_seconds: Option<u64>,
    session_ttl_seconds: Option<u64>,
    web_csp: Option<String>,
    public_homepage: Option<bool>,
}

fn range_error(field: &str, min: u64, max: u64) -> ConfigError {
    ConfigError::Field {
        field: field.to_owned(),
        rule: format!("must be within {min}..={max}"),
    }
}

/// 判断用户名是否由可见 ASCII 组成且长度在允许范围内
/// Check whether a username consists of visible ASCII within the allowed length
pub fn is_valid_admin_username(value: &str) -> bool {
    (1..=MAX_ADMIN_USERNAME_LEN).contains(&value.len())
        && value.bytes().all(|byte| (0x21..=0x7E).contains(&byte))
}

fn check_range(field: &str, value: u64, min: u64, max: u64) -> Result<(), ConfigError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(range_error(field, min, max))
    }
}

fn parse_optional_address(
    value: Option<&str>,
    field: &str,
) -> Result<Option<SocketAddr>, ConfigError> {
    match value {
        Some(text) => text
            .parse::<SocketAddr>()
            .map(Some)
            .map_err(|_| ConfigError::Field {
                field: field.to_owned(),
                rule: "must be a socket address literal such as `127.0.0.1:8080`".to_owned(),
            }),
        None => Ok(None),
    }
}

fn parse_tls_pair(
    tls: Option<&RawTlsConfig>,
    field_prefix: &str,
) -> Result<(Option<PathBuf>, Option<PathBuf>), ConfigError> {
    let Some(tls) = tls else {
        return Ok((None, None));
    };
    let cert = tls.cert.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let key = tls.key.as_deref().map(str::trim).filter(|s| !s.is_empty());
    match (cert, key) {
        (Some(c), Some(k)) => Ok((Some(PathBuf::from(c)), Some(PathBuf::from(k)))),
        (None, None) => Ok((None, None)),
        _ => Err(ConfigError::Field {
            field: format!("{field_prefix}.cert/{field_prefix}.key"),
            rule: "both `cert` and `key` must be set when configuring TLS".to_owned(),
        }),
    }
}

fn validate(raw: RawConfig) -> Result<ServerConfig, ConfigError> {
    let web = raw.web.unwrap_or_default();
    let agent = raw.agent.unwrap_or_default();
    let storage = raw.storage.unwrap_or_default();
    let admin = raw.admin.unwrap_or_default();
    let retention = raw.retention.unwrap_or_default();
    let limits = raw.limits.unwrap_or_default();

    let legacy_listen = parse_optional_address(raw.listen.as_deref(), "listen")?;
    let web_listen = match web.listen.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(addr) => parse_optional_address(Some(addr), "web.listen")?,
        None => legacy_listen,
    };
    let agent_listen = match agent.listen.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(addr) => parse_optional_address(Some(addr), "agent.listen")?,
        None => legacy_listen,
    };

    let http_listen = match agent
        .http_listen
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        Some(addr) => parse_optional_address(Some(addr), "agent.http_listen")?,
        None => parse_optional_address(raw.http_listen.as_deref(), "http_listen")?,
    };
    let ws_listen = match agent.ws_listen.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(addr) => parse_optional_address(Some(addr), "agent.ws_listen")?,
        None => parse_optional_address(raw.ws_listen.as_deref(), "ws_listen")?,
    };
    let tcp_listen = match agent.tcp_listen.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(addr) => parse_optional_address(Some(addr), "agent.tcp_listen")?,
        None => parse_optional_address(raw.tcp_listen.as_deref(), "tcp_listen")?,
    };
    let legacy_tls_listen = parse_optional_address(raw.tls_listen.as_deref(), "tls_listen")?;

    if web_listen.is_none()
        && agent_listen.is_none()
        && http_listen.is_none()
        && ws_listen.is_none()
        && tcp_listen.is_none()
        && legacy_tls_listen.is_none()
    {
        return Err(ConfigError::Field {
            field: "listen".to_owned(),
            rule: "at least one listener (`web.listen`, `agent.listen`, `listen`, or `tls_listen`) must be configured".to_owned(),
        });
    }

    let database = match storage.database.as_deref().or(raw.database.as_deref()) {
        Some(value) if !value.is_empty() => value.to_owned(),
        _ => {
            return Err(ConfigError::Field {
                field: "database".to_owned(),
                rule: "is required and must not be empty".to_owned(),
            });
        }
    };

    let (mut web_tls_cert, mut web_tls_key) = parse_tls_pair(web.tls.as_ref(), "web.tls")?;
    let (mut agent_tls_cert, mut agent_tls_key) = parse_tls_pair(agent.tls.as_ref(), "agent.tls")?;

    let (legacy_tls_cert, legacy_tls_key) = match (
        legacy_tls_listen.is_some(),
        raw.tls_cert.as_deref(),
        raw.tls_key.as_deref(),
    ) {
        (true, Some(cert), Some(key)) if !cert.is_empty() && !key.is_empty() => {
            (Some(PathBuf::from(cert)), Some(PathBuf::from(key)))
        }
        (true, _, _) => {
            return Err(ConfigError::Field {
                field: "tls_cert/tls_key".to_owned(),
                rule: "are required when `tls_listen` is configured".to_owned(),
            });
        }
        (false, None, None) => (None, None),
        (false, _, _) => {
            return Err(ConfigError::Field {
                field: "tls_cert/tls_key".to_owned(),
                rule: "must not be configured without `tls_listen`".to_owned(),
            });
        }
    };

    if web_tls_cert.is_none() && legacy_tls_cert.is_some() {
        web_tls_cert = legacy_tls_cert.clone();
        web_tls_key = legacy_tls_key.clone();
    }
    if agent_tls_cert.is_none() && legacy_tls_cert.is_some() {
        agent_tls_cert = legacy_tls_cert;
        agent_tls_key = legacy_tls_key;
    }

    // 当 web.listen 与 agent.listen 相同时，若一侧未配置 TLS 则继承另一侧的 TLS 配置
    // When web.listen == agent.listen, if one side omits TLS, inherit it from the other side
    if web_listen.is_some() && web_listen == agent_listen {
        if agent_tls_cert.is_none() && web_tls_cert.is_some() {
            agent_tls_cert = web_tls_cert.clone();
            agent_tls_key = web_tls_key.clone();
        } else if web_tls_cert.is_none() && agent_tls_cert.is_some() {
            web_tls_cert = agent_tls_cert.clone();
            web_tls_key = agent_tls_key.clone();
        }
    }

    let idle_timeout_seconds = limits
        .idle_timeout_seconds
        .or(raw.idle_timeout_seconds)
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECONDS);
    let handshake_timeout_seconds = limits
        .handshake_timeout_seconds
        .or(raw.handshake_timeout_seconds)
        .unwrap_or(DEFAULT_HANDSHAKE_TIMEOUT_SECONDS);
    let max_connections_u64 = limits
        .max_connections
        .or(raw.max_connections)
        .unwrap_or(DEFAULT_MAX_CONNECTIONS);
    let max_message_bytes_u64 = limits
        .max_message_bytes
        .or(raw.max_message_bytes)
        .unwrap_or(DEFAULT_MAX_MESSAGE_BYTES);
    let max_inflight_bytes_u64 = limits
        .max_inflight_bytes
        .or(raw.max_inflight_bytes)
        .unwrap_or(DEFAULT_MAX_INFLIGHT_BYTES);
    let min_report_interval_ms = limits
        .min_report_interval_ms
        .or(raw.min_report_interval_ms)
        .unwrap_or(DEFAULT_MIN_REPORT_INTERVAL_MS);
    let reports_per_agent_u64 = limits
        .reports_per_agent
        .or(raw.reports_per_agent)
        .unwrap_or(DEFAULT_REPORTS_PER_AGENT);
    let reports_max_bytes_per_agent_u64 = limits
        .reports_max_bytes_per_agent
        .or(raw.reports_max_bytes_per_agent)
        .unwrap_or(DEFAULT_REPORTS_MAX_BYTES_PER_AGENT);
    let traffic_retention_days = retention
        .traffic_retention_days
        .or(raw.traffic_retention_days)
        .unwrap_or(DEFAULT_TRAFFIC_RETENTION_DAYS);
    let online_retention_days = retention
        .online_retention_days
        .or(raw.online_retention_days)
        .unwrap_or(DEFAULT_ONLINE_RETENTION_DAYS);
    let service_retention_days = retention
        .service_retention_days
        .or(raw.service_retention_days)
        .unwrap_or(DEFAULT_SERVICE_RETENTION_DAYS);
    let offline_after_seconds_explicit = agent
        .offline_after_seconds
        .or(raw.offline_after_seconds);
    let offline_after_seconds =
        offline_after_seconds_explicit.unwrap_or(DEFAULT_OFFLINE_AFTER_SECONDS);
    let session_ttl_seconds = web
        .session_ttl_seconds
        .or(raw.session_ttl_seconds)
        .unwrap_or(DEFAULT_SESSION_TTL_SECONDS);
    let public_homepage = web
        .public_homepage
        .or(raw.public_homepage)
        .unwrap_or(DEFAULT_PUBLIC_HOMEPAGE);
    let web_allow_insecure = web.allow_insecure.or(raw.allow_insecure).unwrap_or(false);
    let agent_allow_insecure = agent.allow_insecure.or(raw.allow_insecure).unwrap_or(false);

    check_range("idle_timeout_seconds", idle_timeout_seconds, 1, 3600)?;
    check_range(
        "handshake_timeout_seconds",
        handshake_timeout_seconds,
        1,
        60,
    )?;
    check_range("max_connections", max_connections_u64, 1, 65535)?;
    check_range(
        "max_message_bytes",
        max_message_bytes_u64,
        1024,
        4 * 1024 * 1024,
    )?;
    check_range(
        "max_inflight_bytes",
        max_inflight_bytes_u64,
        1024 * 1024,
        1024 * 1024 * 1024,
    )?;
    check_range(
        "min_report_interval_ms",
        min_report_interval_ms,
        0,
        3_600_000,
    )?;
    check_range("reports_per_agent", reports_per_agent_u64, 1, 100_000)?;
    check_range(
        "reports_max_bytes_per_agent",
        reports_max_bytes_per_agent_u64,
        1024 * 1024,
        1024 * 1024 * 1024,
    )?;
    check_range("traffic_retention_days", traffic_retention_days, 7, 3650)?;
    check_range("online_retention_days", online_retention_days, 7, 3650)?;
    check_range("service_retention_days", service_retention_days, 7, 3650)?;
    check_range("offline_after_seconds", offline_after_seconds, 5, 3600)?;
    check_range("session_ttl_seconds", session_ttl_seconds, 300, 2_592_000)?;

    let (admin_username, admin_password_hash) = match (
        admin.username.or(raw.admin_username),
        admin.password_hash.or(raw.admin_password_hash),
    ) {
        (Some(username), Some(password_hash)) => {
            if !is_valid_admin_username(&username) {
                return Err(ConfigError::Field {
                    field: "admin_username".to_owned(),
                    rule: format!("must be 1..={MAX_ADMIN_USERNAME_LEN} visible ASCII characters"),
                });
            }
            if !is_valid_admin_password_hash(&password_hash) {
                return Err(ConfigError::Field {
                    field: "admin_password_hash".to_owned(),
                    rule: "must be an Argon2id PHC string".to_owned(),
                });
            }
            (Some(username), Some(password_hash))
        }
        (None, None) => (None, None),
        (Some(username), None) => {
            if !is_valid_admin_username(&username) {
                return Err(ConfigError::Field {
                    field: "admin_username".to_owned(),
                    rule: format!("must be 1..={MAX_ADMIN_USERNAME_LEN} visible ASCII characters"),
                });
            }
            // 允许密码哈希已自动迁移到数据库后从配置文件中移除 password_hash
            (Some(username), None)
        }
        _ => {
            return Err(ConfigError::Field {
                field: "admin_username/admin_password_hash".to_owned(),
                rule: "must be configured together".to_owned(),
            });
        }
    };
    let web_dir = match web.web_dir {
        Some(value) if value.is_empty() => None,
        Some(value) if value.chars().any(char::is_control) => {
            return Err(ConfigError::Field {
                field: "web.web_dir".to_owned(),
                rule: "must not contain control characters".to_owned(),
            });
        }
        Some(value) => Some(PathBuf::from(value)),
        None => match raw.web_dir {
            Some(value) if value.is_empty() => {
                return Err(ConfigError::Field {
                    field: "web_dir".to_owned(),
                    rule: "must not be empty".to_owned(),
                });
            }
            Some(value) if value.chars().any(char::is_control) => {
                return Err(ConfigError::Field {
                    field: "web_dir".to_owned(),
                    rule: "must not contain control characters".to_owned(),
                });
            }
            Some(value) => Some(PathBuf::from(value)),
            None => None,
        },
    };
    let web_csp = match web.web_csp {
        Some(value) if value.is_empty() => None,
        Some(value)
            if (1..=MAX_WEB_CSP_BYTES).contains(&value.len())
                && value.bytes().all(|byte| (0x20..=0x7E).contains(&byte)) =>
        {
            Some(value)
        }
        Some(_) => {
            return Err(ConfigError::Field {
                field: "web.web_csp".to_owned(),
                rule: format!("must be 1..={MAX_WEB_CSP_BYTES} visible ASCII characters or spaces"),
            });
        }
        None => match raw.web_csp {
            Some(value)
                if (1..=MAX_WEB_CSP_BYTES).contains(&value.len())
                    && value.bytes().all(|byte| (0x20..=0x7E).contains(&byte)) =>
            {
                Some(value)
            }
            Some(_) => {
                return Err(ConfigError::Field {
                    field: "web_csp".to_owned(),
                    rule: format!(
                        "must be 1..={MAX_WEB_CSP_BYTES} visible ASCII characters or spaces"
                    ),
                });
            }
            None => None,
        },
    };

    let max_connections = usize::try_from(max_connections_u64)
        .map_err(|_| range_error("max_connections", 1, 65535))?;
    let max_message_bytes = usize::try_from(max_message_bytes_u64)
        .map_err(|_| range_error("max_message_bytes", 1024, 4 * 1024 * 1024))?;
    let max_inflight_bytes = usize::try_from(max_inflight_bytes_u64)
        .map_err(|_| range_error("max_inflight_bytes", 1024 * 1024, 1024 * 1024 * 1024))?;
    let reports_per_agent = usize::try_from(reports_per_agent_u64)
        .map_err(|_| range_error("reports_per_agent", 1, 100_000))?;
    let reports_max_bytes_per_agent =
        usize::try_from(reports_max_bytes_per_agent_u64).map_err(|_| {
            range_error(
                "reports_max_bytes_per_agent",
                1024 * 1024,
                1024 * 1024 * 1024,
            )
        })?;

    let minimum_inflight = max_message_bytes
        .saturating_mul(2)
        .saturating_add(64 * 1024);
    if max_inflight_bytes < minimum_inflight {
        return Err(ConfigError::Field {
            field: "max_inflight_bytes".to_owned(),
            rule: "must be at least `max_message_bytes * 2 + 64 KiB`".to_owned(),
        });
    }

    if let Some(address) = web_listen
        && !address.ip().is_loopback()
        && web_tls_cert.is_none()
        && !web_allow_insecure
    {
        return Err(ConfigError::Field {
            field: "allow_insecure".to_owned(),
            rule: "must be true to bind a plain listener on a non-loopback address; prefer TLS"
                .to_owned(),
        });
    }
    for address in [agent_listen, http_listen, ws_listen, tcp_listen]
        .into_iter()
        .flatten()
    {
        if !address.ip().is_loopback() && agent_tls_cert.is_none() && !agent_allow_insecure {
            return Err(ConfigError::Field {
                field: "allow_insecure".to_owned(),
                rule: "must be true to bind a plain listener on a non-loopback address; prefer TLS"
                    .to_owned(),
            });
        }
    }

    Ok(ServerConfig {
        web_listen,
        web_allow_insecure,
        web_tls_cert,
        web_tls_key,
        agent_listen,
        agent_allow_insecure,
        agent_tls_cert,
        agent_tls_key,
        http_listen,
        ws_listen,
        tcp_listen,
        legacy_tls_listen,
        database,
        idle_timeout: Duration::from_secs(idle_timeout_seconds),
        handshake_timeout: Duration::from_secs(handshake_timeout_seconds),
        max_connections,
        max_message_bytes,
        max_inflight_bytes,
        min_report_interval_ms,
        reports_per_agent,
        reports_max_bytes_per_agent,
        traffic_retention_days,
        online_retention_days,
        service_retention_days,
        admin_username,
        admin_password_hash,
        web_dir,
        offline_after_seconds,
        offline_after_seconds_explicit,
        session_ttl_seconds,
        web_csp,
        public_homepage,
    })
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::{
        ConfigError, ConfigSource, MAX_CONFIG_BYTES, bootstrap_config, config_path, config_source,
        line_col, load_from, parse_str,
    };
    use crate::files::ReadError;
    use crate::session::AdminCredentials;

    const TOKEN_A: &str = "example-token-0123456789abcdef0123456789abcdef";

    fn agent_block(_agent_id: &str, _token: &str) -> String {
        String::new()
    }

    fn config_with_agents(top: &str, _agents: &str) -> String {
        format!("listen = \"127.0.0.1:8080\"\ndatabase = \"sqlite://lanx.db\"\n{top}\n")
    }

    fn base_config() -> String {
        "listen = \"127.0.0.1:8080\"\ndatabase = \"sqlite://lanx.db\"\n".to_owned()
    }

    fn temp_path(name: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("lanx-server-config-{}-{name}", std::process::id()));
        path
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let mut path = std::env::temp_dir();
            path.push(format!(
                "lanx-server-config-dir-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create the temporary directory");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_private(path: &std::path::Path, contents: &[u8]) {
        std::fs::write(path, contents).expect("write the temporary configuration");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .expect("restrict the temporary configuration");
        }
    }

    #[test]
    fn applies_defaults_to_a_minimal_configuration() {
        let config = parse_str(&base_config()).expect("valid configuration");
        assert_eq!(
            config.web_listen,
            Some("127.0.0.1:8080".parse().expect("address"))
        );
        assert_eq!(
            config.agent_listen,
            Some("127.0.0.1:8080".parse().expect("address"))
        );
        assert_eq!(config.legacy_tls_listen, None);
        assert_eq!(config.web_tls_cert, None);
        assert_eq!(config.web_tls_key, None);
        assert_eq!(config.database, "sqlite://lanx.db");
        assert!(!config.web_allow_insecure);
        assert!(!config.agent_allow_insecure);
        assert_eq!(config.idle_timeout, Duration::from_secs(120));
        assert_eq!(config.handshake_timeout, Duration::from_secs(10));
        assert_eq!(config.max_connections, 1024);
        assert_eq!(config.max_message_bytes, 1024 * 1024);
        assert_eq!(config.max_inflight_bytes, 64 * 1024 * 1024);
        assert_eq!(config.min_report_interval_ms, 1000);
        assert_eq!(config.reports_per_agent, 1000);
        assert_eq!(config.reports_max_bytes_per_agent, 16 * 1024 * 1024);
        assert_eq!(config.admin_username, None);
        assert_eq!(config.admin_password_hash, None);
        assert_eq!(config.web_dir, None);
        assert_eq!(config.offline_after_seconds, 180);
        assert_eq!(config.session_ttl_seconds, 86_400);
        assert_eq!(config.web_csp, None);
        assert!(config.public_homepage);
        assert_eq!(config.traffic_retention_days, 365);
        assert_eq!(config.online_retention_days, 30);
        assert_eq!(config.service_retention_days, 30);
    }

    #[test]
    fn accepts_explicit_values_and_tls_only_listener() {
        let config = format!(
            "tls_listen = \"127.0.0.1:8443\"\ntls_cert = \"example-cert.pem\"\ntls_key = \"example-key.pem\"\ndatabase = \"sqlite://lanx.db\"\nidle_timeout_seconds = 60\nhandshake_timeout_seconds = 5\nmax_connections = 32\nmax_message_bytes = 2048\nmax_inflight_bytes = 1048576\nmin_report_interval_ms = 0\nreports_per_agent = 10\nreports_max_bytes_per_agent = 2097152\ntraffic_retention_days = 30\nonline_retention_days = 60\nservice_retention_days = 90\nadmin_username = \"example\"\nadmin_password_hash = \"{}\"\nweb_dir = \"example-web\"\noffline_after_seconds = 120\nsession_ttl_seconds = 600\nweb_csp = \"default-src 'self'\"\npublic_homepage = false\n{}",
            crate::session::example_admin_hash(),
            agent_block("example", TOKEN_A)
        );
        let config = parse_str(&config).expect("valid configuration");
        assert_eq!(config.web_listen, None);
        assert_eq!(config.agent_listen, None);
        assert_eq!(
            config.legacy_tls_listen,
            Some("127.0.0.1:8443".parse().expect("address"))
        );
        assert_eq!(config.web_tls_cert, Some(PathBuf::from("example-cert.pem")));
        assert_eq!(config.web_tls_key, Some(PathBuf::from("example-key.pem")));
        assert_eq!(
            config.agent_tls_cert,
            Some(PathBuf::from("example-cert.pem"))
        );
        assert_eq!(config.agent_tls_key, Some(PathBuf::from("example-key.pem")));
        assert_eq!(config.idle_timeout, Duration::from_secs(60));
        assert_eq!(config.handshake_timeout, Duration::from_secs(5));
        assert_eq!(config.max_connections, 32);
        assert_eq!(config.max_message_bytes, 2048);
        assert_eq!(config.max_inflight_bytes, 1048576);
        assert_eq!(config.min_report_interval_ms, 0);
        assert_eq!(config.reports_per_agent, 10);
        assert_eq!(config.reports_max_bytes_per_agent, 2097152);
        assert_eq!(config.admin_username.as_deref(), Some("example"));
        assert_eq!(
            config.admin_password_hash.as_deref(),
            Some(crate::session::example_admin_hash())
        );
        assert_eq!(config.web_dir, Some(PathBuf::from("example-web")));
        assert_eq!(config.offline_after_seconds, 120);
        assert_eq!(config.session_ttl_seconds, 600);
        assert_eq!(config.web_csp.as_deref(), Some("default-src 'self'"));
        assert!(!config.public_homepage);
        assert_eq!(config.traffic_retention_days, 30);
        assert_eq!(config.online_retention_days, 60);
        assert_eq!(config.service_retention_days, 90);
    }

    #[test]
    fn accepts_a_non_loopback_plain_listener_only_with_allow_insecure() {
        let insecure = format!(
            "listen = \"0.0.0.0:8080\"\nallow_insecure = true\ndatabase = \"sqlite://lanx.db\"\n{}",
            agent_block("example", TOKEN_A)
        );
        let config = parse_str(&insecure).expect("allowed by explicit opt-in");
        assert!(config.web_allow_insecure);
        assert!(config.agent_allow_insecure);
        assert_eq!(
            config.web_listen,
            Some("0.0.0.0:8080".parse().expect("address"))
        );
        assert_eq!(
            config.agent_listen,
            Some("0.0.0.0:8080".parse().expect("address"))
        );

        let loopback = format!(
            "listen = \"[::1]:8080\"\ndatabase = \"sqlite://lanx.db\"\n{}",
            agent_block("example", TOKEN_A)
        );
        assert!(parse_str(&loopback).is_ok());
    }

    #[test]
    fn validates_extra_listeners_with_allow_insecure_rule() {
        for field in ["http_listen", "ws_listen", "tcp_listen"] {
            let rejected = format!(
                "listen = \"127.0.0.1:8080\"\n{field} = \"0.0.0.0:9529\"\ndatabase = \"sqlite://lanx.db\"\n{}",
                agent_block("example", TOKEN_A)
            );
            let error = parse_str(&rejected).expect_err("non-loopback extra listener");
            assert!(error.to_string().contains("allow_insecure"), "{error}");

            let allowed = format!(
                "listen = \"127.0.0.1:8080\"\n{field} = \"0.0.0.0:9529\"\nallow_insecure = true\ndatabase = \"sqlite://lanx.db\"\n{}",
                agent_block("example", TOKEN_A)
            );
            assert!(parse_str(&allowed).is_ok());

            let loopback = format!(
                "listen = \"127.0.0.1:8080\"\n{field} = \"127.0.0.1:9529\"\ndatabase = \"sqlite://lanx.db\"\n{}",
                agent_block("example", TOKEN_A)
            );
            assert!(parse_str(&loopback).is_ok());
        }
    }

    #[test]
    fn rejects_a_non_loopback_plain_listener_by_default() {
        for address in ["0.0.0.0:8080", "[::]:8080"] {
            let config = format!(
                "listen = \"{address}\"\ndatabase = \"sqlite://lanx.db\"\n{}",
                agent_block("example", TOKEN_A)
            );
            let error = parse_str(&config).expect_err("non-loopback plain listener");
            assert!(error.to_string().contains("allow_insecure"), "{error}");
        }
    }

    #[test]
    fn rejects_missing_or_malformed_listeners() {
        let missing = format!(
            "database = \"sqlite://lanx.db\"\n{}",
            agent_block("example", TOKEN_A)
        );
        assert!(parse_str(&missing).is_err());

        let malformed = format!(
            "listen = \"example.com:8080\"\ndatabase = \"sqlite://lanx.db\"\n{}",
            agent_block("example", TOKEN_A)
        );
        let error = parse_str(&malformed).expect_err("host names are not socket address literals");
        assert!(error.to_string().contains("listen"));
        assert!(!error.to_string().contains("example.com"));
    }

    #[test]
    fn rejects_missing_or_empty_database() {
        let missing = format!(
            "listen = \"127.0.0.1:8080\"\n{}",
            agent_block("example", TOKEN_A)
        );
        assert!(parse_str(&missing).is_err());

        let empty = format!(
            "listen = \"127.0.0.1:8080\"\ndatabase = \"\"\n{}",
            agent_block("example", TOKEN_A)
        );
        assert!(parse_str(&empty).is_err());
    }

    #[test]
    fn rejects_tls_material_mismatches() {
        let missing_material = format!(
            "listen = \"127.0.0.1:8080\"\ntls_listen = \"127.0.0.1:8443\"\ndatabase = \"sqlite://lanx.db\"\n{}",
            agent_block("example", TOKEN_A)
        );
        assert!(parse_str(&missing_material).is_err());

        let only_cert = format!(
            "listen = \"127.0.0.1:8080\"\ntls_listen = \"127.0.0.1:8443\"\ntls_cert = \"example-cert.pem\"\ndatabase = \"sqlite://lanx.db\"\n{}",
            agent_block("example", TOKEN_A)
        );
        assert!(parse_str(&only_cert).is_err());

        let without_listener = format!(
            "listen = \"127.0.0.1:8080\"\ntls_cert = \"example-cert.pem\"\ntls_key = \"example-key.pem\"\ndatabase = \"sqlite://lanx.db\"\n{}",
            agent_block("example", TOKEN_A)
        );
        let error = parse_str(&without_listener).expect_err("tls material without a TLS listener");
        assert!(error.to_string().contains("tls_cert/tls_key"));
    }

    #[test]
    fn rejects_out_of_range_values() {
        let cases = [
            "idle_timeout_seconds = 0",
            "idle_timeout_seconds = 3601",
            "handshake_timeout_seconds = 0",
            "handshake_timeout_seconds = 61",
            "max_connections = 0",
            "max_connections = 65536",
            "max_message_bytes = 512",
            "max_message_bytes = 4194305",
            "max_inflight_bytes = 1024",
            "max_inflight_bytes = 1073741825",
            "min_report_interval_ms = 3600001",
            "reports_per_agent = 0",
            "reports_per_agent = 100001",
            "reports_max_bytes_per_agent = 1023",
            "reports_max_bytes_per_agent = 1073741825",
            "offline_after_seconds = 4",
            "offline_after_seconds = 3601",
            "session_ttl_seconds = 299",
            "session_ttl_seconds = 2592001",
            "traffic_retention_days = 6",
            "traffic_retention_days = 3651",
            "online_retention_days = 6",
            "online_retention_days = 3651",
            "service_retention_days = 6",
            "service_retention_days = 3651",
        ];
        for case in cases {
            let config = config_with_agents(case, &agent_block("example", TOKEN_A));
            assert!(parse_str(&config).is_err(), "{case}");
        }
    }

    #[test]
    fn rejects_an_inflight_budget_below_the_message_requirement() {
        let config = config_with_agents(
            "max_message_bytes = 4194304\nmax_inflight_bytes = 1048576",
            &agent_block("example", TOKEN_A),
        );
        let error = parse_str(&config).expect_err("inflight budget too small");
        assert!(error.to_string().contains("max_inflight_bytes"));
    }

    #[test]
    fn rejects_unknown_fields() {
        let top_level = config_with_agents("unknown_field = 1", &agent_block("example", TOKEN_A));
        assert!(matches!(
            parse_str(&top_level),
            Err(ConfigError::Syntax { .. })
        ));
    }

    #[test]
    fn rejects_invalid_admin_credentials_without_echoing_the_hash() {
        let hash = crate::session::example_admin_hash();

        // 密码哈希迁移入库后，允许配置文件仅保留 admin_username 而不带 password_hash
        let username_only = config_with_agents(
            "admin_username = \"example\"",
            &agent_block("example", TOKEN_A),
        );
        let parsed =
            parse_str(&username_only).expect("username without hash allowed after DB migration");
        assert_eq!(parsed.admin_username.as_deref(), Some("example"));
        assert_eq!(parsed.admin_password_hash, None);

        let hash_only = config_with_agents(
            &format!("admin_password_hash = \"{hash}\""),
            &agent_block("example", TOKEN_A),
        );
        let error = parse_str(&hash_only).expect_err("hash without a username");
        assert!(
            error
                .to_string()
                .contains("admin_username/admin_password_hash")
        );

        let bad_username = config_with_agents(
            &format!("admin_username = \"bad username\"\nadmin_password_hash = \"{hash}\""),
            &agent_block("example", TOKEN_A),
        );
        let error = parse_str(&bad_username).expect_err("invalid username");
        assert!(error.to_string().contains("admin_username"));
        assert!(!error.to_string().contains(hash));

        // 验证 strip_admin_password_hash_from_config 仅移除管理员密码哈希，绝不触碰 database DSN
        let temp_dir = TempDir::new("strip-pw");
        let cfg_path = temp_dir.path().join("server.toml");
        std::fs::write(
            &cfg_path,
            format!(
                "[storage]\ndatabase = \"mysql://root:secret@127.0.0.1:3306/lanx\"\n\n[admin]\nusername = \"example\"\npassword_hash = \"{hash}\"\n"
            ),
        )
        .expect("write temp config");
        assert!(super::strip_admin_password_hash_from_config(&cfg_path));
        let after = std::fs::read_to_string(&cfg_path).expect("read stripped config");
        assert!(after.contains("database = \"mysql://root:secret@127.0.0.1:3306/lanx\""));
        assert!(after.contains("username = \"example\""));
        assert!(!after.contains("password_hash"));

        let plain = "example-password";
        let bad_hash = config_with_agents(
            &format!("admin_username = \"example\"\nadmin_password_hash = \"{plain}\""),
            &agent_block("example", TOKEN_A),
        );
        let error = parse_str(&bad_hash).expect_err("plain text hash");
        assert!(error.to_string().contains("admin_password_hash"));
        assert!(!error.to_string().contains(plain));

        let wrong_algorithm = hash.replace("argon2id", "argon2i");
        let bad_algorithm = config_with_agents(
            &format!("admin_username = \"example\"\nadmin_password_hash = \"{wrong_algorithm}\""),
            &agent_block("example", TOKEN_A),
        );
        let error = parse_str(&bad_algorithm).expect_err("non-Argon2id hash");
        assert!(error.to_string().contains("admin_password_hash"));
        assert!(!error.to_string().contains(&wrong_algorithm));
    }

    #[test]
    fn rejects_invalid_web_settings() {
        let empty_dir = config_with_agents("web_dir = \"\"", &agent_block("example", TOKEN_A));
        let error = parse_str(&empty_dir).expect_err("empty web_dir");
        assert!(error.to_string().contains("web_dir"));

        let control_dir = config_with_agents(
            "web_dir = \"example\\u0007dir\"",
            &agent_block("example", TOKEN_A),
        );
        let error = parse_str(&control_dir).expect_err("control character in web_dir");
        assert!(error.to_string().contains("web_dir"));

        let empty_csp = config_with_agents("web_csp = \"\"", &agent_block("example", TOKEN_A));
        let error = parse_str(&empty_csp).expect_err("empty web_csp");
        assert!(error.to_string().contains("web_csp"));

        let long_csp = format!("web_csp = \"{}\"", "a".repeat(2049));
        let error = parse_str(&config_with_agents(
            &long_csp,
            &agent_block("example", TOKEN_A),
        ))
        .expect_err("oversized web_csp");
        assert!(error.to_string().contains("web_csp"));

        let newline_csp = "web_csp = \"default-src 'self'\\nscript-src 'self'\"";
        let error = parse_str(&config_with_agents(
            newline_csp,
            &agent_block("example", TOKEN_A),
        ))
        .expect_err("newline in web_csp");
        assert!(error.to_string().contains("web_csp"));

        let non_ascii_csp = "web_csp = \"default-src 'self'; report-uri 示例\"";
        let error = parse_str(&config_with_agents(
            non_ascii_csp,
            &agent_block("example", TOKEN_A),
        ))
        .expect_err("non-ASCII web_csp");
        assert!(error.to_string().contains("web_csp"));
    }

    #[test]
    fn error_text_does_not_contain_tokens_or_source_lines() {
        let syntax = "listen = \"127.0.0.1:8080\"\ndatabase = \"sqlite://lanx.db\"\nlisten_extra = \"unterminated\n";
        let error = parse_str(syntax).expect_err("syntax error");
        let rendered = error.to_string();
        assert!(!rendered.contains("unterminated"), "{rendered}");
        assert!(rendered.contains("line 3"), "{rendered}");
    }

    #[test]
    fn debug_output_redacts_tokens_and_password_hashes() {
        let hash = crate::session::example_admin_hash();
        let config = parse_str(&config_with_agents(
            &format!("admin_username = \"example\"\nadmin_password_hash = \"{hash}\""),
            &agent_block("example", TOKEN_A),
        ))
        .expect("valid configuration");
        let rendered = format!("{config:?}");
        assert!(!rendered.contains(TOKEN_A));
        assert!(!rendered.contains(hash));
    }

    #[test]
    fn resolves_the_config_path_with_injected_environment() {
        use std::ffi::OsStr;
        use std::path::Path;

        let default = Path::new("/etc/lanx/server.toml");
        assert_eq!(config_path(None, default), default);
        assert_eq!(config_path(Some(OsStr::new("")), default), default);
        assert_eq!(
            config_path(Some(OsStr::new("example/server.toml")), default),
            PathBuf::from("example/server.toml")
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_default_path_prefers_program_data_with_a_fallback() {
        use std::ffi::OsStr;

        use super::default_config_path_for;

        assert_eq!(
            default_config_path_for(Some(OsStr::new("example-data"))),
            PathBuf::from("example-data")
                .join("Lanx")
                .join("server.toml")
        );
        assert_eq!(
            default_config_path_for(None),
            PathBuf::from(r"C:\ProgramData\Lanx\server.toml")
        );
        assert_eq!(
            default_config_path_for(Some(OsStr::new(""))),
            PathBuf::from(r"C:\ProgramData\Lanx\server.toml")
        );
    }

    #[test]
    fn computes_one_based_line_and_column() {
        assert_eq!(line_col("abc", 0), (1, 1));
        assert_eq!(line_col("a\nbc", 3), (2, 2));
        assert_eq!(line_col("a\nbc", 999), (2, 3));
    }

    #[test]
    fn loads_a_configuration_file() {
        let path = temp_path("valid.toml");
        write_private(&path, base_config().as_bytes());
        let _config = load_from(&path).expect("valid configuration file");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_configuration_files_above_the_read_limit() {
        let path = temp_path("oversized.toml");
        write_private(&path, &vec![b'#'; MAX_CONFIG_BYTES + 1]);

        let error = load_from(&path).expect_err("oversized configuration file");
        assert!(matches!(
            error,
            ConfigError::File {
                error: ReadError::TooLarge { .. },
                ..
            }
        ));
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_configuration_file_with_loose_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_path("loose.toml");
        std::fs::write(&path, base_config()).expect("write the temporary configuration");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .expect("loosen the temporary configuration");

        let error = load_from(&path).expect_err("loose configuration permissions");
        assert!(matches!(
            &error,
            ConfigError::Permissions {
                error: crate::files::PermissionError::AccessibleByGroupOrOthers,
                ..
            }
        ));
        let rendered = error.to_string();
        assert!(rendered.contains("configuration file"));
        assert!(rendered.contains("accessible by group or other users"));
        assert!(!rendered.contains(TOKEN_A));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn chooses_the_configuration_source_in_priority_order() {
        let directory = TempDir::new("source");
        let executable_dir = directory.path().join("executable");
        let default_path = directory.path().join("default").join("server.toml");
        std::fs::create_dir_all(&executable_dir).expect("create the example executable directory");
        std::fs::create_dir_all(default_path.parent().expect("default parent"))
            .expect("create the example default directory");

        assert_eq!(
            config_source(
                Some(OsStr::new("example/custom.toml")),
                &executable_dir,
                &default_path
            ),
            ConfigSource::Explicit(PathBuf::from("example/custom.toml"))
        );
        assert_eq!(
            config_source(None, &executable_dir, &default_path),
            ConfigSource::Missing(executable_dir.join("server.toml"))
        );

        std::fs::write(&default_path, "listen = \"127.0.0.1:8080\"\n")
            .expect("write the example default configuration");
        assert_eq!(
            config_source(None, &executable_dir, &default_path),
            ConfigSource::Existing(default_path.clone())
        );

        let beside_executable = executable_dir.join("server.toml");
        std::fs::write(&beside_executable, "listen = \"127.0.0.1:8080\"\n")
            .expect("write the example executable configuration");
        assert_eq!(
            config_source(None, &executable_dir, &default_path),
            ConfigSource::Existing(beside_executable)
        );
    }

    #[test]
    fn an_explicit_missing_configuration_is_an_error() {
        let directory = TempDir::new("explicit-missing");
        let missing = directory.path().join("missing.toml");
        let source = config_source(
            Some(missing.as_os_str()),
            directory.path(),
            &directory.path().join("default.toml"),
        );
        match source {
            ConfigSource::Explicit(path) => {
                assert_eq!(path, missing);
                assert!(load_from(&path).is_err());
            }
            other => panic!("unexpected configuration source: {other:?}"),
        }
    }

    #[test]
    fn a_missing_default_configuration_is_not_created() {
        let directory = TempDir::new("missing-default");
        let executable_dir = directory.path().join("executable");
        std::fs::create_dir_all(&executable_dir).expect("create the example executable directory");
        let default_path = directory.path().join("default.toml");
        let source = config_source(None, &executable_dir, &default_path);
        assert_eq!(
            source,
            ConfigSource::Missing(executable_dir.join("server.toml"))
        );
        if let ConfigSource::Missing(path) = source {
            let error = load_from(&path).expect_err("missing configuration");
            assert!(matches!(error, ConfigError::File { .. }));
            assert!(!path.exists());
        }
    }

    #[test]
    fn init_config_path_prefers_the_argument_then_the_environment() {
        use std::ffi::OsStr;
        use std::path::Path;

        let argument = PathBuf::from("example/custom.toml");
        let environment = PathBuf::from("example/environment.toml");
        let default = Path::new("/etc/lanx/server.toml");
        assert_eq!(
            super::init_config_path_from(
                Some(argument.as_os_str()),
                Some(environment.as_os_str()),
                default
            ),
            argument
        );
        assert_eq!(
            super::init_config_path_from(None, Some(environment.as_os_str()), default),
            environment
        );
        assert_eq!(
            super::init_config_path_from(None, None, default),
            default.to_path_buf()
        );
        assert_eq!(
            super::init_config_path_from(Some(OsStr::new("")), None, default),
            default.to_path_buf()
        );
    }

    #[test]
    fn initialize_config_refuses_to_overwrite() {
        let directory = TempDir::new("initialize");
        let path = directory.path().join("nested").join("server.toml");
        super::initialize_config(&path).expect("initialize the configuration");
        let contents = std::fs::read_to_string(&path).expect("read the generated configuration");
        let error = super::initialize_config(&path).expect_err("existing configuration");
        assert!(matches!(error, ConfigError::AlreadyExists { .. }));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read the existing configuration"),
            contents
        );
    }

    #[test]
    fn bootstraps_a_minimal_config_with_verifiable_credentials() {
        let directory = TempDir::new("bootstrap");
        let path = directory.path().join("server.toml");
        let generated = bootstrap_config(&path)
            .expect("generate the configuration")
            .expect("a new configuration");
        let contents = std::fs::read_to_string(&path).expect("read the generated configuration");

        assert!(contents.contains("[web]\nlisten = \"127.0.0.1:9528\""));
        assert!(contents.contains("[agent]\nlisten = \"127.0.0.1:9529\""));
        assert!(contents.contains("[storage]"));
        assert!(contents.contains("[admin]"));
        assert!(contents.contains(&generated.username));
        assert!(!contents.contains(&generated.password));
        assert!(!contents.contains("[[agents]]"));
        assert!(
            contents.contains(&directory.path().to_string_lossy().replace('\\', "/")),
            "{contents}"
        );

        let config = parse_str(&contents).expect("the generated configuration is valid");
        assert_eq!(
            config.web_listen,
            Some("127.0.0.1:9528".parse().expect("example address"))
        );
        assert_eq!(
            config.agent_listen,
            Some("127.0.0.1:9529".parse().expect("example address"))
        );
        let credentials = AdminCredentials::from_config(
            config.admin_username.as_deref(),
            config.admin_password_hash.as_deref(),
        );
        assert!(credentials.verify(&generated.username, &generated.password));
        assert!(!credentials.verify(&generated.username, "example-wrong-password"));

        let notice = super::generation_notice(&path, &generated);
        let printed_username = notice
            .lines()
            .find_map(|line| line.strip_prefix("lanx-server: admin username: "))
            .expect("printed username");
        assert_eq!(printed_username, generated.username);
        let printed_password = notice
            .lines()
            .find_map(|line| line.strip_prefix("lanx-server: admin password: "))
            .expect("printed password");
        assert_eq!(printed_password, generated.password);

        assert!(notice.contains(&path.display().to_string()));

        assert!(
            bootstrap_config(&path)
                .expect("reuse the configuration")
                .is_none()
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read the reused configuration"),
            contents
        );
    }

    #[cfg(unix)]
    #[test]
    fn generated_configuration_is_private_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TempDir::new("bootstrap-permissions");
        let path = directory.path().join("server.toml");
        bootstrap_config(&path)
            .expect("generate the configuration")
            .expect("a new configuration");
        let mode = std::fs::metadata(&path)
            .expect("read the generated metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[test]
    fn publishes_the_generated_configuration_once_under_concurrency() {
        let directory = TempDir::new("bootstrap-concurrent");
        let path = directory.path().join("server.toml");
        let path_ref = &path;
        let results: Vec<bool> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(move || {
                        bootstrap_config(path_ref)
                            .expect("bootstrap the configuration")
                            .is_some()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("join the bootstrap thread"))
                .collect()
        });
        assert_eq!(results.iter().filter(|created| **created).count(), 1);

        let contents = std::fs::read_to_string(&path).expect("read the published configuration");
        parse_str(&contents).expect("the published configuration is complete");
        let entries = std::fs::read_dir(directory.path())
            .expect("read the temporary directory")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect the temporary directory entries");
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn strip_admin_password_hash_only_touches_admin_section_and_legacy_top_level() {
        let directory = TempDir::new("strip-password-hash");
        let path = directory.path().join("server.toml");
        let input = concat!(
            "admin_password_hash = \"legacy-top\"\n",
            "[storage]\n",
            "database = \"sqlite://./lanx.db\"\n",
            "password_hash = \"keep-in-other-section\"\n",
            "[admin]\n",
            "username = \"example-admin\"\n",
            "password_hash = \"remove-me\"\n",
        );
        std::fs::write(&path, input).expect("write fixture");
        assert!(super::strip_admin_password_hash_from_config(&path));
        let output = std::fs::read_to_string(&path).expect("read stripped file");
        assert!(!output.contains("legacy-top"));
        assert!(!output.contains("remove-me"));
        assert!(output.contains("keep-in-other-section"));
        assert!(output.contains("username = \"example-admin\""));
        assert!(output.contains("database = \"sqlite://./lanx.db\""));
        assert!(!super::strip_admin_password_hash_from_config(&path));
        let entries = std::fs::read_dir(directory.path())
            .expect("read temp dir")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect entries");
        assert_eq!(entries.len(), 1, "no temporary file should remain");
    }

    #[test]
    fn strip_offline_after_seconds_only_touches_agent_section_and_top_level() {
        let directory = TempDir::new("strip-offline-after");
        let path = directory.path().join("server.toml");
        let input = concat!(
            "offline_after_seconds = 120\n",
            "[web]\n",
            "offline_after_seconds = 999\n",
            "[agent]\n",
            "listen = \"127.0.0.1:9529\"\n",
            "offline_after_seconds = 180\n",
        );
        std::fs::write(&path, input).expect("write fixture");
        assert!(super::strip_offline_after_seconds_from_config(&path));
        let output = std::fs::read_to_string(&path).expect("read stripped file");
        assert!(!output.contains("= 120"));
        assert!(!output.contains("= 180"));
        assert!(output.contains("offline_after_seconds = 999"));
        assert!(output.contains("listen = \"127.0.0.1:9529\""));
        assert!(!super::strip_offline_after_seconds_from_config(&path));
    }
}
