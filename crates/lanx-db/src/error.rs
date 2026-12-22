//! 数据库层错误类型
//! Database layer error type

use std::fmt;

/// 数据库层统一错误
/// Unified error type for the database layer
#[derive(Debug)]
pub enum DbError {
    /// DSN 缺失或格式不正确
    /// The DSN is missing or malformed
    InvalidDsn {
        /// 简短原因，不包含 DSN 原文
        /// Short reason that does not include the raw DSN
        reason: &'static str,
    },
    /// 无法识别的数据库 scheme
    /// Unrecognized database scheme
    UnsupportedScheme {
        /// 规范化后的 scheme 名称
        /// Normalized scheme name
        scheme: String,
    },
    /// scheme 已知，但对应驱动未在当前构建中启用
    /// The scheme is known but its driver is not enabled in this build
    DriverUnavailable {
        /// 规范化后的 scheme 名称
        /// Normalized scheme name
        scheme: String,
    },
    /// 上报未通过 lanx_proto 的字段校验
    /// The report failed lanx_proto field validation
    InvalidReport(lanx_proto::ValidationError),
    /// 序列化后的上报超过大小上限
    /// The serialized report exceeds the size limit
    ReportTooLarge {
        /// 实际序列化字节数
        /// Actual serialized byte count
        size: usize,
        /// 允许的最大字节数
        /// Allowed maximum byte count
        limit: usize,
    },
    /// 时间戳超出数据库 INTEGER 的表示范围
    /// A timestamp does not fit the database INTEGER range
    TimestampOutOfRange {
        /// 越界字段名
        /// Name of the offending field
        field: &'static str,
    },
    /// JSON 编解码失败
    /// JSON encoding or decoding failed
    Json(serde_json::Error),
    /// 数据库中的内容无法解析
    /// Stored content could not be parsed
    CorruptData {
        /// 出错位置，例如表名与列名
        /// Where the problem was detected, such as a table and column name
        context: &'static str,
    },
    /// 数据库 schema 版本高于当前程序支持的版本
    /// The database schema version is newer than this build supports
    SchemaTooNew {
        /// 数据库中记录的版本
        /// Version recorded in the database
        found: i64,
        /// 当前程序支持的版本
        /// Version supported by this build
        supported: i64,
    },
    /// 互斥锁已中毒
    /// The mutex lock is poisoned
    LockPoisoned,
    /// SQLite 驱动返回的错误
    /// Error returned by the SQLite driver
    #[cfg(feature = "sqlite")]
    Sqlite(rusqlite::Error),
    /// MySQL 驱动返回的错误
    /// Error returned by the MySQL driver
    #[cfg(feature = "mysql")]
    Mysql(mysql::Error),
}

/// 数据库层结果别名
/// Result alias for the database layer
pub type Result<T> = std::result::Result<T, DbError>;

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDsn { reason } => write!(f, "invalid database DSN: {reason}"),
            Self::UnsupportedScheme { scheme } => {
                write!(f, "unsupported database scheme `{scheme}`")
            }
            Self::DriverUnavailable { scheme } => {
                write!(
                    f,
                    "database driver for scheme `{scheme}` is not enabled in this build"
                )
            }
            Self::InvalidReport(error) => write!(f, "invalid agent report: {error}"),
            Self::ReportTooLarge { size, limit } => write!(
                f,
                "serialized agent report is too large: {size} bytes exceeds the {limit} byte limit"
            ),
            Self::TimestampOutOfRange { field } => {
                write!(
                    f,
                    "timestamp field `{field}` exceeds the signed 64-bit range"
                )
            }
            Self::Json(error) => write!(f, "failed to encode or decode JSON: {error}"),
            Self::CorruptData { context } => write!(f, "stored data is corrupt: {context}"),
            Self::SchemaTooNew { found, supported } => write!(
                f,
                "database schema version {found} is newer than the supported version {supported}"
            ),
            Self::LockPoisoned => write!(f, "database lock is poisoned"),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(error) => write!(f, "sqlite error: {error}"),
            #[cfg(feature = "mysql")]
            Self::Mysql(error) => write!(f, "mysql error: {error}"),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidReport(error) => Some(error),
            Self::Json(error) => Some(error),
            #[cfg(feature = "sqlite")]
            Self::Sqlite(error) => Some(error),
            #[cfg(feature = "mysql")]
            Self::Mysql(error) => Some(error),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for DbError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

#[cfg(feature = "sqlite")]
impl From<rusqlite::Error> for DbError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

#[cfg(feature = "mysql")]
impl From<mysql::Error> for DbError {
    fn from(error: mysql::Error) -> Self {
        Self::Mysql(error)
    }
}
