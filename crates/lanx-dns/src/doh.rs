//! DoH 传输：按 RFC 8484 以 application/dns-message 向纯 IP 端点 POST 查询，TLS 身份按端点的 IP SAN 校验
//! DoH transport: POST queries as application/dns-message per RFC 8484 to a pure-IP endpoint, with TLS identity checked against the endpoint IP SAN

use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::dns::MAX_DNS_MESSAGE_BYTES;
use crate::endpoint::ResolverEndpoint;
use crate::error::AttemptError;
use crate::http;
use crate::is_cancelled;
use crate::tls::{TlsMode, TlsSettings, ip_server_name, map_io_error, open_tls};

/// DoH 查询报文允许的最大字节数，超过单个 DNS 报文上限的请求在发送前拒绝
/// Maximum size of a DoH query message; requests above the single-message DNS limit are rejected before sending
const MAX_DOH_REQUEST_BYTES: usize = 4 * 1024;
/// DoH 响应体允许的最大字节数，即单个 DNS 报文的上限
/// Maximum DoH response body size, equal to the single DNS message limit
const MAX_DOH_RESPONSE_BYTES: usize = MAX_DNS_MESSAGE_BYTES;

/// 向一个 DoH 端点发送查询并返回响应报文，HTTP 状态非 200 或内容类型不是 application/dns-message 时失败
/// Send a query to one DoH endpoint and return the response message, failing on non-200 status or a content type other than application/dns-message
pub(crate) fn exchange(
    endpoint: &ResolverEndpoint,
    query_wire: &[u8],
    deadline: Instant,
    settings: &TlsSettings,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, AttemptError> {
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let path = endpoint.path().ok_or(AttemptError::Failed)?;
    if query_wire.is_empty() || query_wire.len() > MAX_DOH_REQUEST_BYTES {
        return Err(AttemptError::Failed);
    }
    let mut stream = open_tls(
        TlsMode::Http11,
        endpoint.socket_addr(),
        ip_server_name(endpoint.ip()),
        deadline,
        settings,
    )?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let request = http::request_bytes(
        "POST",
        path,
        &endpoint.host_header(),
        Some("application/dns-message"),
        Some("application/dns-message"),
        query_wire,
    );
    stream.write_all(&request).map_err(map_io_error)?;
    stream.flush().map_err(map_io_error)?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let response = http::read_response(&mut stream, MAX_DOH_RESPONSE_BYTES)?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    if response.status != 200 {
        return Err(AttemptError::Failed);
    }
    match response.content_type.as_deref() {
        Some(value) if is_dns_message_content_type(value) => {}
        Some(_) => return Err(AttemptError::InvalidResponse),
        None => {}
    }
    if response.body.is_empty() || response.body.len() > MAX_DNS_MESSAGE_BYTES {
        return Err(AttemptError::InvalidResponse);
    }
    Ok(response.body)
}

/// 判断 Content-Type 的媒体类型部分是否为 application/dns-message，允许携带参数
/// Check whether the media type part of Content-Type is application/dns-message, allowing parameters
fn is_dns_message_content_type(value: &str) -> bool {
    value
        .split(';')
        .next()
        .map(str::trim)
        .is_some_and(|media_type| media_type.eq_ignore_ascii_case("application/dns-message"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::{build_query, parse_response, query_name};
    use crate::error::DnsError;
    use crate::test_support::{TestCa, doh_server, record_ips};
    use hickory_proto::rr::RecordType;
    use std::time::Duration;

    #[test]
    fn doh_query_round_trips_through_local_tls_server() {
        let ca = TestCa::new();
        let server = doh_server(&ca, vec!["127.0.0.1".parse().unwrap()], false);
        let endpoint =
            ResolverEndpoint::parse(&format!("https://127.0.0.1:{}/dns-query", server.port()))
                .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::A).expect("query");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        let response =
            exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).expect("doh exchange");
        let addresses =
            parse_response(&name, RecordType::A, &response).expect("dns response parses");
        assert_eq!(addresses.len(), 1);
        assert_eq!(
            addresses[0].ip,
            "127.0.0.1".parse::<std::net::IpAddr>().unwrap()
        );
        assert!(server.request_count() >= 1);
        drop(endpoint);
    }

    #[test]
    fn doh_accepts_chunked_response_body() {
        let ca = TestCa::new();
        let server = doh_server(&ca, vec!["127.0.0.1".parse().unwrap()], true);
        let endpoint =
            ResolverEndpoint::parse(&format!("https://127.0.0.1:{}/dns-query", server.port()))
                .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::AAAA).expect("query");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        let response =
            exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).expect("doh exchange");
        // 服务端只返回 IPv4，AAAA 查询得到空应答，解析层按失败处理
        // The server only returns IPv4, so the AAAA query gets an empty reply and the parser treats it as failed
        assert_eq!(
            parse_response(&name, RecordType::AAAA, &response),
            Err(DnsError::ResolutionFailed)
        );
    }

    #[test]
    fn doh_rejects_untrusted_certificate_and_http_error_status() {
        let ca = TestCa::new();
        let other_ca = TestCa::new();
        let server = doh_server(&ca, vec!["127.0.0.1".parse().unwrap()], false);
        let endpoint =
            ResolverEndpoint::parse(&format!("https://127.0.0.1:{}/dns-query", server.port()))
                .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::A).expect("query");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            exchange(&endpoint, &query, deadline, &other_ca.settings(), &cancel).unwrap_err(),
            AttemptError::Failed
        );

        let failing = doh_server(&ca, record_ips(), false);
        failing.set_status(503);
        let endpoint =
            ResolverEndpoint::parse(&format!("https://127.0.0.1:{}/dns-query", failing.port()))
                .expect("endpoint");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).unwrap_err(),
            AttemptError::Failed
        );
    }

    #[test]
    fn doh_times_out_against_a_stalled_server() {
        let ca = TestCa::new();
        let server = doh_server(&ca, vec!["127.0.0.1".parse().unwrap()], false);
        server.stall();
        let endpoint =
            ResolverEndpoint::parse(&format!("https://127.0.0.1:{}/dns-query", server.port()))
                .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::A).expect("query");
        let deadline = Instant::now() + Duration::from_millis(400);
        let cancel = AtomicBool::new(false);
        let error = exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).unwrap_err();
        assert_eq!(error, AttemptError::Timeout);
    }
}
