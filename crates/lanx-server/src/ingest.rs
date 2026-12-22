//! 上报摄入：时间戳检查、按 agent 限速、入库与历史裁剪
//! 所有拒绝都向连接层返回同一句通用文案，内部细节只写入日志
//!
//! Report ingestion: timestamp checks, per-agent rate limiting, storage and history pruning
//! Every rejection returns the same generic text to the connection layer, while internal details only go to the log

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use lanx_db::{DbError, ServiceResultRow, Store};
use lanx_proto::AgentReport;

use crate::day::{MILLIS_PER_DAY, shift_day, utc_day};
use crate::services::service_applies;

/// 上报时间戳允许领先服务端时钟的最大毫秒数（5 分钟）
/// Maximum number of milliseconds a report timestamp may lead the server clock (5 minutes)
pub const MAX_FUTURE_SKEW_MS: u64 = 5 * 60 * 1000;

/// 回传给连接层的通用拒绝文案
/// Generic rejection text returned to the connection layer
pub const REPORT_REJECTED: &str = "report rejected";

/// 读取当前 Unix 毫秒时间戳，系统时钟早于纪元时返回 0
/// Read the current Unix timestamp in milliseconds, returning 0 when the clock is before the epoch
pub fn server_now_ms() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
        Err(_) => 0,
    }
}

/// 判断上报时间戳是否可被接受：必须放进数据库的 64 位有符号整数且不领先服务端时钟超过 5 分钟
/// Check whether a report timestamp is acceptable: it must fit the database signed 64-bit integer and not lead the server clock by more than 5 minutes
pub fn timestamp_is_acceptable(timestamp_ms: u64, now_ms: u64) -> bool {
    let fits_database = timestamp_ms <= u64::try_from(i64::MAX).unwrap_or(u64::MAX);
    let not_too_far_ahead = timestamp_ms <= now_ms.saturating_add(MAX_FUTURE_SKEW_MS);
    fits_database && not_too_far_ahead
}

/// 判断距上次接受是否仍在最小间隔内，间隔为 0 时不限速，时钟回退按仍在间隔内处理
/// Check whether the minimum interval since the last acceptance has not elapsed; an interval of 0 disables the limit and a clock going backwards counts as still inside the interval
pub fn within_min_interval(last_ms: Option<u64>, now_ms: u64, interval_ms: u64) -> bool {
    match last_ms {
        None => false,
        Some(_) if interval_ms == 0 => false,
        Some(last) => now_ms.saturating_sub(last) < interval_ms,
    }
}

/// 每日清理槽位未运行时的哨兵值
/// Sentinel value for a daily pruning slot that has not run yet
const PRUNE_DAY_UNSET: u64 = u64::MAX;

/// 判断给定 UTC 日序号是否尚未执行过每日清理，未执行时原子占槽并返回 true
/// Check whether the given UTC day index has not been pruned yet, atomically claiming the slot on success
fn claim_prune_day(slot: &AtomicU64, day_index: u64) -> bool {
    let mut current = slot.load(Ordering::Relaxed);
    loop {
        if current == day_index {
            return false;
        }
        match slot.compare_exchange_weak(current, day_index, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
}

/// 计算保留期之前的毫秒截止时刻，下溢时取 0
/// Compute the millisecond cutoff before the retention period, using 0 on underflow
fn retention_cutoff_ms(now_ms: u64, retention_days: u64) -> u64 {
    now_ms.saturating_sub(retention_days.saturating_mul(MILLIS_PER_DAY))
}

/// 计算早于该日期的流量行需要删除，保留天数无法转换时返回 None
/// Compute the day before which traffic rows are deleted, returning None when the retention cannot be converted
fn traffic_cutoff_day(today: &str, retention_days: u64) -> Option<String> {
    let retention = i64::try_from(retention_days).ok()?;
    shift_day(today, -retention)
}

/// 把数据库错误归为固定类别，日志只打印类别而不打印错误携带的参数
/// Map a database error to a fixed category so the log only prints the category instead of the parameters carried by the error
pub fn db_error_category(error: &DbError) -> &'static str {
    match error {
        DbError::InvalidDsn { .. } => "invalid DSN",
        DbError::UnsupportedScheme { .. } => "unsupported scheme",
        DbError::DriverUnavailable { .. } => "driver unavailable",
        DbError::InvalidReport(_) => "invalid report",
        DbError::ReportTooLarge { .. } => "report too large",
        DbError::TimestampOutOfRange { .. } => "timestamp out of range",
        DbError::Json(_) => "json",
        DbError::CorruptData { .. } => "corrupt data",
        DbError::SchemaTooNew { .. } => "schema too new",
        DbError::LockPoisoned => "lock poisoned",
        DbError::Sqlite(_) => "sqlite",
        DbError::Mysql(_) => "mysql",
    }
}

/// 摄入器的运行参数
/// Runtime settings of the ingestor
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IngestOptions {
    /// 同一 agent 两次接受上报之间的最小毫秒间隔
    /// Minimum millisecond interval between accepted reports of one agent
    pub min_report_interval_ms: u64,
    /// 每个 agent 保留的报告条数
    /// Number of reports kept per agent
    pub reports_per_agent: usize,
    /// 每个 agent 保留的报告字节数上限
    /// Byte limit of reports kept per agent
    pub reports_max_bytes_per_agent: usize,
    /// 流量日表的保留天数
    /// Retention in days of the daily traffic table
    pub traffic_retention_days: u64,
    /// 在线会话的保留天数
    /// Retention in days of online sessions
    pub online_retention_days: u64,
    /// 服务探测结果的保留天数
    /// Retention in days of service probe results
    pub service_retention_days: u64,
    /// 判定 agent 仍然在线的上报间隔毫秒数
    /// Report gap in milliseconds under which an agent still counts as online
    pub online_window_ms: u64,
}

impl Default for IngestOptions {
    fn default() -> Self {
        Self {
            min_report_interval_ms: 1000,
            reports_per_agent: 1000,
            reports_max_bytes_per_agent: 16 * 1024 * 1024,
            traffic_retention_days: 365,
            online_retention_days: 30,
            service_retention_days: 30,
            online_window_ms: 180_000,
        }
    }
}

/// 服务器上报历史默认保留天数（超过后每天自动清理一次）
/// Default retention in days for server report history (pruned automatically at most once per UTC day)
const DEFAULT_REPORTS_RETENTION_DAYS: u64 = 30;

/// 常规保留预算下每接受多少条上报才执行一次历史条数与字节裁剪，避免每次写入全表扫描
/// Number of accepted reports between count/byte pruning passes under non-zero budgets to avoid full scans on every write
const PRUNE_EVERY_N_REPORTS: u64 = 50;

/// 保存上报并维护每个 agent 的历史保留量
/// Store reports and maintain the history retention of each agent
pub struct Ingest {
    store: Arc<dyn Store>,
    options: IngestOptions,
    online_window_ms: AtomicU64,
    accepted_counter: AtomicU64,
    last_accepted: Mutex<HashMap<String, AgentAcceptState>>,
    last_reports_prune_day: AtomicU64,
    last_traffic_prune_day: AtomicU64,
    last_online_prune_day: AtomicU64,
    last_service_prune_day: AtomicU64,
}

#[derive(Clone, Copy, Default)]
struct AgentAcceptState {
    last_ms: Option<u64>,
    in_flight: bool,
}

struct AcceptGuard<'a> {
    ingest: &'a Ingest,
    agent_id: &'a str,
    accepted_ms: Option<u64>,
}

impl AcceptGuard<'_> {
    fn commit(&mut self, now_ms: u64) {
        self.accepted_ms = Some(now_ms);
    }
}

impl Drop for AcceptGuard<'_> {
    fn drop(&mut self) {
        let mut map = self.ingest.lock_last_accepted();
        if let Some(entry) = map.get_mut(self.agent_id) {
            entry.in_flight = false;
            if let Some(ms) = self.accepted_ms {
                entry.last_ms = Some(entry.last_ms.map_or(ms, |prev| prev.max(ms)));
            } else if entry.last_ms.is_none() {
                // 首次上报写入失败时移除空占位，避免堆积无效键
                // Remove empty placeholder on first-report failure to avoid retaining dead keys
                map.remove(self.agent_id);
            }
        }
    }
}

impl Ingest {
    /// 使用存储、已配置 agent 与运行参数创建摄入器
    /// Create the ingestor from the store, configured agents and runtime settings
    pub fn new(store: Arc<dyn Store>, options: IngestOptions) -> Self {
        Self {
            store,
            online_window_ms: AtomicU64::new(options.online_window_ms),
            accepted_counter: AtomicU64::new(0),
            options,
            last_accepted: Mutex::new(HashMap::new()),
            last_reports_prune_day: AtomicU64::new(PRUNE_DAY_UNSET),
            last_traffic_prune_day: AtomicU64::new(PRUNE_DAY_UNSET),
            last_online_prune_day: AtomicU64::new(PRUNE_DAY_UNSET),
            last_service_prune_day: AtomicU64::new(PRUNE_DAY_UNSET),
        }
    }

    /// 运行期更新在线会话等待期，供后台修改设置后立即生效
    /// Update the online session grace window at runtime so dashboard setting changes apply immediately
    pub fn set_online_window_ms(&self, window_ms: u64) {
        self.online_window_ms.store(window_ms, Ordering::Relaxed);
    }

    /// 使用服务端当前时间处理一份上报
    /// Handle one report using the current server time
    pub fn handle(&self, report: &AgentReport) -> Result<(), String> {
        self.handle_at_with_enabled(report, server_now_ms(), None)
    }

    /// 使用服务端当前时间与已加载的启用服务 id 列表处理上报，避免重复扫描数据库
    /// Handle one report with the current server time and preloaded enabled service ids to avoid rescanning the database
    pub fn handle_with_enabled_services(
        &self,
        report: &AgentReport,
        enabled_service_ids: &[String],
    ) -> Result<(), String> {
        self.handle_at_with_enabled(report, server_now_ms(), Some(enabled_service_ids))
    }

    /// 使用服务端当前时间与已加载的启用服务 id 列表处理已通过鉴权的上报，避免重复查库校验凭证与扫描目标
    /// Handle an already-authenticated report with preloaded enabled service ids to avoid duplicate credential and target lookups
    pub fn handle_authenticated_with_enabled_services(
        &self,
        report: &AgentReport,
        enabled_service_ids: &[String],
    ) -> Result<(), String> {
        self.handle_inner(report, server_now_ms(), Some(enabled_service_ids), true)
    }

    /// 使用给定时间处理一份上报，便于对限速与时间戳规则做确定性测试
    /// Handle one report at a given time so the rate limit and timestamp rules can be tested deterministically
    #[cfg(test)]
    fn handle_at(&self, report: &AgentReport, now_ms: u64) -> Result<(), String> {
        self.handle_at_with_enabled(report, now_ms, None)
    }

    fn handle_at_with_enabled(
        &self,
        report: &AgentReport,
        now_ms: u64,
        preloaded_enabled: Option<&[String]>,
    ) -> Result<(), String> {
        self.handle_inner(report, now_ms, preloaded_enabled, false)
    }

    fn handle_inner(
        &self,
        report: &AgentReport,
        now_ms: u64,
        preloaded_enabled: Option<&[String]>,
        authenticated: bool,
    ) -> Result<(), String> {
        if report.validate().is_err() {
            return Err(REPORT_REJECTED.to_owned());
        }
        if !timestamp_is_acceptable(report.timestamp_ms, now_ms) {
            return Err(REPORT_REJECTED.to_owned());
        }
        if !authenticated && !self.knows_agent(&report.agent_id) {
            return Err(REPORT_REJECTED.to_owned());
        }

        // 按 agent 占位限速：保证同一 agent 并发连接原子互斥，同时不阻塞其他 agent 的数据库写入
        // Per-agent in-flight reservation: keeps same-agent rate limiting atomic without serializing different agents across DB I/O
        let mut accept_guard = self
            .claim_accept_slot(&report.agent_id, now_ms)
            .ok_or_else(|| REPORT_REJECTED.to_owned())?;

        let service_rows = self.collect_service_rows(report, preloaded_enabled);
        let online_window_ms = self.online_window_ms.load(Ordering::Relaxed);
        let seq = self.accepted_counter.fetch_add(1, Ordering::Relaxed);
        let should_prune = self.options.reports_per_agent == 0
            || self.options.reports_max_bytes_per_agent == 0
            || seq.is_multiple_of(PRUNE_EVERY_N_REPORTS);
        let prune_reports = should_prune.then_some((
            self.options.reports_per_agent,
            self.options.reports_max_bytes_per_agent,
        ));

        if let Err(error) = self.store.ingest_report(
            report,
            now_ms,
            online_window_ms,
            &service_rows,
            prune_reports,
        ) {
            eprintln!(
                "lanx-server: failed to store a report ({})",
                db_error_category(&error)
            );
            return Err(REPORT_REJECTED.to_owned());
        }
        if let Some(guard) = accept_guard.as_mut() {
            guard.commit(now_ms);
        }
        drop(accept_guard);

        self.prune_reports_once(now_ms);
        self.prune_traffic_once(now_ms);
        self.prune_online_once(now_ms);
        self.prune_service_once(now_ms);
        Ok(())
    }

    /// 过滤并构建本次上报中属于已启用服务目标的结果行
    /// Filter and build service result rows belonging to enabled targets for this report
    fn collect_service_rows(
        &self,
        report: &AgentReport,
        preloaded_enabled: Option<&[String]>,
    ) -> Vec<ServiceResultRow> {
        if report.service_results.is_empty() {
            return Vec::new();
        }
        if let Some(enabled_ids) = preloaded_enabled {
            report
                .service_results
                .iter()
                .filter(|result| enabled_ids.iter().any(|id| id == &result.service_id))
                .map(|result| ServiceResultRow {
                    service_id: result.service_id.clone(),
                    agent_id: report.agent_id.clone(),
                    ok: result.ok,
                    latency_ms: result.latency_ms,
                    checked_ms: result.checked_ms,
                })
                .collect()
        } else {
            let targets = match self.store.list_service_targets() {
                Ok(targets) => targets,
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to list service targets ({})",
                        db_error_category(&error)
                    );
                    return Vec::new();
                }
            };
            let group = match self.store.agent_metadata(&report.agent_id) {
                Ok(metadata) => metadata.and_then(|entry| entry.group_name),
                Err(error) => {
                    eprintln!(
                        "lanx-server: failed to read agent metadata ({})",
                        db_error_category(&error)
                    );
                    return Vec::new();
                }
            };
            let enabled: HashSet<&str> = targets
                .iter()
                .filter(|target| {
                    target.enabled && service_applies(target, &report.agent_id, group.as_deref())
                })
                .map(|target| target.id.as_str())
                .collect();
            report
                .service_results
                .iter()
                .filter(|result| enabled.contains(result.service_id.as_str()))
                .map(|result| ServiceResultRow {
                    service_id: result.service_id.clone(),
                    agent_id: report.agent_id.clone(),
                    ok: result.ok,
                    latency_ms: result.latency_ms,
                    checked_ms: result.checked_ms,
                })
                .collect()
        }
    }

    /// 每个 UTC 日最多清理一次超过保留期的服务器上报历史，失败只记录固定类别
    /// Prune server report history older than the retention window at most once per UTC day, logging only a fixed category on failure
    fn prune_reports_once(&self, now_ms: u64) {
        if !claim_prune_day(&self.last_reports_prune_day, now_ms / MILLIS_PER_DAY) {
            return;
        }
        let cutoff = retention_cutoff_ms(now_ms, DEFAULT_REPORTS_RETENTION_DAYS);
        if let Err(error) = self.store.prune_reports_before(cutoff) {
            eprintln!(
                "lanx-server: failed to prune old reports ({})",
                db_error_category(&error)
            );
        }
    }

    /// 每个 UTC 日最多清理一次早于保留期的流量日表，失败只记录固定类别
    /// Prune traffic days older than the retention at most once per UTC day, logging only a fixed category on failure
    fn prune_traffic_once(&self, now_ms: u64) {
        if !claim_prune_day(&self.last_traffic_prune_day, now_ms / MILLIS_PER_DAY) {
            return;
        }
        let today = utc_day(now_ms);
        let Some(cutoff) = traffic_cutoff_day(&today, self.options.traffic_retention_days) else {
            return;
        };
        if let Err(error) = self.store.prune_traffic_before(&cutoff) {
            eprintln!(
                "lanx-server: failed to prune stored traffic ({})",
                db_error_category(&error)
            );
        }
    }

    /// 每个 UTC 日最多清理一次早于保留期的在线会话，失败只记录固定类别
    /// Prune online sessions older than the retention at most once per UTC day, logging only a fixed category on failure
    fn prune_online_once(&self, now_ms: u64) {
        if !claim_prune_day(&self.last_online_prune_day, now_ms / MILLIS_PER_DAY) {
            return;
        }
        let cutoff = retention_cutoff_ms(now_ms, self.options.online_retention_days);
        if let Err(error) = self.store.prune_online_before(cutoff) {
            eprintln!(
                "lanx-server: failed to prune online sessions ({})",
                db_error_category(&error)
            );
        }
    }

    /// 每个 UTC 日最多清理一次早于保留期的服务结果，失败只记录固定类别
    /// Prune service results older than the retention at most once per UTC day, logging only a fixed category on failure
    fn prune_service_once(&self, now_ms: u64) {
        if !claim_prune_day(&self.last_service_prune_day, now_ms / MILLIS_PER_DAY) {
            return;
        }
        let cutoff = retention_cutoff_ms(now_ms, self.options.service_retention_days);
        if let Err(error) = self.store.prune_service_results_before(cutoff) {
            eprintln!(
                "lanx-server: failed to prune service results ({})",
                db_error_category(&error)
            );
        }
    }

    fn claim_accept_slot<'a>(
        &'a self,
        agent_id: &'a str,
        now_ms: u64,
    ) -> Option<Option<AcceptGuard<'a>>> {
        if self.options.min_report_interval_ms == 0 {
            return Some(None);
        }
        let mut map = self.lock_last_accepted();
        let entry = map.entry(agent_id.to_owned()).or_default();
        if entry.in_flight
            || within_min_interval(entry.last_ms, now_ms, self.options.min_report_interval_ms)
        {
            return None;
        }
        entry.in_flight = true;
        Some(Some(AcceptGuard {
            ingest: self,
            agent_id,
            accepted_ms: None,
        }))
    }

    fn lock_last_accepted(&self) -> MutexGuard<'_, HashMap<String, AgentAcceptState>> {
        self.last_accepted
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 判断 agent 是否来自数据库托管凭证，数据库错误按未知处理并记录类别
    /// Check whether an agent has a database-managed credential, treating database errors as unknown and logging the category
    fn knows_agent(&self, agent_id: &str) -> bool {
        match self.store.agent_credential_digest(agent_id) {
            Ok(digest) => digest.is_some(),
            Err(error) => {
                eprintln!(
                    "lanx-server: failed to read an agent credential ({})",
                    db_error_category(&error)
                );
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lanx_db::Store;
    use lanx_proto::{
        AgentReport, CpuMetrics, MemoryMetrics, Metrics, NetworkMetrics, SCHEMA_VERSION,
        ServiceProbeResult,
    };

    use super::{
        Ingest, IngestOptions, MAX_FUTURE_SKEW_MS, PRUNE_DAY_UNSET, claim_prune_day,
        retention_cutoff_ms, timestamp_is_acceptable, traffic_cutoff_day, within_min_interval,
    };
    use crate::day::{MILLIS_PER_DAY, parse_day};

    fn memory_store() -> Arc<dyn Store> {
        let store = lanx_db::open("sqlite://:memory:").expect("in-memory store");
        store.migrate().expect("migrate the in-memory store");
        store
            .upsert_agent_credential("example", &[0x11; 32], 1_000)
            .expect("store agent credential");
        store
    }

    fn sample_report(agent_id: &str, timestamp_ms: u64) -> AgentReport {
        AgentReport {
            schema_version: SCHEMA_VERSION,
            agent_id: agent_id.to_owned(),
            hostname: "example-host".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            agent_version: "0.1.0".to_owned(),
            os_name: None,
            os_version: None,
            cpu_model: None,
            region: None,
            public_ip: None,
            egress_ipv4: None,
            egress_ipv6: None,
            timestamp_ms,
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
                disks: Vec::new(),
                networks: Vec::new(),
                processes: None,
                connections: None,
                load: None,
                uptime_seconds: 3600,
            },
            service_results: Vec::new(),
        }
    }

    #[test]
    fn accepts_timestamps_within_the_database_range_and_future_skew() {
        let now = 1_700_000_000_000;
        assert!(timestamp_is_acceptable(now, now));
        assert!(timestamp_is_acceptable(now - 1000, now));
        assert!(timestamp_is_acceptable(now + MAX_FUTURE_SKEW_MS, now));
        assert!(!timestamp_is_acceptable(now + MAX_FUTURE_SKEW_MS + 1, now));
        assert!(!timestamp_is_acceptable(u64::MAX, now));
        assert!(!timestamp_is_acceptable(
            u64::try_from(i64::MAX).unwrap_or(u64::MAX) + 1,
            u64::MAX
        ));
    }

    #[test]
    fn applies_the_minimum_interval() {
        assert!(!within_min_interval(None, 1000, 1000));
        assert!(!within_min_interval(Some(1000), 1000, 0));
        assert!(within_min_interval(Some(1000), 1500, 1000));
        assert!(!within_min_interval(Some(1000), 2000, 1000));
        assert!(within_min_interval(Some(2000), 1500, 1000));
    }

    #[test]
    fn runs_traffic_pruning_at_most_once_per_utc_day() {
        let slot = std::sync::atomic::AtomicU64::new(PRUNE_DAY_UNSET);
        assert!(claim_prune_day(&slot, 100));
        assert!(!claim_prune_day(&slot, 100));
        assert!(claim_prune_day(&slot, 101));
    }

    #[test]
    fn computes_the_traffic_cutoff_from_the_retention() {
        assert_eq!(
            traffic_cutoff_day("2024-01-10", 7).as_deref(),
            Some("2024-01-03")
        );
        assert_eq!(
            traffic_cutoff_day("2024-03-01", 1).as_deref(),
            Some("2024-02-29")
        );
        assert_eq!(traffic_cutoff_day("not-a-day", 7), None);
        assert_eq!(
            retention_cutoff_ms(10 * MILLIS_PER_DAY, 3),
            7 * MILLIS_PER_DAY
        );
        assert_eq!(retention_cutoff_ms(1_000, 3), 0);
    }

    #[test]
    fn prunes_old_traffic_after_a_successful_save() {
        let store = memory_store();
        let day_ms = |text: &str| -> u64 {
            let days = parse_day(text).expect("example day");
            u64::try_from(days).expect("non-negative day") * MILLIS_PER_DAY
        };
        let traffic_report = |timestamp_ms: u64, uptime_seconds: u64, rx_bytes: u64| {
            let mut report = sample_report("example", timestamp_ms);
            report.metrics.uptime_seconds = uptime_seconds;
            report.metrics.networks = vec![NetworkMetrics {
                interface: "example0".to_owned(),
                rx_bytes,
                tx_bytes: rx_bytes,
                rx_bytes_per_sec: 1.0,
                tx_bytes_per_sec: 1.0,
                mac_address: None,
                ipv4_addrs: Vec::new(),
                ipv6_addrs: Vec::new(),
            }];
            report
        };
        store
            .save_report(
                &traffic_report(day_ms("2024-01-01"), 100, 1000),
                day_ms("2024-01-01"),
            )
            .expect("save the first example report");
        store
            .save_report(
                &traffic_report(day_ms("2024-01-02"), 200, 1500),
                day_ms("2024-01-02"),
            )
            .expect("save the second example report");
        store
            .save_report(
                &traffic_report(day_ms("2024-01-30"), 300, 2000),
                day_ms("2024-01-30"),
            )
            .expect("save the third example report");
        assert_eq!(
            store
                .traffic_daily("example", "2024-01-01", "2024-01-31", None)
                .expect("traffic rows")
                .len(),
            2
        );

        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                traffic_retention_days: 7,
                ..IngestOptions::default()
            },
        );
        assert!(
            ingest
                .handle_at(
                    &sample_report("example", day_ms("2024-02-01")),
                    day_ms("2024-02-01")
                )
                .is_ok()
        );
        let marker = ingest
            .last_traffic_prune_day
            .load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(marker, day_ms("2024-02-01") / crate::day::MILLIS_PER_DAY);

        let remaining = store
            .traffic_daily("example", "2024-01-01", "2024-12-31", None)
            .expect("remaining traffic rows");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].day, "2024-01-30");
    }

    #[test]
    fn stores_reports_and_enforces_the_rate_limit() {
        let store = memory_store();
        let ingest = Ingest::new(Arc::clone(&store), IngestOptions::default());
        let report = sample_report("example", 1000);

        assert!(ingest.handle_at(&report, 10_000).is_ok());
        assert!(ingest.handle_at(&report, 10_500).is_err());
        assert_eq!(
            store.report_history("example", 10).expect("history").len(),
            1
        );

        assert!(ingest.handle_at(&report, 11_000).is_ok());
        assert_eq!(
            store.report_history("example", 10).expect("history").len(),
            2
        );
    }

    #[test]
    fn rejects_invalid_reports_unknown_agents_and_future_timestamps() {
        let store = memory_store();
        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                ..IngestOptions::default()
            },
        );
        let now = 10_000;

        let mut invalid = sample_report("example", 1000);
        invalid.metrics.cpu.usage_percent = 101.0;
        assert!(ingest.handle_at(&invalid, now).is_err());

        assert!(
            ingest
                .handle_at(&sample_report("unknown", 1000), now)
                .is_err()
        );
        assert!(
            ingest
                .handle_at(&sample_report("example", now + MAX_FUTURE_SKEW_MS + 1), now)
                .is_err()
        );
        assert!(
            ingest
                .handle_at(&sample_report("example", now + MAX_FUTURE_SKEW_MS), now)
                .is_ok()
        );

        assert_eq!(
            store.report_history("example", 10).expect("history").len(),
            1
        );
    }

    #[test]
    fn prunes_history_by_count_periodically() {
        let store = memory_store();
        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                reports_per_agent: 2,
                ..IngestOptions::default()
            },
        );
        for index in 0..=super::PRUNE_EVERY_N_REPORTS {
            let report = sample_report("example", 1000 + index);
            assert!(ingest.handle_at(&report, 10_000 + index).is_ok());
        }
        assert_eq!(
            store.report_history("example", 10).expect("history").len(),
            2
        );
    }

    #[test]
    fn prunes_history_by_size_after_each_save() {
        let store = memory_store();
        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                reports_max_bytes_per_agent: 1024 * 1024,
                ..IngestOptions::default()
            },
        );
        for index in 0..3 {
            let report = sample_report("example", 1000 + index);
            assert!(ingest.handle_at(&report, 10_000 + index).is_ok());
        }
        let history = store.report_history("example", 10).expect("history");
        assert_eq!(history.len(), 3);
    }

    #[test]
    fn accepts_reports_from_database_managed_agents() {
        let store = memory_store();
        store
            .upsert_agent_credential("example-webui", &[0x44; 32], 1_000)
            .expect("store the example credential");
        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                ..IngestOptions::default()
            },
        );
        assert!(
            ingest
                .handle_at(&sample_report("example-webui", 1_000), 10_000)
                .is_ok()
        );
        assert!(
            ingest
                .handle_at(&sample_report("example-unknown", 1_000), 10_000)
                .is_err()
        );
    }

    #[test]
    fn saves_only_enabled_service_results_and_records_online_state() {
        let store = memory_store();
        for (id, enabled) in [("svc-enabled", true), ("svc-disabled", false)] {
            store
                .upsert_service_target(&lanx_db::ServiceTarget {
                    id: id.to_owned(),
                    name: "Example".to_owned(),
                    kind: "tcp".to_owned(),
                    target: "example.com:443".to_owned(),
                    interval_seconds: 60,
                    timeout_ms: 3000,
                    enabled,
                    groups: Vec::new(),
                    agents: Vec::new(),
                    created_ms: 1_000,
                    updated_ms: 1_000,
                })
                .expect("store the example target");
        }
        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                ..IngestOptions::default()
            },
        );
        let mut report = sample_report("example", 1_000);
        report.service_results = ["svc-enabled", "svc-disabled", "svc-unknown"]
            .into_iter()
            .map(|service_id| ServiceProbeResult {
                service_id: service_id.to_owned(),
                ok: true,
                latency_ms: Some(5),
                checked_ms: 1_000,
                message: None,
            })
            .collect();
        assert!(ingest.handle_at(&report, 10_000).is_ok());

        let rows = store
            .service_results_since(0, 10)
            .expect("stored service results");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].service_id, "svc-enabled");
        assert_eq!(rows[0].agent_id, "example");

        let online = store
            .online_history("example", 0, 20_000, 20_000, 30_000)
            .expect("online history");
        assert!(!online.periods.is_empty());
    }

    #[test]
    fn service_results_outside_the_agent_coverage_are_ignored() {
        let store = memory_store();
        store
            .upsert_service_target(&lanx_db::ServiceTarget {
                id: "svc-other".to_owned(),
                name: "Example".to_owned(),
                kind: "tcp".to_owned(),
                target: "example.com:443".to_owned(),
                interval_seconds: 60,
                timeout_ms: 3000,
                enabled: true,
                groups: Vec::new(),
                agents: vec!["example-other".to_owned()],
                created_ms: 1_000,
                updated_ms: 1_000,
            })
            .expect("store the example target");
        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                ..IngestOptions::default()
            },
        );
        let mut report = sample_report("example", 1_000);
        report.service_results = vec![ServiceProbeResult {
            service_id: "svc-other".to_owned(),
            ok: true,
            latency_ms: Some(5),
            checked_ms: 1_000,
            message: None,
        }];
        assert!(ingest.handle_at(&report, 10_000).is_ok());
        assert!(
            store
                .service_results_since(0, 10)
                .expect("stored service results")
                .is_empty()
        );
    }

    #[test]
    fn prunes_online_rows_after_a_save() {
        let store = memory_store();
        let day_ms = |text: &str| -> u64 {
            let days = parse_day(text).expect("example day");
            u64::try_from(days).expect("non-negative day") * MILLIS_PER_DAY
        };
        let old = day_ms("2024-01-01");
        let now = day_ms("2024-03-01");
        store
            .record_online("example", old, 30_000)
            .expect("record the old activity");
        let ingest = Ingest::new(
            Arc::clone(&store),
            IngestOptions {
                min_report_interval_ms: 0,
                online_retention_days: 30,
                service_retention_days: 30,
                ..IngestOptions::default()
            },
        );
        assert!(
            ingest
                .handle_at(&sample_report("example", now), now)
                .is_ok()
        );

        let cutoff = now - 30 * MILLIS_PER_DAY;
        let online = store
            .online_history("example", 0, now, now, 30_000)
            .expect("online history");
        assert!(
            online
                .periods
                .iter()
                .all(|period| period.start_ms >= cutoff)
        );
    }

    #[test]
    fn accept_slot_serializes_same_agent_but_allows_other_agents_concurrently() {
        let ingest = Ingest::new(
            memory_store(),
            IngestOptions {
                min_report_interval_ms: 1_000,
                ..IngestOptions::default()
            },
        );

        // First agent holds an in-flight slot
        let mut guard_a = ingest
            .claim_accept_slot("agent-a", 10_000)
            .expect("agent-a should pass")
            .expect("rate limit enabled should return a guard");
        // Same agent is rejected while in flight
        assert!(ingest.claim_accept_slot("agent-a", 10_001).is_none());
        // Different agent proceeds concurrently without blocking
        let guard_b = ingest
            .claim_accept_slot("agent-b", 10_001)
            .expect("agent-b should proceed concurrently")
            .expect("rate limit enabled should return a guard");

        // Dropping agent-b without commit clears in_flight and does not record last_ms
        drop(guard_b);
        assert!(ingest.claim_accept_slot("agent-b", 10_002).is_some());
        assert!(!ingest.lock_last_accepted().contains_key("agent-b"));

        // Committing agent-a records last_ms and enforces min_report_interval_ms
        guard_a.commit(10_000);
        drop(guard_a);
        assert!(ingest.claim_accept_slot("agent-a", 10_500).is_none());
        assert!(ingest.claim_accept_slot("agent-a", 11_000).is_some());
    }

    #[test]
    fn accept_slot_skips_tracking_when_interval_is_zero() {
        let ingest = Ingest::new(
            memory_store(),
            IngestOptions {
                min_report_interval_ms: 0,
                ..IngestOptions::default()
            },
        );
        let first = ingest.claim_accept_slot("agent-a", 10_000);
        let second = ingest.claim_accept_slot("agent-a", 10_000);
        assert!(matches!(first, Some(None)));
        assert!(matches!(second, Some(None)));
        assert!(ingest.lock_last_accepted().is_empty());
    }
}
