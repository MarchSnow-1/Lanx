//! 公共 API 的边界测试：纯 IP 端点校验、默认解析器展开与零超时路径，不访问外网
//! Public API boundary tests: pure-IP endpoint validation, default resolver expansion and zero-timeout paths, without external network access

use std::str::FromStr;
use std::time::Duration;

use lanx_dns::{
    DnsError, DnsProtocol, EndpointError, MAX_RESOLVERS, ResolverEndpoint, default_resolvers,
    fetch_cloudflare_trace, parse_resolvers, resolve_host,
};

#[test]
fn accepts_ipv4_and_ipv6_endpoints_for_each_protocol() {
    let examples = [
        ("https://192.0.2.53/dns-query", DnsProtocol::Doh, 443),
        ("https://192.0.2.53:8443/custom", DnsProtocol::Doh, 8443),
        ("https://[2001:db8::53]/dns-query", DnsProtocol::Doh, 443),
        (
            "https://[2001:db8::53]:8443/dns-query",
            DnsProtocol::Doh,
            8443,
        ),
        ("tls://192.0.2.53", DnsProtocol::Dot, 853),
        ("tls://192.0.2.53:8853", DnsProtocol::Dot, 8853),
        ("tls://[2001:db8::53]", DnsProtocol::Dot, 853),
        ("tls://[2001:db8::53]:8853", DnsProtocol::Dot, 8853),
        ("quic://192.0.2.53", DnsProtocol::Doq, 853),
        ("quic://192.0.2.53:8853", DnsProtocol::Doq, 8853),
        ("quic://[2001:db8::53]", DnsProtocol::Doq, 853),
        ("quic://[2001:db8::53]:8853", DnsProtocol::Doq, 8853),
    ];
    for (text, protocol, port) in examples {
        let endpoint = ResolverEndpoint::from_str(text).unwrap_or_else(|error| {
            panic!("endpoint {text} was rejected: {error}");
        });
        assert_eq!(endpoint.protocol(), protocol, "{text}");
        assert_eq!(endpoint.port(), port, "{text}");
        let round_trip =
            ResolverEndpoint::parse(&endpoint.to_string()).expect("display form parses back");
        assert_eq!(round_trip, endpoint, "{text}");
    }
}

#[test]
fn rejects_host_name_endpoints_with_fixed_categories() {
    let examples = [
        "https://dns.example.com/dns-query",
        "tls://dns.example.com:853",
        "quic://dns.example.com",
        "https://user:dns.example.com@dns.example.com/dns-query",
    ];
    for text in examples {
        let error = ResolverEndpoint::parse(text).expect_err(text);
        assert!(matches!(
            error,
            EndpointError::HostNotIpLiteral | EndpointError::InvalidHost
        ));
        assert!(!error.to_string().contains("example.com"));
    }
    for text in [
        "http://192.0.2.53/dns-query",
        "192.0.2.53",
        "tls://192.0.2.53/",
        "https://192.0.2.53:0/dns-query",
        "https://192.0.2.53/dns-query?name=example",
    ] {
        assert!(ResolverEndpoint::parse(text).is_err(), "{text}");
    }
}

#[test]
fn empty_list_expands_to_defaults_and_any_invalid_item_fails_the_list() {
    let defaults = parse_resolvers(&[]).expect("empty list");
    assert_eq!(defaults, default_resolvers());
    assert!(
        defaults
            .iter()
            .any(|endpoint| endpoint.protocol() == DnsProtocol::Doh)
    );
    assert!(
        defaults
            .iter()
            .any(|endpoint| endpoint.protocol() == DnsProtocol::Dot)
    );
    assert!(
        defaults
            .iter()
            .any(|endpoint| endpoint.protocol() == DnsProtocol::Doq)
    );
    for endpoint in &defaults {
        assert!(endpoint.path().is_some() == (endpoint.protocol() == DnsProtocol::Doh));
        assert!(ResolverEndpoint::parse(&endpoint.to_string()).is_ok());
    }
    let invalid = parse_resolvers(&[
        "tls://192.0.2.53".to_owned(),
        "https://dns.example.com/dns-query".to_owned(),
    ]);
    assert!(invalid.is_err());
}

#[test]
fn zero_timeout_and_invalid_host_fail_without_network_access() {
    assert_eq!(
        fetch_cloudflare_trace(&[], Duration::ZERO),
        Err(DnsError::TraceTimeout)
    );
    assert_eq!(
        resolve_host("invalid host name", &[], Duration::from_secs(1)),
        Err(DnsError::InvalidHost)
    );
    assert_eq!(
        resolve_host("192.0.2.53", &[], Duration::from_secs(1)),
        Err(DnsError::InvalidHost)
    );
}

#[test]
fn resolver_count_is_capped_at_max_resolvers() {
    let valid = "tls://192.0.2.53".to_owned();
    let at_limit = vec![valid.clone(); MAX_RESOLVERS];
    assert_eq!(
        parse_resolvers(&at_limit).expect("limit accepted").len(),
        MAX_RESOLVERS
    );
    let over_limit = vec![valid; MAX_RESOLVERS + 1];
    let error = parse_resolvers(&over_limit).expect_err("over limit rejected");
    assert_eq!(error, EndpointError::TooMany);
    assert_eq!(
        error.to_string(),
        "resolver endpoint count exceeds the limit"
    );

    let defaults = parse_resolvers(&[]).expect("defaults");
    assert!(defaults.len() <= MAX_RESOLVERS);

    // 直接构造超限端点切片时公开入口同样拒绝，且不发起网络访问
    // Public entry points also reject an oversized endpoint slice built directly, without network access
    let endpoints: Vec<ResolverEndpoint> = over_limit
        .iter()
        .map(|input| ResolverEndpoint::parse(input).expect("valid test endpoint"))
        .collect();
    assert_eq!(
        resolve_host("www.example.test", &endpoints, Duration::from_secs(1)),
        Err(DnsError::TooManyResolvers)
    );
    assert_eq!(
        fetch_cloudflare_trace(&endpoints, Duration::from_secs(1)),
        Err(DnsError::TooManyResolvers)
    );
}

#[test]
fn public_error_messages_are_fixed_text_without_inputs() {
    let endpoint_error =
        ResolverEndpoint::parse("https://secret-host.example.com/dns-query").unwrap_err();
    let endpoint_text = endpoint_error.to_string();
    assert!(!endpoint_text.contains("secret-host"));
    let dns_error = DnsError::ResolutionFailed;
    assert_eq!(dns_error.to_string(), "encrypted DNS resolution failed");
    let timeout_error = DnsError::TraceTimeout;
    assert_eq!(timeout_error.to_string(), "trace request timed out");
    for error in [
        DnsError::InvalidHost,
        DnsError::ResolutionFailed,
        DnsError::ResolutionTimeout,
        DnsError::TraceInvalid,
        DnsError::TraceConnectFailed,
        DnsError::TraceTimeout,
    ] {
        assert!(!error.to_string().is_empty());
    }
}
