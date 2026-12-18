//! 固定类别的端点与探测错误：只保存类别，不保存地址、域名、证书细节或原始报文
//! Fixed-category endpoint and probe errors: they keep only a category, not addresses, names, certificate details or raw messages

use std::fmt;

/// 解析器端点字符串被拒绝的原因
/// Reasons a resolver endpoint string can be rejected
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EndpointError {
    /// 输入为空或只有空白
    /// The input is empty or contains only whitespace
    Empty,
    /// 输入超过长度上限
    /// The input exceeds the length limit
    TooLong,
    /// 协议方案不是 https、tls 或 quic
    /// The scheme is not https, tls or quic
    UnsupportedScheme,
    /// 缺少地址部分
    /// The address part is missing
    MissingAuthority,
    /// 主机部分不是合法的 IP 字面量（含用户名信息、方括号或端口格式错误）
    /// The host part is not a valid IP literal (including userinfo, bracket or port format errors)
    InvalidHost,
    /// 主机部分是主机名而不是 IP 字面量
    /// The host part is a host name rather than an IP literal
    HostNotIpLiteral,
    /// 端口不在允许范围内或不是十进制数字
    /// The port is outside the allowed range or not decimal digits
    InvalidPort,
    /// 仅用于 DoH 的路径、查询或片段被用在了 DoT 或 DoQ 端点上
    /// A DoH-only path, query or fragment was used on a DoT or DoQ endpoint
    UnexpectedPath,
    /// DoH 路径或查询片段不符合允许格式
    /// The DoH path or query fragment does not match the allowed format
    InvalidPath,
    /// 配置的解析器端点数量超过上限
    /// The number of configured resolver endpoints exceeds the limit
    TooMany,
}

impl fmt::Display for EndpointError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Empty => "resolver endpoint is empty",
            Self::TooLong => "resolver endpoint is too long",
            Self::UnsupportedScheme => "resolver endpoint scheme must be https, tls or quic",
            Self::MissingAuthority => "resolver endpoint is missing its address",
            Self::InvalidHost => {
                "resolver endpoint host must be a bracketed IPv6 literal or an IPv4 literal"
            }
            Self::HostNotIpLiteral => {
                "resolver endpoint host must be an IP literal, not a host name"
            }
            Self::InvalidPort => "resolver endpoint port must be in 1..=65535",
            Self::UnexpectedPath => "resolver endpoint must not include a path, query or fragment",
            Self::InvalidPath => "resolver endpoint path is invalid",
            Self::TooMany => "resolver endpoint count exceeds the limit",
        };
        formatter.write_str(text)
    }
}

impl std::error::Error for EndpointError {}

/// 加密 DNS 解析或 trace 探测失败的固定类别
/// Fixed categories for encrypted DNS resolution or trace probe failures
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DnsError {
    /// 待解析的域名不是合法的 ASCII 主机名
    /// The name to resolve is not a valid ASCII host name
    InvalidHost,
    /// 所有配置的解析器都未能给出地址记录
    /// None of the configured resolvers produced address records
    ResolutionFailed,
    /// 解析阶段在总期限内没有拿到地址记录
    /// The resolution phase did not produce address records within the total deadline
    ResolutionTimeout,
    /// trace 响应体不符合 ip=/loc= 格式或 loc 不合法
    /// The trace body does not follow the ip=/loc= format or the loc value is invalid
    TraceInvalid,
    /// 通过已解析地址发起的 trace 请求失败（连接、TLS 或 HTTP 状态）
    /// The trace request through the resolved addresses failed (connect, TLS or HTTP status)
    TraceConnectFailed,
    /// trace 请求在总期限内没有得到有效响应
    /// The trace request did not obtain a valid response within the total deadline
    TraceTimeout,
    /// 传入的解析器端点数量超过上限
    /// The number of resolver endpoints passed in exceeds the limit
    TooManyResolvers,
}

impl fmt::Display for DnsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::InvalidHost => "host name is invalid",
            Self::ResolutionFailed => "encrypted DNS resolution failed",
            Self::ResolutionTimeout => "encrypted DNS resolution timed out",
            Self::TraceInvalid => "trace response is invalid",
            Self::TraceConnectFailed => "trace request failed",
            Self::TraceTimeout => "trace request timed out",
            Self::TooManyResolvers => "resolver endpoint count exceeds the limit",
        };
        formatter.write_str(text)
    }
}

impl std::error::Error for DnsError {}

/// crate 内部的单次尝试失败类别，只在协议传输与编排之间流转
/// Internal per-attempt failure categories, passed only between protocol transports and the orchestrator
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttemptError {
    /// 本次尝试在期限前未完成
    /// This attempt did not finish before its deadline
    Timeout,
    /// 连接、TLS 握手或 HTTP 状态等传输层失败
    /// Transport failure such as connect, TLS handshake or HTTP status
    Failed,
    /// 收到的报文或响应格式不符合协议
    /// A received message or response does not match the protocol format
    InvalidResponse,
}
