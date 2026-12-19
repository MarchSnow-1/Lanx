//! Lanx 的共享指标类型、协议消息与鉴权约定
//! Shared metric types, protocol messages and authentication conventions for Lanx

#![forbid(unsafe_code)]

mod auth;
mod metrics;
mod protocol;

pub use auth::*;
pub use metrics::*;
pub use protocol::*;

/// 当前协议版本号，用于后续字段演进时的兼容判断
/// Current protocol version used to judge compatibility while fields evolve
pub const SCHEMA_VERSION: u16 = 1;

// 优先使用 CI 构建时注入的版本号并去掉前导 v，本地未注入时回退 Cargo 包版本
// Prefer the version injected by CI at build time without a leading v, falling back to the Cargo package version locally
pub fn version() -> &'static str {
    match option_env!("LANX_VERSION") {
        Some(value) => {
            let trimmed = value.trim();
            let normalized = trimmed.strip_prefix('v').unwrap_or(trimmed);
            if normalized.is_empty() {
                env!("CARGO_PKG_VERSION")
            } else {
                normalized
            }
        }
        None => env!("CARGO_PKG_VERSION"),
    }
}
