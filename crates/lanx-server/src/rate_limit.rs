//! 按客户端 IP 的固定窗口请求限速
//! 条目表有固定上限，过期窗口在每次检查时清理，达到上限时对新 IP 直接拒绝
//!
//! Fixed-window request rate limiting per client IP
//! The entry table has a fixed cap, expired windows are removed on each check, and new IPs are rejected once the cap is reached

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Mutex, MutexGuard};

struct Window {
    start_ms: u64,
    count: u32,
}

/// 固定窗口请求限速表
/// Fixed-window request limiter
pub struct RequestLimiter {
    entries: Mutex<HashMap<IpAddr, Window>>,
    window_ms: u64,
    max_requests: u32,
    max_entries: usize,
}

impl RequestLimiter {
    /// 使用窗口长度、窗口内允许的请求数与条目上限创建限速表
    /// Create a limiter from the window length, allowed requests per window and the entry cap
    pub fn new(window_ms: u64, max_requests: u32, max_entries: usize) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            window_ms,
            max_requests,
            max_entries,
        }
    }

    /// 记录一次请求并返回是否放行，窗口过期后重新计数
    /// Record one request and return whether it is allowed, restarting the count after the window expires
    pub fn check(&self, peer: IpAddr, now_ms: u64) -> bool {
        let peer = rate_limit_key(peer);
        let mut entries = self.lock_entries();
        entries.retain(|_, window| now_ms.saturating_sub(window.start_ms) < self.window_ms);
        match entries.get_mut(&peer) {
            Some(window) => {
                if window.count >= self.max_requests {
                    false
                } else {
                    window.count = window.count.saturating_add(1);
                    true
                }
            }
            None => {
                if entries.len() >= self.max_entries {
                    return false;
                }
                entries.insert(
                    peer,
                    Window {
                        start_ms: now_ms,
                        count: 1,
                    },
                );
                true
            }
        }
    }

    fn lock_entries(&self) -> MutexGuard<'_, HashMap<IpAddr, Window>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// 把 IPv6 归并到 /64 前缀，IPv4 保持 /32，IPv4 映射的 IPv6 按其 IPv4 地址处理
/// Group IPv6 addresses by their /64 prefix, keep IPv4 as /32 and treat IPv4-mapped IPv6 as its IPv4 address
fn rate_limit_key(peer: IpAddr) -> IpAddr {
    match peer {
        IpAddr::V4(address) => IpAddr::V4(address),
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(mapped) => IpAddr::V4(mapped),
            None => {
                let segments = address.segments();
                IpAddr::V6(Ipv6Addr::new(
                    segments[0],
                    segments[1],
                    segments[2],
                    segments[3],
                    0,
                    0,
                    0,
                    0,
                ))
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::RequestLimiter;

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    #[test]
    fn allows_the_limit_then_rejects_until_the_window_resets() {
        let limiter = RequestLimiter::new(60_000, 3, 8);
        for _ in 0..3 {
            assert!(limiter.check(ip(1), 1_000));
        }
        assert!(!limiter.check(ip(1), 1_000));
        assert!(limiter.check(ip(2), 1_000));
        assert!(limiter.check(ip(1), 61_000));
    }

    #[test]
    fn fails_closed_when_the_entry_table_is_full() {
        let limiter = RequestLimiter::new(60_000, 3, 1);
        assert!(limiter.check(ip(1), 1_000));
        assert!(!limiter.check(ip(2), 1_000));
        assert!(limiter.check(ip(2), 61_000));
    }

    #[test]
    fn groups_ipv6_by_64_prefix_and_keeps_ipv4_independent() {
        let limiter = RequestLimiter::new(60_000, 2, 8);
        let first: IpAddr = "2001:db8::1".parse().expect("example IPv6");
        let second: IpAddr = "2001:db8::2".parse().expect("example IPv6");
        let third: IpAddr = "2001:db8::3".parse().expect("example IPv6");
        let other_prefix: IpAddr = "2001:db8:0:1::1".parse().expect("example IPv6");
        assert!(limiter.check(first, 1_000));
        assert!(limiter.check(second, 1_000));
        assert!(!limiter.check(third, 1_000));
        assert!(limiter.check(other_prefix, 1_000));

        let ipv4_limiter = RequestLimiter::new(60_000, 1, 8);
        assert!(ipv4_limiter.check(ip(1), 1_000));
        assert!(ipv4_limiter.check(ip(2), 1_000));
        let mapped = IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0xc000, 0x0201));
        assert!(!ipv4_limiter.check(mapped, 1_000));
    }
}
