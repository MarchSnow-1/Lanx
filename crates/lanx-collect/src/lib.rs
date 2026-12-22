//! 跨平台系统指标采集，基于 sysinfo 返回 lanx_proto::Metrics
//! Cross-platform system metrics collection built on sysinfo, returning lanx_proto::Metrics

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use lanx_proto::{
    ConnectionMetrics, CpuMetrics, DiskMetrics, MAX_CPU_CORES, MAX_CPU_MODEL_LEN,
    MAX_DISK_NAME_LEN, MAX_DISKS, MAX_HOSTNAME_LEN, MAX_INTERFACE_LEN, MAX_MOUNT_POINT_LEN,
    MAX_NETWORK_INTERFACES, MAX_NIC_IPS, MAX_OS_NAME_LEN, MAX_OS_VERSION_LEN, MemoryMetrics,
    Metrics, NetworkMetrics, ProcessMetrics,
};
use sysinfo::{
    CpuRefreshKind, DiskRefreshKind, Disks, MemoryRefreshKind, Networks, RefreshKind, System,
};
#[cfg(not(target_os = "linux"))]
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};

/// 磁盘基线条目：设备名、挂载点、累计读写与本轮访问标记
/// Disk baseline entry: device name, mount point, cumulative read/write and seen flag for this cycle
struct DiskBaseline {
    name: OsString,
    mount_point: PathBuf,
    read_bytes: u64,
    write_bytes: u64,
    seen: bool,
}

/// 网卡基线条目：网卡名、累计收发与本轮访问标记
/// Network baseline entry: interface name, cumulative rx/tx and seen flag for this cycle
struct NetworkBaseline {
    name: OsString,
    rx_bytes: u64,
    tx_bytes: u64,
    seen: bool,
}

/// 主机静态描述信息，启动时读取并随上报一起携带
/// Static host description read at startup and carried with reports
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostDetails {
    /// 操作系统全名，不可用时为 None
    /// Full operating system name, or None when unavailable
    pub os_name: Option<String>,
    /// 操作系统版本，不可用时为 None
    /// Operating system version, or None when unavailable
    pub os_version: Option<String>,
    /// CPU 型号名，不可用时为 None
    /// CPU model name, or None when unavailable
    pub cpu_model: Option<String>,
}

/// 进程总数缓存刷新周期：进程数变化较慢，避免在短上报间隔下反复枚举
/// Cache interval for total process count; process counts change slowly so avoid re-enumerating on every short report tick
#[cfg(not(target_os = "linux"))]
const PROCESS_COUNT_CACHE_TTL: Duration = Duration::from_secs(30);

/// 系统指标采集器，保存 sysinfo 句柄与上次采样的计数器基线
/// Metrics collector holding the sysinfo handles and the counter baselines of the previous sample
pub struct Collector {
    system: Option<System>,
    disks: Option<Disks>,
    networks: Option<Networks>,
    disk_baselines: Vec<DiskBaseline>,
    network_baselines: Vec<NetworkBaseline>,
    #[cfg(not(target_os = "linux"))]
    cached_process_count: Option<(Instant, u32)>,
    host_details: HostDetails,
    last_sample: Instant,
}

impl Collector {
    /// 创建采集器并完成首帧采样，建立 CPU 与计数器速率基线
    /// Create the collector and take the first sample to establish CPU and counter rate baselines
    pub fn new() -> Self {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_usage())
                .with_memory(MemoryRefreshKind::nothing().with_ram().with_swap()),
        )
        .ok();
        let host_details = build_host_details(system.as_ref());
        let mut collector = Self {
            system,
            disks: Disks::new_with_refreshed_list_specifics(disk_refresh_kind()).ok(),
            networks: Networks::new_with_refreshed_list().ok(),
            disk_baselines: Vec::new(),
            network_baselines: Vec::new(),
            #[cfg(not(target_os = "linux"))]
            cached_process_count: None,
            host_details,
            last_sample: Instant::now(),
        };
        collector.record_baselines();
        collector.last_sample = Instant::now();
        collector
    }

    /// 返回启动时读取的主机静态描述信息
    /// Return the static host description read at startup
    pub fn host_details(&self) -> HostDetails {
        self.host_details.clone()
    }

    /// 采集一次指标，速率基于与上一次 collect 之间实际经过的时间
    /// Collect metrics once; rates use the actual elapsed time since the previous collect
    pub fn collect(&mut self) -> Metrics {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.last_sample);
        self.last_sample = now;

        if let Some(system) = self.system.as_mut() {
            system.refresh_cpu_usage();
            system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram().with_swap());
        }

        let (cpu, memory) = self.collect_cpu_and_memory();
        let processes = self.collect_processes();
        let disks = self.collect_disks(elapsed);
        let networks = self.collect_networks(elapsed);
        let connections = collect_connections();
        let load = load_average();
        let uptime_seconds = System::uptime().unwrap_or(0);

        Metrics {
            cpu,
            memory,
            disks,
            networks,
            processes,
            connections,
            load,
            uptime_seconds,
        }
    }

    /// 读取最新的累计计数器并写入基线，不计算速率，供构造阶段使用
    /// Read the latest cumulative counters into the baselines without computing rates, for construction
    fn record_baselines(&mut self) {
        if let Some(disks) = &self.disks {
            self.disk_baselines = disks
                .iter()
                .map(|disk| {
                    let usage = disk.usage();
                    DiskBaseline {
                        name: disk.name().to_os_string(),
                        mount_point: disk.mount_point().to_path_buf(),
                        read_bytes: usage.total_read_bytes,
                        write_bytes: usage.total_written_bytes,
                        seen: true,
                    }
                })
                .collect();
        }
        if let Some(networks) = &self.networks {
            self.network_baselines = networks
                .iter()
                .map(|(name, data)| NetworkBaseline {
                    name: name.clone(),
                    rx_bytes: data.total_received(),
                    tx_bytes: data.total_transmitted(),
                    seen: true,
                })
                .collect();
        }
    }

    /// 从 system 句柄取出 CPU 与内存指标，句柄缺失时返回零值
    /// Read CPU and memory metrics from the system handle; return zeros when the handle is missing
    fn collect_cpu_and_memory(&self) -> (CpuMetrics, MemoryMetrics) {
        let Some(system) = &self.system else {
            return (
                CpuMetrics {
                    usage_percent: 0.0,
                    per_core_percent: Vec::new(),
                },
                MemoryMetrics {
                    total_bytes: 0,
                    used_bytes: 0,
                    available_bytes: 0,
                    swap_total_bytes: 0,
                    swap_used_bytes: 0,
                },
            );
        };

        let cpu = CpuMetrics {
            usage_percent: clamp_percent(system.global_cpu_usage()),
            per_core_percent: system
                .cpus()
                .iter()
                .take(MAX_CPU_CORES)
                .map(|core| clamp_percent(core.usage()))
                .collect(),
        };

        let total_bytes = system.total_memory();
        let available_bytes = system.available_memory().min(total_bytes);
        let used_bytes = total_bytes.saturating_sub(available_bytes);
        let swap_total_bytes = system.total_swap();
        let swap_used_bytes = system.used_swap().min(swap_total_bytes);

        let memory = MemoryMetrics {
            total_bytes,
            used_bytes,
            available_bytes,
            swap_total_bytes,
            swap_used_bytes,
        };
        (cpu, memory)
    }

    /// 刷新磁盘并按累计计数器的差值计算读写速率
    /// Refresh disks and compute read and write rates from cumulative counter deltas
    fn collect_disks(&mut self, elapsed: Duration) -> Vec<DiskMetrics> {
        let Some(disks) = self.disks.as_mut() else {
            self.disk_baselines.clear();
            return Vec::new();
        };

        disks.refresh_specifics(true, disk_refresh_kind());
        for entry in &mut self.disk_baselines {
            entry.seen = false;
        }
        let mut metrics = Vec::with_capacity(disks.len().min(MAX_DISKS));

        for disk in disks.iter().take(MAX_DISKS) {
            let usage = disk.usage();
            let name = disk.name();
            let mount_point = disk.mount_point();
            let (read_bytes_per_sec, write_bytes_per_sec) = if let Some(entry) = self
                .disk_baselines
                .iter_mut()
                .find(|entry| entry.name.as_os_str() == name && entry.mount_point.as_path() == mount_point)
            {
                let rates = (
                    compute_rate(usage.total_read_bytes, entry.read_bytes, elapsed),
                    compute_rate(usage.total_written_bytes, entry.write_bytes, elapsed),
                );
                // 无论是否发生回绕或重置，基线都更新为本次读到的累计值
                // The baseline is replaced with the values read this time, whether or not a wrap or reset occurred
                entry.read_bytes = usage.total_read_bytes;
                entry.write_bytes = usage.total_written_bytes;
                entry.seen = true;
                rates
            } else {
                self.disk_baselines.push(DiskBaseline {
                    name: name.to_os_string(),
                    mount_point: mount_point.to_path_buf(),
                    read_bytes: usage.total_read_bytes,
                    write_bytes: usage.total_written_bytes,
                    seen: true,
                });
                (0.0, 0.0)
            };

            let total_bytes = disk.total_space();
            let available_bytes = disk.available_space().min(total_bytes);
            let used_bytes = total_bytes.saturating_sub(available_bytes);
            metrics.push(DiskMetrics {
                name: sanitize_text(
                    name.to_string_lossy().as_ref(),
                    MAX_DISK_NAME_LEN,
                    "unknown",
                ),
                mount_point: sanitize_text(
                    mount_point.to_string_lossy().as_ref(),
                    MAX_MOUNT_POINT_LEN,
                    "",
                ),
                total_bytes,
                used_bytes,
                available_bytes,
                read_bytes: usage.total_read_bytes,
                write_bytes: usage.total_written_bytes,
                read_bytes_per_sec,
                write_bytes_per_sec,
            });
        }

        self.disk_baselines.retain(|entry| entry.seen);
        metrics
    }

    /// 刷新网卡并按累计计数器的差值计算收发速率
    /// Refresh network interfaces and compute receive and transmit rates from cumulative counter deltas
    fn collect_networks(&mut self, elapsed: Duration) -> Vec<NetworkMetrics> {
        let Some(networks) = self.networks.as_mut() else {
            self.network_baselines.clear();
            return Vec::new();
        };

        networks.refresh(true);
        for entry in &mut self.network_baselines {
            entry.seen = false;
        }
        let mut metrics = Vec::with_capacity(networks.len().min(MAX_NETWORK_INTERFACES));

        for (name, data) in networks.iter().take(MAX_NETWORK_INTERFACES) {
            let rx_bytes = data.total_received();
            let tx_bytes = data.total_transmitted();
            let (rx_bytes_per_sec, tx_bytes_per_sec) = if let Some(entry) = self
                .network_baselines
                .iter_mut()
                .find(|entry| entry.name.as_os_str() == name.as_os_str())
            {
                let rates = (
                    compute_rate(rx_bytes, entry.rx_bytes, elapsed),
                    compute_rate(tx_bytes, entry.tx_bytes, elapsed),
                );
                // 无论是否发生回绕或重置，基线都更新为本次读到的累计值
                // The baseline is replaced with the values read this time, whether or not a wrap or reset occurred
                entry.rx_bytes = rx_bytes;
                entry.tx_bytes = tx_bytes;
                entry.seen = true;
                rates
            } else {
                self.network_baselines.push(NetworkBaseline {
                    name: name.clone(),
                    rx_bytes,
                    tx_bytes,
                    seen: true,
                });
                (0.0, 0.0)
            };

            let mac = data.mac_address();
            let mac_address = if mac.0.iter().any(|&byte| byte != 0) {
                Some(format!(
                    "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
                    mac.0[0], mac.0[1], mac.0[2], mac.0[3], mac.0[4], mac.0[5]
                ))
            } else {
                None
            };
            let mut ipv4_addrs = Vec::new();
            let mut ipv6_addrs = Vec::new();
            for ip_net in data.ip_networks() {
                match ip_net.addr {
                    std::net::IpAddr::V4(v4) if ipv4_addrs.len() < MAX_NIC_IPS => {
                        ipv4_addrs.push(v4.to_string());
                    }
                    std::net::IpAddr::V6(v6) if ipv6_addrs.len() < MAX_NIC_IPS => {
                        ipv6_addrs.push(v6.to_string());
                    }
                    _ => {}
                }
            }

            metrics.push(NetworkMetrics {
                interface: sanitize_text(
                    name.to_string_lossy().as_ref(),
                    MAX_INTERFACE_LEN,
                    "unknown",
                ),
                rx_bytes,
                tx_bytes,
                rx_bytes_per_sec,
                tx_bytes_per_sec,
                mac_address,
                ipv4_addrs,
                ipv6_addrs,
            });
        }

        self.network_baselines.retain(|entry| entry.seen);
        metrics
    }

    /// 刷新进程列表并读取总数，刷新失败时返回 None
    /// Refresh the process list and read the total; return None when the refresh fails
    fn collect_processes(&mut self) -> Option<ProcessMetrics> {
        #[cfg(target_os = "linux")]
        {
            count_linux_processes().map(|total| ProcessMetrics { total })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let now = Instant::now();
            if let Some((sampled_at, total)) = self.cached_process_count
                && now.duration_since(sampled_at) < PROCESS_COUNT_CACHE_TTL
            {
                return Some(ProcessMetrics { total });
            }
            // 使用临时 System 仅统计数量并立即释放，避免在 Windows 上长期持有全部进程句柄
            // Use a short-lived System solely to count processes and drop it immediately so Windows does not retain handles for every running process
            let mut tmp = System::new().ok()?;
            let updated = tmp.refresh_processes_specifics(
                ProcessesToUpdate::All,
                false,
                process_refresh_kind(),
            );
            if updated == 0 {
                return None;
            }
            let total = u32::try_from(tmp.processes().len()).unwrap_or(u32::MAX);
            self.cached_process_count = Some((now, total));
            Some(ProcessMetrics { total })
        }
    }
}

/// Linux 下仅统计 /proc 中纯数字目录项数量，避免为进程总数解析所有 /proc/<pid>/stat 并维护进程表
/// On Linux, count only numeric directory entries under /proc to avoid parsing every /proc/<pid>/stat and maintaining a process map just for the total count
#[cfg(target_os = "linux")]
fn count_linux_processes() -> Option<u32> {
    let entries = std::fs::read_dir("/proc").ok()?;
    let mut total: u32 = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit) {
            total = total.saturating_add(1);
        }
    }
    (total > 0).then_some(total)
}

impl Default for Collector {
    /// 委托 Collector::new 创建采集器
    /// Create a collector by delegating to Collector::new
    fn default() -> Self {
        Self::new()
    }
}

/// 读取本机主机名，失败或结果为空时返回 unknown
/// Read the local hostname; return unknown on failure or when the result is empty
pub fn hostname() -> String {
    match System::host_name() {
        Ok(name) => sanitize_text(&name, MAX_HOSTNAME_LEN, "unknown"),
        Err(_) => "unknown".to_owned(),
    }
}

/// 只刷新磁盘容量与 I/O 累计值，跳过设备类型探测
/// Refresh only disk capacity and cumulative I/O, skipping device kind detection
fn disk_refresh_kind() -> DiskRefreshKind {
    DiskRefreshKind::nothing().with_storage().with_io_usage()
}

/// 只刷新进程列表并跳过线程，不读取进程级 CPU 与内存明细
/// Refresh only the process list and skip thread tasks, without per-process CPU or memory details
#[cfg(not(target_os = "linux"))]
fn process_refresh_kind() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing().without_tasks()
}

/// 读取操作系统与 CPU 型号，并做控制字符清理、空白裁剪与长度截断
/// Read the operating system and CPU model, removing control characters, trimming whitespace and truncating to the limits
fn build_host_details(system: Option<&System>) -> HostDetails {
    let os_name = System::long_os_version()
        .ok()
        .or_else(|| System::name().ok());
    let os_version = System::os_version().ok();
    let cpu_model = system
        .and_then(|system| system.cpus().first())
        .map(cpu_model_from_sysinfo)
        .filter(|model| !model.is_empty())
        .or_else(cpu_model_from_proc_cpuinfo)
        .or_else(cpu_model_from_dmi);
    let cpu_model = clean_optional(cpu_model, MAX_CPU_MODEL_LEN);
    if cpu_model.is_none() {
        log_unavailable_cpu_model(system);
    }
    HostDetails {
        os_name: clean_optional(os_name, MAX_OS_NAME_LEN),
        os_version: clean_optional(os_version, MAX_OS_VERSION_LEN),
        cpu_model,
    }
}

/// 从 sysinfo 的 CPU 信息生成型号描述，品牌为空时退回厂商与架构
/// Build a CPU model description from sysinfo CPU info, falling back to the vendor and architecture when the brand is empty
fn cpu_model_from_sysinfo(cpu: &sysinfo::Cpu) -> String {
    let brand = cpu.brand().trim();
    if !brand.is_empty() {
        return brand.to_owned();
    }
    let vendor = cpu.vendor_id().trim();
    if vendor.is_empty() {
        return String::new();
    }
    format!("{vendor} ({})", System::cpu_arch())
}

/// /proc/cpuinfo 中与 CPU 型号有关的原始字段
/// Raw /proc/cpuinfo fields related to the CPU model
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default)]
struct CpuInfoFields {
    model_name: Option<String>,
    hardware: Option<String>,
    processor: Option<String>,
    cpu_model: Option<String>,
    cpu: Option<String>,
    implementer: Option<u32>,
    part: Option<u32>,
}

#[cfg(any(target_os = "linux", test))]
/// 解析 cpuinfo 中以 0x 开头的十六进制字段
/// Parse a hexadecimal field prefixed with 0x from cpuinfo
fn parse_cpuinfo_hex(value: &str) -> Option<u32> {
    let trimmed = value.trim();
    let digits = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u32::from_str_radix(digits, 16).ok()
}

#[cfg(any(target_os = "linux", test))]
/// 读取每个 CPU 块中与型号相关的第一个非空字段
/// Read the first non-empty model-related field in each CPU block
fn parse_proc_cpuinfo(content: &str) -> CpuInfoFields {
    let mut fields = CpuInfoFields::default();
    for line in content.lines() {
        let Some((raw_key, raw_value)) = line.split_once(':') else {
            continue;
        };
        let key = raw_key.trim();
        let value = raw_value.trim();
        if value.is_empty() {
            continue;
        }
        let slot = match key {
            "model name" => &mut fields.model_name,
            "Hardware" => &mut fields.hardware,
            "Processor" => &mut fields.processor,
            "cpu model" => &mut fields.cpu_model,
            "cpu" => &mut fields.cpu,
            "CPU implementer" => {
                if fields.implementer.is_none() {
                    fields.implementer = parse_cpuinfo_hex(value);
                }
                continue;
            }
            "CPU part" => {
                if fields.part.is_none() {
                    fields.part = parse_cpuinfo_hex(value);
                }
                continue;
            }
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(value.to_owned());
        }
    }
    fields
}

#[cfg(any(target_os = "linux", test))]
/// 把 ARM implementer 编号映射为厂商名称，未知编号返回 None
/// Map an ARM implementer number to a vendor name and return None for unknown numbers
fn arm_implementer_name(implementer: u32) -> Option<&'static str> {
    Some(match implementer {
        0x41 => "ARM",
        0x42 => "Broadcom",
        0x43 => "Cavium",
        0x44 => "DEC",
        0x46 => "Fujitsu",
        0x48 => "HiSilicon",
        0x49 => "Infineon",
        0x4d => "Motorola/Freescale",
        0x4e => "NVIDIA",
        0x50 => "APM",
        0x51 => "Qualcomm",
        0x53 => "Samsung",
        0x56 => "Marvell",
        0x61 => "Apple",
        0x66 => "Faraday",
        0x69 => "Intel",
        0x70 => "Phytium",
        0xc0 => "Ampere",
        _ => return None,
    })
}

#[cfg(any(target_os = "linux", test))]
/// 用 ARM implementer 与 part 编号生成可读描述，不依赖厂商是否收录在对照表中
/// Build a readable description from ARM implementer and part numbers without requiring a table entry
fn arm_cpu_model(implementer: Option<u32>, part: Option<u32>) -> Option<String> {
    let detail = match (implementer, part) {
        (Some(implementer), Some(part)) => {
            format!("implementer 0x{implementer:02x}, part 0x{part:03x}")
        }
        (Some(implementer), None) => format!("implementer 0x{implementer:02x}"),
        (None, Some(part)) => format!("part 0x{part:03x}"),
        (None, None) => return None,
    };
    Some(match implementer.and_then(arm_implementer_name) {
        Some(vendor) => format!("{vendor} ({detail})"),
        None => format!("CPU ({detail})"),
    })
}

#[cfg(any(target_os = "linux", test))]
/// 从 cpuinfo 字段中挑选型号，完整型号缺失时退回 ARM 标识描述
/// Pick a model from cpuinfo fields, falling back to an ARM identifier description when no full model is present
fn cpu_model_from_cpuinfo(fields: &CpuInfoFields) -> Option<String> {
    // 优先采用内核提供的完整型号，缺失时再用架构字段与 ARM 标识拼出可读描述
    // Prefer the full model provided by the kernel and fall back to architectural fields and ARM identifiers when it is missing
    [
        &fields.model_name,
        &fields.cpu_model,
        &fields.processor,
        &fields.hardware,
        &fields.cpu,
    ]
    .into_iter()
    .flatten()
    .next()
    .cloned()
    .or_else(|| arm_cpu_model(fields.implementer, fields.part))
}

#[cfg(target_os = "linux")]
/// 直接读取 /proc/cpuinfo 作为 sysinfo 的补充来源
/// Read /proc/cpuinfo directly as a supplementary source for sysinfo
fn cpu_model_from_proc_cpuinfo() -> Option<String> {
    let content = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    let fields = parse_proc_cpuinfo(&content);
    cpu_model_from_cpuinfo(&fields)
}

#[cfg(not(target_os = "linux"))]
fn cpu_model_from_proc_cpuinfo() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
/// 依次读取 DMI 的机器型号、主板型号与厂商作为最后回退
/// Read the DMI product name, board name and vendor in order as the final fallback
fn cpu_model_from_dmi() -> Option<String> {
    const DMI_FIELDS: [&str; 3] = ["product_name", "board_name", "sys_vendor"];
    DMI_FIELDS.iter().find_map(|field| {
        std::fs::read_to_string(format!("/sys/devices/virtual/dmi/id/{field}"))
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    })
}

#[cfg(not(target_os = "linux"))]
fn cpu_model_from_dmi() -> Option<String> {
    None
}

/// 型号在所有来源都缺失时输出诊断日志，保留 sysinfo 与 /proc/cpuinfo 的原始标识便于排查
/// Log diagnostics when every source missed the model, keeping raw sysinfo and /proc/cpuinfo identifiers for troubleshooting
fn log_unavailable_cpu_model(system: Option<&System>) {
    let (brand, vendor) = match system.and_then(|system| system.cpus().first()) {
        Some(cpu) => (
            cpu.brand().trim().to_owned(),
            cpu.vendor_id().trim().to_owned(),
        ),
        None => (String::new(), String::new()),
    };
    #[cfg(target_os = "linux")]
    {
        let content = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let fields = parse_proc_cpuinfo(&content);
        let implementer = fields.implementer.map(|value| format!("0x{value:02x}"));
        let part = fields.part.map(|value| format!("0x{value:03x}"));
        eprintln!(
            "lanx-agent: cpu model unavailable: brand={brand:?} vendor={vendor:?} implementer={implementer:?} part={part:?}"
        );
    }
    #[cfg(not(target_os = "linux"))]
    eprintln!("lanx-agent: cpu model unavailable: brand={brand:?} vendor={vendor:?}");
}

/// 清理可选文本，去掉控制字符与首尾空白，结果为空或缺失时返回 None
/// Clean optional text by removing control characters and trimming surrounding whitespace; return None when missing or empty
fn clean_optional(value: Option<String>, max_len: usize) -> Option<String> {
    let raw = value?;
    let cleaned = sanitize_text(raw.trim(), max_len, "");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// 把 sysinfo 的百分比转换为有限且位于 0..=100 的数值
/// Convert a sysinfo percentage into a finite value within 0..=100
fn clamp_percent(value: f32) -> f64 {
    let value = f64::from(value);
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// 按实际经过时间计算每秒速率，计数器回绕或重置以及时间差为 0 时返回 0
/// Compute bytes per second from the actual elapsed time; return 0 when the counter wraps or resets, or when the elapsed time is zero
fn compute_rate(current: u64, previous: u64, elapsed: Duration) -> f64 {
    if elapsed.is_zero() {
        return 0.0;
    }
    let Some(delta) = current.checked_sub(previous) else {
        return 0.0;
    };
    let seconds = elapsed.as_secs_f64();
    if !seconds.is_finite() || seconds <= 0.0 {
        return 0.0;
    }
    let rate = delta as f64 / seconds;
    if rate.is_finite() && rate >= 0.0 {
        rate
    } else {
        0.0
    }
}

/// 去除控制字符并按字节上限截断，结果为空时使用回退文本
/// Remove control characters and truncate to the byte limit; use the fallback when the result is empty
fn sanitize_text(value: &str, max_len: usize, fallback: &str) -> String {
    let mut output = String::with_capacity(value.len().min(max_len));
    for ch in value.chars() {
        if ch.is_control() {
            continue;
        }
        if output.len() + ch.len_utf8() > max_len {
            break;
        }
        output.push(ch);
    }
    if output.is_empty() {
        fallback.to_owned()
    } else {
        output
    }
}

/// 在 Unix 读取系统负载，值非法时返回 None
/// Read the system load average on Unix; return None when a value is invalid
#[cfg(unix)]
fn load_average() -> Option<lanx_proto::LoadAvg> {
    match System::load_average() {
        Ok(load)
            if load.one.is_finite()
                && load.one >= 0.0
                && load.five.is_finite()
                && load.five >= 0.0
                && load.fifteen.is_finite()
                && load.fifteen >= 0.0 =>
        {
            Some(lanx_proto::LoadAvg {
                one: load.one,
                five: load.five,
                fifteen: load.fifteen,
            })
        }
        _ => None,
    }
}

/// 没有负载指标的平台上返回 None
/// Return None on platforms without a load average metric
#[cfg(not(unix))]
fn load_average() -> Option<lanx_proto::LoadAvg> {
    None
}

/// 在 Linux 读取 /proc/net 下的 TCP/UDP 表，只统计表头之后的数据行
/// Read the TCP/UDP tables under /proc/net on Linux and count only data rows after the header
#[cfg(target_os = "linux")]
fn collect_connections() -> Option<ConnectionMetrics> {
    let mut any_readable = false;
    let mut tcp: u64 = 0;
    let mut udp: u64 = 0;
    for path in ["/proc/net/tcp", "/proc/net/tcp6"] {
        if let Some(count) = count_proc_net_entries(path) {
            any_readable = true;
            tcp = tcp.saturating_add(count);
        }
    }
    for path in ["/proc/net/udp", "/proc/net/udp6"] {
        if let Some(count) = count_proc_net_entries(path) {
            any_readable = true;
            udp = udp.saturating_add(count);
        }
    }
    if any_readable {
        Some(ConnectionMetrics {
            tcp: u32::try_from(tcp).unwrap_or(u32::MAX),
            udp: u32::try_from(udp).unwrap_or(u32::MAX),
        })
    } else {
        None
    }
}

/// 在 Linux 打开一个 /proc/net 表并统计数据行
/// Open one /proc/net table on Linux and count its data rows
#[cfg(target_os = "linux")]
fn count_proc_net_entries(path: &str) -> Option<u64> {
    let file = std::fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(file);
    count_proc_net_content(&mut reader)
}

/// 统计表头之后非空数据行的数量，读取失败时返回 None
/// Count non-empty data rows after the header, returning None on a read failure
#[cfg(any(target_os = "linux", test))]
fn count_proc_net_content<R: std::io::BufRead>(reader: &mut R) -> Option<u64> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut count = 0u64;
    loop {
        line.clear();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        if !line.trim().is_empty() {
            count = count.saturating_add(1);
        }
    }
    Some(count)
}

/// 在 Windows 通过 netstat2 统计当前可见的 TCP/UDP socket 条目数
/// Count currently visible TCP/UDP socket entries on Windows through netstat2
#[cfg(target_os = "windows")]
fn collect_connections() -> Option<ConnectionMetrics> {
    use netstat2::{AddressFamilyFlags, ProtocolFlags, ProtocolSocketInfo, iterate_sockets_info};

    let sockets = iterate_sockets_info(
        AddressFamilyFlags::IPV4 | AddressFamilyFlags::IPV6,
        ProtocolFlags::TCP | ProtocolFlags::UDP,
    )
    .ok()?;
    let mut tcp: u64 = 0;
    let mut udp: u64 = 0;
    // 单个 socket 查询失败时跳过该条目，按仍可见的条目计数
    // Skip an entry when its query fails and count the entries that remain visible
    for socket in sockets.flatten() {
        match socket.protocol_socket_info {
            ProtocolSocketInfo::Tcp(_) => tcp = tcp.saturating_add(1),
            ProtocolSocketInfo::Udp(_) => udp = udp.saturating_add(1),
        }
    }
    Some(ConnectionMetrics {
        tcp: u32::try_from(tcp).unwrap_or(u32::MAX),
        udp: u32::try_from(udp).unwrap_or(u32::MAX),
    })
}

/// 没有连接数采集来源的平台上返回 None，其中 macOS 的连接表需要原生 libproc/bindgen，因此只统计 Windows 与 Linux 上的连接数
/// Return None on platforms without a connection count source; macOS needs native libproc/bindgen, so counts are only collected on Windows and Linux
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn collect_connections() -> Option<ConnectionMetrics> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_rate_uses_elapsed_seconds() {
        assert_eq!(compute_rate(2_500, 1_000, Duration::from_secs(2)), 750.0);
    }

    #[test]
    fn compute_rate_returns_zero_when_counter_resets() {
        assert_eq!(compute_rate(100, 1_000, Duration::from_secs(1)), 0.0);
    }

    #[test]
    fn compute_rate_returns_zero_when_elapsed_is_zero() {
        assert_eq!(compute_rate(2_000, 1_000, Duration::ZERO), 0.0);
    }

    #[test]
    fn compute_rate_returns_zero_when_counter_is_unchanged() {
        assert_eq!(compute_rate(1_000, 1_000, Duration::from_millis(250)), 0.0);
    }

    #[test]
    fn compute_rate_stays_finite_for_large_delta_and_tiny_window() {
        let rate = compute_rate(u64::MAX, 0, Duration::from_nanos(1));
        assert!(rate.is_finite());
        assert!(rate >= 0.0);
    }

    #[test]
    fn clamp_percent_keeps_values_in_range() {
        assert_eq!(clamp_percent(-5.0), 0.0);
        assert_eq!(clamp_percent(150.0), 100.0);
        assert_eq!(clamp_percent(f32::NAN), 0.0);
        assert_eq!(clamp_percent(f32::INFINITY), 0.0);
        assert_eq!(clamp_percent(42.5), 42.5);
    }

    #[test]
    fn sanitize_text_removes_control_characters_and_truncates() {
        assert_eq!(sanitize_text("example\nname", 32, "unknown"), "examplename");
        assert_eq!(sanitize_text("", 32, "unknown"), "unknown");
        assert_eq!(sanitize_text("example", 4, "unknown"), "exam");
        assert_eq!(sanitize_text("例子", 4, "unknown"), "例");
    }

    #[test]
    fn clean_optional_trims_drops_empty_and_truncates() {
        assert_eq!(clean_optional(None, 8), None);
        assert_eq!(clean_optional(Some("   ".to_owned()), 8), None);
        assert_eq!(clean_optional(Some(" \u{7} ".to_owned()), 8), None);
        assert_eq!(
            clean_optional(Some(" Example OS ".to_owned()), 8),
            Some("Example".to_owned())
        );
        assert_eq!(
            clean_optional(Some("例子系统".to_owned()), 7),
            Some("例子".to_owned())
        );
        let long = "x".repeat(MAX_OS_NAME_LEN + 10);
        assert_eq!(
            clean_optional(Some(long), MAX_OS_NAME_LEN).map(|value| value.len()),
            Some(MAX_OS_NAME_LEN)
        );
    }

    #[test]
    fn cpuinfo_prefers_model_name() {
        let content = "\
processor\t: 0
vendor_id\t: GenuineIntel
model name\t: Example CPU @ 2.00GHz
";
        let fields = parse_proc_cpuinfo(content);
        assert_eq!(
            cpu_model_from_cpuinfo(&fields),
            Some("Example CPU @ 2.00GHz".to_owned())
        );
    }

    #[test]
    fn cpuinfo_arm_without_model_name_is_non_empty() {
        let content = "\
processor\t: 0
BogoMIPS\t: 48.00
Features\t: fp asimd evtstrm
CPU implementer\t: 0x61
CPU architecture: 8
CPU variant\t: 0x0
CPU part\t: 0x000
CPU revision\t: 1
";
        let fields = parse_proc_cpuinfo(content);
        assert_eq!(fields.implementer, Some(0x61));
        assert_eq!(fields.part, Some(0x000));
        assert_eq!(
            cpu_model_from_cpuinfo(&fields),
            Some("Apple (implementer 0x61, part 0x000)".to_owned())
        );
    }

    #[test]
    fn cpuinfo_uses_architecture_fields_when_model_missing() {
        let content = "\
processor\t: 0
Processor\t: ARMv7 Processor rev 4 (v7l)
Hardware\t: BCM2835
CPU implementer\t: 0x41
CPU part\t: 0x123
";
        let fields = parse_proc_cpuinfo(content);
        assert_eq!(
            cpu_model_from_cpuinfo(&fields),
            Some("ARMv7 Processor rev 4 (v7l)".to_owned())
        );
    }

    #[test]
    fn cpuinfo_unknown_arm_identifiers_stay_readable() {
        let content = "CPU implementer\t: 0x99\nCPU part\t: 0x123\n";
        let fields = parse_proc_cpuinfo(content);
        assert_eq!(
            cpu_model_from_cpuinfo(&fields),
            Some("CPU (implementer 0x99, part 0x123)".to_owned())
        );
    }

    #[test]
    fn cpuinfo_without_model_fields_returns_none() {
        let content = "processor\t: 0\nBogoMIPS\t: 48.00\n";
        let fields = parse_proc_cpuinfo(content);
        assert_eq!(cpu_model_from_cpuinfo(&fields), None);
    }

    #[test]
    fn collector_reports_bounded_host_details_and_process_total() {
        let mut collector = Collector::new();
        let details = collector.host_details();
        if let Some(os_name) = &details.os_name {
            assert!(!os_name.is_empty());
            assert!(os_name.len() <= MAX_OS_NAME_LEN);
            assert!(!os_name.chars().any(char::is_control));
        }
        if let Some(os_version) = &details.os_version {
            assert!(!os_version.is_empty());
            assert!(os_version.len() <= MAX_OS_VERSION_LEN);
        }
        if let Some(cpu_model) = &details.cpu_model {
            assert!(!cpu_model.is_empty());
            assert!(cpu_model.len() <= MAX_CPU_MODEL_LEN);
        }
        let metrics = collector.collect();
        if let Some(processes) = &metrics.processes {
            assert!(processes.total > 0);
        }
    }

    #[test]
    fn count_proc_net_content_skips_header_and_blank_lines() {
        let content = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 100 0 0 10 0
   1: 0100007F:1F91 0100007F:1F92 01 00000000:00000000 00:00000000 00000000  1000        0 12346 1 0000000000000000 20 4 30 10 -1

";
        let mut reader = std::io::Cursor::new(content.as_bytes());
        assert_eq!(count_proc_net_content(&mut reader), Some(2));

        let mut header_only = std::io::Cursor::new(b"header\n".as_slice());
        assert_eq!(count_proc_net_content(&mut header_only), Some(0));

        let mut empty = std::io::Cursor::new(b"".as_slice());
        assert_eq!(count_proc_net_content(&mut empty), Some(0));
    }
}
