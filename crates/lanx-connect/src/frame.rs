//! 长度前缀消息帧（u32 大端长度 + JSON）与 JSON 编解码封装
//! Length-prefixed message frames (u32 big-endian length plus JSON) and JSON encode/decode wrappers

use std::io::{self, Read, Write};

use lanx_proto::{AgentReport, ClientMessage, ServerMessage};

use crate::HARD_MAX_MESSAGE_BYTES;
use crate::error::{ConnectError, io_error};

/// 帧读写失败的原因
/// Reasons frame reads and writes can fail
#[derive(Debug)]
pub(crate) enum FrameError {
    /// 对端关闭连接，或帧体在读完前结束
    /// Peer closed the connection, or the frame body ended early
    Eof,
    /// 底层 I/O 错误
    /// Underlying I/O error
    Io(io::Error),
    /// 声明长度超过上限
    /// Declared length exceeds the limit
    TooLarge,
}

impl FrameError {
    /// 把帧错误转换为对外的连接错误，只保留静态说明
    /// Convert a frame error into a public connection error with static descriptions only
    pub(crate) fn into_connect_error(self, context: &'static str) -> ConnectError {
        match self {
            FrameError::Eof => ConnectError::Io("connection closed by peer"),
            FrameError::Io(error) => io_error(&error, context),
            FrameError::TooLarge => ConnectError::MessageTooLarge,
        }
    }
}

/// 读取 4 字节大端长度并校验上限，prefix 用于已经读出的前 4 字节
/// Read the 4-byte big-endian length and validate the limit; prefix carries 4 bytes already read
pub(crate) fn read_frame_header<R: Read>(
    reader: &mut R,
    prefix: Option<[u8; 4]>,
    max: usize,
) -> Result<usize, FrameError> {
    let mut header = [0u8; 4];
    let mut filled = 0;
    if let Some(bytes) = prefix {
        header = bytes;
        filled = 4;
    }
    while filled < 4 {
        match reader.read(&mut header[filled..]) {
            Ok(0) => return Err(FrameError::Eof),
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(FrameError::Io(error)),
        }
    }
    let length = u32::from_be_bytes(header) as usize;
    if length > max || length > HARD_MAX_MESSAGE_BYTES {
        return Err(FrameError::TooLarge);
    }
    Ok(length)
}

/// 按已校验的长度读取帧体
/// Read the frame body using an already validated length
pub(crate) fn read_frame_payload<R: Read>(
    reader: &mut R,
    length: usize,
) -> Result<Vec<u8>, FrameError> {
    let mut payload = vec![0u8; length];
    if length == 0 {
        return Ok(payload);
    }
    match reader.read_exact(&mut payload) {
        Ok(()) => Ok(payload),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Err(FrameError::Eof),
        Err(error) => Err(FrameError::Io(error)),
    }
}

/// 读取一帧完整消息，帧体上限由调用方给出且不超过硬上限
/// Read one complete framed message; the caller supplies the body limit, which is capped by the hard limit
pub(crate) fn read_frame<R: Read>(
    reader: &mut R,
    prefix: Option<[u8; 4]>,
    max: usize,
) -> Result<Vec<u8>, FrameError> {
    let length = read_frame_header(reader, prefix, max)?;
    read_frame_payload(reader, length)
}

/// 写入一帧消息并刷新，声明长度超过 max 时拒绝且不写出任何字节
/// Write one framed message and flush; a length above max is rejected before any byte is written
pub(crate) fn write_frame<W: Write>(
    writer: &mut W,
    payload: &[u8],
    max: usize,
) -> Result<(), ConnectError> {
    if payload.len() > max
        || payload.len() > HARD_MAX_MESSAGE_BYTES
        || payload.len() > u32::MAX as usize
    {
        return Err(ConnectError::MessageTooLarge);
    }
    let length = u32::try_from(payload.len()).map_err(|_| ConnectError::MessageTooLarge)?;
    writer
        .write_all(&length.to_be_bytes())
        .and_then(|_| writer.write_all(payload))
        .and_then(|_| writer.flush())
        .map_err(|error| io_error(&error, "failed to write a frame"))
}

/// 把客户端消息编码为 JSON 字节并检查上限，失败信息不包含消息内容
/// Encode a client message into JSON bytes and check the limit; failures do not include message content
pub(crate) fn encode_client_message(
    message: &ClientMessage,
    max: usize,
) -> Result<Vec<u8>, ConnectError> {
    let bytes = serde_json::to_vec(message)
        .map_err(|_| ConnectError::Protocol("message encoding failed"))?;
    check_encoded_len(bytes, max)
}

/// 解码客户端消息，失败只返回静态协议错误
/// Decode a client message; failures return only a static protocol error
pub(crate) fn decode_client_message(bytes: &[u8]) -> Result<ClientMessage, ConnectError> {
    serde_json::from_slice(bytes).map_err(|_| ConnectError::Protocol("invalid client message"))
}

/// 把服务端消息编码为 JSON 字节并检查上限
/// Encode a server message into JSON bytes and check the limit
pub(crate) fn encode_server_message(
    message: &ServerMessage,
    max: usize,
) -> Result<Vec<u8>, ConnectError> {
    let bytes = serde_json::to_vec(message)
        .map_err(|_| ConnectError::Protocol("message encoding failed"))?;
    check_encoded_len(bytes, max)
}

/// 解码服务端消息，失败只返回静态协议错误
/// Decode a server message; failures return only a static protocol error
pub(crate) fn decode_server_message(bytes: &[u8]) -> Result<ServerMessage, ConnectError> {
    serde_json::from_slice(bytes).map_err(|_| ConnectError::Protocol("invalid server message"))
}

/// 检查编码后的字节数不超过给定上限与硬上限，超出时返回 MessageTooLarge
/// Check that encoded bytes stay within the given limit and the hard limit, returning MessageTooLarge otherwise
fn check_encoded_len(bytes: Vec<u8>, max: usize) -> Result<Vec<u8>, ConnectError> {
    if bytes.len() > max || bytes.len() > HARD_MAX_MESSAGE_BYTES || bytes.len() > u32::MAX as usize
    {
        return Err(ConnectError::MessageTooLarge);
    }
    Ok(bytes)
}

/// 报告 JSON 的编码与上限检查，供 HTTP 上报使用
/// Encode a report to JSON and check the limit, used by HTTP reporting
pub(crate) fn encode_report(report: &AgentReport, max: usize) -> Result<Vec<u8>, ConnectError> {
    let bytes =
        serde_json::to_vec(report).map_err(|_| ConnectError::Protocol("report encoding failed"))?;
    check_encoded_len(bytes, max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanx_proto::{
        CpuMetrics, DiskMetrics, LoadAvg, MemoryMetrics, Metrics, NetworkMetrics, ProcessMetrics,
        SCHEMA_VERSION, ServiceProbeResult,
    };

    fn sample_report(agent_id: &str) -> AgentReport {
        AgentReport {
            schema_version: SCHEMA_VERSION,
            agent_id: agent_id.to_owned(),
            hostname: "example-host".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            agent_version: "example-version".to_owned(),
            os_name: Some("Example Linux".to_owned()),
            os_version: Some("Example 1".to_owned()),
            cpu_model: Some("Example CPU".to_owned()),
            region: Some("EX".to_owned()),
            public_ip: Some("192.0.2.1".to_owned()),
            egress_ipv4: None,
            egress_ipv6: None,
            timestamp_ms: 1_700_000_000_000,
            metrics: Metrics {
                cpu: CpuMetrics {
                    usage_percent: 12.5,
                    per_core_percent: vec![10.0, 15.0],
                },
                memory: MemoryMetrics {
                    total_bytes: 1024,
                    used_bytes: 512,
                    available_bytes: 512,
                    swap_total_bytes: 0,
                    swap_used_bytes: 0,
                },
                disks: vec![DiskMetrics {
                    name: "example-disk".to_owned(),
                    mount_point: "/".to_owned(),
                    total_bytes: 1024,
                    used_bytes: 512,
                    available_bytes: 512,
                    read_bytes: 0,
                    write_bytes: 0,
                    read_bytes_per_sec: 0.0,
                    write_bytes_per_sec: 0.0,
                }],
                networks: vec![NetworkMetrics {
                    interface: "example0".to_owned(),
                    rx_bytes: 0,
                    tx_bytes: 0,
                    rx_bytes_per_sec: 0.0,
                    tx_bytes_per_sec: 0.0,
                    mac_address: None,
                    ipv4_addrs: Vec::new(),
                    ipv6_addrs: Vec::new(),
                }],
                processes: Some(ProcessMetrics { total: 8 }),
                connections: None,
                load: Some(LoadAvg {
                    one: 0.1,
                    five: 0.2,
                    fifteen: 0.3,
                }),
                uptime_seconds: 10,
            },
            service_results: vec![ServiceProbeResult {
                service_id: "example-service-01".to_owned(),
                ok: false,
                latency_ms: Some(250),
                checked_ms: 1_700_000_000_000,
                message: Some("probe timed out".to_owned()),
            }],
        }
    }

    #[test]
    fn frames_roundtrip_and_reject_oversized_length_before_body() {
        let mut buffer = Vec::new();
        write_frame(&mut buffer, b"example", 16).expect("write frame within limit");
        assert_eq!(&buffer[..4], &7u32.to_be_bytes());
        assert_eq!(
            read_frame(&mut buffer.as_slice(), None, 16).expect("read frame"),
            b"example"
        );

        let mut oversized = Vec::new();
        oversized.extend_from_slice(&5u32.to_be_bytes());
        let error =
            read_frame(&mut oversized.as_slice(), None, 4).expect_err("reject oversized length");
        assert!(matches!(error, FrameError::TooLarge));

        let mut too_large_write = Vec::new();
        assert_eq!(
            write_frame(&mut too_large_write, b"example", 4).unwrap_err(),
            ConnectError::MessageTooLarge
        );
        assert!(too_large_write.is_empty());
    }

    #[test]
    fn frame_prefix_and_zero_length_are_handled() {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&3u32.to_be_bytes());
        buffer.extend_from_slice(b"abc");
        let mut payload_reader: &[u8] = b"abc";
        let payload =
            read_frame(&mut payload_reader, Some([0, 0, 0, 3]), 8).expect("read with prefix");
        assert_eq!(payload, b"abc");

        let mut empty: &[u8] = &[0, 0, 0, 0];
        assert_eq!(
            read_frame(&mut empty, None, 8).expect("zero length frame"),
            Vec::<u8>::new()
        );

        let mut truncated: &[u8] = &[0, 0, 0, 4, b'a'];
        assert!(matches!(
            read_frame(&mut truncated, None, 8),
            Err(FrameError::Eof)
        ));
        let mut eof: &[u8] = &[];
        assert!(matches!(
            read_frame(&mut eof, None, 8),
            Err(FrameError::Eof)
        ));
    }

    #[test]
    fn client_and_server_messages_roundtrip() {
        let report = sample_report("example-agent-01");
        let auth = ClientMessage::auth("example-agent-01", "example-token");
        let encoded = encode_client_message(&auth, 1024).expect("encode auth");
        let decoded = decode_client_message(&encoded).expect("decode auth");
        assert_eq!(decoded, auth);

        let report_message = ClientMessage::report(report.clone());
        let encoded = encode_client_message(&report_message, 4096).expect("encode report");
        let decoded = decode_client_message(&encoded).expect("decode report");
        assert_eq!(decoded, report_message);

        let ack = ServerMessage::Ack(lanx_proto::Ack::ok_with_actions(
            1_700_000_000_000,
            vec![crate::test_support::example_action("example-service-01")],
            7,
        ));
        let encoded = encode_server_message(&ack, 2048).expect("encode ack");
        assert_eq!(decode_server_message(&encoded).expect("decode ack"), ack);
    }

    #[test]
    fn legacy_report_json_without_new_metrics_fields_decodes() {
        let legacy = br#"{"type":"report","report":{"schema_version":1,"agent_id":"example-agent-01","hostname":"example-host","os":"linux","arch":"x86_64","agent_version":"example-version","timestamp_ms":1700000000000,"metrics":{"cpu":{"usage_percent":0.0},"memory":{"total_bytes":0,"used_bytes":0,"available_bytes":0,"swap_total_bytes":0,"swap_used_bytes":0},"disks":[],"networks":[],"gpus":[],"processes":{"total":0,"top":[]},"uptime_seconds":1}}}"#;
        let message =
            decode_client_message(legacy).expect("legacy report json should still decode");
        let ClientMessage::Report { report } = message else {
            panic!("expected a report message");
        };
        assert_eq!(report.agent_id, "example-agent-01");
        assert!(report.os_name.is_none());
        assert!(report.os_version.is_none());
        assert!(report.cpu_model.is_none());
        assert!(report.region.is_none());
        assert!(report.public_ip.is_none());
        assert!(report.service_results.is_empty());
        assert!(report.validate().is_ok());
    }

    #[test]
    fn invalid_json_maps_to_static_protocol_error() {
        let error =
            decode_client_message(b"{\"type\":\"auth\",\"token\":\"example-secret\"}").unwrap_err();
        assert_eq!(error, ConnectError::Protocol("invalid client message"));
        assert!(!error.to_string().contains("example-secret"));
        let error = decode_server_message(b"not json").unwrap_err();
        assert_eq!(error, ConnectError::Protocol("invalid server message"));
    }

    #[test]
    fn encode_enforces_message_limit() {
        let report = sample_report("example-agent-01");
        let message = ClientMessage::report(report);
        let encoded = encode_client_message(&message, 100_000).expect("encode within limit");
        assert!(encoded.len() > 100);
        let error = encode_client_message(&message, encoded.len() - 1).unwrap_err();
        assert_eq!(error, ConnectError::MessageTooLarge);
    }
}
