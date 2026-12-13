//! What the lens shell's stats bar samples once a second (`shell::stats_bar`):
//! the proxy's client byte totals and hexe's resident memory, both read
//! without blocking.
//!
//! The byte totals are relaxed atomics the listeners add to
//! ([`hexe_core::proxy::ProxyCounters`]): the main listener's counters live
//! here for the engine's life (a restart keeps counting into them), and a
//! running managed browser's listener is added. Resident memory is read
//! from `/proc/self/statm` by a background task once a second
//! ([`spawn_resident_sampler`]) into an atomic, so the UI thread never
//! touches the file.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, Weak};
use std::time::Duration;

use hexe_core::proxy::ProxyCounters;

use super::EngineHandle;

/// How often the resident-memory task reads `/proc/self/statm`.
const RESIDENT_EVERY: Duration = Duration::from_secs(1);

/// The engine's sampled process figures.
#[derive(Debug, Default)]
pub(super) struct StatsSlot {
    /// The main listener's client byte counters (kept across restarts).
    pub(super) traffic: Arc<ProxyCounters>,
    /// hexe's resident bytes as last read; 0 = not known (not Linux, not
    /// read yet, or the read failed).
    resident: Arc<AtomicU64>,
}

/// Starts the task that reads hexe's resident memory once a second into
/// `slot` (on the blocking pool). It ends with the engine.
pub(super) fn spawn_resident_sampler(slot: &StatsSlot) {
    let weak: Weak<AtomicU64> = Arc::downgrade(&slot.resident);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(RESIDENT_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            if weak.strong_count() == 0 {
                return;
            }
            let read = tokio::task::spawn_blocking(hexe_core::sys::resident_bytes)
                .await
                .ok()
                .flatten();
            let Some(cell) = weak.upgrade() else {
                return;
            };
            cell.store(read.unwrap_or(0), Ordering::Relaxed);
            if read.is_none() {
                // Not Linux, or no procfs: nothing will change.
                return;
            }
        }
    });
}

impl EngineHandle {
    /// Bytes the proxy's clients sent and received, `(up, down)`, summed
    /// over the main listener and a running managed browser's. Never
    /// blocks (atomics and one short lock).
    pub fn proxy_bytes(&self) -> (u64, u64) {
        let (mut up, mut down) = self.inner.stats.traffic.totals();
        let browser = self
            .inner
            .browser
            .live_counters()
            .map_or((0, 0), |c| c.totals());
        up = up.saturating_add(browser.0);
        down = down.saturating_add(browser.1);
        (up, down)
    }

    /// hexe's resident memory as last sampled, `None` while it is not
    /// known (not Linux, or the first read has not landed).
    pub fn resident_bytes(&self) -> Option<u64> {
        match self.inner.stats.resident.load(Ordering::Relaxed) {
            0 => None,
            n => Some(n),
        }
    }
}

impl super::browser::BrowserSlot {
    /// The running browser listener's byte counters, if one runs.
    pub(super) fn live_counters(&self) -> Option<Arc<ProxyCounters>> {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|l| l.counters())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::testkit::engine::{echo_origin, roundtrip, RealEngine};

    /// Bytes through the proxy show in both directions, counted on the
    /// client side of the listener.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn proxied_bytes_are_counted_both_ways() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let proxy = rig.proxy_addr().await;
        assert_eq!(handle.proxy_bytes(), (0, 0));
        let origin = echo_origin().await;
        let req = format!(
            "GET http://{origin}/count HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
        );
        let resp = roundtrip(proxy, req.as_bytes()).await;
        assert!(
            resp.starts_with(b"HTTP/1.1 200"),
            "{}",
            String::from_utf8_lossy(&resp)
        );
        let (up, down) = handle.proxy_bytes();
        assert_eq!(up, req.len() as u64);
        assert_eq!(down, resp.len() as u64);
        // The resident sampler is running (Linux reads `/proc`).
        if cfg!(target_os = "linux") {
            let mut tries = 0;
            while handle.resident_bytes().is_none() && tries < 30 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                tries += 1;
            }
            assert!(handle.resident_bytes().is_some_and(|b| b > 1 << 20));
        }
        rig.shutdown(Duration::from_secs(3)).await;
    }
}
