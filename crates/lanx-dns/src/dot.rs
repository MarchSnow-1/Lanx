//! DoT 传输：在已校验 IP SAN 的 TLS 流上按 RFC 7858 的两字节长度前缀收发 DNS 报文
//! DoT transport: exchange DNS messages with the RFC 7858 two-byte length prefix over a TLS stream whose IP SAN has been verified

use std::io::{Read, Write};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::dns::MAX_DNS_MESSAGE_BYTES;
use crate::endpoint::ResolverEndpoint;
use crate::error::AttemptError;
use crate::is_cancelled;
use crate::tls::{TlsMode, TlsSettings, ip_server_name, map_io_error, open_tls};

/// 向一个 DoT 端点发送查询并读取一条响应，长度前缀为零或超过上限时返回 InvalidResponse
/// Send a query to one DoT endpoint and read one response, returning InvalidResponse when the length prefix is zero or above the limit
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
    let length = u16::try_from(query_wire.len()).map_err(|_| AttemptError::Failed)?;
    if length == 0 {
        return Err(AttemptError::Failed);
    }
    let mut stream = open_tls(
        TlsMode::Dot,
        endpoint.socket_addr(),
        ip_server_name(endpoint.ip()),
        deadline,
        settings,
    )?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let mut framed = Vec::with_capacity(2 + query_wire.len());
    framed.extend_from_slice(&length.to_be_bytes());
    framed.extend_from_slice(query_wire);
    stream.write_all(&framed).map_err(map_io_error)?;
    stream.flush().map_err(map_io_error)?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let mut length_bytes = [0u8; 2];
    stream.read_exact(&mut length_bytes).map_err(map_io_error)?;
    let response_length = usize::from(u16::from_be_bytes(length_bytes));
    if response_length == 0 || response_length > MAX_DNS_MESSAGE_BYTES {
        return Err(AttemptError::InvalidResponse);
    }
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    let mut response = vec![0u8; response_length];
    stream.read_exact(&mut response).map_err(map_io_error)?;
    if is_cancelled(cancel) {
        return Err(AttemptError::Failed);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::{build_query, parse_response, query_name};
    use crate::test_support::{TestCa, dot_server};
    use hickory_proto::rr::RecordType;
    use std::net::IpAddr;
    use std::time::Duration;

    #[test]
    fn dot_query_round_trips_through_local_tls_server() {
        let ca = TestCa::new();
        let record: IpAddr = "192.0.2.53".parse().unwrap();
        let server = dot_server(&ca, vec![record]);
        let endpoint = ResolverEndpoint::parse(&format!("tls://127.0.0.1:{}", server.port()))
            .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::A).expect("query");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        let response =
            exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).expect("dot exchange");
        let addresses =
            parse_response(&name, RecordType::A, &response).expect("dns response parses");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, record);
        assert_eq!(server.request_count(), 1);
    }

    #[test]
    fn dot_rejects_untrusted_certificate() {
        let ca = TestCa::new();
        let other_ca = TestCa::new();
        let server = dot_server(&ca, vec!["192.0.2.53".parse().unwrap()]);
        let endpoint = ResolverEndpoint::parse(&format!("tls://127.0.0.1:{}", server.port()))
            .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::A).expect("query");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            exchange(&endpoint, &query, deadline, &other_ca.settings(), &cancel).unwrap_err(),
            AttemptError::Failed
        );
        assert_eq!(server.request_count(), 0);
    }

    #[test]
    fn dot_times_out_against_a_stalled_server() {
        let ca = TestCa::new();
        let server = dot_server(&ca, vec!["192.0.2.53".parse().unwrap()]);
        server.stall();
        let endpoint = ResolverEndpoint::parse(&format!("tls://127.0.0.1:{}", server.port()))
            .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::A).expect("query");
        let deadline = Instant::now() + Duration::from_millis(400);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).unwrap_err(),
            AttemptError::Timeout
        );
    }
}
