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
