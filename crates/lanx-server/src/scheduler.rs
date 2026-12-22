//! 无状态哈希绝对相位调度器：O(1) 时间、零状态内存、使用单调时钟将任意间隔的 Agent 平滑对齐到各自目标相位
//! Stateless hash-phase report scheduler: O(1) time, zero per-agent memory and monotonic clock alignment for arbitrary intervals

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// 服务端未配置单节点上报间隔时的默认间隔（秒），与 lanx-agent 默认值保持一致
/// Default report interval in seconds when no per-agent interval is configured, matching lanx-agent
pub const DEFAULT_REPORT_INTERVAL_SECONDS: u64 = 5;

/// 默认连续漏报多少个预期周期后判定节点离线
/// Default number of consecutive missed expected report cycles before marking an agent offline
pub const DEFAULT_OFFLINE_MISSED_REPORTS: u64 = 3;

/// 允许配置的连续漏报离线阈值范围
/// Allowed range for the consecutive missed report offline threshold
pub const MIN_OFFLINE_MISSED_REPORTS: u64 = 2;
pub const MAX_OFFLINE_MISSED_REPORTS: u64 = 50;

/// 将旧版 `offline_after_seconds` 向上取整换算为连续漏报容忍次数，并夹紧到允许范围
/// Convert legacy `offline_after_seconds` into a missed-report count (rounded up), clamped to the allowed range
pub fn missed_reports_from_seconds(seconds: u64, base_interval_seconds: u64) -> u64 {
    let interval = base_interval_seconds.max(1);
    seconds
        .div_ceil(interval)
        .clamp(MIN_OFFLINE_MISSED_REPORTS, MAX_OFFLINE_MISSED_REPORTS)
}

/// 根据当前有效上报间隔和连续漏报阈值计算离线判定窗口（秒）
/// Compute the offline detection window in seconds from the effective report interval and missed-report threshold
pub fn offline_window_seconds(effective_interval_seconds: u64, missed_reports: u64) -> u64 {
    let interval = effective_interval_seconds.max(1);
    let multiplier = missed_reports.clamp(MIN_OFFLINE_MISSED_REPORTS, MAX_OFFLINE_MISSED_REPORTS);
    interval.saturating_mul(multiplier)
}

/// 自适应动态间隔允许自动拉长的上限（秒），避免节点在极端压力下完全停报
/// Upper bound in seconds for adaptive report interval stretching so nodes never stop reporting under extreme load
const MAX_ADAPTIVE_INTERVAL_SECONDS: u64 = 60;

/// 期望的稳态处理忙碌度目标（35%），低于该值保持基础间隔以保证实时性
/// Target steady-state processing utilization (35%); below this threshold keep the base interval for responsiveness
const TARGET_UTILIZATION: f64 = 0.35;

/// 实时 EMA 负载统计（使用整数原子变量做到零锁开销）
/// Lock-free EMA load statistics using integer atomics
#[derive(Debug)]
struct LoadTracker {
    /// 用于将并发度（利特尔法则 L = λ * W）归一化为单核忙碌度的并行度基数
    /// Parallelism divisor normalizing Little's Law concurrency (L = λ * W) into per-core utilization
    parallelism: usize,
    /// 上一次采样时刻（相对 origin 的微秒数）
    /// Timestamp of the previous sample in microseconds since origin
    last_sample_us: AtomicU64,
    /// 平滑后的单次上报处理耗时（微秒）
    /// Exponential moving average of single-report handling latency (microseconds)
    ema_service_us: AtomicU64,
    /// 平滑后的请求间隔（微秒）
    /// Exponential moving average of inter-arrival time (microseconds)
    ema_inter_arrival_us: AtomicU64,
}

impl LoadTracker {
    fn new() -> Self {
        let parallelism = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .clamp(1, 64);
        Self::with_parallelism(parallelism)
    }

    fn with_parallelism(parallelism: usize) -> Self {
        Self {
            parallelism: parallelism.max(1),
            last_sample_us: AtomicU64::new(0),
            ema_service_us: AtomicU64::new(0),
            ema_inter_arrival_us: AtomicU64::new(0),
        }
    }

    fn record(&self, now_us: u64, service_us: u64) {
        let prev_us = self.last_sample_us.swap(now_us, Ordering::Relaxed);
        if prev_us > 0 && now_us > prev_us {
            let gap = now_us - prev_us;
            update_ema(&self.ema_inter_arrival_us, gap);
        }
        update_ema(&self.ema_service_us, service_us.max(1));
    }

    /// 计算按并行度归一化后的实时处理忙碌度（(ema_service_us / ema_inter_arrival_us) / parallelism）
    /// Compute live per-core utilization normalized by parallelism ((ema_service_us / ema_inter_arrival_us) / parallelism)
    fn utilization(&self) -> f64 {
        let svc = self.ema_service_us.load(Ordering::Relaxed);
        let gap = self.ema_inter_arrival_us.load(Ordering::Relaxed);
        if svc == 0 || gap == 0 {
            return 0.0;
        }
        ((svc as f64) / (gap as f64)) / (self.parallelism as f64)
    }
}

/// 用 alpha = 1/8 的指数滑动平均通过 CAS 循环无锁更新原子计数器
/// Lock-free exponential moving average update with alpha = 1/8 using a CAS loop
fn update_ema(slot: &AtomicU64, sample: u64) {
    let mut cur = slot.load(Ordering::Relaxed);
    loop {
        let next = if cur == 0 {
            sample
        } else {
            // (7 * cur + sample) / 8
            cur.saturating_mul(7).saturating_add(sample) / 8
        };
        match slot.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
}

/// 无状态哈希相位调度器 + 实时 EMA 自适应上报间隔控制器
/// Stateless hash-phase scheduler with live EMA adaptive report interval control
#[derive(Debug)]
pub struct ReportScheduler {
    origin: Instant,
    secret_key: u64,
    load: LoadTracker,
}

impl ReportScheduler {
    /// 使用单调时钟原点与进程随机种子创建调度器
    /// Create a scheduler anchored at the current monotonic instant with a random process seed
    pub fn new() -> Self {
        let mut key_bytes = [0_u8; 8];
        if getrandom::fill(&mut key_bytes).is_err() {
            key_bytes = 0x9e37_79b9_7f4a_7c15_u64.to_le_bytes();
        }
        Self {
            origin: Instant::now(),
            secret_key: u64::from_le_bytes(key_bytes),
            load: LoadTracker::new(),
        }
    }

    #[cfg(test)]
    fn with_seed(secret_key: u64) -> Self {
        Self {
            origin: Instant::now(),
            secret_key,
            load: LoadTracker::new(),
        }
    }

    /// 记录一次真实上报处理耗时（微秒），驱动实时弹性间隔计算
    /// Record one actual report handling duration (microseconds) to drive live adaptive interval calculation
    pub fn record_report_latency(&self, elapsed_us: u64) {
        let now_us = u64::try_from(self.origin.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.load.record(now_us, elapsed_us);
    }

    /// 结合当前实时负载忙碌度动态计算有效上报间隔（秒）；低负载时保持基础间隔不变
    /// Dynamically compute the effective report interval (seconds) from live utilization; keeps base_interval under light load
    pub fn effective_interval_seconds(&self, base_interval_seconds: u64) -> u64 {
        adaptive_interval_seconds(base_interval_seconds, self.load.utilization())
    }

    /// 计算本轮下次上报建议延迟（毫秒）；当安全余量不足时返回 None，避免截断导致提前上报
    /// Compute the suggested delay (ms) before the next report; returns None when headroom is insufficient so we never push early reports
    pub fn next_delay_ms(
        &self,
        agent_id: &str,
        interval_seconds: u64,
        online_window_ms: u64,
        idle_timeout_ms: u64,
    ) -> Option<u64> {
        let now_ms = u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX);
        compute_delay_ms(
            agent_id,
            self.secret_key,
            interval_seconds,
            now_ms,
            online_window_ms,
            idle_timeout_ms,
        )
    }
}

/// 纯函数：根据实时处理忙碌度按比例弹性拉长间隔，低负载时原样返回基础间隔
/// Pure function: stretch the interval proportionally when live utilization exceeds the target, returning base_interval otherwise
pub fn adaptive_interval_seconds(base_interval_seconds: u64, utilization: f64) -> u64 {
    let base = base_interval_seconds.max(1);
    if !utilization.is_finite() || utilization <= TARGET_UTILIZATION {
        return base;
    }
    let scale = utilization / TARGET_UTILIZATION;
    let stretched = (base as f64 * scale).ceil();
    if !stretched.is_finite() {
        return base.max(MAX_ADAPTIVE_INTERVAL_SECONDS);
    }
    let max_interval = base.max(MAX_ADAPTIVE_INTERVAL_SECONDS);
    (stretched as u64).clamp(base, max_interval)
}

impl Default for ReportScheduler {
    fn default() -> Self {
        Self::new()
    }
}

/// 带密钥的稳定 64 位哈希（FNV-1a + SplitMix64 终混），用于将任意 agent_id 均匀映射到目标相位
/// Keyed stable 64-bit hash (FNV-1a + SplitMix64 finalizer) mapping any agent_id evenly onto a target phase
fn keyed_hash(secret_key: u64, agent_id: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64 ^ secret_key;
    for byte in agent_id.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(0x94d0_49bb_1331_11eb);
    hash ^ (hash >> 31)
}

/// 纯函数：给定单调时钟毫秒数、周期、离线窗口与连接超时，计算平滑对齐到目标相位的下次延迟
/// Pure calculation: given monotonic ms, interval, online window and idle timeout, return the smoothed delay aligning to the target phase
pub fn compute_delay_ms(
    agent_id: &str,
    secret_key: u64,
    interval_seconds: u64,
    now_ms: u64,
    online_window_ms: u64,
    idle_timeout_ms: u64,
) -> Option<u64> {
    if interval_seconds == 0 {
        return None;
    }
    let p = interval_seconds.saturating_mul(1000);
    let limit = online_window_ms.min(idle_timeout_ms);
    let safety_margin = (limit / 5).max(1_000);
    let d_max = limit.saturating_sub(safety_margin);
    if d_max <= p {
        return None;
    }
    let h = (p / 2).min(d_max.saturating_sub(p));
    if h == 0 {
        return None;
    }

    let phase = keyed_hash(secret_key, agent_id) % p;
    let p_i = i128::from(p);
    let target_i = i128::from(phase);
    let predicted_i = i128::from(now_ms.saturating_add(p));
    let mut err = (target_i - predicted_i).rem_euclid(p_i);
    if err >= p_i / 2 {
        err -= p_i;
    }
    let h_i = i128::from(h);
    let clamped = err.clamp(-h_i, h_i);
    let delay = i128::from(p) + clamped;
    u64::try_from(delay).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_none_when_window_or_idle_timeout_has_no_headroom() {
        // offline_after = 5s, interval = 5s -> d_max = 4s <= 5s -> must return None
        assert_eq!(
            compute_delay_ms("example-1", 42, 5, 10_000, 5_000, 120_000),
            None
        );
        // idle_timeout = 5s -> same safety cutoff
        assert_eq!(
            compute_delay_ms("example-1", 42, 5, 10_000, 180_000, 5_000),
            None
        );
        // interval = 0 -> None
        assert_eq!(
            compute_delay_ms("example-1", 42, 0, 10_000, 180_000, 120_000),
            None
        );
    }

    #[test]
    fn delay_stays_within_bounds_and_never_exceeds_d_max() {
        let seed = 0x1234_5678_9abc_def0;
        for interval_s in [1_u64, 5, 7, 10, 15, 30, 45, 60, 120] {
            let p = interval_s * 1000;
            let online = 180_000;
            let idle = 180_000;
            let limit = online.min(idle);
            let d_max = limit - (limit / 5).max(1_000);
            for i in 0..50 {
                let id = format!("agent-{interval_s}-{i}");
                let now = i * 317;
                if let Some(d) = compute_delay_ms(&id, seed, interval_s, now, online, idle) {
                    assert!(
                        d >= p / 2,
                        "delay {d} below 0.5*p for interval {interval_s}"
                    );
                    assert!(
                        d <= p + p / 2,
                        "delay {d} above 1.5*p for interval {interval_s}"
                    );
                    assert!(d <= d_max, "delay {d} exceeded d_max {d_max}");
                }
            }
        }
    }

    #[test]
    fn tight_headroom_converges_gradually_over_multiple_rounds() {
        let seed = 99;
        let interval_s = 10;
        let p = interval_s * 1000;
        // limit = 15s -> d_max = 12s -> h = 2s (less than 0.5*p = 5s)
        let online = 15_000;
        let idle = 15_000;
        let id = "converge-agent";
        let phi = keyed_hash(seed, id) % p;
        let mut now = 0_u64;
        for _ in 0..8 {
            let d = compute_delay_ms(id, seed, interval_s, now, online, idle)
                .expect("should return smoothed delay");
            assert!((8_000..=12_000).contains(&d));
            now += d;
        }
        let residual = ((i128::from(now) - i128::from(phi)).rem_euclid(i128::from(p)))
            .min((i128::from(phi) - i128::from(now)).rem_euclid(i128::from(p)));
        assert_eq!(residual, 0, "should converge exactly to target phase");
    }

    #[test]
    fn recovers_evenly_after_simultaneous_burst_with_virtual_clock() {
        let seed = 2026;
        let count = 1_000_usize;
        let interval_s = 5;
        let p = interval_s * 1000;
        let mut arrivals = vec![0_u64; count]; // all 1,000 agents report at t=0
        for round in 0..3 {
            let mut next_arrivals = Vec::with_capacity(count);
            for (i, &now) in arrivals.iter().enumerate() {
                let id = format!("fleet-{i:04}");
                let d =
                    compute_delay_ms(&id, seed, interval_s, now, 180_000, 120_000).expect("delay");
                next_arrivals.push(now + d);
            }
            arrivals = next_arrivals;
            if round == 0 {
                // Count 100ms buckets across the 5s window after the first scheduled cycle
                let mut buckets = [0_u32; 50];
                for &t in &arrivals {
                    buckets[((t % p) / 100) as usize] += 1;
                }
                let peak = *buckets.iter().max().unwrap();
                let mean = count as f64 / 50.0;
                // All 1,000 started in 1 bucket (peak=1000, ratio=50x); after 1 cycle peak should be well below 3x mean
                assert!(
                    (peak as f64) / mean < 3.0,
                    "expected peak/mean < 3.0 after 1 round, got peak={peak} mean={mean}"
                );
            }
        }
        let mut buckets = [0_u32; 50];
        for &t in &arrivals {
            buckets[((t % p) / 100) as usize] += 1;
        }
        let peak = *buckets.iter().max().unwrap();
        assert!(peak < 45, "steady peak bucket too high: {peak}");
    }

    #[test]
    fn scheduler_uses_monotonic_clock() {
        let scheduler = ReportScheduler::with_seed(7);
        let d = scheduler.next_delay_ms("example-agent", 5, 180_000, 120_000);
        assert!(d.is_some());
    }

    #[test]
    fn adaptive_interval_stays_base_under_light_load_and_stretches_under_pressure() {
        assert_eq!(adaptive_interval_seconds(5, 0.0), 5);
        assert_eq!(adaptive_interval_seconds(5, 0.35), 5);
        assert_eq!(adaptive_interval_seconds(5, 0.70), 10);
        assert_eq!(adaptive_interval_seconds(5, 1.40), 20);
        assert_eq!(
            adaptive_interval_seconds(5, 10.0),
            MAX_ADAPTIVE_INTERVAL_SECONDS
        );
        // Respects explicit larger per-agent interval
        assert_eq!(adaptive_interval_seconds(120, 10.0), 120);
    }

    #[test]
    fn offline_window_scales_with_effective_interval_and_clamps_threshold() {
        assert_eq!(offline_window_seconds(5, 3), 15);
        assert_eq!(offline_window_seconds(12, 3), 36);
        assert_eq!(offline_window_seconds(5, 1), 10);
        assert_eq!(offline_window_seconds(5, 99), 250);
        assert_eq!(offline_window_seconds(0, 3), 3);
    }

    #[test]
    fn missed_reports_from_seconds_rounds_up_and_clamps() {
        assert_eq!(missed_reports_from_seconds(180, 5), 36);
        assert_eq!(missed_reports_from_seconds(120, 5), 24);
        assert_eq!(missed_reports_from_seconds(16, 5), 4);
        assert_eq!(missed_reports_from_seconds(5, 5), 2);
        assert_eq!(missed_reports_from_seconds(3600, 5), 50);
    }

    #[test]
    fn load_tracker_normalizes_concurrency_by_parallelism() {
        let single = LoadTracker::with_parallelism(1);
        let multi = LoadTracker::with_parallelism(16);
        for i in 1..=20_u64 {
            // 10ms service time, 2ms arrival gap => concurrency L = 5.0
            single.record(i * 2_000, 10_000);
            multi.record(i * 2_000, 10_000);
        }
        assert!((single.utilization() - 5.0).abs() < 0.05);
        assert!((multi.utilization() - (5.0 / 16.0)).abs() < 0.05);
        assert_eq!(adaptive_interval_seconds(5, multi.utilization()), 5);
        assert_eq!(
            adaptive_interval_seconds(5, single.utilization()),
            MAX_ADAPTIVE_INTERVAL_SECONDS
        );
    }

    #[test]
    fn update_ema_handles_concurrent_updates() {
        let slot = std::sync::Arc::new(AtomicU64::new(0));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let slot = std::sync::Arc::clone(&slot);
                scope.spawn(move || {
                    for _ in 0..1_000 {
                        update_ema(&slot, 1_000);
                    }
                });
            }
        });
        assert_eq!(slot.load(Ordering::Relaxed), 1_000);
    }
}
