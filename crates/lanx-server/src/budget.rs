//! Web 响应字节预算：静态与 JSON 响应在分配正文前先预留全局预算
//! 预留凭证在响应写完并释放时归还字节数，避免多个并发响应同时占用无上限的内存
//!
//! Web response byte budget: static and JSON responses reserve the global budget before allocating their body
//! A reservation returns its bytes when the response is written and released, keeping concurrent responses from using unbounded memory

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

/// 默认的全局 Web 响应预算（16 MiB）
/// Default global web response budget (16 MiB)
pub const MAX_WEB_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// 全局响应字节预算，用互斥锁保护当前已预留的字节数
/// Global response byte budget protecting the currently reserved bytes with a mutex
pub struct ResponseBudget {
    limit: usize,
    used: Mutex<usize>,
}

/// 一次成功预留的凭证，Drop 时归还对应字节数
/// A successful reservation voucher that returns its bytes on Drop
pub struct ResponseGuard {
    budget: Arc<ResponseBudget>,
    bytes: usize,
}

impl ResponseBudget {
    /// 创建指定上限的响应预算
    /// Create a response budget with the given limit
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            used: Mutex::new(0),
        }
    }

    /// 尝试预留 `bytes` 字节，超过上限或计数溢出时返回 None 且不改变已用字节数
    /// Try to reserve `bytes`, returning None without changing the used count when the limit or counter would overflow
    pub fn try_reserve(self: &Arc<Self>, bytes: usize) -> Option<ResponseGuard> {
        let mut used = self.lock_used();
        let next = used.checked_add(bytes)?;
        if next > self.limit {
            return None;
        }
        *used = next;
        Some(ResponseGuard {
            budget: Arc::clone(self),
            bytes,
        })
    }

    /// 预算上限的字节数
    /// Byte limit of the budget
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// 当前已预留的字节数，供测试检查释放行为
    /// Currently reserved bytes, used by tests to check release behavior
    #[cfg(test)]
    pub fn used(&self) -> usize {
        *self.lock_used()
    }

    fn lock_used(&self) -> MutexGuard<'_, usize> {
        self.used
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for ResponseGuard {
    fn drop(&mut self) {
        let mut used = self.budget.lock_used();
        *used = used.saturating_sub(self.bytes);
    }
}

impl fmt::Debug for ResponseBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponseBudget")
            .field("limit", &self.limit)
            .field("used", &*self.lock_used())
            .finish()
    }
}

impl fmt::Debug for ResponseGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponseGuard")
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::ResponseBudget;

    #[test]
    fn reserves_up_to_the_limit_and_releases_on_drop() {
        let budget = Arc::new(ResponseBudget::new(10));
        let first = budget.try_reserve(6).expect("reserve within the limit");
        assert_eq!(budget.used(), 6);
        assert!(budget.try_reserve(5).is_none());
        assert_eq!(budget.used(), 6);
        let second = budget.try_reserve(4).expect("reserve the remaining bytes");
        assert_eq!(budget.used(), 10);
        assert!(budget.try_reserve(1).is_none());

        drop(first);
        assert_eq!(budget.used(), 4);
        assert!(budget.try_reserve(6).is_some());
        drop(second);
    }

    #[test]
    fn handles_zero_and_overflowing_reservations() {
        let budget = Arc::new(ResponseBudget::new(16));
        let zero = budget.try_reserve(0).expect("zero bytes always fit");
        assert_eq!(budget.used(), 0);
        drop(zero);
        assert!(budget.try_reserve(usize::MAX).is_none());
        assert!(budget.try_reserve(17).is_none());
        assert_eq!(budget.used(), 0);
        assert_eq!(budget.limit(), 16);
    }

    #[test]
    fn concurrent_reservations_never_exceed_the_limit() {
        let budget = Arc::new(ResponseBudget::new(100));
        let mut handles = Vec::new();
        for _ in 0..16 {
            let budget = Arc::clone(&budget);
            handles.push(std::thread::spawn(move || budget.try_reserve(10)));
        }
        let guards: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().expect("worker thread"))
            .collect();
        let granted = guards.iter().filter(|guard| guard.is_some()).count();
        assert_eq!(granted, 10);
        assert_eq!(budget.used(), 100);
        drop(guards);
        assert_eq!(budget.used(), 0);
    }
}
