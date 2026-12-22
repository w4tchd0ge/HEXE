//! Per-source-address token buckets and connection counters, bounded.
//!
//! The tables hold at most [`MAX_TRACKED`] addresses; when full, idle
//! entries (full buckets, no open connections) are dropped first and, if
//! that frees nothing, the new address shares a single overflow bucket, so
//! a flood from many addresses can neither grow memory nor dodge the limit.
//!
//! An IPv6 source counts by its `/64` ([`source_key`]): one host or LAN
//! usually holds a whole `/64`, so keying by the full address would let it
//! rotate through 2^64 fresh budgets.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Most source addresses tracked per limiter.
pub const MAX_TRACKED: usize = 65_536;
/// While the table stays full of busy sources, it is rescanned for idle
/// ones at most this often (a scan is linear in [`MAX_TRACKED`]).
const RESCAN_EVERY: Duration = Duration::from_secs(1);

/// The address a limit is counted against: IPv4 as is (an IPv4-mapped IPv6
/// address as its IPv4 address), IPv6 by its `/64` prefix.
pub fn source_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return IpAddr::V4(v4);
            }
            let s = v6.segments();
            IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
    }
}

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
    table: Mutex<Table>,
    overflow: Mutex<Bucket>,
}

#[derive(Debug, Default)]
struct Table {
    buckets: HashMap<IpAddr, Bucket>,
    /// When a full table was last scanned for idle entries.
    scanned: Option<Instant>,
}

impl RateLimiter {
    /// `rate` tokens per second, up to `burst`.
    pub fn new(rate: f64, burst: f64) -> Self {
        let burst = burst.max(1.0);
        Self {
            rate: rate.max(0.0),
            burst,
            table: Mutex::new(Table::default()),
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

    /// Takes one token for `ip`'s source ([`source_key`]); `false` when it
    /// is over the limit.
    pub fn allow(&self, ip: IpAddr) -> bool {
        self.allow_at(ip, Instant::now())
    }

    /// [`allow`](Self::allow) at a given instant (tests).
    pub fn allow_at(&self, ip: IpAddr, now: Instant) -> bool {
        let ip = source_key(ip);
        let mut guard = self.table.lock().unwrap_or_else(|p| p.into_inner());
        let table = &mut *guard;
        if !table.buckets.contains_key(&ip) && table.buckets.len() >= MAX_TRACKED {
            let due = table
                .scanned
                .is_none_or(|t| now.saturating_duration_since(t) >= RESCAN_EVERY);
            if due {
                let (rate, burst) = (self.rate, self.burst);
                table.buckets.retain(|_, b| {
                    let refill = now.saturating_duration_since(b.at).as_secs_f64() * rate;
                    b.tokens + refill < burst
                });
                table.scanned = Some(now);
            }
            if table.buckets.len() >= MAX_TRACKED {
                drop(guard);
                let mut o = self.overflow.lock().unwrap_or_else(|p| p.into_inner());
                return self.take_from(&mut o, now);
            }
        }
        let b = table.buckets.entry(ip).or_insert(Bucket {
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

    /// A slot for a new connection from `ip` (counted by [`source_key`]),
    /// or `None` when over a limit.
    pub fn acquire(self: &Arc<Self>, ip: IpAddr) -> Option<ConnSlot> {
        let ip = source_key(ip);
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

    // Regression (K3 review): per-address limits were keyed by the full
    // IPv6 address, so a host with a /64 dodged every one of them.
    #[test]
    fn ipv6_sources_count_by_their_64() {
        let l = RateLimiter::new(0.0, 2.0);
        let t = Instant::now();
        assert!(l.allow_at("2001:db8:1:2::1".parse().unwrap(), t));
        assert!(l.allow_at("2001:db8:1:2:ffff::9".parse().unwrap(), t));
        assert!(!l.allow_at("2001:db8:1:2:dead:beef:0:1".parse().unwrap(), t));
        assert!(
            l.allow_at("2001:db8:1:3::1".parse().unwrap(), t),
            "next /64"
        );
        // An IPv4-mapped address is its IPv4 source.
        let v4 = RateLimiter::new(0.0, 1.0);
        assert!(v4.allow_at("192.0.2.9".parse().unwrap(), t));
        assert!(!v4.allow_at("::ffff:192.0.2.9".parse().unwrap(), t));

        let c = ConnLimiter::new(10, 1);
        let _s = c.acquire("2001:db8::1".parse().unwrap()).unwrap();
        assert!(c.acquire("2001:db8::2".parse().unwrap()).is_none());
    }

    #[test]
    fn a_full_table_of_busy_sources_shares_the_overflow_bucket() {
        let l = RateLimiter::new(0.0, 1.0);
        let t = Instant::now();
        for i in 0..MAX_TRACKED as u32 {
            assert!(l.allow_at(IpAddr::V4(std::net::Ipv4Addr::from(i)), t));
        }
        // Every tracked source is busy: newcomers share one bucket, and the
        // scan for idle entries is not repeated on each of them.
        let fresh = |n: u32| IpAddr::V4(std::net::Ipv4Addr::from(0xF000_0000 + n));
        assert!(l.allow_at(fresh(1), t));
        assert!(!l.allow_at(fresh(2), t));
        assert!(!l.allow_at(fresh(3), t + Duration::from_millis(10)));
    }
}
