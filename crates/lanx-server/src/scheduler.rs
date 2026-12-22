//! 无状态哈希绝对相位调度器：O(1) 时间、零状态内存、使用单调时钟将任意间隔的 Agent 平滑对齐到各自目标相位
//! Stateless hash-phase report scheduler: O(1) time, zero per-agent memory and monotonic clock alignment for arbitrary intervals

use std::time::Instant;

/// 服务端未配置单节点上报间隔时的默认间隔（秒），与 lanx-agent 默认值保持一致
/// Default report interval in seconds when no per-agent interval is configured, matching lanx-agent
pub const DEFAULT_REPORT_INTERVAL_SECONDS: u64 = 5;

/// 无状态哈希相位调度器
/// Stateless hash-phase scheduler
#[derive(Debug, Clone, Copy)]
pub struct ReportScheduler {
    origin: Instant,
    secret_key: u64,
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
        }
    }

    #[cfg(test)]
    fn with_seed(secret_key: u64) -> Self {
        Self {
            origin: Instant::now(),
            secret_key,
        }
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
}
