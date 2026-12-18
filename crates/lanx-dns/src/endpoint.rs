//! 解析器端点解析与校验：主机必须是以 IP 字面量写出的解析器地址，主机名端点在这里被拒绝
//! Resolver endpoint parsing and validation: hosts must be resolver addresses written as IP literals, so host-name endpoints are rejected here

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr;

use crate::error::EndpointError;

/// 单个端点字符串允许的最大字节数
/// Maximum number of bytes allowed for one endpoint string
pub const MAX_ENDPOINT_LEN: usize = 512;
/// 一次配置允许的解析器端点数量上限
/// Maximum number of resolver endpoints allowed in one configuration
pub const MAX_RESOLVERS: usize = 64;
/// DoH 路径允许的最大字节数
/// Maximum number of bytes allowed for a DoH path
const MAX_DOH_PATH_LEN: usize = 256;
/// DoH 默认端口
/// Default port of DoH
pub const DEFAULT_DOH_PORT: u16 = 443;
/// DoT 与 DoQ 默认端口
/// Default port of DoT and DoQ
pub const DEFAULT_DNS_TLS_PORT: u16 = 853;

/// 加密 DNS 传输协议
/// Encrypted DNS transport protocol
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DnsProtocol {
    /// 基于 HTTPS 的 DNS，RFC 8484
    /// DNS over HTTPS, RFC 8484
    Doh,
    /// 基于 TLS 的 DNS，RFC 7858
    /// DNS over TLS, RFC 7858
    Dot,
    /// 基于 QUIC 的 DNS，RFC 9250
    /// DNS over QUIC, RFC 9250
    Doq,
}

impl DnsProtocol {
    /// 该协议在未显式写端口时使用的端口
    /// Port used by this protocol when no port is given explicitly
    pub fn default_port(self) -> u16 {
        match self {
            Self::Doh => DEFAULT_DOH_PORT,
            Self::Dot | Self::Doq => DEFAULT_DNS_TLS_PORT,
        }
    }

    /// 该协议在端点字符串中的方案名
    /// Scheme name of this protocol in an endpoint string
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Doh => "https",
            Self::Dot => "tls",
            Self::Doq => "quic",
        }
    }
}

/// 经过校验的解析器端点；地址部分已校验为 IP 字面量，连接时不会触发任何主机名解析
/// A validated resolver endpoint; the address has been validated as an IP literal, so connecting does not trigger host-name resolution
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolverEndpoint {
    protocol: DnsProtocol,
    ip: IpAddr,
    port: u16,
    doh_path: String,
}

impl ResolverEndpoint {
    /// 解析端点字符串：`https://IP[:port]/path`、`tls://IP[:port]` 或 `quic://IP[:port]`
    /// Parse an endpoint string: `https://IP[:port]/path`, `tls://IP[:port]` or `quic://IP[:port]`
    pub fn parse(input: &str) -> Result<Self, EndpointError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(EndpointError::Empty);
        }
        if input.len() > MAX_ENDPOINT_LEN {
            return Err(EndpointError::TooLong);
        }
        // 方案与地址之间只允许可打印的非空白 ASCII，控制字符或空白会破坏后续的 HTTP 头或地址解析
        // Only printable non-whitespace ASCII is allowed between scheme and path; control bytes or whitespace would break later HTTP headers or address parsing
        if input.bytes().any(|byte| byte <= 0x20 || byte == 0x7f) {
            return Err(EndpointError::InvalidHost);
        }
        let (scheme, rest) = input
            .split_once("://")
            .ok_or(EndpointError::UnsupportedScheme)?;
        let protocol = if scheme.eq_ignore_ascii_case("https") {
            DnsProtocol::Doh
        } else if scheme.eq_ignore_ascii_case("tls") {
            DnsProtocol::Dot
        } else if scheme.eq_ignore_ascii_case("quic") {
            DnsProtocol::Doq
        } else {
            return Err(EndpointError::UnsupportedScheme);
        };
        if rest.is_empty() {
            return Err(EndpointError::MissingAuthority);
        }
        let (authority, path_part) = match rest.find('/') {
            Some(index) => (&rest[..index], Some(&rest[index..])),
            None => (rest, None),
        };
        if authority.is_empty() {
            return Err(EndpointError::MissingAuthority);
        }
        if authority.contains('@') {
            return Err(EndpointError::InvalidHost);
        }
        if authority.contains('?') || authority.contains('#') {
            return Err(if protocol == DnsProtocol::Doh {
                EndpointError::InvalidPath
            } else {
                EndpointError::UnexpectedPath
            });
        }
        let (ip, port) = parse_authority(protocol, authority)?;
        match protocol {
            DnsProtocol::Doh => {
                let doh_path = match path_part {
                    Some(path) => {
                        validate_doh_path(path)?;
                        path.to_owned()
                    }
                    None => "/dns-query".to_owned(),
                };
                Ok(Self {
                    protocol,
                    ip,
                    port,
                    doh_path,
                })
            }
            DnsProtocol::Dot | DnsProtocol::Doq => {
                if path_part.is_some() {
                    return Err(EndpointError::UnexpectedPath);
                }
                Ok(Self {
                    protocol,
                    ip,
                    port,
                    doh_path: String::new(),
                })
            }
        }
    }

    /// 端点使用的协议
    /// Protocol used by the endpoint
    pub fn protocol(&self) -> DnsProtocol {
        self.protocol
    }

    /// 端点连接的 IP 地址
    /// IP address the endpoint connects to
    pub fn ip(&self) -> IpAddr {
        self.ip
    }

    /// 端点连接的端口
    /// Port the endpoint connects to
    pub fn port(&self) -> u16 {
        self.port
    }

    /// DoH 端点的请求路径；DoT 与 DoQ 返回 None
    /// Request path of a DoH endpoint; DoT and DoQ return None
    pub fn path(&self) -> Option<&str> {
        (self.protocol == DnsProtocol::Doh).then_some(self.doh_path.as_str())
    }

    /// 端点对应的 socket 地址，连接时直接使用该地址
    /// Socket address of the endpoint, used directly when connecting
    pub(crate) fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.ip, self.port)
    }

    /// HTTP Host 头使用的权威部分；非默认端口会附带端口，IPv6 地址带方括号
    /// Authority used for the HTTP Host header; non-default ports are included and IPv6 addresses are bracketed
    pub(crate) fn host_header(&self) -> String {
        let host = match self.ip {
            IpAddr::V4(address) => address.to_string(),
            IpAddr::V6(address) => format!("[{address}]"),
        };
        if self.port == self.protocol.default_port() {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }
}

impl fmt::Display for ResolverEndpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let host = match self.ip {
            IpAddr::V4(address) => address.to_string(),
            IpAddr::V6(address) => format!("[{address}]"),
        };
        match self.protocol {
            DnsProtocol::Doh => {
                if self.port == DEFAULT_DOH_PORT {
                    write!(formatter, "https://{host}{}", self.doh_path)
                } else {
                    write!(formatter, "https://{host}:{}{}", self.port, self.doh_path)
                }
            }
            DnsProtocol::Dot | DnsProtocol::Doq => {
                write!(
                    formatter,
                    "{}://{host}:{}",
                    self.protocol.scheme(),
                    self.port
                )
            }
        }
    }
}

impl FromStr for ResolverEndpoint {
    type Err = EndpointError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

/// 校验 DoH 路径：必须以斜杠开头，只允许可见 ASCII，不能带查询串或片段
/// Validate a DoH path: it must start with a slash, contain only visible ASCII, and carry no query or fragment
fn validate_doh_path(path: &str) -> Result<(), EndpointError> {
    if !path.starts_with('/') || path.len() > MAX_DOH_PATH_LEN {
        return Err(EndpointError::InvalidPath);
    }
    if path
        .bytes()
        .any(|byte| !(0x21..=0x7e).contains(&byte) || byte == b'?' || byte == b'#')
    {
        return Err(EndpointError::InvalidPath);
    }
    Ok(())
}

/// 解析权威部分为 IP 与端口，IPv6 必须写在方括号中，端口为空或越界时返回 InvalidPort
/// Parse an authority into an IP and port; IPv6 must be bracketed and empty or out-of-range ports return InvalidPort
fn parse_authority(protocol: DnsProtocol, authority: &str) -> Result<(IpAddr, u16), EndpointError> {
    let (ip, explicit_port) = if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']').ok_or(EndpointError::InvalidHost)?;
        let host = &rest[..close];
        let after = &rest[close + 1..];
        let port = if after.is_empty() {
            None
        } else if let Some(port) = after.strip_prefix(':') {
            Some(parse_port(port)?)
        } else {
            return Err(EndpointError::InvalidHost);
        };
        let address: Ipv6Addr = host.parse().map_err(|_| EndpointError::InvalidHost)?;
        (IpAddr::V6(address), port)
    } else {
        if authority.contains('[') || authority.contains(']') {
            return Err(EndpointError::InvalidHost);
        }
        match authority.rfind(':') {
            Some(index) if authority[..index].contains(':') => {
                return Err(EndpointError::InvalidHost);
            }
            Some(index) => {
                let host = &authority[..index];
                let port = parse_port(&authority[index + 1..])?;
                (parse_ipv4_host(host)?, Some(port))
            }
            None => (parse_ipv4_host(authority)?, None),
        }
    };
    Ok((ip, explicit_port.unwrap_or_else(|| protocol.default_port())))
}

/// 把主机部分解析为 IPv4 地址，主机名样式与其它格式分别返回固定类别
/// Parse the host part as an IPv4 address, returning fixed categories for host-name shapes and other malformed input
fn parse_ipv4_host(host: &str) -> Result<IpAddr, EndpointError> {
    if let Ok(address) = host.parse::<Ipv4Addr>() {
        return Ok(IpAddr::V4(address));
    }
    let looks_like_host_name = !host.is_empty()
        && host.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.' || byte == b'_'
        });
    Err(if looks_like_host_name {
        EndpointError::HostNotIpLiteral
    } else {
        EndpointError::InvalidHost
    })
}

/// 解析十进制端口，只接受 1 到 65535 的纯数字
/// Parse a decimal port, accepting only plain digits in 1 through 65535
fn parse_port(port: &str) -> Result<u16, EndpointError> {
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(EndpointError::InvalidPort);
    }
    match port.parse::<u16>() {
        Ok(0) | Err(_) => Err(EndpointError::InvalidPort),
        Ok(value) => Ok(value),
    }
}

/// 构造 DoH 端点
/// Build a DoH endpoint
fn doh(ip: IpAddr, port: u16, path: &str) -> ResolverEndpoint {
    ResolverEndpoint {
        protocol: DnsProtocol::Doh,
        ip,
        port,
        doh_path: path.to_owned(),
    }
}

/// 构造 DoT 或 DoQ 端点
/// Build a DoT or DoQ endpoint
fn stream(protocol: DnsProtocol, ip: IpAddr, port: u16) -> ResolverEndpoint {
    ResolverEndpoint {
        protocol,
        ip,
        port,
        doh_path: String::new(),
    }
}

/// 内置默认解析器列表：全球主要公共安全 DNS 的纯 IP 端点，DoH、DoT、DoQ 按各家实际提供的协议混排
///
/// 列表前面的主地址覆盖三种协议以便在 DoH 或 DoT 被阻断时尽早回退到另一种传输，后面的备用地址与 IPv6 地址继续提供冗余；各端点证书需要包含对应 IP 的 SAN，校验失败时由调用方按顺序回退
///
/// Built-in default resolver list: pure-IP endpoints of major public secure DNS services, interleaving DoH, DoT and DoQ according to what each service actually offers
///
/// The leading primary addresses cover all three protocols so a blocked DoH or DoT falls back to another transport early, while secondary and IPv6 addresses add redundancy; each endpoint certificate must carry a SAN for its IP, and callers fall back in order when validation fails
pub fn default_resolvers() -> Vec<ResolverEndpoint> {
    let doh_port = DEFAULT_DOH_PORT;
    let dns_port = DEFAULT_DNS_TLS_PORT;
    let endpoints = [
        doh(
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            dns_port,
        ),
        stream(
            DnsProtocol::Doq,
            IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)),
            dns_port,
        ),
        // 阿里公共 DNS（DoH IPv4 / IPv6）
        // Alibaba AliDNS (DoH IPv4 / IPv6)
        doh(
            IpAddr::V4(Ipv4Addr::new(223, 5, 5, 5)),
            doh_port,
            "/dns-query",
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2400, 0x3200, 0, 0, 0, 0, 0, 1)),
            doh_port,
            "/dns-query",
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2400, 0x3200, 0xbaba, 0, 0, 0, 0, 1)),
            doh_port,
            "/dns-query",
        ),
        doh(
            IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            dns_port,
        ),
        doh(
            IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)),
            dns_port,
        ),
        doh(
            IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V4(Ipv4Addr::new(1, 0, 0, 1)),
            dns_port,
        ),
        doh(
            IpAddr::V4(Ipv4Addr::new(8, 8, 4, 4)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V4(Ipv4Addr::new(8, 8, 4, 4)),
            dns_port,
        ),
        doh(
            IpAddr::V4(Ipv4Addr::new(149, 112, 112, 112)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V4(Ipv4Addr::new(149, 112, 112, 112)),
            dns_port,
        ),
        stream(
            DnsProtocol::Doq,
            IpAddr::V4(Ipv4Addr::new(149, 112, 112, 112)),
            dns_port,
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111)),
            dns_port,
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888)),
            dns_port,
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2620, 0xfe, 0, 0, 0, 0, 0, 0xfe)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V6(Ipv6Addr::new(0x2620, 0xfe, 0, 0, 0, 0, 0, 0xfe)),
            dns_port,
        ),
        stream(
            DnsProtocol::Doq,
            IpAddr::V6(Ipv6Addr::new(0x2620, 0xfe, 0, 0, 0, 0, 0, 0xfe)),
            dns_port,
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1001)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1001)),
            dns_port,
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8844)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8844)),
            dns_port,
        ),
        doh(
            IpAddr::V6(Ipv6Addr::new(0x2620, 0xfe, 0, 0, 0, 0, 0, 0x9)),
            doh_port,
            "/dns-query",
        ),
        stream(
            DnsProtocol::Dot,
            IpAddr::V6(Ipv6Addr::new(0x2620, 0xfe, 0, 0, 0, 0, 0, 0x9)),
            dns_port,
        ),
        stream(
            DnsProtocol::Doq,
            IpAddr::V6(Ipv6Addr::new(0x2620, 0xfe, 0, 0, 0, 0, 0, 0x9)),
            dns_port,
        ),
    ];
    endpoints.to_vec()
}

/// 解析一组端点字符串；空列表展开为内置默认解析器，条目数超过 [`MAX_RESOLVERS`] 时整体返回 [`EndpointError::TooMany`]，任意一项非法时整体返回错误而不是静默丢弃
/// Parse a list of endpoint strings; an empty list expands to the built-in defaults, more than [`MAX_RESOLVERS`] entries make the whole call fail with [`EndpointError::TooMany`], and any invalid item makes the whole call fail instead of being dropped silently
pub fn parse_resolvers(inputs: &[String]) -> Result<Vec<ResolverEndpoint>, EndpointError> {
    if inputs.is_empty() {
        return Ok(default_resolvers());
    }
    if inputs.len() > MAX_RESOLVERS {
        return Err(EndpointError::TooMany);
    }
    inputs
        .iter()
        .map(|input| ResolverEndpoint::parse(input))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pure_ip_endpoints_for_all_three_protocols() {
        let doh = ResolverEndpoint::parse("https://192.0.2.53/dns-query").expect("doh endpoint");
        assert_eq!(doh.protocol(), DnsProtocol::Doh);
        assert_eq!(doh.ip(), IpAddr::V4(Ipv4Addr::new(192, 0, 2, 53)));
        assert_eq!(doh.port(), 443);
        assert_eq!(doh.path(), Some("/dns-query"));

        let doh_default_path = ResolverEndpoint::parse("https://192.0.2.53").expect("default path");
        assert_eq!(doh_default_path.path(), Some("/dns-query"));
        assert_eq!(doh_default_path.port(), 443);

        let doh_custom = ResolverEndpoint::parse("HTTPS://192.0.2.53:8443/custom-query")
            .expect("custom doh endpoint");
        assert_eq!(doh_custom.protocol(), DnsProtocol::Doh);
        assert_eq!(doh_custom.port(), 8443);
        assert_eq!(doh_custom.path(), Some("/custom-query"));

        let dot = ResolverEndpoint::parse("tls://192.0.2.53").expect("dot endpoint");
        assert_eq!(dot.protocol(), DnsProtocol::Dot);
        assert_eq!(dot.port(), 853);
        assert_eq!(dot.path(), None);

        let dot_custom = ResolverEndpoint::parse("tls://192.0.2.53:8853").expect("custom dot");
        assert_eq!(dot_custom.port(), 8853);

        let doq = ResolverEndpoint::parse("quic://192.0.2.53:853").expect("doq endpoint");
        assert_eq!(doq.protocol(), DnsProtocol::Doq);
        assert_eq!(doq.port(), 853);

        let doq_default = ResolverEndpoint::parse("quic://192.0.2.53").expect("default doq port");
        assert_eq!(doq_default.port(), 853);

        let v6_doh =
            ResolverEndpoint::parse("https://[2001:db8::53]:8443/dns-query").expect("v6 doh");
        assert_eq!(v6_doh.ip(), "2001:db8::53".parse::<IpAddr>().unwrap());
        assert_eq!(v6_doh.port(), 8443);

        let v6_dot = ResolverEndpoint::parse("tls://[2001:db8::53]").expect("v6 dot");
        assert_eq!(v6_dot.protocol(), DnsProtocol::Dot);
        assert_eq!(v6_dot.port(), 853);

        let v6_doq = ResolverEndpoint::parse("quic://[2001:db8::53]:853").expect("v6 doq");
        assert_eq!(v6_doq.protocol(), DnsProtocol::Doq);
    }

    #[test]
    fn accepts_surrounding_whitespace_and_round_trips_display_form() {
        let endpoint = ResolverEndpoint::parse("  tls://192.0.2.53  ").expect("trimmed endpoint");
        assert_eq!(endpoint.to_string(), "tls://192.0.2.53:853");
        assert_eq!(endpoint, "tls://192.0.2.53:853".parse().unwrap());

        let v6 = "quic://[2001:db8::53]:853"
            .parse::<ResolverEndpoint>()
            .unwrap();
        assert_eq!(v6.to_string(), "quic://[2001:db8::53]:853");

        let doh = "https://192.0.2.53/dns-query"
            .parse::<ResolverEndpoint>()
            .unwrap();
        assert_eq!(doh.to_string(), "https://192.0.2.53/dns-query");
        assert_eq!(doh.host_header(), "192.0.2.53");
        assert_eq!(
            "https://192.0.2.53:8443/dns-query"
                .parse::<ResolverEndpoint>()
                .unwrap()
                .host_header(),
            "192.0.2.53:8443"
        );
        assert_eq!(
            "https://[2001:db8::53]/dns-query"
                .parse::<ResolverEndpoint>()
                .unwrap()
                .host_header(),
            "[2001:db8::53]"
        );
    }

    #[test]
    fn rejects_host_name_endpoints() {
        let examples = [
            "https://dns.example.com/dns-query",
            "https://example.com",
            "tls://dns.example.com",
            "tls://dns.example.com:853",
            "quic://dns.example.com:853",
            "https://user@dns.example.com/dns-query",
            "tls://localhost:853",
        ];
        for example in examples {
            let error = ResolverEndpoint::parse(example).expect_err(example);
            assert!(
                matches!(
                    error,
                    EndpointError::HostNotIpLiteral | EndpointError::InvalidHost
                ),
                "{example} produced {error:?}"
            );
            let rendered = error.to_string();
            assert!(!rendered.contains("example.com"));
            assert!(!rendered.contains("localhost"));
        }
    }

    #[test]
    fn rejects_unsupported_schemes_and_bare_addresses() {
        let examples = [
            (
                "http://192.0.2.53/dns-query",
                EndpointError::UnsupportedScheme,
            ),
            ("dot://192.0.2.53", EndpointError::UnsupportedScheme),
            (
                "doh://192.0.2.53/dns-query",
                EndpointError::UnsupportedScheme,
            ),
            ("192.0.2.53", EndpointError::UnsupportedScheme),
            ("192.0.2.53:853", EndpointError::UnsupportedScheme),
            ("", EndpointError::Empty),
            ("   ", EndpointError::Empty),
            ("https://", EndpointError::MissingAuthority),
            ("tls://", EndpointError::MissingAuthority),
            ("https:///dns-query", EndpointError::MissingAuthority),
        ];
        for (example, expected) in examples {
            assert_eq!(ResolverEndpoint::parse(example).unwrap_err(), expected);
        }
    }

    #[test]
    fn rejects_malformed_addresses_and_ports() {
        let examples = [
            ("https://192.0.2.53:0/dns-query", EndpointError::InvalidPort),
            (
                "https://192.0.2.53:65536/dns-query",
                EndpointError::InvalidPort,
            ),
            (
                "https://192.0.2.53:abc/dns-query",
                EndpointError::InvalidPort,
            ),
            ("https://192.0.2.53:/dns-query", EndpointError::InvalidPort),
            (
                "https://192.0.2.53:+853/dns-query",
                EndpointError::InvalidPort,
            ),
            (
                "https://192.0.2.300/dns-query",
                EndpointError::HostNotIpLiteral,
            ),
            ("https://2001:db8::53/dns-query", EndpointError::InvalidHost),
            (
                "https://[2001:db8::53/dns-query",
                EndpointError::InvalidHost,
            ),
            (
                "https://[2001:db8::53]x/dns-query",
                EndpointError::InvalidHost,
            ),
            ("https://[]/dns-query", EndpointError::InvalidHost),
            (
                "https://192.0.2.53:853:853/dns-query",
                EndpointError::InvalidHost,
            ),
            ("tls://192.0.2.53:0", EndpointError::InvalidPort),
            ("quic://192.0.2.53:99999", EndpointError::InvalidPort),
            ("tls://user:pass@192.0.2.53", EndpointError::InvalidHost),
            ("tls://192.0.2.53:85 3", EndpointError::InvalidHost),
        ];
        for (example, expected) in examples {
            let error = ResolverEndpoint::parse(example).expect_err(example);
            assert_eq!(error, expected, "input {example:?}");
        }
    }

    #[test]
    fn rejects_paths_queries_and_fragments_where_not_allowed() {
        let examples = [
            ("tls://192.0.2.53/", EndpointError::UnexpectedPath),
            ("tls://192.0.2.53/dns-query", EndpointError::UnexpectedPath),
            ("quic://192.0.2.53:853/", EndpointError::UnexpectedPath),
            ("tls://192.0.2.53?x=1", EndpointError::UnexpectedPath),
            ("quic://192.0.2.53#fragment", EndpointError::UnexpectedPath),
            (
                "https://192.0.2.53/dns-query?x=1",
                EndpointError::InvalidPath,
            ),
            (
                "https://192.0.2.53/dns-query#fragment",
                EndpointError::InvalidPath,
            ),
            ("https://192.0.2.53?x=1", EndpointError::InvalidPath),
            (
                "https://192.0.2.53:443/dns query",
                EndpointError::InvalidHost,
            ),
        ];
        for (example, expected) in examples {
            let error = ResolverEndpoint::parse(example).expect_err(example);
            assert_eq!(error, expected, "input {example:?}");
        }
    }

    #[test]
    fn rejects_overlong_endpoints_and_paths() {
        let long_path = format!("https://192.0.2.53/{}", "a".repeat(300));
        assert_eq!(
            ResolverEndpoint::parse(&long_path).unwrap_err(),
            EndpointError::InvalidPath
        );
        let long_host = format!("https://{}/dns-query", "a".repeat(MAX_ENDPOINT_LEN));
        assert_eq!(
            ResolverEndpoint::parse(&long_host).unwrap_err(),
            EndpointError::TooLong
        );
    }

    #[test]
    fn parse_resolvers_expands_empty_list_and_rejects_any_invalid_item() {
        let defaults = parse_resolvers(&[]).expect("empty list uses defaults");
        assert_eq!(defaults, default_resolvers());

        let parsed = parse_resolvers(&[
            "https://192.0.2.53/dns-query".to_owned(),
            "tls://192.0.2.53".to_owned(),
            "quic://[2001:db8::53]:853".to_owned(),
        ])
        .expect("valid list");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].protocol(), DnsProtocol::Doh);
        assert_eq!(parsed[1].protocol(), DnsProtocol::Dot);
        assert_eq!(parsed[2].protocol(), DnsProtocol::Doq);

        let invalid = parse_resolvers(&[
            "https://192.0.2.53/dns-query".to_owned(),
            "https://dns.example.com/dns-query".to_owned(),
        ]);
        assert!(matches!(
            invalid,
            Err(EndpointError::HostNotIpLiteral | EndpointError::InvalidHost)
        ));
    }

    #[test]
    fn default_resolvers_are_pure_ip_unique_and_cover_all_protocols() {
        let defaults = default_resolvers();
        let mut protocols = std::collections::BTreeSet::new();
        let mut seen = std::collections::BTreeSet::new();
        for endpoint in &defaults {
            protocols.insert(endpoint.protocol());
            assert!(!endpoint.ip().is_unspecified());
            assert!(endpoint.port() != 0);
            assert!(seen.insert(endpoint.to_string()), "duplicate {endpoint}");
            assert_eq!(
                ResolverEndpoint::parse(&endpoint.to_string()).as_ref(),
                Ok(endpoint)
            );
        }
        assert!(protocols.contains(&DnsProtocol::Doh));
        assert!(protocols.contains(&DnsProtocol::Dot));
        assert!(protocols.contains(&DnsProtocol::Doq));

        let v4_doh = defaults
            .iter()
            .filter(|endpoint| {
                endpoint.protocol() == DnsProtocol::Doh && matches!(endpoint.ip(), IpAddr::V4(_))
            })
            .count();
        let v6_doh = defaults
            .iter()
            .filter(|endpoint| {
                endpoint.protocol() == DnsProtocol::Doh && matches!(endpoint.ip(), IpAddr::V6(_))
            })
            .count();
        assert!(v4_doh >= 6);
        assert!(v6_doh >= 3);
        assert!(defaults.len() >= 20);
        assert!(defaults.len() <= MAX_RESOLVERS);
    }

    #[test]
    fn parse_resolvers_caps_endpoint_count() {
        let valid = "tls://192.0.2.53".to_owned();
        let at_limit = vec![valid.clone(); MAX_RESOLVERS];
        let parsed = parse_resolvers(&at_limit).expect("limit accepted");
        assert_eq!(parsed.len(), MAX_RESOLVERS);

        let over_limit = vec![valid.clone(); MAX_RESOLVERS + 1];
        let error = parse_resolvers(&over_limit).expect_err("over limit rejected");
        assert_eq!(error, EndpointError::TooMany);
        assert_eq!(
            error.to_string(),
            "resolver endpoint count exceeds the limit"
        );
        assert!(!error.to_string().contains("192.0.2.53"));

        // 超限列表即使包含非法条目也先按数量拒绝，不解析任何一项
        // An over-limit list is rejected by count before parsing any item, even when it contains invalid entries
        let mut mixed = vec![valid; MAX_RESOLVERS];
        mixed.push("https://dns.example.com/dns-query".to_owned());
        assert_eq!(parse_resolvers(&mixed), Err(EndpointError::TooMany));
    }
}
