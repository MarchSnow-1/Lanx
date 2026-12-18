//! DNS 报文构建与解析：查询报文固定 ID 0 并置 RD 位，响应按 hickory-proto 解码并校验 ID、问题段、TC 位与响应码
//! DNS message building and parsing: queries use ID 0 with the RD bit set, responses are decoded by hickory-proto and checked for ID, question section, TC bit and response code

use std::net::IpAddr;

use hickory_proto::op::{Message, MessageType, OpCode, Query, ResponseCode};
use hickory_proto::rr::{DNSClass, Name, RData, RecordType};

use crate::error::DnsError;

/// 单条 DNS 报文允许的最大字节数
/// Maximum number of bytes allowed for one DNS message
pub(crate) const MAX_DNS_MESSAGE_BYTES: usize = 64 * 1024;
/// 单次查询接受的最大地址记录数
/// Maximum number of address records accepted from one query
pub(crate) const MAX_ADDRESSES_PER_QUERY: usize = 16;
/// 记录 TTL 的上限（24 小时）；库本身不保留缓存，TTL 只随解析结果返回
/// Upper bound of record TTL (24 hours); the library keeps no cache and only reports TTL with the resolution result
pub(crate) const MAX_RECORD_TTL_SECONDS: u32 = 24 * 60 * 60;
/// 主机名允许的最大长度（不含结尾点）
/// Maximum host name length excluding a trailing dot
const MAX_HOST_LEN: usize = 253;
/// 单个标签允许的最大长度
/// Maximum length of one label
const MAX_LABEL_LEN: usize = 63;

/// 一条解析出的地址记录
/// One resolved address record
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAddress {
    /// 解析得到的 IP 地址
    /// Resolved IP address
    pub ip: IpAddr,
    /// 记录 TTL 的秒数，已限制在 24 小时以内
    /// Record TTL in seconds, capped at 24 hours
    pub ttl_seconds: u32,
}

/// 校验主机名是否为普通 ASCII 域名，允许结尾点，拒绝 IP 字面量、空标签与非主机名字符
/// Validate that a host is an ordinary ASCII domain name, allowing a trailing dot and rejecting IP literals, empty labels and non-host-name characters
pub(crate) fn validate_host(host: &str) -> Result<String, DnsError> {
    let without_trailing_dot = host.strip_suffix('.').unwrap_or(host);
    if without_trailing_dot.is_empty() || without_trailing_dot.len() > MAX_HOST_LEN {
        return Err(DnsError::InvalidHost);
    }
    if without_trailing_dot.parse::<IpAddr>().is_ok() {
        return Err(DnsError::InvalidHost);
    }
    for label in without_trailing_dot.split('.') {
        if label.is_empty() || label.len() > MAX_LABEL_LEN {
            return Err(DnsError::InvalidHost);
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(DnsError::InvalidHost);
        }
        if !label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(DnsError::InvalidHost);
        }
    }
    Ok(without_trailing_dot.to_ascii_lowercase())
}

/// 把主机名转换为带结尾点的 DNS 名称
/// Convert a host name into a DNS name with a trailing dot
pub(crate) fn query_name(host: &str) -> Result<Name, DnsError> {
    let normalized = validate_host(host)?;
    Name::from_ascii(format!("{normalized}.")).map_err(|_| DnsError::InvalidHost)
}

/// 构造一条使用 ID 0、开启递归期望的地址查询报文
/// Build an address query message with ID 0 and recursion desired
pub(crate) fn build_query(name: &Name, record_type: RecordType) -> Result<Vec<u8>, DnsError> {
    let mut message = Message::new(0, MessageType::Query, OpCode::Query);
    message.metadata.recursion_desired = true;
    message
        .queries
        .push(Query::query(name.clone(), record_type));
    message.to_vec().map_err(|_| DnsError::ResolutionFailed)
}

/// 校验并解析响应报文，只接受与查询同名、同类型、同类别且未截断的 NoError 应答
/// Validate and parse a response message, accepting only a non-truncated NoError reply with the same name, type and class as the query
pub(crate) fn parse_response(
    expected_name: &Name,
    record_type: RecordType,
    bytes: &[u8],
) -> Result<Vec<ResolvedAddress>, DnsError> {
    if bytes.len() < 12 || bytes.len() > MAX_DNS_MESSAGE_BYTES {
        return Err(DnsError::ResolutionFailed);
    }
    let message = Message::from_vec(bytes).map_err(|_| DnsError::ResolutionFailed)?;
    let metadata = &message.metadata;
    if metadata.id != 0
        || metadata.message_type != MessageType::Response
        || metadata.op_code != OpCode::Query
        || metadata.truncation
        || metadata.response_code != ResponseCode::NoError
    {
        return Err(DnsError::ResolutionFailed);
    }
    if message.queries.len() != 1 {
        return Err(DnsError::ResolutionFailed);
    }
    let question = &message.queries[0];
    if question.query_type() != record_type
        || question.query_class() != DNSClass::IN
        || !names_equal(question.name(), expected_name)
    {
        return Err(DnsError::ResolutionFailed);
    }
    let mut addresses: Vec<ResolvedAddress> = Vec::new();
    for record in &message.answers {
        if record.record_type() != record_type || record.dns_class != DNSClass::IN {
            continue;
        }
        let ip = match (record_type, &record.data) {
            (RecordType::A, RData::A(value)) => IpAddr::V4(value.0),
            (RecordType::AAAA, RData::AAAA(value)) => IpAddr::V6(value.0),
            _ => continue,
        };
        if addresses.len() >= MAX_ADDRESSES_PER_QUERY {
            break;
        }
        if addresses.iter().any(|entry| entry.ip == ip) {
            continue;
        }
        addresses.push(ResolvedAddress {
            ip,
            ttl_seconds: record.ttl.min(MAX_RECORD_TTL_SECONDS),
        });
    }
    if addresses.is_empty() {
        return Err(DnsError::ResolutionFailed);
    }
    Ok(addresses)
}

/// 比较两个 DNS 名称，忽略大小写与结尾点差异
/// Compare two DNS names while ignoring case and trailing-dot differences
fn names_equal(left: &Name, right: &Name) -> bool {
    let left = left.to_ascii();
    let right = right.to_ascii();
    left.trim_end_matches('.')
        .eq_ignore_ascii_case(right.trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::rr::Record;
    use hickory_proto::rr::rdata::{A, AAAA};
    use std::net::{Ipv4Addr, Ipv6Addr};

    fn query_for(name: &str, record_type: RecordType) -> (Name, Vec<u8>) {
        let name = query_name(name).expect("valid query name");
        let wire = build_query(&name, record_type).expect("query encodes");
        (name, wire)
    }

    fn response_for(query: &[u8], answers: Vec<hickory_proto::rr::Record>) -> Vec<u8> {
        let request = Message::from_vec(query).expect("query decodes");
        let mut response = Message::new(request.metadata.id, MessageType::Response, OpCode::Query);
        response.metadata.recursion_desired = request.metadata.recursion_desired;
        response.metadata.recursion_available = true;
        response.queries = request.queries.clone();
        for record in answers {
            response.answers.push(record);
        }
        response.to_vec().expect("response encodes")
    }

    fn a_record(name: &Name, ip: Ipv4Addr, ttl: u32) -> Record {
        Record::from_rdata(name.clone(), ttl, RData::A(A::from(ip)))
    }

    fn aaaa_record(name: &Name, ip: Ipv6Addr, ttl: u32) -> Record {
        Record::from_rdata(name.clone(), ttl, RData::AAAA(AAAA::from(ip)))
    }

    #[test]
    fn validates_host_names() {
        assert_eq!(
            validate_host("Www.Example.TEST").unwrap(),
            "www.example.test"
        );
        assert_eq!(
            validate_host("www.example.test.").unwrap(),
            "www.example.test"
        );
        assert_eq!(validate_host("a.b-c.example").unwrap(), "a.b-c.example");
        for invalid in [
            "",
            ".",
            "..",
            "192.0.2.1",
            "2001:db8::1",
            "-example.test",
            "example-.test",
            "exa mple.test",
            "example..test",
            "example.test/",
            "例子.test",
            &format!("{}.test", "a".repeat(64)),
            &format!("{}.test", "a".repeat(254)),
        ] {
            assert_eq!(
                validate_host(invalid),
                Err(DnsError::InvalidHost),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn query_uses_zero_id_and_recursion_desired() {
        let (name, wire) = query_for("www.example.test", RecordType::A);
        let message = Message::from_vec(&wire).expect("query decodes");
        assert_eq!(message.metadata.id, 0);
        assert_eq!(message.metadata.message_type, MessageType::Query);
        assert_eq!(message.metadata.op_code, OpCode::Query);
        assert!(message.metadata.recursion_desired);
        assert_eq!(message.queries.len(), 1);
        assert_eq!(message.queries[0].query_type(), RecordType::A);
        assert_eq!(message.queries[0].query_class(), DNSClass::IN);
        assert!(names_equal(message.queries[0].name(), &name));
        assert!(wire.len() < 64);
    }

    #[test]
    fn parses_a_and_aaaa_records_with_ttl_cap() {
        let (name, query) = query_for("www.example.test", RecordType::A);
        let response = response_for(
            &query,
            vec![
                a_record(&name, Ipv4Addr::new(192, 0, 2, 7), 120),
                a_record(&name, Ipv4Addr::new(192, 0, 2, 8), 300),
                a_record(&name, Ipv4Addr::new(192, 0, 2, 7), 60),
                aaaa_record(&name, Ipv6Addr::LOCALHOST, 60),
            ],
        );
        let addresses = parse_response(&name, RecordType::A, &response).expect("a response parses");
        assert_eq!(addresses.len(), 2);
        assert_eq!(addresses[0].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
        assert_eq!(addresses[0].ttl_seconds, 120);
        assert_eq!(addresses[1].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 8)));
        assert_eq!(addresses[1].ttl_seconds, 300);

        let (name6, query6) = query_for("www.example.test", RecordType::AAAA);
        let response6 = response_for(
            &query6,
            vec![
                aaaa_record(&name6, "2001:db8::7".parse().unwrap(), 900),
                aaaa_record(&name6, "2001:db8::8".parse().unwrap(), u32::MAX),
            ],
        );
        let addresses6 =
            parse_response(&name6, RecordType::AAAA, &response6).expect("aaaa response parses");
        assert_eq!(addresses6.len(), 2);
        assert_eq!(addresses6[0].ip, "2001:db8::7".parse::<IpAddr>().unwrap());
        assert_eq!(addresses6[0].ttl_seconds, 900);
        assert_eq!(addresses6[1].ttl_seconds, MAX_RECORD_TTL_SECONDS);
    }

    #[test]
    fn accepts_address_records_belonging_to_a_cname_target() {
        let (name, query) = query_for("www.example.test", RecordType::A);
        let target = Name::from_ascii("edge.example.test.").unwrap();
        let response = response_for(
            &query,
            vec![
                Record::from_rdata(
                    name.clone(),
                    60,
                    RData::CNAME(hickory_proto::rr::rdata::CNAME(target.clone())),
                ),
                a_record(&target, Ipv4Addr::new(192, 0, 2, 9), 60),
            ],
        );
        let addresses = parse_response(&name, RecordType::A, &response).expect("cname chain");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].ip, IpAddr::V4(Ipv4Addr::new(192, 0, 2, 9)));
    }

    #[test]
    fn rejects_mismatched_or_broken_responses() {
        let (name, query) = query_for("www.example.test", RecordType::A);
        let no_records = response_for(&query, vec![]);
        assert_eq!(
            parse_response(&name, RecordType::A, &no_records),
            Err(DnsError::ResolutionFailed)
        );

        let aaaa_only = response_for(&query, vec![aaaa_record(&name, Ipv6Addr::LOCALHOST, 60)]);
        assert_eq!(
            parse_response(&name, RecordType::A, &aaaa_only),
            Err(DnsError::ResolutionFailed)
        );

        // 查询类型与响应中的问题段不一致时拒绝
        // Reject when the record type differs from the question section
        assert_eq!(
            parse_response(&name, RecordType::AAAA, &no_records),
            Err(DnsError::ResolutionFailed)
        );

        let mut wrong_id = response_for(
            &query,
            vec![a_record(&name, Ipv4Addr::new(192, 0, 2, 1), 60)],
        );
        wrong_id[0] = 0x12;
        assert_eq!(
            parse_response(&name, RecordType::A, &wrong_id),
            Err(DnsError::ResolutionFailed)
        );

        let mut truncated = response_for(
            &query,
            vec![a_record(&name, Ipv4Addr::new(192, 0, 2, 1), 60)],
        );
        // 标志位高字节的 TC 位位于第 2 字节的 0x02
        // The TC bit lives in the second header byte as 0x02
        truncated[2] |= 0x02;
        assert_eq!(
            parse_response(&name, RecordType::A, &truncated),
            Err(DnsError::ResolutionFailed)
        );

        let mut server_failure = response_for(
            &query,
            vec![a_record(&name, Ipv4Addr::new(192, 0, 2, 1), 60)],
        );
        server_failure[3] = (server_failure[3] & 0xf0) | 0x02;
        assert_eq!(
            parse_response(&name, RecordType::A, &server_failure),
            Err(DnsError::ResolutionFailed)
        );

        for garbage in [&b""[..], &b"short"[..], &[0u8; 40][..]] {
            assert_eq!(
                parse_response(&name, RecordType::A, garbage),
                Err(DnsError::ResolutionFailed)
            );
        }
    }
}
