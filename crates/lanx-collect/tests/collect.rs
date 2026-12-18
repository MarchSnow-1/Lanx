//! Collector 公共接口的本机集成测试
//! On-machine integration tests for the public Collector API

use std::thread;
use std::time::Duration;

use lanx_collect::{Collector, hostname};
use lanx_proto::{AgentReport, Metrics, SCHEMA_VERSION};

/// 采样窗口，需大于 sysinfo 的最小 CPU 刷新间隔
/// Sampling window, larger than the minimum CPU refresh interval of sysinfo
const SAMPLE_WINDOW: Duration = Duration::from_millis(250);

fn wrap_metrics(metrics: Metrics) -> AgentReport {
    AgentReport {
        schema_version: SCHEMA_VERSION,
        agent_id: "example-agent-01".to_owned(),
        hostname: hostname(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        agent_version: "example-version".to_owned(),
        os_name: None,
        os_version: None,
        cpu_model: None,
        region: None,
        public_ip: None,
        egress_ipv4: None,
        egress_ipv6: None,
        timestamp_ms: 1_700_000_000_000,
        metrics,
        service_results: Vec::new(),
    }
}

fn assert_finite_non_negative(value: f64, label: &str) {
    assert!(value.is_finite(), "{label} should be finite, got {value}");
    assert!(value >= 0.0, "{label} should be non-negative, got {value}");
}

fn assert_monitoring_metrics(metrics: &Metrics) {
    if let Some(processes) = &metrics.processes {
        assert!(processes.total > 0, "process total should be positive");
    }
}

#[test]
fn collector_reports_valid_metrics_on_this_machine() {
    let mut collector = Collector::new();
    thread::sleep(SAMPLE_WINDOW);
    let report = wrap_metrics(collector.collect());
    report
        .validate()
        .expect("collected metrics should pass AgentReport validation");
    let metrics = report.metrics;

    assert!(
        metrics.memory.total_bytes > 0,
        "memory total should be positive"
    );
    assert!(metrics.uptime_seconds > 0, "uptime should be positive");
    assert!(!metrics.disks.is_empty(), "disk list should not be empty");

    assert!(metrics.cpu.usage_percent.is_finite());
    assert!((0.0..=100.0).contains(&metrics.cpu.usage_percent));
    for percent in &metrics.cpu.per_core_percent {
        assert!(percent.is_finite(), "per-core usage should be finite");
        assert!((0.0..=100.0).contains(percent));
    }

    let memory = &metrics.memory;
    assert!(memory.used_bytes <= memory.total_bytes);
    assert!(memory.available_bytes <= memory.total_bytes);
    assert!(memory.swap_used_bytes <= memory.swap_total_bytes);

    for disk in &metrics.disks {
        assert!(disk.used_bytes <= disk.total_bytes);
        assert!(disk.available_bytes <= disk.total_bytes);
        assert_finite_non_negative(disk.read_bytes_per_sec, "disk read rate");
        assert_finite_non_negative(disk.write_bytes_per_sec, "disk write rate");
    }

    for network in &metrics.networks {
        assert_finite_non_negative(network.rx_bytes_per_sec, "network rx rate");
        assert_finite_non_negative(network.tx_bytes_per_sec, "network tx rate");
    }

    assert_monitoring_metrics(&metrics);
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        let processes = metrics
            .processes
            .as_ref()
            .expect("process metrics should be available on supported platforms");
        assert!(processes.total > 0, "process total should be positive");
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    assert!(
        metrics.connections.is_some(),
        "connection counts should be available on Linux and Windows"
    );

    #[cfg(not(unix))]
    assert!(
        metrics.load.is_none(),
        "load average should be absent on non-Unix platforms"
    );
    #[cfg(unix)]
    if let Some(load) = &metrics.load {
        for value in [load.one, load.five, load.fifteen] {
            assert_finite_non_negative(value, "load average");
        }
    }
}

#[test]
fn consecutive_collections_stay_valid() {
    let mut collector = Collector::new();
    for _ in 0..2 {
        thread::sleep(SAMPLE_WINDOW);
        let report = wrap_metrics(collector.collect());
        report
            .validate()
            .expect("consecutive collection should pass AgentReport validation");
        for disk in &report.metrics.disks {
            assert_finite_non_negative(disk.read_bytes_per_sec, "disk read rate");
            assert_finite_non_negative(disk.write_bytes_per_sec, "disk write rate");
        }
        for network in &report.metrics.networks {
            assert_finite_non_negative(network.rx_bytes_per_sec, "network rx rate");
            assert_finite_non_negative(network.tx_bytes_per_sec, "network tx rate");
        }
        assert_monitoring_metrics(&report.metrics);
    }
}

#[test]
fn immediate_collect_after_new_stays_valid() {
    let mut collector = Collector::new();
    let report = wrap_metrics(collector.collect());
    report
        .validate()
        .expect("immediate collection should pass AgentReport validation");
    for percent in &report.metrics.cpu.per_core_percent {
        assert!(percent.is_finite());
        assert!((0.0..=100.0).contains(percent));
    }
    for disk in &report.metrics.disks {
        assert_finite_non_negative(disk.read_bytes_per_sec, "disk read rate");
        assert_finite_non_negative(disk.write_bytes_per_sec, "disk write rate");
    }
    for network in &report.metrics.networks {
        assert_finite_non_negative(network.rx_bytes_per_sec, "network rx rate");
        assert_finite_non_negative(network.tx_bytes_per_sec, "network tx rate");
    }
    assert_monitoring_metrics(&report.metrics);
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn connection_counts_include_bound_sockets() {
    let tcp_listener =
        std::net::TcpListener::bind("127.0.0.1:0").expect("bind example TCP listener");
    let udp_socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind example UDP socket");

    let mut collector = Collector::new();
    thread::sleep(SAMPLE_WINDOW);
    let report = wrap_metrics(collector.collect());
    report
        .validate()
        .expect("connection counts should pass AgentReport validation");
    let connections = report
        .metrics
        .connections
        .expect("connection counts should be available");
    assert!(connections.tcp >= 1, "bound TCP listener should be counted");
    assert!(connections.udp >= 1, "bound UDP socket should be counted");

    drop(tcp_listener);
    drop(udp_socket);
}

#[test]
fn hostname_is_usable_in_reports() {
    let name = hostname();
    assert!(!name.is_empty(), "hostname should not be empty");
    assert!(
        name.len() <= lanx_proto::MAX_HOSTNAME_LEN,
        "hostname should fit the report limit"
    );
    assert!(
        !name.chars().any(char::is_control),
        "hostname should not contain control characters"
    );
}

#[test]
fn host_details_are_bounded_and_clean() {
    let collector = Collector::new();
    let details = collector.host_details();
    if let Some(os_name) = &details.os_name {
        assert!(!os_name.is_empty());
        assert!(os_name.len() <= lanx_proto::MAX_OS_NAME_LEN);
        assert!(!os_name.chars().any(char::is_control));
    }
    if let Some(os_version) = &details.os_version {
        assert!(!os_version.is_empty());
        assert!(os_version.len() <= lanx_proto::MAX_OS_VERSION_LEN);
        assert!(!os_version.chars().any(char::is_control));
    }
    if let Some(cpu_model) = &details.cpu_model {
        assert!(!cpu_model.is_empty());
        assert!(cpu_model.len() <= lanx_proto::MAX_CPU_MODEL_LEN);
        assert!(!cpu_model.chars().any(char::is_control));
    }
}
