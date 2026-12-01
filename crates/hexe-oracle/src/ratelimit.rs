//! Per-source-address token buckets and connection counters, bounded.
//!
//! The tables hold at most [`MAX_TRACKED`] addresses; when full, idle
//! entries (full buckets, no open connections) are dropped first and, if
//! that frees nothing, the new address shares a single overflow bucket, so
//! a flood from many addresses can neither grow memory nor dodge the limit.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Most source addresses tracked per limiter.
pub const MAX_TRACKED: usize = 65_536;

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

/// A token bucket per source address.
#[derive(Debug)]
pub struct RateLimiter {
    rate: f64,
    burst: f64,
    table: Mutex<HashMap<IpAddr, Bucket>>,
    overflow: Mutex<Bucket>,
}

impl RateLimiter {
    /// `rate` tokens per second, up to `burst`.
    pub fn new(rate: f64, burst: f64) -> Self {
        let burst = burst.max(1.0);
        Self {
            rate: rate.max(0.0),
            burst,
            table: Mutex::new(HashMap::new()),
            overflow: Mutex::new(Bucket {
                tokens: burst,
                at: Instant::now(),
            }),
        }
    }

    fn take_from(&self, b: &mut Bucket, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(b.at).as_secs_f64();
        b.tokens = (b.tokens + elapsed * self.rate).min(self.burst);
        b.at = now;
        if b.tokens >= 1.0 {
            b.tokens -= 1.0;
            true
        } else {
            false
        }
    }

    /// Takes one token for `ip`; `false` when it is over the limit.
    pub fn allow(&self, ip: IpAddr) -> bool {
        self.allow_at(ip, Instant::now())
    }

    /// [`allow`](Self::allow) at a given instant (tests).
    pub fn allow_at(&self, ip: IpAddr, now: Instant) -> bool {
        let mut table = self.table.lock().unwrap_or_else(|p| p.into_inner());
        if !table.contains_key(&ip) && table.len() >= MAX_TRACKED {
            let (rate, burst) = (self.rate, self.burst);
            table.retain(|_, b| {
                let refill = now.saturating_duration_since(b.at).as_secs_f64() * rate;
                b.tokens + refill < burst
            });
            if table.len() >= MAX_TRACKED {
                drop(table);
                let mut o = self.overflow.lock().unwrap_or_else(|p| p.into_inner());
                return self.take_from(&mut o, now);
            }
        }
        let b = table.entry(ip).or_insert(Bucket {
            tokens: self.burst,
            at: now,
        });
        self.take_from(b, now)
    }
}

/// Open-connection counts, global and per source address.
#[derive(Debug)]
pub struct ConnLimiter {
    max_total: usize,
    max_per_ip: usize,
    state: Mutex<(usize, HashMap<IpAddr, usize>)>,
}

/// A held connection slot; released on drop.
#[derive(Debug)]
pub struct ConnSlot {
    owner: Arc<ConnLimiter>,
    ip: IpAddr,
}

impl Drop for ConnSlot {
    fn drop(&mut self) {
        let mut st = self.owner.state.lock().unwrap_or_else(|p| p.into_inner());
        st.0 = st.0.saturating_sub(1);
        if let Some(n) = st.1.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                st.1.remove(&self.ip);
            }
        }
    }
}

impl ConnLimiter {
    /// At most `max_total` connections, `max_per_ip` from one address.
    pub fn new(max_total: usize, max_per_ip: usize) -> Arc<Self> {
        Arc::new(Self {
            max_total: max_total.max(1),
            max_per_ip: max_per_ip.max(1),
            state: Mutex::new((0, HashMap::new())),
        })
    }

    /// A slot for a new connection from `ip`, or `None` when over a limit.
    pub fn acquire(self: &Arc<Self>, ip: IpAddr) -> Option<ConnSlot> {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if st.0 >= self.max_total {
            return None;
        }
        let n = st.1.get(&ip).copied().unwrap_or(0);
        if n >= self.max_per_ip {
            return None;
        }
        st.0 += 1;
        st.1.insert(ip, n + 1);
        Some(ConnSlot {
            owner: Arc::clone(self),
            ip,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::time::Duration;

    #[test]
    fn bucket_allows_burst_then_refills() {
        let l = RateLimiter::new(1.0, 3.0);
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        let t = Instant::now();
        assert!(l.allow_at(ip, t));
        assert!(l.allow_at(ip, t));
        assert!(l.allow_at(ip, t));
        assert!(!l.allow_at(ip, t));
        assert!(l.allow_at(ip, t + Duration::from_millis(1100)));
        // Another address has its own bucket.
        assert!(l.allow_at("192.0.2.2".parse().unwrap(), t));
    }

    #[test]
    fn connection_slots_are_bounded_and_released() {
        let c = ConnLimiter::new(3, 2);
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        let s1 = c.acquire(a).unwrap();
        let _s2 = c.acquire(a).unwrap();
        assert!(c.acquire(a).is_none(), "per-ip cap");
        let _s3 = c.acquire(b).unwrap();
        assert!(c.acquire(b).is_none(), "global cap");
        drop(s1);
        assert!(c.acquire(a).is_some());
    }
}
