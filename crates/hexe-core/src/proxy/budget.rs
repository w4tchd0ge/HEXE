//! The common limit on response bodies held in memory
//! ([`ProxyConfig::max_buffered`](super::ProxyConfig::max_buffered)).
//!
//! [`ProxyConfig::max_body`](super::ProxyConfig::max_body) bounds one
//! message; a client can have hundreds of them on their way at once. What a
//! response takes beyond the first [`FREE`] bytes of its body is charged here,
//! once for each copy kept, until its exchange is over. A response that finds
//! the budget spent is streamed and recorded truncated, like one over
//! `max_body`: nothing waits, so nothing can block. The free part keeps ordinary responses buffered, and so in
//! front of the hooks, however full the budget is.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// The part of every response body held without a charge, whatever number of
/// copies the connection keeps: the same for HTTP/1 and HTTP/2 (PROXY-1).
pub(super) const FREE: usize = 1024 * 1024;

/// Charges grow by this much, so a slow body does not touch the counter for
/// every piece.
const STEP: usize = 1024 * 1024;

/// The budget of one listener.
#[derive(Debug)]
pub(super) struct BodyBudget {
    cap: usize,
    used: AtomicUsize,
}

impl BodyBudget {
    /// A budget of `cap` bytes.
    pub(super) fn new(cap: usize) -> Arc<Self> {
        Arc::new(Self {
            cap,
            used: AtomicUsize::new(0),
        })
    }

    /// Charges `more` bytes if they fit.
    fn take(&self, more: usize) -> bool {
        let mut used = self.used.load(Ordering::Relaxed);
        loop {
            let Some(total) = used.checked_add(more).filter(|t| *t <= self.cap) else {
                return false;
            };
            match self
                .used
                .compare_exchange_weak(used, total, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return true,
                Err(now) => used = now,
            }
        }
    }

    /// A charge for one response, nothing taken yet.
    pub(super) fn open(self: &Arc<Self>) -> BodyCharge {
        BodyCharge {
            budget: Arc::clone(self),
            taken: 0,
        }
    }
}

/// What one response holds of its [`BodyBudget`]; dropping it gives that
/// back.
#[derive(Debug)]
pub(super) struct BodyCharge {
    budget: Arc<BodyBudget>,
    taken: usize,
}

impl BodyCharge {
    /// Whether the response may hold `len` bytes of body in `copies` copies;
    /// charges what that needs.
    pub(super) fn covers(&mut self, len: usize, copies: usize) -> bool {
        let need = len.saturating_sub(FREE).saturating_mul(copies);
        if need <= self.taken {
            return true;
        }
        let exact = need - self.taken;
        for more in [exact.max(STEP), exact] {
            if self.budget.take(more) {
                self.taken += more;
                return true;
            }
        }
        false
    }
}

impl Drop for BodyCharge {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.taken, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_charge_is_shared_out_and_given_back() {
        let budget = BodyBudget::new(3 * STEP);
        let mut a = budget.open();
        assert!(a.covers(FREE, 1), "free");
        assert_eq!(budget.used.load(Ordering::Relaxed), 0);
        assert!(a.covers(FREE + 1, 1));
        assert_eq!(budget.used.load(Ordering::Relaxed), STEP);
        let mut b = budget.open();
        assert!(b.covers(FREE + 2 * STEP, 1));
        assert!(!b.covers(FREE + 2 * STEP + 1, 1), "spent");
        assert!(b.covers(FREE + 2 * STEP, 1), "keeps what it has");
        assert!(budget.open().covers(FREE, 1), "the free part always fits");
        drop(a);
        assert!(b.covers(FREE + 2 * STEP + 1, 1));
        drop(b);
        assert_eq!(budget.used.load(Ordering::Relaxed), 0);
    }

    /// PROXY-1: the free part is a part of the body, not of its copies.
    #[test]
    fn the_free_part_does_not_shrink_with_the_copies() {
        let spent = BodyBudget::new(0);
        assert!(spent.open().covers(FREE, 2));
        assert!(!spent.open().covers(FREE + 1, 2));
        let budget = BodyBudget::new(4 * STEP);
        let mut a = budget.open();
        assert!(a.covers(FREE + 2 * STEP, 2));
        assert_eq!(budget.used.load(Ordering::Relaxed), 4 * STEP);
        assert!(!a.covers(FREE + 2 * STEP + 1, 2));
    }
}
