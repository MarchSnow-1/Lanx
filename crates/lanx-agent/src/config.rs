//! Agent 配置的路径解析、限额读取、字段校验与脱敏错误文案
//! 本模块的错误类型只保存固定类别、文件路径与行列号，不保存 token 值或原始 toml/serde 错误文本
//!
//! Agent configuration path resolution, bounded reads, field validation and redacted error text
//! Error types in this module keep only fixed categories, file paths and line or column numbers, without token values or raw toml/serde error text

use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// interval_seconds 未配置时使用的默认值
/// Default value used when interval_seconds is not configured
pub const DEFAULT_INTERVAL_SECONDS: u64 = 5;
/// interval_seconds 允许的最小值
/// Minimum allowed value of interval_seconds
pub const MIN_INTERVAL_SECONDS: u64 = 1;
/// interval_seconds 允许的最大值
/// Maximum allowed value of interval_seconds
pub const MAX_INTERVAL_SECONDS: u64 = 3600;
/// timeout_seconds 未配置时使用的默认值
/// Default value used when timeout_seconds is not configured
pub const DEFAULT_TIMEOUT_SECONDS: u64 = 5;
/// timeout_seconds 允许的最小值
/// Minimum allowed value of timeout_seconds
pub const MIN_TIMEOUT_SECONDS: u64 = 1;
/// timeout_seconds 允许的最大值
/// Maximum allowed value of timeout_seconds
pub const MAX_TIMEOUT_SECONDS: u64 = 60;
/// backoff_initial_seconds 未配置时使用的默认值
/// Default value used when backoff_initial_seconds is not configured
pub const DEFAULT_BACKOFF_INITIAL_SECONDS: u64 = 1;
/// backoff_max_seconds 未配置时使用的默认值
/// Default value used when backoff_max_seconds is not configured
pub const DEFAULT_BACKOFF_MAX_SECONDS: u64 = 10;
/// backoff_multiplier 未配置时使用的默认值
/// Default value used when backoff_multiplier is not configured
pub const DEFAULT_BACKOFF_MULTIPLIER: f64 = 1.5;
/// 退避秒数允许的最小值
/// Minimum allowed value for backoff seconds
pub const MIN_BACKOFF_SECONDS: u64 = 1;
/// backoff_initial_seconds 允许的最大值
/// Maximum allowed value of backoff_initial_seconds
pub const MAX_BACKOFF_INITIAL_SECONDS: u64 = 60;
/// backoff_max_seconds 允许的最大值
/// Maximum allowed value of backoff_max_seconds
pub const MAX_BACKOFF_MAX_SECONDS: u64 = 3600;
/// backoff_multiplier 允许的最小值
/// Minimum allowed value of backoff_multiplier
pub const MIN_BACKOFF_MULTIPLIER: f64 = 1.0;
/// backoff_multiplier 允许的最大值
/// Maximum allowed value of backoff_multiplier
pub const MAX_BACKOFF_MULTIPLIER: f64 = 10.0;
/// 配置文件允许读取的最大字节数
/// Maximum number of bytes read from the configuration file
pub const MAX_CONFIG_FILE_BYTES: u64 = 1024 * 1024;
/// ca_cert 指向的 PEM 文件允许读取的最大字节数
/// Maximum number of bytes read from the PEM file referenced by ca_cert
pub const MAX_CA_CERT_BYTES: u64 = 1024 * 1024;
/// dns_resolvers 允许配置的最大条目数
/// Maximum number of entries allowed in dns_resolvers
pub const MAX_DNS_RESOLVERS: usize = 32;
/// servers 允许配置的最大条目数
/// Maximum number of entries allowed in servers
pub const MAX_SERVERS: usize = 16;
/// Unix 下的默认配置文件路径
/// Default configuration file path on Unix
#[cfg(not(windows))]
pub const UNIX_CONFIG_PATH: &str = "/etc/lanx/agent.toml";
/// Windows 下 ProgramData 缺失或为空时使用的配置文件路径
/// Configuration file path used on Windows when ProgramData is missing or empty
#[cfg(any(windows, test))]
pub const WINDOWS_FALLBACK_CONFIG_PATH: &str = r"C:\ProgramData\Lanx\agent.toml";

/// 校验通过且已读入 ca_cert 字节的 agent 配置，Debug 输出对 token 脱敏
/// Validated agent configuration holding the loaded ca_cert bytes; Debug output redacts the token
#[derive(Clone)]
pub struct Config {
    /// 主服务端地址，支持 http、https、ws、wss 与 tcp
    /// Primary server address supporting http, https, ws, wss and tcp
    pub server: String,
    /// 按优先级排列的服务端地址列表，至少包含一个有效地址
    /// Priority-ordered list of server addresses containing at least one valid endpoint
    pub servers: Vec<String>,
    /// 探针标识，符合 lanx_proto::is_valid_agent_id
    /// Probe identifier satisfying lanx_proto::is_valid_agent_id
    pub agent_id: String,
    /// 认证 token，符合 lanx_proto::is_valid_token
    /// Authentication token satisfying lanx_proto::is_valid_token
    pub token: String,
    /// 两次采集之间的间隔秒数
    /// Interval in seconds between two collections
    pub interval_seconds: u64,
    /// 是否在本地配置中显式覆写了 interval_seconds（true 时忽略服务端下发值）
    /// Whether interval_seconds was explicitly overridden locally (ignores server push when true)
    pub interval_override: bool,
    /// 连接层单次操作的绝对总期限秒数
    /// Absolute total deadline in seconds for one connection-layer operation
    pub timeout_seconds: u64,
    /// 首次重连失败后的退避等待秒数
    /// Initial backoff wait in seconds after a reconnect failure
    pub backoff_initial_seconds: u64,
    /// 重连退避等待秒数的上限
    /// Upper bound in seconds for reconnect backoff waits
    pub backoff_max_seconds: u64,
    /// 每次重连失败后的退避倍增系数
    /// Backoff multiplier applied after each reconnect failure
    pub backoff_multiplier: f64,
    /// 是否允许以明文 http、ws 或 tcp 连接非回环主机
    /// Whether plaintext http, ws or tcp connections to non-loopback hosts are allowed
    pub allow_insecure: bool,
    /// 可选手动地区代码，设置后优先于 DNS trace 得到的地区
    /// Optional manual region code; when set it takes precedence over the region from the DNS trace
    pub region: Option<String>,
    /// 可选纯 IP 加密 DNS 解析器端点列表，空列表使用内置默认解析器
    /// Optional list of pure-IP encrypted DNS resolver endpoints; an empty list uses the built-in default resolvers
    pub dns_resolvers: Vec<String>,
    /// 可选 CA 证书 PEM 字节，None 时使用系统信任根
    /// Optional CA certificate PEM bytes; None uses the system trust roots
    pub ca_cert_pem: Option<Vec<u8>>,
}

impl Config {
    /// 返回按优先级排列的服务端地址列表
    /// Return the priority-ordered list of server URLs
    pub fn server_urls(&self) -> Vec<String> {
        if self.servers.is_empty() {
            vec![self.server.clone()]
        } else {
            self.servers.clone()
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("server", &self.server)
            .field("servers", &self.servers)
            .field("agent_id", &self.agent_id)
            .field("token", &"<redacted>")
            .field("interval_seconds", &self.interval_seconds)
            .field("timeout_seconds", &self.timeout_seconds)
            .field("backoff_initial_seconds", &self.backoff_initial_seconds)
            .field("backoff_max_seconds", &self.backoff_max_seconds)
            .field("backoff_multiplier", &self.backoff_multiplier)
            .field("allow_insecure", &self.allow_insecure)
            .field("region", &self.region)
            .field("dns_resolvers", &self.dns_resolvers)
            .field("ca_cert_pem", &self.ca_cert_pem.as_ref().map(Vec::len))
            .finish()
    }
}

/// 配置加载错误，Display 只包含固定类别、文件路径与安全位置，不包含 token 或配置原文
/// Configuration loading error; Display contains only fixed categories, file paths and safe positions, without tokens or raw configuration text
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// 配置文件无法打开或读取
    /// The configuration file cannot be opened or read
    Read {
        /// 配置文件路径
        /// Path of the configuration file
        path: PathBuf,
    },
    /// 配置文件超过读取上限
    /// The configuration file exceeds the read limit
    TooLarge {
        /// 配置文件路径
        /// Path of the configuration file
        path: PathBuf,
        /// 读取上限字节数
        /// Read limit in bytes
        limit: u64,
    },
    /// Unix 下配置文件权限允许组或其他用户访问，启动时拒绝加载
    /// On Unix the configuration file permissions allow group or other user access, so loading is refused at startup
    #[cfg(unix)]
    Permissions {
        /// 配置文件路径
        /// Path of the configuration file
        path: PathBuf,
    },
    /// 配置文件不是合法 UTF-8，或 TOML 语法与字段结构不合法
    /// The configuration file is not valid UTF-8, or its TOML syntax and field structure are invalid
    Syntax {
        /// 配置文件路径
        /// Path of the configuration file
        path: PathBuf,
        /// 出错位置的行号，无法确定时为 None
        /// Line number of the error, or None when it cannot be determined
        line: Option<usize>,
        /// 出错位置的列号，无法确定时为 None
        /// Column number of the error, or None when it cannot be determined
        column: Option<usize>,
    },
    /// 某个字段不符合规则，只携带字段名与固定规则文案
    /// A field violates its rule; carries only the field name and fixed rule text
    Field {
        /// 字段名
        /// Field name
        field: &'static str,
        /// 固定规则说明
        /// Fixed rule description
        rule: &'static str,
    },
    /// ca_cert 指向的文件无法读取
    /// The file referenced by ca_cert cannot be read
    CaCertRead,
    /// ca_cert 指向的文件超过读取上限
    /// The file referenced by ca_cert exceeds the read limit
    CaCertTooLarge {
        /// 读取上限字节数
        /// Read limit in bytes
        limit: u64,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path } => write!(f, "failed to read the config file: {}", path.display()),
            Self::TooLarge { path, limit } => {
                write!(
                    f,
                    "config file exceeds the {limit} byte limit: {}",
                    path.display()
                )
            }
            #[cfg(unix)]
            Self::Permissions { path } => write!(
                f,
                "config file permissions allow group or other access: {}",
                path.display()
            ),
            Self::Syntax { path, line, column } => {
                write!(f, "invalid config syntax or schema")?;
                if let (Some(line), Some(column)) = (line, column) {
                    write!(f, " at line {line}, column {column}")?;
                }
                write!(f, ": {}", path.display())
            }
            Self::Field { field, rule } => write!(f, "invalid config field `{field}`: {rule}"),
            Self::CaCertRead => write!(
                f,
                "failed to read the CA certificate file configured by ca_cert"
            ),
            Self::CaCertTooLarge { limit } => {
                write!(
                    f,
                    "CA certificate file configured by ca_cert exceeds the {limit} byte limit"
                )
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// 配置文本解析阶段的错误，只在 crate 内部流转
/// Error produced while parsing configuration text; kept internal to the crate
#[derive(Debug, Clone, PartialEq, Eq)]
enum ParseFailure {
    /// TOML 语法或字段结构不合法
    /// TOML syntax or field structure is invalid
    Syntax {
        /// 出错位置的行号
        /// Line number of the error
        line: Option<usize>,
        /// 出错位置的列号
        /// Column number of the error
        column: Option<usize>,
    },
    /// 字段不符合校验规则
    /// A field violates its validation rule
    Field {
        /// 字段名
        /// Field name
        field: &'static str,
        /// 固定规则说明
        /// Fixed rule description
        rule: &'static str,
    },
}

impl fmt::Display for ParseFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { line, column } => {
                write!(f, "invalid config syntax or schema")?;
                if let (Some(line), Some(column)) = (line, column) {
                    write!(f, " at line {line}, column {column}")?;
                }
                Ok(())
            }
            Self::Field { field, rule } => write!(f, "invalid config field `{field}`: {rule}"),
        }
    }
}

/// 配置文件在 TOML 层的原始结构，禁止未知字段且不派生 Debug 以免打印 token
/// Raw TOML structure of the configuration file; unknown fields are denied and Debug is not derived so the token is not printed
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    servers: Vec<String>,
    agent_id: String,
    token: String,
    #[serde(default)]
    interval_seconds: Option<u64>,
    #[serde(default = "default_timeout_seconds")]
    timeout_seconds: u64,
    #[serde(default = "default_backoff_initial_seconds")]
    backoff_initial_seconds: u64,
    #[serde(default = "default_backoff_max_seconds")]
    backoff_max_seconds: u64,
    #[serde(default = "default_backoff_multiplier")]
    backoff_multiplier: f64,
    #[serde(default)]
    allow_insecure: bool,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    dns_resolvers: Vec<String>,
    #[serde(default)]
    ca_cert: Option<String>,
}

/// 文本解析与字段校验通过后的中间结构，ca_cert 仍是待读取的路径
/// Intermediate structure after text parsing and field validation; ca_cert is still a path to load
struct ParsedConfig {
    server: String,
    servers: Vec<String>,
    agent_id: String,
    token: String,
    interval_seconds: u64,
    interval_override: bool,
    timeout_seconds: u64,
    backoff_initial_seconds: u64,
    backoff_max_seconds: u64,
    backoff_multiplier: f64,
    allow_insecure: bool,
    region: Option<String>,
    dns_resolvers: Vec<String>,
    ca_cert: Option<String>,
}

/// 读取文件失败的两类固定原因
/// Two fixed reasons for failing to read a file
enum FileReadFailure {
    /// 打开或读取失败
    /// Opening or reading failed
    Read,
    /// 文件大小超过上限
    /// File size exceeds the limit
    TooLarge,
}

/// timeout_seconds 的 serde 默认值函数
/// Serde default function for timeout_seconds
fn default_timeout_seconds() -> u64 {
    DEFAULT_TIMEOUT_SECONDS
}

/// backoff_initial_seconds 的 serde 默认值函数
/// Serde default function for backoff_initial_seconds
fn default_backoff_initial_seconds() -> u64 {
    DEFAULT_BACKOFF_INITIAL_SECONDS
}

/// backoff_max_seconds 的 serde 默认值函数
/// Serde default function for backoff_max_seconds
fn default_backoff_max_seconds() -> u64 {
    DEFAULT_BACKOFF_MAX_SECONDS
}

/// backoff_multiplier 的 serde 默认值函数
/// Serde default function for backoff_multiplier
fn default_backoff_multiplier() -> f64 {
    DEFAULT_BACKOFF_MULTIPLIER
}

/// 在 LANX_CONFIG 环境值与平台默认路径之间选择配置文件路径，非空环境值优先
/// Choose the configuration file path between the LANX_CONFIG environment value and the platform default; a non-empty environment value wins
pub fn resolve_config_path(env_config: Option<&OsStr>, platform_default: &Path) -> PathBuf {
    match env_config {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => platform_default.to_path_buf(),
    }
}

/// 计算 Windows 下的默认配置路径，ProgramData 缺失或为空时退回固定路径
/// Compute the Windows default configuration path, falling back to a fixed path when ProgramData is missing or empty
#[cfg(any(windows, test))]
pub fn windows_config_path(program_data: Option<&OsStr>) -> PathBuf {
    match program_data {
        Some(value) if !value.is_empty() => PathBuf::from(value).join("Lanx").join("agent.toml"),
        _ => PathBuf::from(WINDOWS_FALLBACK_CONFIG_PATH),
    }
}

/// 按当前平台计算默认配置文件路径，Windows 读取 ProgramData，Unix 使用固定路径
/// Compute the default configuration file path for the current platform; Windows reads ProgramData and Unix uses a fixed path
pub fn default_config_path(program_data: Option<&OsStr>) -> PathBuf {
    #[cfg(windows)]
    {
        windows_config_path(program_data)
    }
    #[cfg(not(windows))]
    {
        let _ = program_data;
        PathBuf::from(UNIX_CONFIG_PATH)
    }
}

/// 判断 Unix 权限位是否允许组或其他用户访问
/// Check whether Unix permission bits grant access to group or other users
#[cfg(unix)]
fn mode_is_exposed(mode: u32) -> bool {
    mode & 0o077 != 0
}

/// 读取配置文件元数据并判断其权限是否过宽，元数据不可用时返回 false 且不打印内容
/// Read configuration file metadata and check whether its permissions are too open; returns false without printing content when metadata is unavailable
#[cfg(unix)]
pub fn permissions_are_exposed(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    match std::fs::metadata(path) {
        Ok(metadata) => mode_is_exposed(metadata.permissions().mode()),
        Err(_) => false,
    }
}

/// 加载前检查 Unix 配置文件权限，组或其他用户可访问时返回固定类别
/// Check Unix configuration file permissions before loading, returning a fixed category when group or other users may access the file
#[cfg(unix)]
fn check_config_permissions(path: &Path) -> Result<(), ConfigError> {
    if permissions_are_exposed(path) {
        return Err(ConfigError::Permissions {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// 非 Unix 平台不做权限位检查
/// Non-Unix platforms perform no permission bit check
#[cfg(not(unix))]
fn check_config_permissions(_path: &Path) -> Result<(), ConfigError> {
    Ok(())
}

/// 读取最多 limit 字节的文件内容，超过上限时在读取前或读取后返回 TooLarge
/// Read at most limit bytes; return TooLarge before or after reading when the limit is exceeded
fn read_file_limited(path: &Path, limit: u64) -> Result<Vec<u8>, FileReadFailure> {
    let file = File::open(path).map_err(|_| FileReadFailure::Read)?;
    let metadata = file.metadata().map_err(|_| FileReadFailure::Read)?;
    if metadata.len() > limit {
        return Err(FileReadFailure::TooLarge);
    }
    let initial_capacity = usize::try_from(metadata.len().min(limit)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(initial_capacity);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| FileReadFailure::Read)?;
    if bytes.len() as u64 > limit {
        return Err(FileReadFailure::TooLarge);
    }
    Ok(bytes)
}

/// 从字节偏移计算从 1 开始的行号与列号，偏移不落在字符边界时返回 None
/// Compute one-based line and column numbers from a byte offset; return None when the offset is not on a character boundary
fn line_and_column(text: &str, offset: usize) -> (Option<usize>, Option<usize>) {
    let Some(prefix) = text.get(..offset) else {
        return (None, None);
    };
    let line = prefix
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        .saturating_add(1);
    let column = prefix
        .rsplit('\n')
        .next()
        .map_or(1, |segment| segment.chars().count().saturating_add(1));
    (Some(line), Some(column))
}

/// 解析并校验配置文本，不读取 ca_cert 指向的文件
/// Parse and validate configuration text without reading the file referenced by ca_cert
fn parse_config(text: &str) -> Result<ParsedConfig, ParseFailure> {
    let raw = toml::from_str::<RawConfig>(text).map_err(|error| {
        let (line, column) = match error.span() {
            Some(span) => line_and_column(text, span.start),
            None => (None, None),
        };
        ParseFailure::Syntax { line, column }
    })?;
    validate_raw(raw)
}

/// 判断端点主机是否属于回环范围：localhost、127.0.0.0/8 或 ::1
/// Check whether an endpoint host is in the loopback scope: localhost, 127.0.0.0/8 or ::1
fn host_is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// 校验原始配置的字段规则，失败时只返回字段名与固定规则
/// Validate field rules of the raw configuration, returning only the field name and fixed rule on failure
fn validate_raw(raw: RawConfig) -> Result<ParsedConfig, ParseFailure> {
    let has_servers = !raw.servers.is_empty();
    let servers = if has_servers {
        let mut list = raw.servers;
        if let Some(primary) = raw.server
            && !list.iter().any(|entry| entry == &primary)
        {
            list.insert(0, primary);
        }
        list
    } else if let Some(primary) = raw.server {
        vec![primary]
    } else {
        return Err(ParseFailure::Field {
            field: "server",
            rule: "must be provided when servers is empty",
        });
    };

    if servers.len() > MAX_SERVERS {
        return Err(ParseFailure::Field {
            field: "servers",
            rule: "must contain at most 16 entries",
        });
    }

    let url_field = if has_servers { "servers" } else { "server" };
    for url in &servers {
        let endpoint = match lanx_connect::parse_endpoint(url) {
            Ok(endpoint) => endpoint,
            Err(_) => {
                return Err(ParseFailure::Field {
                    field: url_field,
                    rule: "must be a valid http, https, ws, wss or tcp endpoint URL",
                });
            }
        };
        // 明文方案连接非回环主机时需要显式许可，TLS 方案不做该校验
        // Plaintext schemes to non-loopback hosts need explicit permission, while TLS schemes skip this check
        if !endpoint.is_tls() && !host_is_loopback(endpoint.host()) && !raw.allow_insecure {
            return Err(ParseFailure::Field {
                field: "allow_insecure",
                rule: "must be true to allow plaintext http, ws or tcp connections to a non-loopback host",
            });
        }
    }
    let primary_server = servers.first().cloned().unwrap_or_default();
    if !lanx_proto::is_valid_agent_id(&raw.agent_id) {
        return Err(ParseFailure::Field {
            field: "agent_id",
            rule: "must start with a letter or digit and contain only letters, digits, dot, underscore or hyphen, with at most 128 bytes",
        });
    }
    if !lanx_proto::is_valid_token(&raw.token) {
        return Err(ParseFailure::Field {
            field: "token",
            rule: "must be 32 to 4096 visible ASCII characters",
        });
    }
    let interval_override = raw.interval_seconds.is_some();
    let interval_seconds = raw.interval_seconds.unwrap_or(DEFAULT_INTERVAL_SECONDS);
    if !(MIN_INTERVAL_SECONDS..=MAX_INTERVAL_SECONDS).contains(&interval_seconds) {
        return Err(ParseFailure::Field {
            field: "interval_seconds",
            rule: "must be between 1 and 3600 seconds",
        });
    }
    if !(MIN_TIMEOUT_SECONDS..=MAX_TIMEOUT_SECONDS).contains(&raw.timeout_seconds) {
        return Err(ParseFailure::Field {
            field: "timeout_seconds",
            rule: "must be between 1 and 60 seconds",
        });
    }
    if !(MIN_BACKOFF_SECONDS..=MAX_BACKOFF_INITIAL_SECONDS).contains(&raw.backoff_initial_seconds) {
        return Err(ParseFailure::Field {
            field: "backoff_initial_seconds",
            rule: "must be between 1 and 60 seconds",
        });
    }
    if !(MIN_BACKOFF_SECONDS..=MAX_BACKOFF_MAX_SECONDS).contains(&raw.backoff_max_seconds)
        || raw.backoff_max_seconds < raw.backoff_initial_seconds
    {
        return Err(ParseFailure::Field {
            field: "backoff_max_seconds",
            rule: "must be between backoff_initial_seconds and 3600 seconds",
        });
    }
    if !raw.backoff_multiplier.is_finite()
        || !(MIN_BACKOFF_MULTIPLIER..=MAX_BACKOFF_MULTIPLIER).contains(&raw.backoff_multiplier)
    {
        return Err(ParseFailure::Field {
            field: "backoff_multiplier",
            rule: "must be a finite number between 1.0 and 10.0",
        });
    }
    if raw.ca_cert.as_deref().is_some_and(str::is_empty) {
        return Err(ParseFailure::Field {
            field: "ca_cert",
            rule: "must not be empty when present",
        });
    }
    if let Some(region) = &raw.region
        && !crate::region::is_valid_region_code(region)
    {
        return Err(ParseFailure::Field {
            field: "region",
            rule: "must be 2 to 8 uppercase ASCII letters or digits",
        });
    }
    if raw.dns_resolvers.len() > MAX_DNS_RESOLVERS {
        return Err(ParseFailure::Field {
            field: "dns_resolvers",
            rule: "must contain at most 32 entries",
        });
    }
    if lanx_dns::parse_resolvers(&raw.dns_resolvers).is_err() {
        return Err(ParseFailure::Field {
            field: "dns_resolvers",
            rule: "must be valid pure-IP encrypted DNS endpoints: https://IP[:port]/path, tls://IP[:port] or quic://IP[:port]",
        });
    }
    Ok(ParsedConfig {
        server: primary_server,
        servers,
        agent_id: raw.agent_id,
        token: raw.token,
        interval_seconds,
        interval_override,
        timeout_seconds: raw.timeout_seconds,
        backoff_initial_seconds: raw.backoff_initial_seconds,
        backoff_max_seconds: raw.backoff_max_seconds,
        backoff_multiplier: raw.backoff_multiplier,
        allow_insecure: raw.allow_insecure,
        region: raw.region,
        dns_resolvers: raw.dns_resolvers,
        ca_cert: raw.ca_cert,
    })
}

/// 读取并校验配置文件中指出的 CA 证书，相对路径按进程工作目录解析，失败时只返回固定类别
/// Read and validate the CA certificate referenced by the configuration file; relative paths resolve against the process working directory, and failures return only a fixed category
fn read_ca_cert(path_text: &str) -> Result<Vec<u8>, ConfigError> {
    match read_file_limited(Path::new(path_text), MAX_CA_CERT_BYTES) {
        Ok(bytes) => Ok(bytes),
        Err(FileReadFailure::Read) => Err(ConfigError::CaCertRead),
        Err(FileReadFailure::TooLarge) => Err(ConfigError::CaCertTooLarge {
            limit: MAX_CA_CERT_BYTES,
        }),
    }
}

/// 加载并校验配置文件，ca_cert 存在时一并读入其 PEM 字节
/// Load and validate the configuration file, also reading the PEM bytes of ca_cert when present
pub fn load_config(path: &Path) -> Result<Config, ConfigError> {
    check_config_permissions(path)?;
    let bytes =
        read_file_limited(path, MAX_CONFIG_FILE_BYTES).map_err(|failure| match failure {
            FileReadFailure::Read => ConfigError::Read {
                path: path.to_path_buf(),
            },
            FileReadFailure::TooLarge => ConfigError::TooLarge {
                path: path.to_path_buf(),
                limit: MAX_CONFIG_FILE_BYTES,
            },
        })?;
    let text = std::str::from_utf8(&bytes).map_err(|_| ConfigError::Syntax {
        path: path.to_path_buf(),
        line: None,
        column: None,
    })?;
    let parsed = parse_config(text).map_err(|failure| match failure {
        ParseFailure::Syntax { line, column } => ConfigError::Syntax {
            path: path.to_path_buf(),
            line,
            column,
        },
        ParseFailure::Field { field, rule } => ConfigError::Field { field, rule },
    })?;
    let ca_cert_pem = match parsed.ca_cert.as_deref() {
        Some(ca_cert) => Some(read_ca_cert(ca_cert)?),
        None => None,
    };
    Ok(Config {
        server: parsed.server,
        servers: parsed.servers,
        agent_id: parsed.agent_id,
        token: parsed.token,
        interval_seconds: parsed.interval_seconds,
        interval_override: parsed.interval_override,
        timeout_seconds: parsed.timeout_seconds,
        backoff_initial_seconds: parsed.backoff_initial_seconds,
        backoff_max_seconds: parsed.backoff_max_seconds,
        backoff_multiplier: parsed.backoff_multiplier,
        allow_insecure: parsed.allow_insecure,
        region: parsed.region,
        dns_resolvers: parsed.dns_resolvers,
        ca_cert_pem,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    const EXAMPLE_TOKEN: &str = "example-token-0123456789abcdef0123456789abcdef";
    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

    /// 带自动清理的测试临时文件
    /// Test temporary file with automatic cleanup
    struct TempFile {
        path: PathBuf,
    }

    impl TempFile {
        fn new(extension: &str, content: &[u8]) -> Self {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let name = format!("lanx-agent-test-{}-{id}.{extension}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, content).expect("write temporary test file");
            // Unix 下配置文件权限必须为仅属主可访问，测试临时文件统一收紧到 0600
            // On Unix the configuration file must be accessible only by its owner, so test temporary files are tightened to 0600
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                    .expect("set private permissions on temporary test file");
            }
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn example_config_with(extra: &str) -> String {
        format!(
            "server = \"http://127.0.0.1:8080\"\nagent_id = \"example-agent-01\"\ntoken = \"{EXAMPLE_TOKEN}\"\n{extra}"
        )
    }

    fn config_with_token(token: &str) -> String {
        format!(
            "server = \"http://127.0.0.1:8080\"\nagent_id = \"example-agent-01\"\ntoken = {}\n",
            toml_basic_string(token)
        )
    }

    fn config_with_server(server: &str, extra: &str) -> String {
        format!(
            "server = {}\nagent_id = \"example-agent-01\"\ntoken = \"{EXAMPLE_TOKEN}\"\n{extra}",
            toml_basic_string(server)
        )
    }

    fn toml_basic_string(value: &str) -> String {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('"');
        for ch in value.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                other if other.is_control() => {
                    out.push_str(&format!("\\u{:04x}", u32::from(other)));
                }
                other => out.push(other),
            }
        }
        out.push('"');
        out
    }

    fn parse_failure(result: Result<ParsedConfig, ParseFailure>) -> ParseFailure {
        match result {
            Ok(_) => panic!("config was accepted unexpectedly"),
            Err(failure) => failure,
        }
    }

    fn assert_field_error(failure: &ParseFailure, expected_field: &str) {
        match failure {
            ParseFailure::Field { field, .. } => assert_eq!(*field, expected_field),
            ParseFailure::Syntax { .. } => {
                panic!("expected a field error for {expected_field}, got {failure}")
            }
        }
    }

    #[test]
    fn parse_config_uses_defaults() {
        let parsed = match parse_config(&example_config_with("")) {
            Ok(parsed) => parsed,
            Err(failure) => panic!("config was rejected: {failure}"),
        };
        assert_eq!(parsed.server, "http://127.0.0.1:8080");
        assert_eq!(parsed.agent_id, "example-agent-01");
        assert_eq!(parsed.token, EXAMPLE_TOKEN);
        assert_eq!(parsed.interval_seconds, DEFAULT_INTERVAL_SECONDS);
        assert_eq!(parsed.timeout_seconds, DEFAULT_TIMEOUT_SECONDS);
        assert_eq!(
            parsed.backoff_initial_seconds,
            DEFAULT_BACKOFF_INITIAL_SECONDS
        );
        assert_eq!(parsed.backoff_max_seconds, DEFAULT_BACKOFF_MAX_SECONDS);
        assert_eq!(parsed.backoff_multiplier, DEFAULT_BACKOFF_MULTIPLIER);
        assert!(!parsed.allow_insecure);
        assert!(parsed.region.is_none());
        assert!(parsed.dns_resolvers.is_empty());
        assert!(parsed.ca_cert.is_none());
    }

    #[test]
    fn parse_config_reads_explicit_values() {
        let text = example_config_with(
            "interval_seconds = 1\ntimeout_seconds = 60\nca_cert = \"/example/ca.pem\"\n",
        );
        let parsed = match parse_config(&text) {
            Ok(parsed) => parsed,
            Err(failure) => panic!("config was rejected: {failure}"),
        };
        assert_eq!(parsed.interval_seconds, MIN_INTERVAL_SECONDS);
        assert_eq!(parsed.timeout_seconds, MAX_TIMEOUT_SECONDS);
        assert_eq!(parsed.ca_cert.as_deref(), Some("/example/ca.pem"));

        let text = example_config_with(
            "interval_seconds = 3600\ntimeout_seconds = 1\nallow_insecure = true\n",
        );
        let parsed = match parse_config(&text) {
            Ok(parsed) => parsed,
            Err(failure) => panic!("config was rejected: {failure}"),
        };
        assert_eq!(parsed.interval_seconds, MAX_INTERVAL_SECONDS);
        assert_eq!(parsed.timeout_seconds, MIN_TIMEOUT_SECONDS);
        assert!(parsed.allow_insecure);
        assert!(parsed.ca_cert.is_none());
    }

    #[test]
    fn parse_config_reads_region_and_dns_resolvers() {
        let text = example_config_with(
            "region = \"US\"\ndns_resolvers = [\"https://192.0.2.53/dns-query\", \"tls://192.0.2.53\", \"quic://[2001:db8::53]:853\"]\n",
        );
        let parsed = match parse_config(&text) {
            Ok(parsed) => parsed,
            Err(failure) => panic!("config was rejected: {failure}"),
        };
        assert_eq!(parsed.region.as_deref(), Some("US"));
        assert_eq!(parsed.dns_resolvers.len(), 3);
        assert_eq!(parsed.dns_resolvers[0], "https://192.0.2.53/dns-query");
    }

    #[test]
    fn parse_config_rejects_invalid_region_without_echoing_value() {
        let examples = ["zz", "Q_", "ABCDEFGHI", "", "Q1-2", "地区"];
        for region in examples {
            let text = example_config_with(&format!("region = {}\n", toml_basic_string(region)));
            let failure = parse_failure(parse_config(&text));
            assert_field_error(&failure, "region");
            let rendered = failure.to_string();
            assert!(rendered.contains("region"));
            assert!(!rendered.contains(EXAMPLE_TOKEN));
            if !region.is_empty() {
                assert!(!rendered.contains(region));
            }
        }
    }

    #[test]
    fn parse_config_rejects_non_loopback_dns_resolver_without_echoing_value() {
        let examples = [
            "https://dns.example.com/dns-query",
            "tls://dns.example.com",
            "quic://dns.example.com:853",
            "http://192.0.2.53/dns-query",
            "192.0.2.53",
        ];
        for resolver in examples {
            let text = example_config_with(&format!(
                "dns_resolvers = [{}]\n",
                toml_basic_string(resolver)
            ));
            let failure = parse_failure(parse_config(&text));
            assert_field_error(&failure, "dns_resolvers");
            let rendered = failure.to_string();
            assert!(rendered.contains("dns_resolvers"));
            assert!(!rendered.contains("dns.example.com"));
            assert!(!rendered.contains("192.0.2.53"));
            assert!(!rendered.contains(EXAMPLE_TOKEN));
        }
    }

    #[test]
    fn parse_config_bounds_dns_resolver_count() {
        let entry = "\"https://192.0.2.53/dns-query\"";
        let allowed = format!(
            "dns_resolvers = [{}]\n",
            (0..MAX_DNS_RESOLVERS)
                .map(|_| entry)
                .collect::<Vec<_>>()
                .join(", ")
        );
        let parsed = match parse_config(&example_config_with(&allowed)) {
            Ok(parsed) => parsed,
            Err(failure) => panic!("config at resolver limit was rejected: {failure}"),
        };
        assert_eq!(parsed.dns_resolvers.len(), MAX_DNS_RESOLVERS);

        let excessive = format!(
            "dns_resolvers = [{}]\n",
            (0..=MAX_DNS_RESOLVERS)
                .map(|_| entry)
                .collect::<Vec<_>>()
                .join(", ")
        );
        let failure = parse_failure(parse_config(&example_config_with(&excessive)));
        assert_field_error(&failure, "dns_resolvers");
        let rendered = failure.to_string();
        assert!(rendered.contains("dns_resolvers"));
        assert!(!rendered.contains("192.0.2.53"));
        assert!(!rendered.contains(EXAMPLE_TOKEN));
    }

    #[test]
    fn parse_config_rejects_invalid_agent_id() {
        let examples = [
            "-example".to_owned(),
            "example agent".to_owned(),
            String::new(),
            "a".repeat(lanx_proto::MAX_AGENT_ID_LEN + 1),
            "example/agent".to_owned(),
        ];
        for agent_id in examples {
            let text = format!(
                "server = \"http://127.0.0.1:8080\"\nagent_id = {}\ntoken = \"{EXAMPLE_TOKEN}\"\n",
                toml_basic_string(&agent_id)
            );
            let failure = parse_failure(parse_config(&text));
            assert_field_error(&failure, "agent_id");
            assert!(!failure.to_string().contains(&agent_id) || agent_id.is_empty());
        }
    }

    #[test]
    fn parse_config_rejects_token_rules_without_echoing_values() {
        let too_short = "example-short-token".to_owned();
        let too_long = format!("example-token-{}", "x".repeat(4100));
        let with_space = format!("{} with-space", "x".repeat(32));
        let non_ascii = format!("{}{}", "x".repeat(32), "é");
        let with_bell = "\u{7}example-token-0123456789abcdef".to_owned();
        let with_delete = format!("{}\u{7f}", "x".repeat(32));
        for token in [
            too_short,
            too_long,
            with_space,
            non_ascii,
            with_bell,
            with_delete,
        ] {
            let failure = parse_failure(parse_config(&config_with_token(&token)));
            assert_field_error(&failure, "token");
            let rendered = failure.to_string();
            assert!(rendered.contains("token"));
            assert!(!rendered.contains("example-"));
            assert!(!rendered.contains("with-space"));
            assert!(!rendered.contains("xxxx"));
        }
    }

    #[test]
    fn parse_config_accepts_token_length_boundaries() {
        for length in [lanx_proto::MIN_TOKEN_LEN, lanx_proto::MAX_TOKEN_LEN] {
            let token = "e".repeat(length);
            let parsed = match parse_config(&config_with_token(&token)) {
                Ok(parsed) => parsed,
                Err(failure) => panic!("token of length {length} was rejected: {failure}"),
            };
            assert_eq!(parsed.token.len(), length);
        }
    }

    #[test]
    fn parse_config_rejects_out_of_range_numbers() {
        let examples = [
            ("interval_seconds = 0\n", "interval_seconds"),
            ("interval_seconds = 3601\n", "interval_seconds"),
            ("timeout_seconds = 0\n", "timeout_seconds"),
            ("timeout_seconds = 61\n", "timeout_seconds"),
            ("backoff_initial_seconds = 0\n", "backoff_initial_seconds"),
            ("backoff_initial_seconds = 61\n", "backoff_initial_seconds"),
            ("backoff_max_seconds = 0\n", "backoff_max_seconds"),
            ("backoff_max_seconds = 3601\n", "backoff_max_seconds"),
            (
                "backoff_initial_seconds = 10\nbackoff_max_seconds = 5\n",
                "backoff_max_seconds",
            ),
            ("backoff_multiplier = 0.9\n", "backoff_multiplier"),
            ("backoff_multiplier = 10.1\n", "backoff_multiplier"),
            ("backoff_multiplier = nan\n", "backoff_multiplier"),
        ];
        for (extra, expected_field) in examples {
            let failure = parse_failure(parse_config(&example_config_with(extra)));
            assert_field_error(&failure, expected_field);
            assert!(!failure.to_string().contains(EXAMPLE_TOKEN));
        }
    }

    #[test]
    fn parse_config_rejects_unknown_field_without_echoing_values() {
        let value = format!("example-value-{}", "z".repeat(48));
        let extra = format!("unexpected_field = \"{value}\"\n");
        let failure = parse_failure(parse_config(&example_config_with(&extra)));
        assert!(matches!(failure, ParseFailure::Syntax { .. }));
        let rendered = failure.to_string();
        assert!(!rendered.contains("unexpected_field"));
        assert!(!rendered.contains(&value));
        assert!(!rendered.contains(EXAMPLE_TOKEN));
    }

    #[test]
    fn parse_config_rejects_missing_required_fields() {
        let missing_server =
            format!("agent_id = \"example-agent-01\"\ntoken = \"{EXAMPLE_TOKEN}\"\n");
        let failure = parse_failure(parse_config(&missing_server));
        assert_eq!(
            failure,
            ParseFailure::Field {
                field: "server",
                rule: "must be provided when servers is empty",
            }
        );
        assert!(!failure.to_string().contains(EXAMPLE_TOKEN));

        let examples = [
            format!("server = \"http://127.0.0.1:8080\"\ntoken = \"{EXAMPLE_TOKEN}\"\n"),
            "server = \"http://127.0.0.1:8080\"\nagent_id = \"example-agent-01\"\n".to_owned(),
            String::new(),
        ];
        for text in examples {
            let failure = parse_failure(parse_config(&text));
            assert!(matches!(failure, ParseFailure::Syntax { .. }));
            assert!(!failure.to_string().contains(EXAMPLE_TOKEN));
        }
    }

    #[test]
    fn parse_config_rejects_invalid_server() {
        let servers = [
            "",
            "ftp://example.com",
            "http://user:pass@example.com",
            "http://example.com/?example=1",
            "tcp://example.com",
            "http://example.com:0",
        ];
        for server in servers {
            let text = format!(
                "server = {}\nagent_id = \"example-agent-01\"\ntoken = \"{EXAMPLE_TOKEN}\"\n",
                toml_basic_string(server)
            );
            let failure = parse_failure(parse_config(&text));
            assert_field_error(&failure, "server");
            assert!(!failure.to_string().contains("example.com"));
        }
    }

    #[test]
    fn parse_config_allows_loopback_plaintext_by_default() {
        let servers = [
            "http://127.0.0.1:8080",
            "http://127.10.20.30:8080",
            "http://[::1]:8080",
            "ws://localhost:8080/ws",
            "ws://LOCALHOST:8080/",
            "tcp://localhost:9000",
        ];
        for server in servers {
            let parsed = match parse_config(&config_with_server(server, "")) {
                Ok(parsed) => parsed,
                Err(failure) => panic!("loopback server {server} was rejected: {failure}"),
            };
            assert!(!parsed.allow_insecure);
        }
    }

    #[test]
    fn parse_config_rejects_non_loopback_plaintext_by_default() {
        let servers = [
            "http://example.com",
            "http://example.com:8080",
            "ws://example.com/ws",
            "tcp://example.com:9000",
            "http://192.0.2.10:8080",
            "ws://[2001:db8::1]:8080/",
        ];
        for server in servers {
            let failure = parse_failure(parse_config(&config_with_server(server, "")));
            assert_field_error(&failure, "allow_insecure");
            let rendered = failure.to_string();
            assert!(rendered.contains("allow_insecure"));
            assert!(!rendered.contains("example.com"));
            assert!(!rendered.contains(EXAMPLE_TOKEN));
        }
    }

    #[test]
    fn parse_config_allows_non_loopback_plaintext_with_allow_insecure() {
        let servers = [
            "http://example.com",
            "ws://example.com/ws",
            "tcp://example.com:9000",
        ];
        for server in servers {
            let parsed = match parse_config(&config_with_server(server, "allow_insecure = true\n"))
            {
                Ok(parsed) => parsed,
                Err(failure) => {
                    panic!("server {server} was rejected with allow_insecure: {failure}")
                }
            };
            assert!(parsed.allow_insecure);
        }
    }

    #[test]
    fn parse_config_allows_non_loopback_tls_by_default() {
        let servers = [
            "https://example.com",
            "https://example.com:8443/report",
            "wss://example.com/ws",
            "https://[2001:db8::1]:8443/report",
        ];
        for server in servers {
            let parsed = match parse_config(&config_with_server(server, "")) {
                Ok(parsed) => parsed,
                Err(failure) => panic!("TLS server {server} was rejected: {failure}"),
            };
            assert!(!parsed.allow_insecure);
        }
    }

    #[test]
    fn parse_config_rejects_non_boolean_allow_insecure_without_echoing_value() {
        let failure = parse_failure(parse_config(&config_with_server(
            "http://127.0.0.1:8080",
            "allow_insecure = \"example\"\n",
        )));
        assert!(matches!(failure, ParseFailure::Syntax { .. }));
        assert!(!failure.to_string().contains("example"));
    }

    #[test]
    fn parse_config_rejects_empty_ca_cert() {
        let failure = parse_failure(parse_config(&example_config_with("ca_cert = \"\"\n")));
        assert_field_error(&failure, "ca_cert");
    }

    #[test]
    fn parse_syntax_error_display_hides_source_line() {
        let malformed = format!(
            "server = \"http://127.0.0.1:8080\"\nagent_id = \"example-agent-01\"\ntoken = \"{EXAMPLE_TOKEN}\\q\"\n"
        );
        let failure = parse_failure(parse_config(&malformed));
        assert!(matches!(failure, ParseFailure::Syntax { .. }));
        let rendered = failure.to_string();
        assert!(!rendered.contains("example-token"));
        assert!(!rendered.contains("\\q"));

        let wrong_type = example_config_with("interval_seconds = \"example\"\n");
        let failure = parse_failure(parse_config(&wrong_type));
        match &failure {
            ParseFailure::Syntax {
                line: Some(line),
                column: Some(column),
            } => {
                assert_eq!(*line, 4);
                assert!(*column >= 1);
            }
            other => panic!("expected a positioned syntax error, got {other}"),
        }
        let rendered = failure.to_string();
        assert!(!rendered.contains("interval_seconds"));
        assert!(!rendered.contains("example"));
        assert!(!rendered.contains(EXAMPLE_TOKEN));
    }

    #[test]
    fn load_config_accepts_valid_file() {
        let file = TempFile::new("toml", example_config_with("").as_bytes());
        let config = match load_config(file.path()) {
            Ok(config) => config,
            Err(error) => panic!("config was rejected: {error}"),
        };
        assert_eq!(config.agent_id, "example-agent-01");
        assert_eq!(config.token, EXAMPLE_TOKEN);
        assert_eq!(config.interval_seconds, DEFAULT_INTERVAL_SECONDS);
        assert_eq!(config.timeout_seconds, DEFAULT_TIMEOUT_SECONDS);
        assert!(config.ca_cert_pem.is_none());
    }

    #[test]
    fn load_config_reads_ca_cert_bytes() {
        let ca = TempFile::new("pem", b"example-ca-certificate");
        let text = example_config_with(&format!("ca_cert = '{}'\n", ca.path().display()));
        let file = TempFile::new("toml", text.as_bytes());
        let config = match load_config(file.path()) {
            Ok(config) => config,
            Err(error) => panic!("config was rejected: {error}"),
        };
        assert_eq!(
            config.ca_cert_pem.as_deref(),
            Some(b"example-ca-certificate".as_slice())
        );
    }

    #[test]
    fn load_config_reports_missing_and_oversized_ca_cert() {
        let missing_path = std::env::temp_dir().join(format!(
            "lanx-agent-missing-ca-{}-{}.pem",
            std::process::id(),
            NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let text = example_config_with(&format!("ca_cert = '{}'\n", missing_path.display()));
        let file = TempFile::new("toml", text.as_bytes());
        let error = match load_config(file.path()) {
            Ok(_) => panic!("missing CA certificate was accepted"),
            Err(error) => error,
        };
        assert_eq!(error, ConfigError::CaCertRead);
        let rendered = error.to_string();
        assert!(!rendered.contains("lanx-agent-missing-ca"));
        assert!(!rendered.contains(EXAMPLE_TOKEN));

        let large_size = usize::try_from(MAX_CA_CERT_BYTES + 1).expect("CA size fits in usize");
        let large = TempFile::new("pem", &vec![b'x'; large_size]);
        let text = example_config_with(&format!("ca_cert = '{}'\n", large.path().display()));
        let file = TempFile::new("toml", text.as_bytes());
        let error = match load_config(file.path()) {
            Ok(_) => panic!("oversized CA certificate was accepted"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            ConfigError::CaCertTooLarge {
                limit: MAX_CA_CERT_BYTES
            }
        );
        let rendered = error.to_string();
        assert!(!rendered.contains("lanx-agent-test"));
        assert!(!rendered.contains("xxxx"));
    }

    #[test]
    fn load_config_reports_missing_and_oversized_config_file() {
        let missing_path = std::env::temp_dir().join(format!(
            "lanx-agent-missing-config-{}-{}.toml",
            std::process::id(),
            NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let error = match load_config(&missing_path) {
            Ok(_) => panic!("missing config file was accepted"),
            Err(error) => error,
        };
        assert!(matches!(error, ConfigError::Read { .. }));
        assert!(!error.to_string().contains(EXAMPLE_TOKEN));

        let large_size =
            usize::try_from(MAX_CONFIG_FILE_BYTES + 1).expect("config size fits in usize");
        let large = TempFile::new("toml", &vec![b'#'; large_size]);
        let error = match load_config(large.path()) {
            Ok(_) => panic!("oversized config file was accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            ConfigError::TooLarge {
                limit: MAX_CONFIG_FILE_BYTES,
                ..
            }
        ));
        let rendered = error.to_string();
        assert!(rendered.contains(&MAX_CONFIG_FILE_BYTES.to_string()));
        assert!(!rendered.contains("####"));
        assert!(!rendered.contains(EXAMPLE_TOKEN));
    }

    #[test]
    fn load_config_rejects_non_utf8_config() {
        let file = TempFile::new("toml", &[0xff, 0xfe, 0x00]);
        let error = match load_config(file.path()) {
            Ok(_) => panic!("non UTF-8 config was accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            ConfigError::Syntax {
                line: None,
                column: None,
                ..
            }
        ));
        assert!(!error.to_string().contains(EXAMPLE_TOKEN));
    }

    #[test]
    fn load_config_validation_error_does_not_contain_token() {
        let short_token = "example-short-token";
        let text = config_with_token(short_token);
        let file = TempFile::new("toml", text.as_bytes());
        let error = match load_config(file.path()) {
            Ok(_) => panic!("short token was accepted"),
            Err(error) => error,
        };
        assert!(matches!(error, ConfigError::Field { field: "token", .. }));
        let rendered = error.to_string();
        assert!(rendered.contains("token"));
        assert!(!rendered.contains(short_token));
    }

    #[test]
    fn load_config_rejects_non_loopback_plaintext_without_leaking_values() {
        let file = TempFile::new(
            "toml",
            config_with_server("http://example.com", "").as_bytes(),
        );
        let error = match load_config(file.path()) {
            Ok(_) => panic!("non-loopback plaintext config was accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            ConfigError::Field {
                field: "allow_insecure",
                ..
            }
        ));
        let rendered = error.to_string();
        assert!(!rendered.contains("example.com"));
        assert!(!rendered.contains(EXAMPLE_TOKEN));
    }

    #[test]
    fn config_debug_redacts_token() {
        let config = Config {
            server: "http://127.0.0.1:8080".to_owned(),
            servers: vec!["http://127.0.0.1:8080".to_owned()],
            agent_id: "example-agent-01".to_owned(),
            token: EXAMPLE_TOKEN.to_owned(),
            interval_seconds: 5,
            interval_override: false,
            timeout_seconds: 5,
            backoff_initial_seconds: DEFAULT_BACKOFF_INITIAL_SECONDS,
            backoff_max_seconds: DEFAULT_BACKOFF_MAX_SECONDS,
            backoff_multiplier: DEFAULT_BACKOFF_MULTIPLIER,
            allow_insecure: false,
            region: None,
            dns_resolvers: Vec::new(),
            ca_cert_pem: Some(vec![b'x'; 16]),
        };
        let rendered = format!("{config:?}");
        assert!(rendered.contains("<redacted>"));
        assert!(rendered.contains("example-agent-01"));
        assert!(rendered.contains("16"));
        assert!(!rendered.contains("example-token"));
        assert!(!rendered.contains("xxxx"));
    }

    #[test]
    fn resolve_config_path_prefers_non_empty_env_value() {
        let default_path = PathBuf::from("example/default/agent.toml");
        assert_eq!(
            resolve_config_path(Some(OsStr::new("example/custom/agent.toml")), &default_path),
            PathBuf::from("example/custom/agent.toml")
        );
        assert_eq!(resolve_config_path(None, &default_path), default_path);
        assert_eq!(
            resolve_config_path(Some(OsStr::new("")), &default_path),
            default_path
        );
    }

    #[test]
    fn default_config_path_follows_platform_rules() {
        let program_data = OsStr::new("example/program-data");
        let expected_windows = PathBuf::from("example/program-data")
            .join("Lanx")
            .join("agent.toml");
        assert_eq!(windows_config_path(Some(program_data)), expected_windows);
        assert_eq!(
            windows_config_path(None),
            PathBuf::from(WINDOWS_FALLBACK_CONFIG_PATH)
        );
        assert_eq!(
            windows_config_path(Some(OsStr::new(""))),
            PathBuf::from(WINDOWS_FALLBACK_CONFIG_PATH)
        );
        #[cfg(windows)]
        {
            assert_eq!(
                default_config_path(None),
                PathBuf::from(WINDOWS_FALLBACK_CONFIG_PATH)
            );
            assert_eq!(default_config_path(Some(program_data)), expected_windows);
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                default_config_path(Some(program_data)),
                PathBuf::from(UNIX_CONFIG_PATH)
            );
            assert_eq!(default_config_path(None), PathBuf::from(UNIX_CONFIG_PATH));
        }
    }

    #[cfg(unix)]
    #[test]
    fn permissions_check_flags_group_and_other_bits() {
        use std::os::unix::fs::PermissionsExt;

        assert!(!mode_is_exposed(0o600));
        assert!(!mode_is_exposed(0o700));
        assert!(mode_is_exposed(0o640));
        assert!(mode_is_exposed(0o604));

        let file = TempFile::new("toml", b"example");
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o644))
            .expect("set wide permissions");
        assert!(permissions_are_exposed(file.path()));
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o600))
            .expect("set private permissions");
        assert!(!permissions_are_exposed(file.path()));
    }

    #[cfg(unix)]
    #[test]
    fn unix_config_permissions_must_be_private_for_loading() {
        use std::os::unix::fs::PermissionsExt;

        let file = TempFile::new("toml", example_config_with("").as_bytes());
        assert!(load_config(file.path()).is_ok());

        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o640))
            .expect("set group-readable permissions");
        let error = match load_config(file.path()) {
            Ok(_) => panic!("config with group access was accepted"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            ConfigError::Permissions {
                path: file.path().to_path_buf()
            }
        );
        let rendered = error.to_string();
        assert!(rendered.contains(&file.path().display().to_string()));
        assert!(!rendered.contains(EXAMPLE_TOKEN));
        assert!(!rendered.contains("agent_id"));
        assert!(!rendered.contains("ca_cert"));
    }

    #[test]
    fn parse_config_supports_servers_priority_list_and_backward_compat() {
        let toml = format!(
            "servers = [\"https://primary.example.com\", \"wss://backup.example.com\"]\nagent_id = \"example-agent\"\ntoken = \"{EXAMPLE_TOKEN}\"\n"
        );
        let parsed = parse_config(&toml).expect("servers list should parse");
        assert_eq!(parsed.server, "https://primary.example.com");
        assert_eq!(
            parsed.servers,
            vec![
                "https://primary.example.com".to_owned(),
                "wss://backup.example.com".to_owned(),
            ]
        );

        let both_toml = format!(
            "server = \"https://lead.example.com\"\nservers = [\"https://backup.example.com\"]\nagent_id = \"example-agent\"\ntoken = \"{EXAMPLE_TOKEN}\"\n"
        );
        let both = parse_config(&both_toml).expect("server + servers should prepend server");
        assert_eq!(both.server, "https://lead.example.com");
        assert_eq!(
            both.servers,
            vec![
                "https://lead.example.com".to_owned(),
                "https://backup.example.com".to_owned(),
            ]
        );
    }

    #[test]
    fn parse_config_validates_servers_rules_and_bounds() {
        let missing_toml = format!("agent_id = \"example-agent\"\ntoken = \"{EXAMPLE_TOKEN}\"\n");
        assert_eq!(
            parse_config(&missing_toml).err(),
            Some(ParseFailure::Field {
                field: "server",
                rule: "must be provided when servers is empty",
            })
        );

        let invalid_entry = format!(
            "servers = [\"https://ok.example.com\", \"ftp://bad.example.com\"]\nagent_id = \"example-agent\"\ntoken = \"{EXAMPLE_TOKEN}\"\n"
        );
        assert_eq!(
            parse_config(&invalid_entry).err(),
            Some(ParseFailure::Field {
                field: "servers",
                rule: "must be a valid http, https, ws, wss or tcp endpoint URL",
            })
        );

        let insecure_entry = format!(
            "servers = [\"https://ok.example.com\", \"http://plain.example.com\"]\nagent_id = \"example-agent\"\ntoken = \"{EXAMPLE_TOKEN}\"\n"
        );
        assert_eq!(
            parse_config(&insecure_entry).err(),
            Some(ParseFailure::Field {
                field: "allow_insecure",
                rule: "must be true to allow plaintext http, ws or tcp connections to a non-loopback host",
            })
        );

        let too_many = (0..=MAX_SERVERS)
            .map(|i| format!("\"https://s{i}.example.com\""))
            .collect::<Vec<_>>()
            .join(", ");
        let too_many_toml = format!(
            "servers = [{too_many}]\nagent_id = \"example-agent\"\ntoken = \"{EXAMPLE_TOKEN}\"\n"
        );
        assert_eq!(
            parse_config(&too_many_toml).err(),
            Some(ParseFailure::Field {
                field: "servers",
                rule: "must contain at most 16 entries",
            })
        );
    }
}
