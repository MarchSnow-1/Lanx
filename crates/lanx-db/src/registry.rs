//! 驱动注册表
//! Driver registry

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::dsn::parse_dsn;
use crate::error::{DbError, Result};
use crate::store::{Driver, Store};

/// 内置驱动使用的 scheme 名称，特性关闭时仍保留以便错误信息说明驱动未启用
/// Scheme names used by builtin drivers; kept when a feature is off so errors can say the driver is not enabled
const BUILTIN_SCHEMES: &[&str] = &["sqlite", "mysql"];

/// 按 scheme 分发 DSN 的驱动集合
/// Collection of drivers that dispatches DSNs by scheme
pub struct Registry {
    drivers: HashMap<&'static str, Arc<dyn Driver>>,
}

impl Registry {
    /// 创建只包含内置驱动的注册表
    /// Create a registry containing the builtin drivers
    pub fn with_builtin() -> Self {
        let mut registry = Self {
            drivers: HashMap::new(),
        };
        registry.register_builtin();
        registry
    }

    /// 按已启用的特性注册内置驱动
    /// Register the builtin drivers enabled by the current features
    fn register_builtin(&mut self) {
        #[cfg(feature = "sqlite")]
        self.register(Arc::new(crate::sqlite::SqliteDriver));
        #[cfg(feature = "mysql")]
        self.register(Arc::new(crate::mysql::MysqlDriver));
    }

    /// 注册驱动，同 scheme 的旧驱动会被替换
    /// Register a driver; an older driver with the same scheme is replaced
    pub fn register(&mut self, driver: Arc<dyn Driver>) {
        self.drivers.insert(driver.scheme(), driver);
    }

    /// 解析 DSN 并交给对应驱动打开
    /// Parse a DSN and open it through the matching driver
    pub fn open(&self, dsn: &str) -> Result<Arc<dyn Store>> {
        let parsed = parse_dsn(dsn)?;
        let scheme = parsed.scheme.to_ascii_lowercase();
        if let Some(driver) = self.drivers.get(scheme.as_str()) {
            return driver.open(dsn);
        }
        if BUILTIN_SCHEMES.iter().any(|known| scheme == *known) {
            return Err(DbError::DriverUnavailable { scheme });
        }
        Err(DbError::UnsupportedScheme { scheme })
    }
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut schemes: Vec<&str> = self.drivers.keys().copied().collect();
        schemes.sort_unstable();
        f.debug_struct("Registry")
            .field("schemes", &schemes)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Registry;
    use crate::Result;
    use crate::error::DbError;
    use crate::store::{Driver, Store};

    struct ExampleDriver;

    impl Driver for ExampleDriver {
        fn scheme(&self) -> &'static str {
            "example"
        }

        fn open(&self, _dsn: &str) -> Result<Arc<dyn Store>> {
            Err(DbError::InvalidDsn {
                reason: "example driver reached",
            })
        }
    }

    #[test]
    fn malformed_dsns_are_rejected() {
        let registry = Registry::with_builtin();
        for dsn in ["", "sqlite", "sqlite:/example.db", "sqlite://"] {
            assert!(
                matches!(registry.open(dsn), Err(DbError::InvalidDsn { .. })),
                "{dsn:?}"
            );
        }
    }

    #[test]
    fn unknown_schemes_are_rejected() {
        let registry = Registry::with_builtin();
        assert!(matches!(
            registry.open("postgres://example"),
            Err(DbError::UnsupportedScheme { .. })
        ));
    }

    #[test]
    fn registered_drivers_receive_their_dsns() {
        let mut registry = Registry::with_builtin();
        registry.register(Arc::new(ExampleDriver));
        match registry.open("example://example") {
            Err(DbError::InvalidDsn { reason }) => {
                assert_eq!(reason, "example driver reached");
            }
            Err(other) => panic!("unexpected error: {other}"),
            Ok(_) => panic!("unexpected success"),
        }
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn builtin_registry_opens_sqlite() {
        let registry = Registry::with_builtin();
        let store = registry
            .open("sqlite://:memory:")
            .expect("open sqlite memory database");
        store.migrate().expect("migrate");
    }

    #[cfg(not(feature = "sqlite"))]
    #[test]
    fn sqlite_scheme_reports_a_disabled_driver() {
        let registry = Registry::with_builtin();
        match registry.open("sqlite://:memory:") {
            Err(DbError::DriverUnavailable { scheme }) => assert_eq!(scheme, "sqlite"),
            Err(other) => panic!("unexpected error: {other}"),
            Ok(_) => panic!("unexpected success"),
        }
    }
}
