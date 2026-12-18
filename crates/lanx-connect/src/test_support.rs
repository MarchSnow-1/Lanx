//! 单元测试共用的示例数据：合法与错误的 token 以及一份合法的示例上报
//! Shared unit test data: valid and wrong tokens plus one valid example report

use lanx_proto::{
    AgentReport, CpuMetrics, DiskMetrics, LoadAvg, MemoryMetrics, Metrics, NetworkMetrics,
    ProcessMetrics, SCHEMA_VERSION, ServiceAction, ServiceProbeResult,
};

/// 测试用合法 token，长度超过最小要求且只含可见 ASCII
/// Valid test token whose length exceeds the minimum and which contains only visible ASCII
pub(crate) fn valid_token() -> String {
    "example-token-0123456789abcdef0123456789abcdef".to_owned()
}

/// 测试用错误 token，格式合法但与正确值不同
/// Wrong test token with a valid format that differs from the correct value
pub(crate) fn wrong_token() -> String {
    "example-wrong-0123456789abcdef0123456789abcdef".to_owned()
}

/// 构造一条字段均满足协议上限的示例探测动作
/// Build one example probe action whose fields satisfy the protocol limits
pub(crate) fn example_action(id: &str) -> ServiceAction {
    ServiceAction {
        id: id.to_owned(),
        name: format!("Example Service {id}"),
        kind: "https".to_owned(),
        target: "https://example.com/health".to_owned(),
        interval_seconds: 60,
        timeout_ms: 3000,
    }
}

/// 构造一份所有字段都合法的示例上报
/// Build an example report whose fields are all valid
pub(crate) fn sample_report(agent_id: &str) -> AgentReport {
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
            processes: Some(ProcessMetrics { total: 24 }),
            connections: None,
            load: Some(LoadAvg {
                one: 0.5,
                five: 0.4,
                fifteen: 0.3,
            }),
            uptime_seconds: 86_400,
        },
        service_results: vec![ServiceProbeResult {
            service_id: "example-service-01".to_owned(),
            ok: true,
            latency_ms: Some(42),
            checked_ms: 1_700_000_000_000,
            message: None,
        }],
    }
}
