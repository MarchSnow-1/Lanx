//! 采集指标数据结构与校验规则
//! Metric data structures and validation rules

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::SCHEMA_VERSION;

/// 单个上报中允许的最大磁盘条目数
/// Maximum number of disk entries allowed in one report
pub const MAX_DISKS: usize = 1024;
/// 单个上报中允许的最大网卡条目数
/// Maximum number of network interfaces allowed in one report
pub const MAX_NETWORK_INTERFACES: usize = 1024;
/// 单个上报中允许的最大 CPU 核心数
/// Maximum number of CPU cores allowed in one report
pub const MAX_CPU_CORES: usize = 4096;
/// agent_id 的最大字节长度
/// Maximum byte length of an agent_id
pub const MAX_AGENT_ID_LEN: usize = 128;
/// 主机名的最大字节长度
/// Maximum byte length of a hostname
pub const MAX_HOSTNAME_LEN: usize = 255;
/// 操作系统名的最大字节长度
/// Maximum byte length of an OS name
pub const MAX_OS_LEN: usize = 32;
/// CPU 架构名的最大字节长度
/// Maximum byte length of an architecture name
pub const MAX_ARCH_LEN: usize = 32;
/// agent 版本号的最大字节长度
/// Maximum byte length of an agent version
pub const MAX_VERSION_LEN: usize = 64;
/// 磁盘设备名的最大字节长度
/// Maximum byte length of a disk name
pub const MAX_DISK_NAME_LEN: usize = 256;
/// 挂载点的最大字节长度
/// Maximum byte length of a mount point
pub const MAX_MOUNT_POINT_LEN: usize = 1024;
/// 网卡名的最大字节长度
/// Maximum byte length of a network interface name
pub const MAX_INTERFACE_LEN: usize = 128;
/// MAC 地址的最大字节长度
/// Maximum byte length of a MAC address
pub const MAX_MAC_ADDRESS_LEN: usize = 32;
/// 单张网卡每个协议族允许的最大 IP 数量
/// Maximum number of IP addresses per address family on one network interface
pub const MAX_NIC_IPS: usize = 64;
/// 出口 IP 字面量的最大字节长度
/// Maximum byte length of an egress IP literal
pub const MAX_EGRESS_IP_LEN: usize = 45;
/// 操作系统全名的最大字节长度
/// Maximum byte length of the full operating system name
pub const MAX_OS_NAME_LEN: usize = 128;
/// 操作系统版本的最大字节长度
/// Maximum byte length of the operating system version
pub const MAX_OS_VERSION_LEN: usize = 128;
/// CPU 型号名的最大字节长度
/// Maximum byte length of the CPU model name
pub const MAX_CPU_MODEL_LEN: usize = 256;
/// 地区代码的最大字节长度
/// Maximum byte length of a region code
pub const MAX_REGION_LEN: usize = 8;
/// 单个上报中允许的最大服务探测结果数
/// Maximum number of service probe results in one report
pub const MAX_SERVICE_RESULTS: usize = 256;
/// 服务 id 的最大字节长度
/// Maximum byte length of a service id
pub const MAX_SERVICE_ID_LEN: usize = 64;
/// 服务名称的最大字节长度
/// Maximum byte length of a service name
pub const MAX_SERVICE_NAME_LEN: usize = 128;
/// 服务目标的最大字节长度
/// Maximum byte length of a service target
pub const MAX_SERVICE_TARGET_LEN: usize = 512;
/// 服务探测说明的最大字节长度
/// Maximum byte length of a service probe message
pub const MAX_SERVICE_MESSAGE_LEN: usize = 64;
/// 服务延迟允许的最大毫秒数
/// Maximum allowed service latency in milliseconds
pub const MAX_SERVICE_LATENCY_MS: u64 = 600_000;
/// 一次确认中允许携带的最大服务动作数
/// Maximum number of service actions carried by one acknowledgement
pub const MAX_SERVICE_ACTIONS: usize = 256;
/// 服务探测间隔允许的最小秒数
/// Minimum allowed seconds between service probes
pub const MIN_SERVICE_INTERVAL_SECONDS: u32 = 5;
/// 服务探测间隔允许的最大秒数
/// Maximum allowed seconds between service probes
pub const MAX_SERVICE_INTERVAL_SECONDS: u32 = 86_400;
/// 服务探测超时允许的最小毫秒数
/// Minimum allowed service probe timeout in milliseconds
pub const MIN_SERVICE_TIMEOUT_MS: u32 = 500;
/// 服务探测超时允许的最大毫秒数
/// Maximum allowed service probe timeout in milliseconds
pub const MAX_SERVICE_TIMEOUT_MS: u32 = 30_000;

/// 一次待上报的 agent 快照
/// One agent snapshot ready to be reported
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentReport {
    /// 上报所遵循的协议版本
    /// Protocol version this report follows
    pub schema_version: u16,
    /// agent 的唯一标识，只允许字母、数字、点、下划线和连字符
    /// Unique agent identifier; only letters, digits, dot, underscore and hyphen are allowed
    pub agent_id: String,
    /// 被采集主机的主机名
    /// Hostname of the monitored host
    pub hostname: String,
    /// 操作系统类型，例如 linux、macos、windows
    /// Operating system kind such as linux, macos or windows
    pub os: String,
    /// CPU 架构，例如 x86_64、aarch64
    /// CPU architecture such as x86_64 or aarch64
    pub arch: String,
    /// Lanx Agent 自身版本
    /// Lanx Agent version
    pub agent_version: String,
    /// 操作系统全名，未上报时为 None
    /// Full operating system name, or None when it is not reported
    #[serde(default)]
    pub os_name: Option<String>,
    /// 操作系统版本，未上报时为 None
    /// Operating system version, or None when it is not reported
    #[serde(default)]
    pub os_version: Option<String>,
    /// CPU 型号名，未上报时为 None
    /// CPU model name, or None when it is not reported
    #[serde(default)]
    pub cpu_model: Option<String>,
    /// 大写字母数字的地区代码，未上报时为 None
    /// Uppercase alphanumeric region code, or None when it is not reported
    #[serde(default)]
    pub region: Option<String>,
    /// 公网 IP 字面量，未获取到时为 None
    /// Public IP literal, or None when it cannot be obtained
    #[serde(default)]
    pub public_ip: Option<String>,
    /// 出口 IPv4 字面量，未获取到时为 None
    /// Egress IPv4 literal, or None when it cannot be obtained
    #[serde(default)]
    pub egress_ipv4: Option<String>,
    /// 出口 IPv6 字面量，未获取到时为 None
    /// Egress IPv6 literal, or None when it cannot be obtained
    #[serde(default)]
    pub egress_ipv6: Option<String>,
    /// 采集时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the snapshot was taken
    pub timestamp_ms: u64,
    /// 本次采集到的系统指标
    /// System metrics collected for this report
    pub metrics: Metrics,
    /// 本地服务探测结果，未启用服务监控时为空
    /// Local service probe results, empty when service monitoring is not enabled
    #[serde(default)]
    pub service_results: Vec<ServiceProbeResult>,
}

/// 单台主机的系统指标快照
/// A system metrics snapshot for one host
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    /// CPU 占用
    /// CPU usage
    pub cpu: CpuMetrics,
    /// 内存与交换分区
    /// Memory and swap
    pub memory: MemoryMetrics,
    /// 各磁盘的空间与 I/O
    /// Capacity and I/O for each disk
    pub disks: Vec<DiskMetrics>,
    /// 各网卡的流量
    /// Traffic for each network interface
    pub networks: Vec<NetworkMetrics>,
    /// 当前可见的进程总数，平台不支持时为 None
    /// Current visible process count; None when the platform does not support it
    #[serde(default)]
    pub processes: Option<ProcessMetrics>,
    /// 当前可见的 TCP/UDP socket 条目数，平台不支持时为 None
    /// Currently visible TCP/UDP socket entry counts; None when the platform does not support it
    #[serde(default)]
    pub connections: Option<ConnectionMetrics>,
    /// 1、5、15 分钟系统负载，没有该指标的平台上为 None
    /// 1, 5 and 15 minute load averages; None on platforms without this metric
    #[serde(default)]
    pub load: Option<LoadAvg>,
    /// 系统自启动以来的运行时长，单位秒
    /// Time since the system booted, in seconds
    pub uptime_seconds: u64,
}

/// CPU 占用百分比，取值 0 到 100
/// CPU usage percentages in the 0 to 100 range
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuMetrics {
    /// 所有核心合计的占用百分比
    /// Aggregate usage percentage across all cores
    pub usage_percent: f64,
    /// 每个核心的占用百分比，顺序与采集源的顺序一致
    /// Per-core usage percentages in the order reported by the collector
    #[serde(default)]
    pub per_core_percent: Vec<f64>,
}

/// 内存与交换分区容量，单位字节
/// Memory and swap capacity in bytes
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryMetrics {
    /// 物理内存总量
    /// Total physical memory
    pub total_bytes: u64,
    /// 已使用物理内存
    /// Used physical memory
    pub used_bytes: u64,
    /// 仍可分配的物理内存
    /// Physical memory still available for allocation
    pub available_bytes: u64,
    /// 交换分区总量
    /// Total swap space
    pub swap_total_bytes: u64,
    /// 已使用交换分区
    /// Used swap space
    pub swap_used_bytes: u64,
}

/// 单个磁盘的空间与 I/O 指标
/// Capacity and I/O metrics for one disk
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskMetrics {
    /// 磁盘或卷的设备名
    /// Device name of the disk or volume
    pub name: String,
    /// 挂载点，Windows 卷为盘符路径
    /// Mount point; Windows volumes use drive letter paths
    #[serde(default)]
    pub mount_point: String,
    /// 文件系统总容量，单位字节
    /// Total filesystem capacity in bytes
    pub total_bytes: u64,
    /// 已使用容量，单位字节
    /// Used capacity in bytes
    pub used_bytes: u64,
    /// 可用容量，单位字节
    /// Available capacity in bytes
    pub available_bytes: u64,
    /// 累计读取字节数，无法获取时为 0
    /// Cumulative bytes read; 0 when unavailable
    #[serde(default)]
    pub read_bytes: u64,
    /// 累计写入字节数，无法获取时为 0
    /// Cumulative bytes written; 0 when unavailable
    #[serde(default)]
    pub write_bytes: u64,
    /// 采样窗口内的平均读取速率，单位字节每秒
    /// Average read rate over the sample window in bytes per second
    pub read_bytes_per_sec: f64,
    /// 采样窗口内的平均写入速率，单位字节每秒
    /// Average write rate over the sample window in bytes per second
    pub write_bytes_per_sec: f64,
}

impl DiskMetrics {
    /// 计算磁盘总使用率百分比，总容量为 0 时返回 0
    /// Compute the disk usage percentage; returns 0 when total capacity is 0
    pub fn usage_percent(&self) -> f64 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        let percent = self.used_bytes as f64 / self.total_bytes as f64 * 100.0;
        percent.clamp(0.0, 100.0)
    }
}

/// 单个网卡的流量指标
/// Traffic metrics for one network interface
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkMetrics {
    /// 网卡名称
    /// Network interface name
    pub interface: String,
    /// 累计接收字节数
    /// Cumulative bytes received
    pub rx_bytes: u64,
    /// 累计发送字节数
    /// Cumulative bytes transmitted
    pub tx_bytes: u64,
    /// 采样窗口内的平均接收速率，单位字节每秒
    /// Average receive rate over the sample window in bytes per second
    pub rx_bytes_per_sec: f64,
    /// 采样窗口内的平均发送速率，单位字节每秒
    /// Average transmit rate over the sample window in bytes per second
    pub tx_bytes_per_sec: f64,
    /// 网卡 MAC 地址，未获取到时为 None
    /// Network interface MAC address, or None when unavailable
    #[serde(default)]
    pub mac_address: Option<String>,
    /// 网卡分配的 IPv4 地址列表
    /// IPv4 addresses assigned to this network interface
    #[serde(default)]
    pub ipv4_addrs: Vec<String>,
    /// 网卡分配的 IPv6 地址列表
    /// IPv6 addresses assigned to this network interface
    #[serde(default)]
    pub ipv6_addrs: Vec<String>,
}

/// 当前可见的进程总数
/// Current visible process count
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessMetrics {
    /// 当前可见的进程总数
    /// Total number of currently visible processes
    pub total: u32,
}

/// 当前可见的 TCP/UDP socket 条目数
/// Currently visible TCP/UDP socket entry counts
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionMetrics {
    /// TCP socket 条目数
    /// Number of TCP socket entries
    pub tcp: u32,
    /// UDP socket 条目数
    /// Number of UDP socket entries
    pub udp: u32,
}

/// 一次本地服务探测的结果，随上报一起发送
/// Result of one local service probe sent with a report
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProbeResult {
    /// 服务目标 id
    /// Service target id
    pub service_id: String,
    /// 探测是否成功
    /// Whether the probe succeeded
    pub ok: bool,
    /// 探测耗时毫秒数，无法测量时为 None
    /// Probe latency in milliseconds, or None when it cannot be measured
    #[serde(default)]
    pub latency_ms: Option<u64>,
    /// 探测时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the probe ran
    pub checked_ms: u64,
    /// 固定类别的简短说明，成功或无需说明时为 None
    /// Short fixed-category message, or None on success or when no message is needed
    #[serde(default)]
    pub message: Option<String>,
}

impl ServiceProbeResult {
    /// 校验服务 id、延迟上限、探测时刻与说明长度
    /// Validate the service id, latency bound, check time and message length
    pub fn validate(&self) -> Result<(), ValidationError> {
        if !is_valid_service_id(&self.service_id) {
            return Err(ValidationError::new(
                "service_results.service_id",
                "must start with an alphanumeric character and only contain letters, digits, dot, underscore or hyphen",
            ));
        }
        if let Some(latency) = self.latency_ms
            && latency > MAX_SERVICE_LATENCY_MS
        {
            return Err(ValidationError::new(
                "service_results.latency_ms",
                "exceeds the maximum latency",
            ));
        }
        if self.checked_ms == 0 {
            return Err(ValidationError::new(
                "service_results.checked_ms",
                "must be greater than 0",
            ));
        }
        if let Some(message) = &self.message {
            validate_text(
                message,
                "service_results.message",
                MAX_SERVICE_MESSAGE_LEN,
                false,
            )?;
        }
        Ok(())
    }
}

/// 服务端下发给 agent 的探测动作
/// Probe action sent from the server to an agent
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceAction {
    /// 服务目标 id
    /// Service target id
    pub id: String,
    /// 服务显示名称
    /// Service display name
    pub name: String,
    /// 探测类型：http、https、tcp 或 icmp
    /// Probe kind: http, https, tcp or icmp
    pub kind: String,
    /// 探测目标地址
    /// Probe target address
    pub target: String,
    /// 两次探测之间的秒数
    /// Seconds between two probes
    pub interval_seconds: u32,
    /// 单次探测的超时毫秒数
    /// Timeout of one probe in milliseconds
    pub timeout_ms: u32,
}

impl ServiceAction {
    /// 校验 id、名称、类型、目标、间隔与超时
    /// Validate the id, name, kind, target, interval and timeout
    pub fn validate(&self) -> Result<(), ValidationError> {
        if !is_valid_service_id(&self.id) {
            return Err(ValidationError::new(
                "actions.id",
                "must start with an alphanumeric character and only contain letters, digits, dot, underscore or hyphen",
            ));
        }
        validate_text(&self.name, "actions.name", MAX_SERVICE_NAME_LEN, false)?;
        if !matches!(self.kind.as_str(), "http" | "https" | "tcp" | "icmp") {
            return Err(ValidationError::new(
                "actions.kind",
                "must be http, https, tcp or icmp",
            ));
        }
        validate_text(
            &self.target,
            "actions.target",
            MAX_SERVICE_TARGET_LEN,
            false,
        )?;
        if !(MIN_SERVICE_INTERVAL_SECONDS..=MAX_SERVICE_INTERVAL_SECONDS)
            .contains(&self.interval_seconds)
        {
            return Err(ValidationError::new(
                "actions.interval_seconds",
                "is outside the allowed range",
            ));
        }
        if !(MIN_SERVICE_TIMEOUT_MS..=MAX_SERVICE_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(ValidationError::new(
                "actions.timeout_ms",
                "is outside the allowed range",
            ));
        }
        Ok(())
    }
}

/// 系统平均负载
/// System load averages
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoadAvg {
    /// 最近 1 分钟的平均负载
    /// Load average over the last minute
    pub one: f64,
    /// 最近 5 分钟的平均负载
    /// Load average over the last five minutes
    pub five: f64,
    /// 最近 15 分钟的平均负载
    /// Load average over the last fifteen minutes
    pub fifteen: f64,
}

/// 字段校验失败的原因，携带出错字段名与简短说明
/// Why a field failed validation, carrying the field name and a short reason
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    field: &'static str,
    reason: &'static str,
}

impl ValidationError {
    /// 构造一条字段校验错误
    /// Build a field validation error
    pub fn new(field: &'static str, reason: &'static str) -> Self {
        Self { field, reason }
    }

    /// 出错的字段名
    /// Name of the field that failed validation
    pub fn field(&self) -> &'static str {
        self.field
    }

    /// 失败原因
    /// Failure reason
    pub fn reason(&self) -> &'static str {
        self.reason
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid field {}: {}", self.field, self.reason)
    }
}

impl std::error::Error for ValidationError {}

/// 判断 agent_id 是否符合允许的字符与长度规则
/// Check whether an agent_id satisfies the allowed character and length rules
pub fn is_valid_agent_id(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_AGENT_ID_LEN {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// 判断服务 id 是否符合允许的字符与长度规则
/// Check whether a service id satisfies the allowed character and length rules
pub fn is_valid_service_id(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_SERVICE_ID_LEN {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn validate_text(
    value: &str,
    field: &'static str,
    max_len: usize,
    allow_empty: bool,
) -> Result<(), ValidationError> {
    if !allow_empty && value.is_empty() {
        return Err(ValidationError::new(field, "must not be empty"));
    }
    if value.len() > max_len {
        return Err(ValidationError::new(field, "exceeds maximum length"));
    }
    if value.chars().any(char::is_control) {
        return Err(ValidationError::new(field, "contains control characters"));
    }
    Ok(())
}

fn validate_ascii_token(
    value: &str,
    field: &'static str,
    max_len: usize,
) -> Result<(), ValidationError> {
    validate_text(value, field, max_len, false)?;
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(ValidationError::new(
            field,
            "contains unsupported characters",
        ));
    }
    Ok(())
}

fn validate_optional_text(
    value: &Option<String>,
    field: &'static str,
    max_len: usize,
) -> Result<(), ValidationError> {
    match value {
        Some(text) => validate_text(text, field, max_len, false),
        None => Ok(()),
    }
}

fn validate_rate(value: f64, field: &'static str) -> Result<(), ValidationError> {
    if !value.is_finite() || value < 0.0 {
        return Err(ValidationError::new(
            field,
            "must be a finite non-negative number",
        ));
    }
    Ok(())
}

fn validate_percent(value: f64, field: &'static str) -> Result<(), ValidationError> {
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return Err(ValidationError::new(
            field,
            "must be a finite percentage from 0 to 100",
        ));
    }
    Ok(())
}

impl AgentReport {
    /// 校验整份上报的字段范围与长度，服务端在入库前调用
    /// Validate field ranges and lengths of the whole report; the server calls this before storing
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ValidationError::new(
                "schema_version",
                "unsupported protocol version",
            ));
        }
        if !is_valid_agent_id(&self.agent_id) {
            return Err(ValidationError::new(
                "agent_id",
                "must start with an alphanumeric character and only contain letters, digits, dot, underscore or hyphen",
            ));
        }
        validate_text(&self.hostname, "hostname", MAX_HOSTNAME_LEN, false)?;
        validate_ascii_token(&self.os, "os", MAX_OS_LEN)?;
        validate_ascii_token(&self.arch, "arch", MAX_ARCH_LEN)?;
        validate_text(&self.agent_version, "agent_version", MAX_VERSION_LEN, false)?;
        if self.timestamp_ms == 0 {
            return Err(ValidationError::new(
                "timestamp_ms",
                "must be greater than 0",
            ));
        }
        validate_optional_text(&self.os_name, "os_name", MAX_OS_NAME_LEN)?;
        validate_optional_text(&self.os_version, "os_version", MAX_OS_VERSION_LEN)?;
        validate_optional_text(&self.cpu_model, "cpu_model", MAX_CPU_MODEL_LEN)?;
        if let Some(region) = &self.region {
            let valid = (2..=MAX_REGION_LEN).contains(&region.len())
                && region
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
            if !valid {
                return Err(ValidationError::new(
                    "region",
                    "must be 2 to 8 uppercase ASCII letters or digits",
                ));
            }
        }
        if let Some(public_ip) = &self.public_ip
            && public_ip.parse::<std::net::IpAddr>().is_err()
        {
            return Err(ValidationError::new(
                "public_ip",
                "must be an IP address literal",
            ));
        }
        if let Some(egress_ipv4) = &self.egress_ipv4
            && (egress_ipv4.len() > MAX_EGRESS_IP_LEN
                || egress_ipv4.parse::<std::net::Ipv4Addr>().is_err())
        {
            return Err(ValidationError::new(
                "egress_ipv4",
                "must be an IPv4 address literal",
            ));
        }
        if let Some(egress_ipv6) = &self.egress_ipv6
            && (egress_ipv6.len() > MAX_EGRESS_IP_LEN
                || egress_ipv6.parse::<std::net::Ipv6Addr>().is_err())
        {
            return Err(ValidationError::new(
                "egress_ipv6",
                "must be an IPv6 address literal",
            ));
        }

        let metrics = &self.metrics;
        validate_percent(metrics.cpu.usage_percent, "cpu.usage_percent")?;
        if metrics.cpu.per_core_percent.len() > MAX_CPU_CORES {
            return Err(ValidationError::new(
                "cpu.per_core_percent",
                "contains too many entries",
            ));
        }
        for value in &metrics.cpu.per_core_percent {
            validate_percent(*value, "cpu.per_core_percent")?;
        }

        let memory = &metrics.memory;
        if memory.used_bytes > memory.total_bytes {
            return Err(ValidationError::new(
                "memory.used_bytes",
                "must not exceed total_bytes",
            ));
        }
        if memory.available_bytes > memory.total_bytes {
            return Err(ValidationError::new(
                "memory.available_bytes",
                "must not exceed total_bytes",
            ));
        }
        if memory.swap_used_bytes > memory.swap_total_bytes {
            return Err(ValidationError::new(
                "memory.swap_used_bytes",
                "must not exceed swap_total_bytes",
            ));
        }

        if metrics.disks.len() > MAX_DISKS {
            return Err(ValidationError::new("disks", "contains too many entries"));
        }
        for disk in &metrics.disks {
            validate_text(&disk.name, "disks.name", MAX_DISK_NAME_LEN, false)?;
            validate_text(
                &disk.mount_point,
                "disks.mount_point",
                MAX_MOUNT_POINT_LEN,
                true,
            )?;
            if disk.used_bytes > disk.total_bytes {
                return Err(ValidationError::new(
                    "disks.used_bytes",
                    "must not exceed total_bytes",
                ));
            }
            if disk.available_bytes > disk.total_bytes {
                return Err(ValidationError::new(
                    "disks.available_bytes",
                    "must not exceed total_bytes",
                ));
            }
            validate_rate(disk.read_bytes_per_sec, "disks.read_bytes_per_sec")?;
            validate_rate(disk.write_bytes_per_sec, "disks.write_bytes_per_sec")?;
        }

        if metrics.networks.len() > MAX_NETWORK_INTERFACES {
            return Err(ValidationError::new(
                "networks",
                "contains too many entries",
            ));
        }
        for network in &metrics.networks {
            validate_text(
                &network.interface,
                "networks.interface",
                MAX_INTERFACE_LEN,
                false,
            )?;
            validate_rate(network.rx_bytes_per_sec, "networks.rx_bytes_per_sec")?;
            validate_rate(network.tx_bytes_per_sec, "networks.tx_bytes_per_sec")?;
            validate_optional_text(
                &network.mac_address,
                "networks.mac_address",
                MAX_MAC_ADDRESS_LEN,
            )?;
            if network.ipv4_addrs.len() > MAX_NIC_IPS {
                return Err(ValidationError::new(
                    "networks.ipv4_addrs",
                    "contains too many entries",
                ));
            }
            for addr in &network.ipv4_addrs {
                if addr.parse::<std::net::Ipv4Addr>().is_err() {
                    return Err(ValidationError::new(
                        "networks.ipv4_addrs",
                        "must be an IPv4 address literal",
                    ));
                }
            }
            if network.ipv6_addrs.len() > MAX_NIC_IPS {
                return Err(ValidationError::new(
                    "networks.ipv6_addrs",
                    "contains too many entries",
                ));
            }
            for addr in &network.ipv6_addrs {
                if addr.parse::<std::net::Ipv6Addr>().is_err() {
                    return Err(ValidationError::new(
                        "networks.ipv6_addrs",
                        "must be an IPv6 address literal",
                    ));
                }
            }
        }

        if let Some(load) = &metrics.load {
            validate_rate(load.one, "load.one")?;
            validate_rate(load.five, "load.five")?;
            validate_rate(load.fifteen, "load.fifteen")?;
        }

        if self.service_results.len() > MAX_SERVICE_RESULTS {
            return Err(ValidationError::new(
                "service_results",
                "contains too many entries",
            ));
        }
        for result in &self.service_results {
            result.validate()?;
        }
        Ok(())
    }
}
