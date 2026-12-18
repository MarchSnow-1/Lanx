//! 端点 URL 解析：方案、主机、端口与路径；带 userinfo、查询或片段的输入一律拒绝
//! Endpoint URL parsing: scheme, host, port and path; input carrying userinfo, query or fragment is rejected

use std::net::Ipv6Addr;

use crate::error::ConnectError;

/// 整个端点文本的长度上限
/// Length limit for the whole endpoint text
const MAX_ENDPOINT_LEN: usize = 4096;

/// 主机名的最大长度
/// Maximum length of a host name
const MAX_HOST_LEN: usize = 255;

/// 路径的最大长度
/// Maximum length of a path
const MAX_PATH_LEN: usize = 2048;

/// 客户端与服务端支持的 URL 方案
/// URL schemes supported by the client and server
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scheme {
    /// 明文 HTTP 上报
    /// Plain HTTP reporting
    Http,
    /// TLS 加密的 HTTP 上报
    /// HTTP reporting protected by TLS
    Https,
    /// 明文 WebSocket 长连接
    /// Plain WebSocket long connection
    Ws,
    /// TLS 加密的 WebSocket 长连接
    /// WebSocket long connection protected by TLS
    Wss,
    /// 明文长度前缀 TCP 长连接
    /// Plain length-prefixed TCP long connection
    Tcp,
}

impl Scheme {
    /// 按小写名称解析方案，不支持时返回 None
    /// Parse a scheme from its lowercase name, returning None when unsupported
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "http" => Some(Scheme::Http),
            "https" => Some(Scheme::Https),
            "ws" => Some(Scheme::Ws),
            "wss" => Some(Scheme::Wss),
            "tcp" => Some(Scheme::Tcp),
            _ => None,
        }
    }

    /// 方案名称的小写形式
    /// Lowercase form of the scheme name
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
            Scheme::Ws => "ws",
            Scheme::Wss => "wss",
            Scheme::Tcp => "tcp",
        }
    }

    /// 该方案是否使用 TLS
    /// Whether the scheme uses TLS
    pub fn is_tls(self) -> bool {
        matches!(self, Scheme::Https | Scheme::Wss)
    }

    /// 该方案是否属于 HTTP(S) 一次一连接上报
    /// Whether the scheme belongs to one-connection-per-report HTTP(S) reporting
    pub fn is_http(self) -> bool {
        matches!(self, Scheme::Http | Scheme::Https)
    }

    /// 该方案是否为 WebSocket
    /// Whether the scheme is WebSocket
    pub fn is_websocket(self) -> bool {
        matches!(self, Scheme::Ws | Scheme::Wss)
    }

    /// 未写端口时使用的默认端口，tcp 没有默认端口
    /// Default port when none is written; tcp has no default port
    pub fn default_port(self) -> Option<u16> {
        match self {
            Scheme::Http | Scheme::Ws => Some(80),
            Scheme::Https | Scheme::Wss => Some(443),
            Scheme::Tcp => None,
        }
    }
}

/// 解析后的连接端点，主机字段对 IPv6 字面量保存不带方括号的文本
/// Parsed connection endpoint; the host field stores IPv6 literals without brackets
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    scheme: Scheme,
    host: String,
    port: u16,
    path: String,
    ipv6: bool,
}

impl Endpoint {
    /// 端点方案
    /// Endpoint scheme
    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// 端点主机，IPv6 字面量不带方括号
    /// Endpoint host; IPv6 literals are stored without brackets
    pub fn host(&self) -> &str {
        &self.host
    }

    /// 端点端口，未写端口时已填入方案默认值
    /// Endpoint port, filled with the scheme default when omitted
    pub fn port(&self) -> u16 {
        self.port
    }

    /// 端点路径，tcp 方案为空字符串
    /// Endpoint path; empty for the tcp scheme
    pub fn path(&self) -> &str {
        &self.path
    }

    /// 该端点是否要求 TLS
    /// Whether this endpoint requires TLS
    pub fn is_tls(&self) -> bool {
        self.scheme.is_tls()
    }

    /// 主机是否为 IPv6 字面量
    /// Whether the host is an IPv6 literal
    pub fn is_ipv6(&self) -> bool {
        self.ipv6
    }

    /// 生成 Host 头与 TCP 连接地址使用的 authority 文本，IPv6 带方括号且端口随主机一并写出
    /// Build the authority text used for the Host header and TCP addresses; IPv6 keeps brackets and the port is written together with the host
    pub fn authority(&self) -> String {
        if self.ipv6 {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// 解析端点 URL，拒绝带 userinfo、查询、片段、控制字符或非法端口的输入
/// Parse an endpoint URL, rejecting input with userinfo, query, fragment, control characters or an invalid port
pub fn parse_endpoint(input: &str) -> Result<Endpoint, ConnectError> {
    if input.is_empty() || input.len() > MAX_ENDPOINT_LEN {
        return Err(ConnectError::InvalidEndpoint(
            "endpoint is empty or too long",
        ));
    }
    if input.bytes().any(|byte| byte <= 0x20 || byte == 0x7f) {
        return Err(ConnectError::InvalidEndpoint(
            "endpoint contains whitespace or control characters",
        ));
    }
    let (scheme_text, rest) = input
        .split_once("://")
        .ok_or(ConnectError::InvalidEndpoint("missing scheme separator"))?;
    let scheme = Scheme::parse(&scheme_text.to_ascii_lowercase())
        .ok_or(ConnectError::InvalidEndpoint("unsupported scheme"))?;
    if rest.contains('?') || rest.contains('#') {
        return Err(ConnectError::InvalidEndpoint(
            "query and fragment are not supported",
        ));
    }
    let (authority, raw_path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err(ConnectError::InvalidEndpoint("missing host"));
    }
    if authority.contains('@') {
        return Err(ConnectError::InvalidEndpoint("userinfo is not supported"));
    }
    let (host, ipv6, explicit_port) = parse_authority(authority)?;
    let port = match explicit_port {
        Some(port) => port,
        None => scheme.default_port().ok_or(ConnectError::InvalidEndpoint(
            "tcp endpoint requires an explicit port",
        ))?,
    };
    let path = match scheme {
        Scheme::Tcp => {
            if !raw_path.is_empty() {
                return Err(ConnectError::InvalidEndpoint(
                    "tcp endpoint must not contain a path",
                ));
            }
            String::new()
        }
        Scheme::Http | Scheme::Https => {
            if raw_path.is_empty() {
                lanx_proto::REPORT_PATH.to_owned()
            } else {
                validate_path(raw_path)?;
                raw_path.to_owned()
            }
        }
        Scheme::Ws | Scheme::Wss => {
            if raw_path.is_empty() {
                "/".to_owned()
            } else {
                validate_path(raw_path)?;
                raw_path.to_owned()
            }
        }
    };
    Ok(Endpoint {
        scheme,
        host,
        port,
        path,
        ipv6,
    })
}

/// 解析 authority 部分，返回主机、是否为 IPv6 字面量以及显式端口
/// Parse the authority part, returning the host, whether it is an IPv6 literal and the explicit port
fn parse_authority(authority: &str) -> Result<(String, bool, Option<u16>), ConnectError> {
    if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open
            .find(']')
            .ok_or(ConnectError::InvalidEndpoint("invalid IPv6 literal"))?;
        let host_text = &after_open[..close];
        let parsed: Ipv6Addr = host_text
            .parse()
            .map_err(|_| ConnectError::InvalidEndpoint("invalid IPv6 literal"))?;
        let trailing = &after_open[close + 1..];
        let port = if trailing.is_empty() {
            None
        } else if let Some(port_text) = trailing.strip_prefix(':') {
            Some(parse_port(port_text)?)
        } else {
            return Err(ConnectError::InvalidEndpoint("invalid endpoint syntax"));
        };
        return Ok((parsed.to_string(), true, port));
    }
    if authority.contains('[') || authority.contains(']') {
        return Err(ConnectError::InvalidEndpoint("invalid IPv6 literal"));
    }
    if authority.matches(':').count() > 1 {
        return Err(ConnectError::InvalidEndpoint(
            "IPv6 literals must be enclosed in brackets",
        ));
    }
    let (host_text, port) = match authority.split_once(':') {
        Some((host, port_text)) => (host, Some(parse_port(port_text)?)),
        None => (authority, None),
    };
    validate_host(host_text)?;
    Ok((host_text.to_owned(), false, port))
}

/// 校验主机文本只含字母、数字、点、连字符与下划线
/// Validate that the host text only contains letters, digits, dots, hyphens and underscores
fn validate_host(host: &str) -> Result<(), ConnectError> {
    if host.is_empty() || host.len() > MAX_HOST_LEN {
        return Err(ConnectError::InvalidEndpoint("invalid host"));
    }
    if !host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err(ConnectError::InvalidEndpoint(
            "host contains unsupported characters",
        ));
    }
    Ok(())
}

/// 校验并解析端口，只接受 1 到 65535 的十进制数字
/// Validate and parse a port; only decimal numbers from 1 to 65535 are accepted
fn parse_port(text: &str) -> Result<u16, ConnectError> {
    if text.is_empty() || text.len() > 5 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ConnectError::InvalidEndpoint("invalid port"));
    }
    let value: u32 = text
        .parse()
        .map_err(|_| ConnectError::InvalidEndpoint("invalid port"))?;
    if value == 0 || value > 65535 {
        return Err(ConnectError::InvalidEndpoint("invalid port"));
    }
    u16::try_from(value).map_err(|_| ConnectError::InvalidEndpoint("invalid port"))
}

/// 校验路径以斜杠开头，只含可见 ASCII 且不含反斜杠
/// Validate that a path starts with a slash, contains only visible ASCII and has no backslash
fn validate_path(path: &str) -> Result<(), ConnectError> {
    if !path.starts_with('/') || path.len() > MAX_PATH_LEN {
        return Err(ConnectError::InvalidEndpoint("invalid path"));
    }
    if path
        .bytes()
        .any(|byte| !(0x21..=0x7e).contains(&byte) || byte == b'\\')
    {
        return Err(ConnectError::InvalidEndpoint("invalid path"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_defaults_and_explicit_values() {
        let endpoint = parse_endpoint("http://example.com").expect("parse http endpoint");
        assert_eq!(endpoint.scheme(), Scheme::Http);
        assert_eq!(endpoint.host(), "example.com");
        assert_eq!(endpoint.port(), 80);
        assert_eq!(endpoint.path(), lanx_proto::REPORT_PATH);
        assert!(!endpoint.is_tls());

        let endpoint =
            parse_endpoint("https://example.com:8443/custom/report").expect("parse https endpoint");
        assert_eq!(endpoint.scheme(), Scheme::Https);
        assert_eq!(endpoint.port(), 8443);
        assert_eq!(endpoint.path(), "/custom/report");
        assert!(endpoint.is_tls());
        assert_eq!(endpoint.authority(), "example.com:8443");

        let endpoint =
            parse_endpoint("HTTP://Example.COM").expect("scheme match is case-insensitive");
        assert_eq!(endpoint.scheme(), Scheme::Http);
        assert_eq!(endpoint.path(), lanx_proto::REPORT_PATH);
    }

    #[test]
    fn parses_ws_and_tcp_defaults() {
        let endpoint = parse_endpoint("ws://example.com").expect("parse ws endpoint");
        assert_eq!(endpoint.scheme(), Scheme::Ws);
        assert_eq!(endpoint.port(), 80);
        assert_eq!(endpoint.path(), "/");

        let endpoint = parse_endpoint("wss://example.com/socket").expect("parse wss endpoint");
        assert_eq!(endpoint.scheme(), Scheme::Wss);
        assert_eq!(endpoint.port(), 443);
        assert_eq!(endpoint.path(), "/socket");
        assert!(endpoint.is_tls());

        let endpoint = parse_endpoint("tcp://example.com:9000").expect("parse tcp endpoint");
        assert_eq!(endpoint.scheme(), Scheme::Tcp);
        assert_eq!(endpoint.port(), 9000);
        assert_eq!(endpoint.path(), "");
    }

    #[test]
    fn parses_ipv6_literals() {
        let endpoint = parse_endpoint("ws://[::1]:8080/socket").expect("parse ipv6 ws endpoint");
        assert_eq!(endpoint.host(), "::1");
        assert!(endpoint.is_ipv6());
        assert_eq!(endpoint.port(), 8080);
        assert_eq!(endpoint.authority(), "[::1]:8080");

        let endpoint =
            parse_endpoint("http://[0:0:0:0:0:0:0:1]:8080").expect("parse expanded ipv6 endpoint");
        assert_eq!(endpoint.host(), "::1");
        assert_eq!(endpoint.port(), 8080);

        let endpoint =
            parse_endpoint("https://[2001:db8::1]").expect("parse ipv6 with default port");
        assert_eq!(endpoint.port(), 443);
        assert_eq!(endpoint.authority(), "[2001:db8::1]:443");
    }

    #[test]
    fn rejects_malformed_endpoints() {
        let cases = [
            "",
            "example.com:80",
            "ftp://example.com",
            "http://",
            "http:///report",
            "http://user@example.com",
            "http://user:password@example.com",
            "http://example.com/report?token=example",
            "http://example.com/report#example",
            "http://example.com:0",
            "http://example.com:65536",
            "http://example.com:",
            "http://example.com:abc",
            "http://example.com:+80",
            "http://exa mple.com",
            "http://example.com/re port",
            "http://example.com/report\r\nX-Test: example",
            "http://example.com/report\nX-Test: example",
            "http://[::1",
            "http://[::1]extra",
            "http://[::1]:",
            "http://[example]:80",
            "http://::1:80",
            "http://[::1]:80:90",
            "http://exa[mple.com",
            "tcp://example.com",
            "tcp://example.com:9000/",
            "tcp://example.com:9000/path",
            "ws://example.com/a b",
            "ws://example.com\\path",
        ];
        for case in cases {
            assert!(
                parse_endpoint(case).is_err(),
                "expected rejection for {case:?}"
            );
        }
    }

    #[test]
    fn parses_percent_encoded_paths() {
        let endpoint =
            parse_endpoint("http://example.com/api/v1/%72eport").expect("parse encoded path");
        assert_eq!(endpoint.path(), "/api/v1/%72eport");
    }
}
