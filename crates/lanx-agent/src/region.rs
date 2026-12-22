//! 地区与公网 IP 的内存缓存：通过纯 IP 加密 DNS 获取 Cloudflare trace，启动探测一次后每 24 小时刷新
//! In-memory cache of region and public IP: fetch the Cloudflare trace through pure-IP encrypted DNS once at startup and refresh every 24 hours

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

/// trace 成功后的刷新间隔（24 小时）
/// Refresh interval after a successful trace fetch (24 hours)
pub const REGION_REFRESH_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// trace 失败后的重试间隔，期间保留上次成功缓存
/// Retry interval after a failed trace fetch, keeping the last successful cache in the meantime
pub const REGION_RETRY_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// 后台 DNS 线程的栈大小，保留充足余量以兼容 TLS 与较大证书链
/// Stack size of the background DNS thread, keeping headroom for TLS and larger certificate chains
const REGION_THREAD_STACK_BYTES: usize = 512 * 1024;

/// 判断地区代码是否为 2 到 8 位大写 ASCII 字母或数字
/// Check whether a region code is 2 to 8 uppercase ASCII letters or digits
pub fn is_valid_region_code(value: &str) -> bool {
    (2..=lanx_proto::MAX_REGION_LEN).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// 一次成功探测得到的地区与公网 IP 快照
/// Region and public IP snapshot from one successful trace fetch
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceSnapshot {
    /// 地区代码，已通过校验
    /// Region code, already validated
    pub region: String,
    /// 公网 IP 字面量，trace 未提供时为 None
    /// Public IP literal, or None when the trace did not provide one
    pub public_ip: Option<String>,
    /// 出口 IPv4 字面量，不可用时为 None
    /// Egress IPv4 literal, or None when unavailable
    pub egress_ipv4: Option<String>,
    /// 出口 IPv6 字面量，不可用时为 None
    /// Egress IPv6 literal, or None when unavailable
    pub egress_ipv6: Option<String>,
}

impl TraceSnapshot {
    /// 从 trace 返回值构造快照，地区非法时返回 None
    /// Build a snapshot from trace output, returning None when the region is invalid
    #[cfg(test)]
    pub fn from_trace(ip: Option<IpAddr>, region: &str) -> Option<Self> {
        let (ipv4, ipv6) = match ip {
            Some(IpAddr::V4(v4)) => (Some(v4), None),
            Some(IpAddr::V6(v6)) => (None, Some(v6)),
            None => (None, None),
        };
        Self::from_trace_dual(ip, ipv4, ipv6, region)
    }

    /// 从双栈 trace 返回值构造快照，地区非法时返回 None
    /// Build a snapshot from dual-stack trace output, returning None when the region is invalid
    pub fn from_trace_dual(
        ip: Option<IpAddr>,
        ipv4: Option<Ipv4Addr>,
        ipv6: Option<Ipv6Addr>,
        region: &str,
    ) -> Option<Self> {
        if !is_valid_region_code(region) {
            return None;
        }
        let preferred_ip = ipv4.map(IpAddr::V4).or_else(|| ipv6.map(IpAddr::V6)).or(ip);
        Some(Self {
            region: region.to_owned(),
            public_ip: preferred_ip.map(|address| address.to_string()),
            egress_ipv4: ipv4.map(|address| address.to_string()),
            egress_ipv6: ipv6.map(|address| address.to_string()),
        })
    }
}

/// 内存中的地区与公网 IP 缓存，失败时保留上次成功值，手动 region 优先
/// In-memory region and public IP cache; failures keep the last successful values and manual region takes precedence
pub struct RegionCache {
    manual_region: Option<String>,
    trace: Option<TraceSnapshot>,
}

impl RegionCache {
    /// 用可选手动地区代码初始化空缓存
    /// Initialize an empty cache with an optional manual region code
    pub fn new(manual_region: Option<String>) -> Self {
        Self {
            manual_region,
            trace: None,
        }
    }

    /// 记录一次成功的 trace 结果，覆盖旧快照
    /// Record one successful trace result, replacing the old snapshot
    pub fn apply(&mut self, snapshot: TraceSnapshot) {
        self.trace = Some(snapshot);
    }

    /// 当前应上报的地区：手动配置优先，否则使用最近一次成功 trace
    /// Region to report now: manual configuration takes precedence, otherwise the most recent successful trace
    pub fn region(&self) -> Option<String> {
        self.manual_region
            .clone()
            .or_else(|| self.trace.as_ref().map(|snapshot| snapshot.region.clone()))
    }

    /// 当前应上报的公网 IP，仅来自最近一次成功 trace
    /// Public IP to report now, taken only from the most recent successful trace
    pub fn public_ip(&self) -> Option<String> {
        self.trace
            .as_ref()
            .and_then(|snapshot| snapshot.public_ip.clone())
    }

    /// 当前应上报的出口 IPv4，仅来自最近一次成功 trace
    /// Egress IPv4 to report now, taken only from the most recent successful trace
    pub fn egress_ipv4(&self) -> Option<String> {
        self.trace
            .as_ref()
            .and_then(|snapshot| snapshot.egress_ipv4.clone())
    }

    /// 当前应上报的出口 IPv6，仅来自最近一次成功 trace
    /// Egress IPv6 to report now, taken only from the most recent successful trace
    pub fn egress_ipv6(&self) -> Option<String> {
        self.trace
            .as_ref()
            .and_then(|snapshot| snapshot.egress_ipv6.clone())
    }
}

/// 根据一次探测是否成功计算下一次探测前的等待时间
/// Compute the wait before the next fetch based on whether the last fetch succeeded
pub fn refresh_delay(success: bool) -> Duration {
    if success {
        REGION_REFRESH_INTERVAL
    } else {
        REGION_RETRY_INTERVAL
    }
}

/// 启动后台地区探测线程，立即探测一次，之后按成功或失败间隔循环
/// Start the background region fetch thread, probing immediately and then looping with success or failure intervals
pub fn spawn_region_worker(
    resolvers: Vec<String>,
    timeout: Duration,
) -> Option<Receiver<TraceSnapshot>> {
    let (sender, receiver) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("lanx-region".to_owned())
        .stack_size(REGION_THREAD_STACK_BYTES)
        .spawn(move || region_worker(resolvers, timeout, sender));
    match spawned {
        Ok(_handle) => Some(receiver),
        Err(_) => None,
    }
}

/// 后台线程主循环：解析解析器端点、获取 trace 并发送快照，失败时保留旧缓存并稍后重试
/// Background loop: parse resolver endpoints, fetch the trace and send a snapshot; on failure, keep the old cache and retry later
fn region_worker(resolvers: Vec<String>, timeout: Duration, sender: Sender<TraceSnapshot>) {
    // 空列表在 lanx-dns 中会展开为内置默认解析器，解析失败时仅输出固定文案
    // An empty list expands to built-in default resolvers in lanx-dns; parse failures only log fixed text
    let endpoints = match lanx_dns::parse_resolvers(&resolvers) {
        Ok(endpoints) => endpoints,
        Err(_) => {
            eprintln!("lanx-agent: region refresh disabled: invalid DNS resolver configuration");
            return;
        }
    };
    loop {
        let success = match lanx_dns::fetch_cloudflare_trace_dual(&endpoints, timeout) {
            Ok(trace) => match TraceSnapshot::from_trace_dual(
                trace.ip,
                trace.ipv4,
                trace.ipv6,
                &trace.region,
            ) {
                Some(snapshot) => {
                    if sender.send(snapshot).is_err() {
                        break;
                    }
                    true
                }
                None => false,
            },
            Err(_) => false,
        };
        thread::sleep(refresh_delay(success));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn region_code_rules_require_uppercase_alnum_between_two_and_eight() {
        assert!(is_valid_region_code("US"));
        assert!(is_valid_region_code("JP"));
        assert!(is_valid_region_code("A1B2C3D4"));
        assert!(!is_valid_region_code("U"));
        assert!(!is_valid_region_code("us"));
        assert!(!is_valid_region_code("U1-2"));
        assert!(!is_valid_region_code("ABCDEFGHI"));
        assert!(!is_valid_region_code(""));
    }

    #[test]
    fn trace_snapshot_validates_region_and_formats_ip() {
        let snapshot =
            TraceSnapshot::from_trace(Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))), "US")
                .expect("valid trace");
        assert_eq!(snapshot.region, "US");
        assert_eq!(snapshot.public_ip.as_deref(), Some("192.0.2.1"));

        let ipv6 = TraceSnapshot::from_trace(Some(IpAddr::V6(Ipv6Addr::LOCALHOST)), "JP")
            .expect("valid trace");
        assert_eq!(ipv6.public_ip.as_deref(), Some("::1"));

        let without_ip = TraceSnapshot::from_trace(None, "DE").expect("valid trace");
        assert!(without_ip.public_ip.is_none());
        assert!(TraceSnapshot::from_trace(None, "de").is_none());
        assert!(TraceSnapshot::from_trace(None, "").is_none());
    }

    #[test]
    fn manual_region_wins_and_failed_refresh_keeps_old_cache() {
        let mut cache = RegionCache::new(Some("CN".to_owned()));
        assert_eq!(cache.region().as_deref(), Some("CN"));
        assert!(cache.public_ip().is_none());

        cache.apply(TraceSnapshot {
            region: "JP".to_owned(),
            public_ip: Some("192.0.2.2".to_owned()),
            egress_ipv4: Some("192.0.2.2".to_owned()),
            egress_ipv6: None,
        });
        assert_eq!(cache.region().as_deref(), Some("CN"));
        assert_eq!(cache.public_ip().as_deref(), Some("192.0.2.2"));

        // 刷新失败时调用方不会调用 apply，因此旧快照保留
        // The caller does not call apply on a failed refresh, so the old snapshot stays
        assert_eq!(cache.public_ip().as_deref(), Some("192.0.2.2"));

        let mut automatic = RegionCache::new(None);
        assert!(automatic.region().is_none());
        automatic.apply(TraceSnapshot {
            region: "DE".to_owned(),
            public_ip: None,
            egress_ipv4: None,
            egress_ipv6: None,
        });
        assert_eq!(automatic.region().as_deref(), Some("DE"));
        assert!(automatic.public_ip().is_none());
    }

    #[test]
    fn refresh_delay_uses_one_day_after_success_and_shorter_retry() {
        assert_eq!(refresh_delay(true), Duration::from_secs(24 * 60 * 60));
        assert_eq!(refresh_delay(false), REGION_RETRY_INTERVAL);
        assert!(REGION_RETRY_INTERVAL < REGION_REFRESH_INTERVAL);
    }
}
