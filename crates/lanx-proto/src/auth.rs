//! 鉴权常量与辅助函数
//! Authentication constants and helpers

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// 环境变量：选择配置文件的路径，不覆盖配置文件内的参数
/// Environment variable that selects the config file path; it does not override values inside the file
pub const ENV_CONFIG: &str = "LANX_CONFIG";

/// HTTP 请求与 WebSocket 握手使用的鉴权头名称
/// Authentication header name used by HTTP requests and WebSocket handshakes
pub const AUTHORIZATION_HEADER: &str = "Authorization";

/// HTTP 上报时携带 agent_id 的请求头，用于在读取正文前完成鉴权
/// Request header carrying the agent_id on HTTP reports so authentication happens before reading the body
pub const AGENT_ID_HEADER: &str = "X-Lanx-Agent-Id";

/// HTTP 上报时携带 agent 版本号的可选请求头，供服务端按版本协商下发能力
/// Optional request header carrying the agent version on HTTP reports for version-aware server responses
pub const AGENT_VERSION_HEADER: &str = "X-Lanx-Agent-Version";

/// Bearer 鉴权方案前缀
/// Bearer authentication scheme prefix
pub const BEARER_PREFIX: &str = "Bearer ";

/// 允许配置的 token 最小长度
/// Minimum allowed length of a configured token
pub const MIN_TOKEN_LEN: usize = 32;

/// 允许配置的 token 最大长度
/// Maximum allowed length of a configured token
pub const MAX_TOKEN_LEN: usize = 4096;

/// 默认的 HTTP 上报路径
/// Default HTTP report path
pub const REPORT_PATH: &str = "/api/v1/report";

/// 健康检查路径
/// Health check path
pub const HEALTH_PATH: &str = "/api/v1/health";

/// 拼接 `Bearer` 前缀的鉴权头值
/// Build an `Authorization` header value with the `Bearer` prefix
pub fn bearer_header_value(token: &str) -> String {
    let mut value = String::with_capacity(BEARER_PREFIX.len() + token.len());
    value.push_str(BEARER_PREFIX);
    value.push_str(token);
    value
}

/// 从鉴权头值中取出 token，方案前缀按 ASCII 大小写不敏感匹配
/// Extract the token from an `Authorization` value; the scheme prefix matches ASCII case-insensitively
pub fn parse_bearer_header_value(value: &str) -> Option<&str> {
    let value = value.trim();
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() { None } else { Some(token) }
}

/// 判断 token 是否符合长度与可见 ASCII 字符规则
/// Check whether a token satisfies the length and visible ASCII character rules
pub fn is_valid_token(value: &str) -> bool {
    (MIN_TOKEN_LEN..=MAX_TOKEN_LEN).contains(&value.len())
        && value.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

/// 先对两侧做 SHA-256 摘要再以常量时间比较，避免直接比较原始 token 带来的长度与内容时序差异
/// Hash both sides with SHA-256 and compare the digests in constant time to avoid length and content timing differences from comparing raw tokens
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let left_digest = Sha256::digest(left);
    let right_digest = Sha256::digest(right);
    bool::from(left_digest.ct_eq(&right_digest))
}

/// 计算 token 的 SHA-256 摘要，供服务端启动时预计算后对请求令牌做定长常量时间比较
/// Compute the SHA-256 digest of a token so the server can precompute it at startup and compare incoming tokens in fixed-length constant time
pub fn token_digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// 以常量时间比较两个 32 字节摘要
/// Compare two 32-byte digests in constant time
pub fn constant_time_eq_digest(left: &[u8; 32], right: &[u8; 32]) -> bool {
    bool::from(left.ct_eq(right))
}
