//! 全局在途字节预算：读取正文前按声明长度占用，守卫释放时归还
//! Global in-flight byte budget: reserved by declared length before reading a body and returned when the guard drops

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 每条在途预留的固定开销（64 KiB），覆盖解析与对象复制带来的内存放大
/// Fixed overhead of every in-flight reservation (64 KiB), covering memory amplification from parsing and object copies
pub(crate) const INFLIGHT_OVERHEAD_BYTES: usize = 64 * 1024;

/// 记录当前在途字节数与上限的共享预算
/// Shared budget tracking current in-flight bytes and the limit
pub(crate) struct InflightBudget {
    used: AtomicUsize,
    limit: usize,
}

/// 一次占用的守卫，Drop 时把占用字节归还预算
/// Guard for one reservation; Drop returns the reserved bytes to the budget
pub(crate) struct InflightGuard {
    budget: Arc<InflightBudget>,
    bytes: usize,
}

impl InflightBudget {
    /// 每条声明长度需要预留的字节数：声明长度两倍再加 64 KiB 固定开销，溢出时返回 None
    /// Bytes to reserve for a declared length: twice the length plus a fixed 64 KiB overhead, returning None on overflow
    pub(crate) fn reservation_for(declared_len: usize) -> Option<usize> {
        declared_len
            .checked_mul(2)?
            .checked_add(INFLIGHT_OVERHEAD_BYTES)
    }

    /// 创建共享预算，上限取该次 serve 调用的 max_inflight_bytes
    /// Create a shared budget whose limit is the max_inflight_bytes of this serve call
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            used: AtomicUsize::new(0),
            limit,
        })
    }

    /// 尝试占用指定字节数，超出上限时返回 None
    /// Try to reserve the given number of bytes, returning None when the limit would be exceeded
    pub(crate) fn try_reserve(self: &Arc<Self>, bytes: usize) -> Option<InflightGuard> {
        let mut current = self.used.load(Ordering::Acquire);
        loop {
            let next = current.checked_add(bytes)?;
            if next > self.limit {
                return None;
            }
            match self.used.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(InflightGuard {
                        budget: Arc::clone(self),
                        bytes,
                    });
                }
                Err(actual) => current = actual,
            }
        }
    }

    /// 当前已占用字节数，仅供测试与诊断使用
    /// Currently reserved bytes, used only by tests and diagnostics
    #[cfg(test)]
    pub(crate) fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }
}

impl InflightGuard {
    /// 增加占用字节数，超出上限时返回 false 并保持原有占用
    /// Increase the reserved bytes, returning false and keeping the previous reservation when the limit would be exceeded
    pub(crate) fn grow(&mut self, extra: usize) -> bool {
        let Some(total) = self.bytes.checked_add(extra) else {
            return false;
        };
        let mut current = self.budget.used.load(Ordering::Acquire);
        loop {
            let Some(next) = current.checked_add(extra) else {
                return false;
            };
            if next > self.budget.limit {
                return false;
            }
            match self.budget.used.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.bytes = total;
                    return true;
                }
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_is_bounded_and_released_on_drop() {
        let budget = InflightBudget::new(100);
        let first = budget.try_reserve(60).expect("reserve within limit");
        assert_eq!(budget.used(), 60);
        assert!(budget.try_reserve(41).is_none());
        let second = budget.try_reserve(40).expect("reserve remaining limit");
        assert_eq!(budget.used(), 100);
        drop(first);
        assert_eq!(budget.used(), 40);
        drop(second);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn grow_respects_limit_and_releases_total() {
        let budget = InflightBudget::new(100);
        let mut guard = budget.try_reserve(30).expect("reserve initial bytes");
        assert!(guard.grow(50));
        assert_eq!(budget.used(), 80);
        assert!(!guard.grow(21));
        assert_eq!(budget.used(), 80);
        assert!(guard.grow(20));
        assert_eq!(budget.used(), 100);
        drop(guard);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn zero_length_reservation_is_allowed() {
        let budget = InflightBudget::new(0);
        let guard = budget.try_reserve(0).expect("zero bytes always fit");
        assert!(budget.try_reserve(1).is_none());
        drop(guard);
        assert_eq!(budget.used(), 0);
    }
}
