//! Cloudflare trace 响应解析：读取 ip= 与 loc= 行，ip 必须是 IP 字面量，loc 规范为大写地区码
//! Cloudflare trace response parsing: read the ip= and loc= lines, requiring an IP literal for ip and normalizing loc to an uppercase region code

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::error::DnsError;

/// trace 响应体允许的最大字节数
/// Maximum response body size of a trace reply
pub(crate) const MAX_TRACE_BODY_BYTES: usize = 16 * 1024;
/// trace 响应允许的最大行数
/// Maximum number of lines allowed in a trace reply
const MAX_TRACE_LINES: usize = 256;
/// 地区码允许的最小长度
/// Minimum length of a region code
const MIN_REGION_LEN: usize = 2;
/// 地区码允许的最大长度，与 Agent 协议字段一致
/// Maximum length of a region code, matching the agent protocol field
const MAX_REGION_LEN: usize = 8;

/// 一次 trace 探测得到的公网 IP 与地区码
/// Public IP and region code obtained from one trace probe
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceInfo {
    /// trace 返回的公网 IP；响应没有 ip= 行时为 None
    /// Public IP returned by the trace; None when the response has no ip= line
    pub ip: Option<IpAddr>,
    /// trace 返回的公网 IPv4；未获取到 IPv4 出口时为 None
    /// Public IPv4 returned by the trace; None when IPv4 egress is unavailable
    pub ipv4: Option<Ipv4Addr>,
    /// trace 返回的公网 IPv6；未获取到 IPv6 出口时为 None
    /// Public IPv6 returned by the trace; None when IPv6 egress is unavailable
    pub ipv6: Option<Ipv6Addr>,
    /// 规范为大写 ASCII 字母或数字的地区码，长度 2 到 8
    /// Region code normalized to uppercase ASCII letters or digits, 2 through 8 characters long
    pub region: String,
}

/// 解析 trace 响应体，缺少或重复的 loc、非法的 ip 或 loc 以及没有等号的行都会使整份响应被拒绝
/// Parse a trace body; a missing or duplicated loc, an invalid ip or loc, or a line without an equals sign rejects the whole response
pub(crate) fn parse_trace(body: &str) -> Result<TraceInfo, DnsError> {
    if body.is_empty() || body.len() > MAX_TRACE_BODY_BYTES {
        return Err(DnsError::TraceInvalid);
    }
    let mut ip: Option<IpAddr> = None;
    let mut region: Option<String> = None;
    let mut line_count = 0usize;
    for line in body.lines() {
        line_count += 1;
        if line_count > MAX_TRACE_LINES {
            return Err(DnsError::TraceInvalid);
        }
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(DnsError::TraceInvalid);
        };
        match key {
            "ip" => {
                if ip.is_some() {
                    return Err(DnsError::TraceInvalid);
                }
                ip = Some(
                    value
                        .parse::<IpAddr>()
                        .map_err(|_| DnsError::TraceInvalid)?,
                );
            }
            "loc" => {
                if region.is_some() {
                    return Err(DnsError::TraceInvalid);
                }
                region = Some(normalize_region(value)?);
            }
            _ => {}
        }
    }
    let region = region.ok_or(DnsError::TraceInvalid)?;
    let (ipv4, ipv6) = match ip {
        Some(IpAddr::V4(v4)) => (Some(v4), None),
        Some(IpAddr::V6(v6)) => (None, Some(v6)),
        None => (None, None),
    };
    Ok(TraceInfo {
        ip,
        ipv4,
        ipv6,
        region,
    })
}

/// 校验并规范化地区码：只接受 2 到 8 位 ASCII 字母或数字，字母统一转为大写
/// Validate and normalize a region code: only 2 through 8 ASCII letters or digits are accepted, with letters converted to uppercase
fn normalize_region(value: &str) -> Result<String, DnsError> {
    if !(MIN_REGION_LEN..=MAX_REGION_LEN).contains(&value.len())
        || !value.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(DnsError::TraceInvalid);
    }
    Ok(value.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE_TRACE: &str = "fl=example\nh=www.example.test\nip=198.51.100.7\nts=1700000000.000\nvisit_scheme=https\ncolo=EXAMPLE\nloc=US\ntls=TLSv1.3\nwarp=off\n";

    #[test]
    fn parses_ip_and_region_from_trace_body() {
        let info = parse_trace(EXAMPLE_TRACE).expect("trace parses");
        assert_eq!(info.ip, Some("198.51.100.7".parse().unwrap()));
        assert_eq!(info.region, "US");
    }

    #[test]
    fn normalizes_region_case_and_accepts_missing_ip() {
        let info = parse_trace("loc=jp\n").expect("region without ip parses");
        assert_eq!(info.ip, None);
        assert_eq!(info.region, "JP");

        let info = parse_trace("ip=2001:db8::7\nloc=mix1\n").expect("mixed region parses");
        assert_eq!(info.ip, Some("2001:db8::7".parse().unwrap()));
        assert_eq!(info.region, "MIX1");
    }

    #[test]
    fn ignores_unrelated_lines_and_values_containing_equals() {
        let info = parse_trace("h=www.example.test\nother=a=b=c\nip=192.0.2.7\nloc=DE\n\n")
            .expect("trace parses");
        assert_eq!(info.ip, Some("192.0.2.7".parse().unwrap()));
        assert_eq!(info.region, "DE");
    }

    #[test]
    fn rejects_missing_duplicate_or_invalid_fields() {
        let cases = [
            "",
            "ip=192.0.2.7\n",
            "loc=US\nloc=DE\n",
            "ip=192.0.2.7\nip=192.0.2.8\nloc=US\n",
            "loc=U\n",
            "loc=ABCDEFGHI\n",
            "loc=U-S\n",
            "loc=地区\n",
            "loc=us \n",
            "loc=\n",
            "ip=not-an-ip\nloc=US\n",
            "ip=192.0.2.7\nloc=US\nline-without-equals\n",
            "ip=192.0.2.7 loc=US\n",
            "garbage",
        ];
        for case in cases {
            assert_eq!(parse_trace(case), Err(DnsError::TraceInvalid), "{case:?}");
        }
        let oversized = "a".repeat(MAX_TRACE_BODY_BYTES + 1);
        assert_eq!(parse_trace(&oversized), Err(DnsError::TraceInvalid));
        let too_many_lines = "x=y\n".repeat(MAX_TRACE_LINES + 1);
        assert_eq!(parse_trace(&too_many_lines), Err(DnsError::TraceInvalid));
    }

    #[test]
    fn trace_error_does_not_echo_response_content() {
        let secret = "loc=us\nip=example-secret-value\n";
        let error = parse_trace(secret).expect_err("invalid ip");
        let rendered = error.to_string();
        assert!(!rendered.contains("example-secret-value"));
        assert!(!rendered.contains("loc"));
    }
}
