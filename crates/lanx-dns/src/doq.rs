//! DoQ 传输：按 RFC 9250 在 ALPN 为 doq 的 QUIC 双向流上收发两字节长度前缀的 DNS 报文，查询 ID 固定为零
//! DoQ transport: exchange two-byte length-prefixed DNS messages on an ALPN doq QUIC bidirectional stream per RFC 9250, with query ID fixed to zero

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::dns::MAX_DNS_MESSAGE_BYTES;
use crate::endpoint::ResolverEndpoint;
use crate::error::AttemptError;
use crate::is_cancelled;
use crate::tls::{TlsMode, TlsSettings, remaining_or_timeout};

/// 一次 DoQ 查询允许在 QUIC 流上读取的最大字节数，含两字节长度前缀
/// Maximum bytes read from one QUIC stream for a DoQ query, including the two-byte length prefix
const MAX_DOQ_STREAM_BYTES: usize = MAX_DNS_MESSAGE_BYTES + 2;

/// 向一个 DoQ 端点发送查询并返回响应报文；QUIC 握手、流读写与响应读取都受同一个绝对截止时间约束
/// Send a query to one DoQ endpoint and return the response message; the QUIC handshake, stream IO and response read all share one absolute deadline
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
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| AttemptError::Failed)?;
    runtime.block_on(async move {
        let remaining = remaining_or_timeout(deadline)?;
        let attempt = async {
            if is_cancelled(cancel) {
                return Err(AttemptError::Failed);
            }
            let target: SocketAddr = endpoint.socket_addr();
            let bind: SocketAddr = if target.is_ipv4() {
                SocketAddr::from(([0, 0, 0, 0], 0))
            } else {
                SocketAddr::from(([0u16; 8], 0))
            };
            let socket = std::net::UdpSocket::bind(bind).map_err(|_| AttemptError::Failed)?;
            // QuicAsyncUdpSocket 包装前需要非阻塞模式，否则 tokio 的 from_std 会拒绝该 socket
            // The socket must be non-blocking before QuicAsyncUdpSocket wraps it, otherwise tokio from_std rejects it
            socket
                .set_nonblocking(true)
                .map_err(|_| AttemptError::Failed)?;
            let endpoint_handle = quinn::Endpoint::new(
                quinn::EndpointConfig::default(),
                None,
                socket,
                Arc::new(quinn::TokioRuntime),
            )
            .map_err(|_| AttemptError::Failed)?;
            let rustls_config = settings.client_config(TlsMode::Doq)?;
            let quic_config = quinn::crypto::rustls::QuicClientConfig::try_from(rustls_config)
                .map_err(|_| AttemptError::Failed)?;
            let client_config = quinn::ClientConfig::new(Arc::new(quic_config));
            // 传入 IP 字符串时 quinn-proto 用 ServerName::try_from 生成 IP 变体，rustls 据此校验 IP SAN 且不发送 SNI
            // With an IP string quinn-proto builds the IP variant through ServerName::try_from, so rustls checks the IP SAN and sends no SNI
            let server_name = endpoint.ip().to_string();
            let connecting = endpoint_handle
                .connect_with(client_config, target, &server_name)
                .map_err(|_| AttemptError::Failed)?;
            if is_cancelled(cancel) {
                return Err(AttemptError::Failed);
            }
            let connection = connecting.await.map_err(|_| AttemptError::Failed)?;
            if is_cancelled(cancel) {
                return Err(AttemptError::Failed);
            }
            let (mut send, mut recv) = connection
                .open_bi()
                .await
                .map_err(|_| AttemptError::Failed)?;
            if is_cancelled(cancel) {
                return Err(AttemptError::Failed);
            }
            let mut framed = Vec::with_capacity(2 + query_wire.len());
            framed.extend_from_slice(&length.to_be_bytes());
            framed.extend_from_slice(query_wire);
            send.write_all(&framed)
                .await
                .map_err(|_| AttemptError::Failed)?;
            send.finish().map_err(|_| AttemptError::Failed)?;
            if is_cancelled(cancel) {
                return Err(AttemptError::Failed);
            }
            let response = recv
                .read_to_end(MAX_DOQ_STREAM_BYTES)
                .await
                .map_err(|_| AttemptError::InvalidResponse)?;
            if is_cancelled(cancel) {
                return Err(AttemptError::Failed);
            }
            if response.len() < 2 {
                return Err(AttemptError::InvalidResponse);
            }
            let response_length = usize::from(u16::from_be_bytes([response[0], response[1]]));
            if response_length == 0 || response_length + 2 != response.len() {
                return Err(AttemptError::InvalidResponse);
            }
            Ok(response[2..].to_vec())
        };
        match tokio::time::timeout(remaining, attempt).await {
            Ok(result) => result,
            Err(_) => Err(AttemptError::Timeout),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dns::{build_query, parse_response, query_name};
    use crate::test_support::{TestCa, doq_server};
    use hickory_proto::rr::RecordType;
    use std::net::IpAddr;
    use std::time::Duration;

    #[test]
    fn doq_query_round_trips_through_local_quic_server() {
        let ca = TestCa::new();
        let record: IpAddr = "2001:db8::53".parse().unwrap();
        let server = doq_server(&ca, vec![record]);
        let endpoint = ResolverEndpoint::parse(&format!("quic://127.0.0.1:{}", server.port()))
            .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::AAAA).expect("query");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        let response =
            exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).expect("doq exchange");
        let addresses =
            parse_response(&name, RecordType::AAAA, &response).expect("dns response parses");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, record);
    }

    #[test]
    fn doq_rejects_untrusted_certificate() {
        let ca = TestCa::new();
        let other_ca = TestCa::new();
        let server = doq_server(&ca, vec!["2001:db8::53".parse().unwrap()]);
        let endpoint = ResolverEndpoint::parse(&format!("quic://127.0.0.1:{}", server.port()))
            .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::AAAA).expect("query");
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            exchange(&endpoint, &query, deadline, &other_ca.settings(), &cancel).unwrap_err(),
            AttemptError::Failed
        );
    }

    #[test]
    fn doq_times_out_against_a_stalled_server() {
        let ca = TestCa::new();
        let server = doq_server(&ca, vec!["2001:db8::53".parse().unwrap()]);
        server.stall();
        let endpoint = ResolverEndpoint::parse(&format!("quic://127.0.0.1:{}", server.port()))
            .expect("endpoint");
        let name = query_name("www.example.test").expect("name");
        let query = build_query(&name, RecordType::AAAA).expect("query");
        let deadline = Instant::now() + Duration::from_millis(500);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            exchange(&endpoint, &query, deadline, &ca.settings(), &cancel).unwrap_err(),
            AttemptError::Timeout
        );
    }
}
