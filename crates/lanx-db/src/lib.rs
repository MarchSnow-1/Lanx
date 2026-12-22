//! Lanx 的数据库驱动抽象、注册表与 SQLite 驱动
//! DSN 形式为 `<scheme>://<location>`，默认特性 `sqlite` 启用时内置 SQLite 驱动
//! 打开数据库时会执行迁移，因此 `Store::migrate` 在 `open` 之后可以重复调用
//!
//! Database driver abstraction, registry and SQLite driver for Lanx
//! DSNs use the form `<scheme>://<location>`; the builtin SQLite driver is available when the default `sqlite` feature is enabled
//! Opening a database runs migrations, so `Store::migrate` may be called repeatedly after `open`

#![forbid(unsafe_code)]

mod dsn;
mod error;
#[cfg(feature = "mysql")]
mod mysql;
mod registry;
#[cfg(feature = "sqlite")]
mod sqlite;
mod store;

pub use error::{DbError, Result};
#[cfg(feature = "mysql")]
pub use mysql::MysqlDriver;
pub use registry::Registry;
#[cfg(feature = "sqlite")]
pub use sqlite::SqliteDriver;
pub use store::{
    AgentCredentialMeta, AgentMetadata, AgentMetadataInput, AgentSummary, AlertRule, AlertState,
    DdnsProfile, Driver, NotificationChannel, NotificationGroup, OnlineDay, OnlineHistoryData,
    OnlinePeriod, ServiceResultBucket, ServiceResultRow, ServiceTarget, Store, TrafficDay,
};

/// 单份上报 JSON 序列化后允许的最大字节数，即 4 MiB
/// Maximum JSON-serialized size of one report, 4 MiB
pub const MAX_REPORT_JSON_BYTES: usize = 4 * 1024 * 1024;

/// `report_history` 允许的最大条数，更大的 limit 按该值处理
/// Maximum number of entries returned by `report_history`; larger limits are capped to this value
pub const MAX_HISTORY_LIMIT: usize = 1000;

/// 使用内置驱动注册表打开 DSN 指向的存储
/// Open the storage pointed to by a DSN using the builtin driver registry
pub fn open(dsn: &str) -> Result<std::sync::Arc<dyn Store>> {
    Registry::with_builtin().open(dsn)
}
