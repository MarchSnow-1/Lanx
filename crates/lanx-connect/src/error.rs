//! 连接层错误类型，所有文案为静态文本，不携带对端数据或 token
//! Connection layer error type; all messages are static text and carry no peer data or token

use std::fmt;

/// 连接层统一错误，变体中的说明均为静态文本，便于保证不泄露 token
/// Unified connection layer error; the descriptions inside variants are static text, which keeps token leakage out
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// 端点 URL 非法
    /// The endpoint URL is invalid
    InvalidEndpoint(&'static str),
    /// 客户端或服务端参数非法
    /// Client or server options are invalid
    InvalidOptions(&'static str),
    /// 使用了 TLS 方案但 crate 未启用 `tls` 特性
    /// A TLS scheme was used while the crate was built without the `tls` feature
    TlsNotEnabled,
    /// TLS 配置、握手或证书校验失败
    /// TLS setup, handshake or certificate verification failed
    Tls(&'static str),
    /// 底层 I/O 失败
    /// Underlying I/O failed
    Io(&'static str),
    /// 读写或连接超时
    /// A read, write or connect operation timed out
    Timeout(&'static str),
    /// 协议解析或状态机违规
    /// Protocol parsing or state machine violation
    Protocol(&'static str),
    /// 消息声明长度或实际长度超过上限
    /// Declared or actual message length exceeds the limit
    MessageTooLarge,
    /// 服务端拒绝了认证
    /// The server rejected authentication
    AuthRejected,
    /// 服务端拒绝了上报
    /// The server rejected the report
    ReportRejected,
    /// 客户端当前没有可用连接
    /// The client currently holds no usable connection
    NotConnected,
}

impl ConnectError {
    /// 判断该错误是否说明当前长连接已经不可继续使用
    /// Tell whether the error means the current long-lived connection can no longer be used
    pub(crate) fn breaks_connection(&self) -> bool {
        !matches!(
            self,
            ConnectError::ReportRejected
                | ConnectError::AuthRejected
                | ConnectError::InvalidEndpoint(_)
                | ConnectError::InvalidOptions(_)
                | ConnectError::NotConnected
        )
    }
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::InvalidEndpoint(reason) => write!(f, "invalid endpoint: {reason}"),
            ConnectError::InvalidOptions(reason) => write!(f, "invalid options: {reason}"),
            ConnectError::TlsNotEnabled => write!(f, "TLS support is not enabled"),
            ConnectError::Tls(reason) => write!(f, "TLS error: {reason}"),
            ConnectError::Io(reason) => write!(f, "I/O error: {reason}"),
            ConnectError::Timeout(reason) => write!(f, "timeout: {reason}"),
            ConnectError::Protocol(reason) => write!(f, "protocol error: {reason}"),
            ConnectError::MessageTooLarge => write!(f, "message exceeds the size limit"),
            ConnectError::AuthRejected => write!(f, "authentication rejected"),
            ConnectError::ReportRejected => write!(f, "report rejected"),
            ConnectError::NotConnected => write!(f, "client is not connected"),
        }
    }
}

impl std::error::Error for ConnectError {}

/// 把 I/O 错误按类型归为超时或普通 I/O 错误，并附上静态上下文
/// Classify an I/O error as timeout or plain I/O failure and attach static context
pub(crate) fn io_error(error: &std::io::Error, context: &'static str) -> ConnectError {
    match error.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
            ConnectError::Timeout(context)
        }
        _ => ConnectError::Io(context),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display_uses_static_text_only() {
        let errors = [
            ConnectError::InvalidEndpoint("missing host"),
            ConnectError::InvalidOptions("bad timeout"),
            ConnectError::TlsNotEnabled,
            ConnectError::Tls("handshake failed"),
            ConnectError::Io("connection closed"),
            ConnectError::Timeout("read timed out"),
            ConnectError::Protocol("invalid message"),
            ConnectError::MessageTooLarge,
            ConnectError::AuthRejected,
            ConnectError::ReportRejected,
            ConnectError::NotConnected,
        ];
        for error in errors {
            let rendered = format!("{error}");
            assert!(!rendered.is_empty());
            assert!(!rendered.contains("example-token"));
        }
    }

    #[test]
    fn io_error_maps_timeout_kinds() {
        let timed_out = std::io::Error::new(std::io::ErrorKind::TimedOut, "example");
        assert_eq!(
            io_error(&timed_out, "context"),
            ConnectError::Timeout("context")
        );
        let would_block = std::io::Error::new(std::io::ErrorKind::WouldBlock, "example");
        assert_eq!(
            io_error(&would_block, "context"),
            ConnectError::Timeout("context")
        );
        let other = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "example");
        assert_eq!(io_error(&other, "context"), ConnectError::Io("context"));
    }
}
