//! Lanx Agent 入口：加载配置、按间隔采集并上报，集成服务探测、地区缓存与失败后的新数据重试
//! Lanx Agent entry: load configuration, collect and report on an interval, integrating service probing, region caching and fresh-data retries after failures

#![forbid(unsafe_code)]

mod config;
mod probe;
mod region;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lanx_collect::{Collector, HostDetails};
use lanx_connect::{Client, ClientOptions};
use lanx_proto::{AgentReport, Metrics, SCHEMA_VERSION, ServiceProbeResult};

use crate::config::{Config, ConfigError};
use crate::probe::{ProbeEngine, ResultBuffer};
use crate::region::{RegionCache, TraceSnapshot};

/// 单次地区探测的总超时秒数，给加密 DNS 解析与 trace 请求留出回退余量
/// Total timeout in seconds for one region fetch, leaving fallback headroom for encrypted DNS resolution and the trace request
const REGION_FETCH_TIMEOUT_SECONDS: u64 = 10;
/// 使用备用服务端时，每隔多少个成功上报周期探测一次更高优先级服务端以回切
/// Number of successful report cycles on a backup server before probing higher-priority servers to fail back
const FAILBACK_PROBE_INTERVAL_CYCLES: u32 = 12;

/// 多服务端优先级故障转移与回切状态
/// Priority-ordered multi-server failover and failback state
struct FailoverState {
    urls: Vec<String>,
    active_index: usize,
    cycles_on_backup: u32,
}

impl FailoverState {
    fn new(urls: Vec<String>) -> Self {
        Self {
            urls,
            active_index: 0,
            cycles_on_backup: 0,
        }
    }

    /// 返回当前优先尝试的服务端索引与地址列表：当前健康索引优先，其余按优先级顺序排列
    /// Return candidate server indices and URLs: current healthy index first, followed by remaining endpoints in priority order
    fn ordered_candidates(&self) -> Vec<(usize, &str)> {
        let mut candidates = Vec::with_capacity(self.urls.len());
        if let Some(active) = self.urls.get(self.active_index) {
            candidates.push((self.active_index, active.as_str()));
        }
        for (idx, url) in self.urls.iter().enumerate() {
            if idx != self.active_index {
                candidates.push((idx, url.as_str()));
            }
        }
        candidates
    }

    fn set_active(&mut self, index: usize) {
        self.active_index = index;
        if index == 0 {
            self.cycles_on_backup = 0;
        }
    }

    fn record_success(&mut self) {
        if self.active_index > 0 {
            self.cycles_on_backup = self.cycles_on_backup.saturating_add(1);
        } else {
            self.cycles_on_backup = 0;
        }
    }

    fn should_probe_failback(&self) -> bool {
        self.active_index > 0 && self.cycles_on_backup >= FAILBACK_PROBE_INTERVAL_CYCLES
    }

    fn higher_priority_candidates(&self) -> Vec<(usize, &str)> {
        self.urls[..self.active_index]
            .iter()
            .enumerate()
            .map(|(idx, url)| (idx, url.as_str()))
            .collect()
    }

    fn reset_failback_counter(&mut self) {
        self.cycles_on_backup = 0;
    }

    fn mark_failed(&mut self) {
        if self.urls.len() > 1 {
            self.active_index = (self.active_index + 1) % self.urls.len();
        }
        self.cycles_on_backup = 0;
    }
}

/// 程序入口：解析配置文件路径、加载配置，配置失败时以非零状态码退出
/// Program entry: resolve and load the configuration file, exiting with a non-zero status on configuration failure
fn main() -> ExitCode {
    let env_config = std::env::var_os(lanx_proto::ENV_CONFIG);
    let program_data = std::env::var_os("ProgramData");
    let platform_default = config::default_config_path(program_data.as_deref());
    let config_path = config::resolve_config_path(env_config.as_deref(), &platform_default);
    let config = match config::load_config(&config_path) {
        Ok(config) => config,
        Err(error) => {
            log_config_error(&config_path, &error);
            return ExitCode::from(1);
        }
    };
    run(&config_path, config)
}

/// 配置错误只输出固定类别、安全位置、字段名与规则，不输出字段值或配置原文
/// Configuration errors print only fixed categories, safe positions, field names and rules, without field values or raw configuration text
fn log_config_error(path: &Path, error: &ConfigError) {
    match error {
        ConfigError::Field { .. } => eprintln!("lanx-agent: {}: {error}", path.display()),
        _ => eprintln!("lanx-agent: {error}"),
    }
}

/// 取回后台线程已产生的地区快照并写入缓存，失败时缓存保留上次成功值
/// Collect region snapshots produced by the background thread and store them in the cache; the cache keeps its last successful values on failure
fn apply_region_updates(updates: &Option<Receiver<TraceSnapshot>>, cache: &mut RegionCache) {
    let Some(receiver) = updates else {
        return;
    };
    loop {
        match receiver.try_recv() {
            Ok(snapshot) => cache.apply(snapshot),
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => break,
        }
    }
}

/// 启动日志只包含配置路径、server URL、agent_id、间隔、超时与开关等非敏感信息，不包含 token
/// The startup log contains only non-sensitive information such as the config path, server URL, agent_id, interval, timeout and switches, without the token
fn run(config_path: &Path, config: Config) -> ExitCode {
    let region_updates = region::spawn_region_worker(
        config.dns_resolvers.clone(),
        Duration::from_secs(REGION_FETCH_TIMEOUT_SECONDS),
    );
    if region_updates.is_none() {
        eprintln!("lanx-agent: region probing disabled: failed to start region worker");
    }
    let probe_engine = ProbeEngine::spawn();
    let mut region_cache = RegionCache::new(config.region.clone());
    let mut result_buffer = ResultBuffer::new();

    let ca_cert_state = if config.ca_cert_pem.is_some() {
        "configured"
    } else {
        "system roots"
    };
    let region_state = if config.region.is_some() {
        "manual"
    } else {
        "auto"
    };
    let server_urls = config.server_urls();
    eprintln!(
        "lanx-agent: starting: version={} config={} server={} servers={} agent_id={} interval_seconds={} timeout_seconds={} backoff={}..{}x{} allow_insecure={} region={} dns_resolvers={} ca_cert={} tls={}",
        agent_version(),
        config_path.display(),
        config.server,
        server_urls.len(),
        config.agent_id,
        config.interval_seconds,
        config.timeout_seconds,
        config.backoff_initial_seconds,
        config.backoff_max_seconds,
        config.backoff_multiplier,
        config.allow_insecure,
        region_state,
        config.dns_resolvers.len(),
        ca_cert_state,
        cfg!(feature = "tls")
    );

    let options = ClientOptions {
        agent_id: config.agent_id.clone(),
        token: config.token.clone(),
        timeout: Duration::from_secs(config.timeout_seconds),
        ca_cert_pem: config.ca_cert_pem.clone(),
    };
    let mut interval = Duration::from_secs(config.interval_seconds);
    let mut next_sleep = initial_jitter_delay(interval, &config.agent_id);
    let mut collector = Collector::new();
    let host_details = collector.host_details();
    let hostname = lanx_collect::hostname();
    let mut failover = FailoverState::new(server_urls);
    let mut client: Option<Client> = None;
    let mut backoff_seconds = config.backoff_initial_seconds;
    // 容器中作为 PID 1 运行时内核会忽略未安装处理函数的 SIGTERM，这里显式注册退出信号量
    // The kernel ignores SIGTERM without an installed handler when running as PID 1 in a container, so register an explicit shutdown signal
    let shutdown = Arc::new(ShutdownSignal::new());
    let signal_flag = Arc::clone(&shutdown);
    if let Err(error) = ctrlc::set_handler(move || {
        signal_flag.trigger();
    }) {
        eprintln!("lanx-agent: failed to install the shutdown signal handler: {error}");
    }

    loop {
        if shutdown.is_set() {
            break;
        }
        apply_region_updates(&region_updates, &mut region_cache);
        if client.is_none() {
            let previous_index = failover.active_index;
            let mut last_error = None;
            for (idx, url) in failover.ordered_candidates() {
                if shutdown.is_set() {
                    break;
                }
                match Client::connect(url, &options) {
                    Ok(connected) => {
                        if idx != previous_index {
                            if idx == 0 {
                                eprintln!("lanx-agent: failing back to primary server {url}");
                            } else {
                                eprintln!(
                                    "lanx-agent: failing over to backup server {url} (priority {})",
                                    idx + 1
                                );
                            }
                        } else {
                            eprintln!("lanx-agent: connected to {url}");
                        }
                        failover.set_active(idx);
                        client = Some(connected);
                        break;
                    }
                    Err(error) => {
                        eprintln!("lanx-agent: connect to {url} failed: {error}");
                        last_error = Some(error);
                    }
                }
            }
            if client.is_none() {
                if let Some(error) = last_error {
                    eprintln!(
                        "lanx-agent: all servers failed (last: {error}); retrying in {backoff_seconds}s"
                    );
                }
                if !shutdown.wait_timeout(Duration::from_secs(backoff_seconds)) {
                    break;
                }
                backoff_seconds = next_backoff(
                    backoff_seconds,
                    config.backoff_multiplier,
                    config.backoff_max_seconds,
                );
                continue;
            }
        } else if failover.should_probe_failback() {
            failover.reset_failback_counter();
            for (idx, url) in failover.higher_priority_candidates() {
                if shutdown.is_set() {
                    break;
                }
                if let Ok(connected) = Client::connect(url, &options) {
                    eprintln!(
                        "lanx-agent: failing back to higher-priority server {url} (priority {})",
                        idx + 1
                    );
                    failover.set_active(idx);
                    client = Some(connected);
                    break;
                }
            }
        }

        if !shutdown.wait_timeout(next_sleep) {
            break;
        }
        next_sleep = interval;
        apply_region_updates(&region_updates, &mut region_cache);
        probe_engine.drain_into(&mut result_buffer);

        let metrics = collector.collect();
        let timestamp_ms = match unix_timestamp_ms() {
            Ok(value) => value,
            Err(reason) => {
                eprintln!("lanx-agent: skipping report: {reason}");
                continue;
            }
        };
        let report = build_report(
            &config.agent_id,
            &hostname,
            &host_details,
            RegionSnapshot {
                region: region_cache.region(),
                public_ip: region_cache.public_ip(),
                egress_ipv4: region_cache.egress_ipv4(),
                egress_ipv6: region_cache.egress_ipv6(),
            },
            timestamp_ms,
            metrics,
            result_buffer.results(),
        );
        if let Err(error) = report.validate() {
            eprintln!("lanx-agent: skipping report with invalid fields: {error}");
            continue;
        }
        let Some(active) = client.as_mut() else {
            continue;
        };
        match active.send_report(&report) {
            Ok(ack) => {
                let previous_revision = result_buffer.actions_revision();
                let actions = probe::sanitize_actions(&ack.actions);
                let action_count = actions.len();
                result_buffer.clear_results();
                result_buffer.set_actions(ack.actions_revision, &actions);
                if ack.actions_revision != previous_revision {
                    eprintln!(
                        "lanx-agent: service actions updated: revision={} count={action_count}",
                        ack.actions_revision
                    );
                }
                probe_engine.update_actions(result_buffer.generation(), actions);
                if !config.interval_override {
                    let target_seconds = ack
                        .report_interval_seconds
                        .filter(|secs| {
                            (config::MIN_INTERVAL_SECONDS..=config::MAX_INTERVAL_SECONDS)
                                .contains(secs)
                        })
                        .unwrap_or(config::DEFAULT_INTERVAL_SECONDS);
                    let target_interval = Duration::from_secs(target_seconds);
                    if target_interval != interval {
                        eprintln!(
                            "lanx-agent: report interval updated from server: {}s -> {}s",
                            interval.as_secs(),
                            target_seconds
                        );
                        interval = target_interval;
                    }
                    next_sleep = clamp_scheduled_delay(interval, ack.next_report_delay_ms);
                }
                failover.record_success();
                backoff_seconds = config.backoff_initial_seconds;
            }
            Err(error) => {
                eprintln!("lanx-agent: report failed: {error}; reconnecting in {backoff_seconds}s");
                client = None;
                failover.mark_failed();
                // 上报失败后丢弃已有探测结果并强制重新探测，重试上报只携带新采集的数据
                // After a failed report, discard existing probe results and force fresh probes so retries only carry newly collected data
                let generation = result_buffer.force_refresh();
                probe_engine.force_refresh(generation);
                if !shutdown.wait_timeout(Duration::from_secs(backoff_seconds)) {
                    break;
                }
                backoff_seconds = next_backoff(
                    backoff_seconds,
                    config.backoff_multiplier,
                    config.backoff_max_seconds,
                );
            }
        }
    }
    eprintln!("lanx-agent: shutting down");
    ExitCode::SUCCESS
}

/// 可立即唤醒的无锁退出信号，避免主循环定期轮询休眠带来的无效唤醒，同时保持信号处理器无锁
/// Lock-free wakeable shutdown signal avoiding wasted polling wakeups while keeping the signal handler lock-free
struct ShutdownSignal {
    stopped: AtomicBool,
    thread: thread::Thread,
}

impl ShutdownSignal {
    fn new() -> Self {
        Self {
            stopped: AtomicBool::new(false),
            thread: thread::current(),
        }
    }

    fn trigger(&self) {
        self.stopped.store(true, Ordering::Release);
        self.thread.unpark();
    }

    fn is_set(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// 休眠最多 duration，收到退出信号时立即返回 false
    /// Park up to duration, returning false immediately once shutdown is triggered
    fn wait_timeout(&self, duration: Duration) -> bool {
        let deadline = std::time::Instant::now() + duration;
        while !self.is_set() {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return true;
            }
            thread::park_timeout(remaining);
        }
        false
    }
}

/// 将服务端下发的动态延迟夹紧在 `[0.5 * interval, 1.5 * interval]` 安全范围内，未提供时回退基础间隔
/// Clamp a server-suggested delay to `[0.5 * interval, 1.5 * interval]`, falling back to the base interval when absent
fn clamp_scheduled_delay(interval: Duration, suggested_ms: Option<u64>) -> Duration {
    let Some(ms) = suggested_ms else {
        return interval;
    };
    let p_ms = u64::try_from(interval.as_millis())
        .unwrap_or(u64::MAX)
        .max(1);
    let min_ms = (p_ms / 2).max(1);
    let max_ms = p_ms.saturating_add(p_ms / 2);
    Duration::from_millis(ms.clamp(min_ms, max_ms))
}

/// 首次上报前的轻度随机化延迟（基于 agent_id 与当前纳秒），避免大规模重启时集体同时上报
/// Lightly jitter the first report delay using agent_id and current nanoseconds to avoid thundering herds on restart
fn initial_jitter_delay(interval: Duration, agent_id: &str) -> Duration {
    let p_ms = u64::try_from(interval.as_millis()).unwrap_or(u64::MAX);
    if p_ms <= 1 {
        return interval;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(0))
        .unwrap_or(0);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64 ^ nanos;
    for byte in agent_id.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Duration::from_millis(hash % p_ms)
}

/// 按配置系数计算下一次退避等待秒数并封顶在 max_seconds
/// Compute the next backoff wait in seconds using the configured multiplier and cap it at max_seconds
fn next_backoff(seconds: u64, multiplier: f64, max_seconds: u64) -> u64 {
    if !multiplier.is_finite() || multiplier <= 1.0 {
        return seconds.min(max_seconds);
    }
    let scaled = (seconds as f64 * multiplier).ceil();
    if !scaled.is_finite() || scaled >= max_seconds as f64 {
        max_seconds
    } else {
        (scaled as u64).max(seconds).min(max_seconds)
    }
}

/// 读取当前 Unix 毫秒时间戳，时钟早于纪元或超出范围时返回固定文案
/// Read the current Unix timestamp in milliseconds, returning fixed text when the clock is before the epoch or out of range
fn unix_timestamp_ms() -> Result<u64, &'static str> {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => u64::try_from(duration.as_millis())
            .map_err(|_| "system time is out of the supported range"),
        Err(_) => Err("system clock is before the Unix epoch"),
    }
}

/// 把主机信息、地区、公网 IP、采集指标与服务探测结果组装成待上报的 AgentReport
/// Assemble host details, region, public IP, metrics and service probe results into an AgentReport ready to be sent
#[allow(clippy::too_many_arguments)]
fn agent_version() -> &'static str {
    lanx_proto::version()
}

struct RegionSnapshot {
    region: Option<String>,
    public_ip: Option<String>,
    egress_ipv4: Option<String>,
    egress_ipv6: Option<String>,
}

fn build_report(
    agent_id: &str,
    hostname: &str,
    host: &HostDetails,
    location: RegionSnapshot,
    timestamp_ms: u64,
    metrics: Metrics,
    service_results: Vec<ServiceProbeResult>,
) -> AgentReport {
    AgentReport {
        schema_version: SCHEMA_VERSION,
        agent_id: agent_id.to_owned(),
        hostname: hostname.to_owned(),
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        agent_version: agent_version().to_owned(),
        os_name: host.os_name.clone(),
        os_version: host.os_version.clone(),
        cpu_model: host.cpu_model.clone(),
        region: location.region,
        public_ip: location.public_ip,
        egress_ipv4: location.egress_ipv4,
        egress_ipv6: location.egress_ipv6,
        timestamp_ms,
        metrics,
        service_results,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanx_proto::{CpuMetrics, MemoryMetrics};

    fn empty_metrics() -> Metrics {
        Metrics {
            cpu: CpuMetrics {
                usage_percent: 0.0,
                per_core_percent: Vec::new(),
            },
            memory: MemoryMetrics {
                total_bytes: 0,
                used_bytes: 0,
                available_bytes: 0,
                swap_total_bytes: 0,
                swap_used_bytes: 0,
            },
            disks: Vec::new(),
            networks: Vec::new(),
            processes: None,
            connections: None,
            load: None,
            uptime_seconds: 0,
        }
    }

    fn example_host_details() -> HostDetails {
        HostDetails {
            os_name: Some("Example OS".to_owned()),
            os_version: Some("1.0".to_owned()),
            cpu_model: Some("Example CPU".to_owned()),
        }
    }

    #[test]
    fn next_backoff_doubles_and_caps() {
        assert_eq!(next_backoff(1, 1.5, 10), 2);
        assert_eq!(next_backoff(2, 1.5, 10), 3);
        assert_eq!(next_backoff(3, 1.5, 10), 5);
        assert_eq!(next_backoff(5, 1.5, 10), 8);
        assert_eq!(next_backoff(8, 1.5, 10), 10);
        assert_eq!(next_backoff(10, 1.5, 10), 10);
        assert_eq!(next_backoff(3, 1.0, 10), 3);
        assert_eq!(next_backoff(u64::MAX, 1.5, 10), 10);
    }

    #[test]
    fn unix_timestamp_is_current_positive_milliseconds() {
        let timestamp = unix_timestamp_ms().expect("system clock should be after the Unix epoch");
        assert!(timestamp > 1_700_000_000_000);
    }

    #[test]
    fn build_report_produces_a_valid_report_with_region_and_service_results() {
        let service_results = vec![ServiceProbeResult {
            service_id: "svc-example-01".to_owned(),
            ok: true,
            latency_ms: Some(12),
            checked_ms: 1_700_000_000_000,
            message: None,
        }];
        let report = build_report(
            "example-agent-01",
            "example-host",
            &example_host_details(),
            RegionSnapshot {
                region: Some("US".to_owned()),
                public_ip: Some("192.0.2.1".to_owned()),
                egress_ipv4: Some("192.0.2.1".to_owned()),
                egress_ipv6: Some("2001:db8::1".to_owned()),
            },
            1_700_000_000_000,
            empty_metrics(),
            service_results,
        );
        assert_eq!(report.schema_version, SCHEMA_VERSION);
        assert_eq!(report.agent_id, "example-agent-01");
        assert_eq!(report.os, std::env::consts::OS);
        assert_eq!(report.arch, std::env::consts::ARCH);
        assert_eq!(report.agent_version, agent_version());
        assert_eq!(report.os_name.as_deref(), Some("Example OS"));
        assert_eq!(report.os_version.as_deref(), Some("1.0"));
        assert_eq!(report.cpu_model.as_deref(), Some("Example CPU"));
        assert_eq!(report.region.as_deref(), Some("US"));
        assert_eq!(report.public_ip.as_deref(), Some("192.0.2.1"));
        assert_eq!(report.egress_ipv4.as_deref(), Some("192.0.2.1"));
        assert_eq!(report.egress_ipv6.as_deref(), Some("2001:db8::1"));
        assert_eq!(report.timestamp_ms, 1_700_000_000_000);
        assert_eq!(report.service_results.len(), 1);
        assert_eq!(report.service_results[0].service_id, "svc-example-01");
        assert!(!report.hostname.is_empty());
        assert!(report.validate().is_ok());
    }

    #[test]
    fn region_updates_apply_with_manual_override_and_keep_public_ip() {
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(TraceSnapshot {
                region: "JP".to_owned(),
                public_ip: Some("192.0.2.2".to_owned()),
                egress_ipv4: Some("192.0.2.2".to_owned()),
                egress_ipv6: None,
            })
            .expect("send example trace snapshot");
        let updates = Some(receiver);
        let mut cache = RegionCache::new(Some("US".to_owned()));
        apply_region_updates(&updates, &mut cache);
        assert_eq!(cache.region().as_deref(), Some("US"));
        assert_eq!(cache.public_ip().as_deref(), Some("192.0.2.2"));
        drop(sender);
        apply_region_updates(&updates, &mut cache);
        assert_eq!(cache.public_ip().as_deref(), Some("192.0.2.2"));
    }

    #[test]
    fn failover_state_orders_candidates_and_probes_failback() {
        let mut state = FailoverState::new(vec![
            "https://primary.example.com".to_owned(),
            "https://backup1.example.com".to_owned(),
            "https://backup2.example.com".to_owned(),
        ]);
        assert_eq!(
            state.ordered_candidates(),
            vec![
                (0, "https://primary.example.com"),
                (1, "https://backup1.example.com"),
                (2, "https://backup2.example.com"),
            ]
        );

        state.set_active(1);
        assert_eq!(
            state.ordered_candidates(),
            vec![
                (1, "https://backup1.example.com"),
                (0, "https://primary.example.com"),
                (2, "https://backup2.example.com"),
            ]
        );
        assert_eq!(
            state.higher_priority_candidates(),
            vec![(0, "https://primary.example.com")]
        );

        for _ in 0..FAILBACK_PROBE_INTERVAL_CYCLES {
            assert!(!state.should_probe_failback());
            state.record_success();
        }
        assert!(state.should_probe_failback());
        state.reset_failback_counter();
        assert!(!state.should_probe_failback());

        state.mark_failed();
        assert_eq!(state.active_index, 2);
    }

    #[test]
    fn shutdown_signal_stops_immediately_when_already_set() {
        let shutdown = ShutdownSignal::new();
        shutdown.trigger();
        let started = std::time::Instant::now();
        assert!(!shutdown.wait_timeout(Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn clamp_scheduled_delay_bounds_server_suggestions() {
        let base = Duration::from_secs(10);
        assert_eq!(clamp_scheduled_delay(base, None), base);
        assert_eq!(
            clamp_scheduled_delay(base, Some(100)),
            Duration::from_secs(5)
        );
        assert_eq!(
            clamp_scheduled_delay(base, Some(60_000)),
            Duration::from_secs(15)
        );
        assert_eq!(
            clamp_scheduled_delay(base, Some(11_250)),
            Duration::from_millis(11_250)
        );
    }

    #[test]
    fn initial_jitter_delay_stays_within_base_interval() {
        let base = Duration::from_secs(5);
        for i in 0..32 {
            let id = format!("example-agent-{i}");
            assert!(initial_jitter_delay(base, &id) < base);
        }
    }
}
