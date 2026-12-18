//! 协议类型序列化、校验与鉴权辅助函数的测试
//! Tests for protocol serialization, validation and authentication helpers

use lanx_proto::{
    Ack, AgentReport, ClientMessage, ConnectionMetrics, CpuMetrics, DiskMetrics, LoadAvg,
    MAX_CPU_CORES, MAX_DISKS, MAX_SERVICE_ACTIONS, MAX_SERVICE_LATENCY_MS, MAX_SERVICE_RESULTS,
    MemoryMetrics, Metrics, NetworkMetrics, ProcessMetrics, SCHEMA_VERSION, ServerMessage,
    ServiceAction, ServiceProbeResult, ValidationError, bearer_header_value, constant_time_eq,
    constant_time_eq_digest, is_valid_agent_id, is_valid_service_id, is_valid_token,
    parse_bearer_header_value, token_digest,
};

fn sample_report() -> AgentReport {
    AgentReport {
        schema_version: SCHEMA_VERSION,
        agent_id: "example-agent-01".to_owned(),
        hostname: "example-host".to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        agent_version: "example-version".to_owned(),
        os_name: Some("Example OS".to_owned()),
        os_version: Some("1.0".to_owned()),
        cpu_model: Some("Example CPU".to_owned()),
        region: Some("US".to_owned()),
        public_ip: Some("192.0.2.10".to_owned()),
        egress_ipv4: None,
        egress_ipv6: None,
        timestamp_ms: 1_700_000_000_000,
        metrics: Metrics {
            cpu: CpuMetrics {
                usage_percent: 12.5,
                per_core_percent: vec![10.0, 15.0],
            },
            memory: MemoryMetrics {
                total_bytes: 8 * 1024 * 1024 * 1024,
                used_bytes: 2 * 1024 * 1024 * 1024,
                available_bytes: 6 * 1024 * 1024 * 1024,
                swap_total_bytes: 1024 * 1024 * 1024,
                swap_used_bytes: 0,
            },
            disks: vec![DiskMetrics {
                name: "example-disk".to_owned(),
                mount_point: "/".to_owned(),
                total_bytes: 100_000_000_000,
                used_bytes: 40_000_000_000,
                available_bytes: 60_000_000_000,
                read_bytes: 1_000_000,
                write_bytes: 2_000_000,
                read_bytes_per_sec: 1024.0,
                write_bytes_per_sec: 2048.0,
            }],
            networks: vec![NetworkMetrics {
                interface: "example0".to_owned(),
                rx_bytes: 10_000,
                tx_bytes: 20_000,
                rx_bytes_per_sec: 100.0,
                tx_bytes_per_sec: 200.0,
                mac_address: None,
                ipv4_addrs: Vec::new(),
                ipv6_addrs: Vec::new(),
            }],
            processes: Some(ProcessMetrics { total: 128 }),
            connections: Some(ConnectionMetrics { tcp: 12, udp: 4 }),
            load: Some(LoadAvg {
                one: 0.5,
                five: 0.4,
                fifteen: 0.3,
            }),
            uptime_seconds: 86_400,
        },
        service_results: vec![ServiceProbeResult {
            service_id: "svc-example".to_owned(),
            ok: true,
            latency_ms: Some(12),
            checked_ms: 1_700_000_000_000,
            message: None,
        }],
    }
}

#[test]
fn report_roundtrips_through_json() {
    let report = sample_report();
    let encoded = serde_json::to_string(&report).expect("serialize report");
    let decoded: AgentReport = serde_json::from_str(&encoded).expect("deserialize report");
    assert_eq!(report, decoded);
    assert_eq!(report.validate(), Ok(()));
}

#[test]
fn report_validation_rejects_invalid_values() {
    let mut report = sample_report();
    report.metrics.cpu.usage_percent = f64::NAN;
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("cpu.usage_percent")
    );

    let mut report = sample_report();
    report.metrics.memory.used_bytes = report.metrics.memory.total_bytes + 1;
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("memory.used_bytes")
    );

    let mut report = sample_report();
    report.agent_id = "example agent".to_owned();
    assert_eq!(report.validate().map_err(|e| e.field()), Err("agent_id"));

    let mut report = sample_report();
    report.metrics.networks[0].interface = "example\n".to_owned();
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("networks.interface")
    );

    let mut report = sample_report();
    report.metrics.disks[0].read_bytes_per_sec = -1.0;
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("disks.read_bytes_per_sec")
    );

    let mut report = sample_report();
    report.schema_version = SCHEMA_VERSION + 1;
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("schema_version")
    );
}

#[test]
fn report_validation_rejects_oversized_collections() {
    let mut report = sample_report();
    report.metrics.cpu.per_core_percent = vec![0.0; MAX_CPU_CORES + 1];
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("cpu.per_core_percent")
    );

    let mut report = sample_report();
    let disk = report.metrics.disks[0].clone();
    report.metrics.disks = vec![disk; MAX_DISKS + 1];
    assert_eq!(report.validate().map_err(|e| e.field()), Err("disks"));

    let mut report = sample_report();
    let result = report.service_results[0].clone();
    report.service_results = vec![result; MAX_SERVICE_RESULTS + 1];
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("service_results")
    );
}

#[test]
fn report_validation_checks_service_results() {
    let mut report = sample_report();
    report.service_results[0].service_id = "bad id".to_owned();
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("service_results.service_id")
    );

    let mut report = sample_report();
    report.service_results[0].latency_ms = Some(MAX_SERVICE_LATENCY_MS + 1);
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("service_results.latency_ms")
    );

    let mut report = sample_report();
    report.service_results[0].checked_ms = 0;
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("service_results.checked_ms")
    );

    let mut report = sample_report();
    report.service_results[0].message = Some("m".repeat(65));
    assert_eq!(
        report.validate().map_err(|e| e.field()),
        Err("service_results.message")
    );
}

#[test]
fn action_validation_checks_fields_and_limits() {
    let action = ServiceAction {
        id: "svc-example".to_owned(),
        name: "Example".to_owned(),
        kind: "https".to_owned(),
        target: "https://example.com".to_owned(),
        interval_seconds: 60,
        timeout_ms: 3000,
    };
    assert_eq!(action.validate(), Ok(()));

    let mut bad = action.clone();
    bad.kind = "udp".to_owned();
    assert_eq!(bad.validate().map_err(|e| e.field()), Err("actions.kind"));

    let mut bad = action.clone();
    bad.interval_seconds = 4;
    assert_eq!(
        bad.validate().map_err(|e| e.field()),
        Err("actions.interval_seconds")
    );

    let mut bad = action.clone();
    bad.timeout_ms = 30_001;
    assert_eq!(
        bad.validate().map_err(|e| e.field()),
        Err("actions.timeout_ms")
    );

    let mut bad = action;
    bad.target = "example\n".to_owned();
    assert_eq!(bad.validate().map_err(|e| e.field()), Err("actions.target"));
}

#[test]
fn service_id_rules_accept_expected_values() {
    for value in ["example", "svc-0123456789ab", "A1._-"] {
        assert!(is_valid_service_id(value), "{value}");
    }
    for value in ["", "-example", "example/other", "example id"] {
        assert!(!is_valid_service_id(value), "{value}");
    }
}

#[test]
fn old_report_json_without_monitoring_fields_still_validates() {
    let mut value = serde_json::to_value(sample_report()).expect("serialize report");
    let metrics = value
        .get_mut("metrics")
        .and_then(|value| value.as_object_mut())
        .expect("metrics object");
    assert!(metrics.remove("processes").is_some());
    assert!(metrics.remove("connections").is_some());
    let report = value.as_object_mut().expect("report object");
    for field in [
        "os_name",
        "os_version",
        "cpu_model",
        "region",
        "public_ip",
        "service_results",
    ] {
        assert!(report.remove(field).is_some(), "{field}");
    }

    let decoded: AgentReport = serde_json::from_value(value).expect("deserialize old report");
    assert!(decoded.metrics.processes.is_none());
    assert!(decoded.metrics.connections.is_none());
    assert!(decoded.os_name.is_none());
    assert!(decoded.os_version.is_none());
    assert!(decoded.cpu_model.is_none());
    assert!(decoded.region.is_none());
    assert!(decoded.public_ip.is_none());
    assert!(decoded.service_results.is_empty());
    assert_eq!(decoded.validate(), Ok(()));
}

#[test]
fn ack_actions_are_optional_in_old_json_and_serialized_when_present() {
    let legacy: Ack =
        serde_json::from_str("{\"ok\":true,\"server_time_ms\":1000}").expect("legacy ack");
    assert!(legacy.actions.is_empty());
    assert_eq!(legacy.actions_revision, 0);

    let action = ServiceAction {
        id: "svc-example".to_owned(),
        name: "Example".to_owned(),
        kind: "tcp".to_owned(),
        target: "example.com:443".to_owned(),
        interval_seconds: 60,
        timeout_ms: 3000,
    };
    let ack = Ack::ok_with_actions(2000, vec![action.clone()], 7);
    assert_eq!(ack.validate(), Ok(()));
    let json = serde_json::to_value(&ack).expect("serialize ack");
    assert_eq!(
        json.get("actions_revision"),
        Some(&serde_json::Value::from(7))
    );
    assert!(json.get("actions").is_some_and(serde_json::Value::is_array));

    let oversized = Ack::ok_with_actions(2000, vec![action; MAX_SERVICE_ACTIONS + 1], 8);
    assert_eq!(oversized.validate().map_err(|e| e.field()), Err("actions"));
}

#[test]
fn agent_id_rules_accept_expected_values() {
    for value in ["example", "example-agent", "example_agent.01", "A1"] {
        assert!(is_valid_agent_id(value), "{value}");
    }
    for value in ["", "-example", ".example", "example/other", "example agent"] {
        assert!(!is_valid_agent_id(value), "{value}");
    }
}

#[test]
fn client_auth_debug_redacts_token() {
    let message = ClientMessage::auth("example-agent-01", "example-token");
    let rendered = format!("{message:?}");
    assert!(rendered.contains("example-agent-01"));
    assert!(!rendered.contains("example-token"));

    let json = serde_json::to_value(&message).expect("serialize auth message");
    assert_eq!(json["type"], "auth");
    assert_eq!(json["agent_id"], "example-agent-01");
    assert_eq!(json["token"], "example-token");
}

#[test]
fn connection_messages_roundtrip() {
    let report_message = ClientMessage::report(sample_report());
    let json = serde_json::to_string(&report_message).expect("serialize report message");
    assert!(json.contains("\"type\":\"report\""));
    let decoded: ClientMessage = serde_json::from_str(&json).expect("deserialize report message");
    assert_eq!(decoded, report_message);

    let server_message = ServerMessage::Ack(Ack::ok(1_700_000_000_000));
    let json = serde_json::to_string(&server_message).expect("serialize ack message");
    assert!(json.contains("\"type\":\"ack\""));
    let decoded: ServerMessage = serde_json::from_str(&json).expect("deserialize ack message");
    assert_eq!(decoded, server_message);

    let server_message = ServerMessage::Auth(Ack::err(1_700_000_000_000, "unauthorized"));
    let json = serde_json::to_string(&server_message).expect("serialize auth error message");
    assert!(json.contains("\"type\":\"auth\""));
    assert!(json.contains("\"ok\":false"));
    let decoded: ServerMessage = serde_json::from_str(&json).expect("deserialize auth message");
    assert_eq!(decoded, server_message);
}

#[test]
fn bearer_helpers_parse_expected_forms() {
    assert_eq!(bearer_header_value("example-token"), "Bearer example-token");
    assert_eq!(
        parse_bearer_header_value("Bearer example-token"),
        Some("example-token")
    );
    assert_eq!(
        parse_bearer_header_value("bearer example-token"),
        Some("example-token")
    );
    assert_eq!(parse_bearer_header_value("Basic example-token"), None);
    assert_eq!(parse_bearer_header_value("Bearer "), None);
    assert_eq!(parse_bearer_header_value("Bearer"), None);
}

#[test]
fn validation_error_displays_field_and_reason() {
    let error = ValidationError::new("cpu.usage_percent", "must be finite");
    assert_eq!(error.field(), "cpu.usage_percent");
    assert!(error.to_string().contains("cpu.usage_percent"));
}

#[test]
fn constant_time_eq_matches_expected_results() {
    assert!(constant_time_eq(b"example-token", b"example-token"));
    assert!(!constant_time_eq(b"example-token", b"example-tokeN"));
    assert!(!constant_time_eq(b"example-token", b"example-token-extra"));
    assert!(constant_time_eq(b"", b""));
}

#[test]
fn token_rules_require_sufficient_length_and_visible_ascii() {
    let valid = "example-token-0123456789abcdef0123456789abcdef";
    assert!(is_valid_token(valid));
    assert!(!is_valid_token("short-token"));
    assert!(!is_valid_token(&"a".repeat(lanx_proto::MIN_TOKEN_LEN - 1)));
    assert!(!is_valid_token(&"a".repeat(lanx_proto::MAX_TOKEN_LEN + 1)));
    assert!(!is_valid_token(
        "example-token-0123456789abcdef0123456789\nabcdef"
    ));
    assert!(!is_valid_token(
        "example-token-0123456789abcdef0123456789 abcdef"
    ));
    assert!(is_valid_token(&"a".repeat(lanx_proto::MAX_TOKEN_LEN)));
}

#[test]
fn token_digests_compare_in_constant_time() {
    let left = token_digest("example-token-0123456789abcdef0123456789abcdef");
    let same = token_digest("example-token-0123456789abcdef0123456789abcdef");
    let other = token_digest("example-token-0123456789abcdef0123456789abcdeX");
    assert_eq!(left.len(), 32);
    assert!(constant_time_eq_digest(&left, &same));
    assert!(!constant_time_eq_digest(&left, &other));
    assert!(constant_time_eq(
        b"example-token-0123456789abcdef0123456789abcdef",
        b"example-token-0123456789abcdef0123456789abcdef"
    ));
}
