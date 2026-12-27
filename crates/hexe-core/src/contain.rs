//! Containing panics of third-party code run on hostile input (R3 QA).
//!
//! The front end's panic hook treats every panic as fatal: it restores the
//! terminal and the app shuts down. That is right for hexe's own bugs,
//! but a decoder or rasteriser (`image`, `resvg`, `tiny-skia`) that
//! panics on a crafted response body must cost one render, not the
//! session. [`contained`] runs such code under `catch_unwind` and marks
//! the thread while it does; the hook asks [`is_contained`] and, when
//! set, only logs (it must not print either: the terminal is in raw mode
//! on the alternate screen). [`contained_task`] does the same for a future:
//! the proxy serves each connection in one, so a panic there ends that
//! connection.

use std::cell::Cell;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::task::Poll;

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// True while this thread runs inside [`contained`].
pub fn is_contained() -> bool {
    DEPTH.with(|d| d.get() > 0)
}

/// Resets the depth on the way out, also when unwinding.
struct Scope;

impl Drop for Scope {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Runs `f`, turning a panic into `Err` with its message (first line, at
/// most 80 characters). Only for code whose state does not outlive the
/// call (a decoder on its own buffers), so unwind safety holds.
pub fn contained<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    DEPTH.with(|d| d.set(d.get().saturating_add(1)));
    let scope = Scope;
    let r = catch_unwind(AssertUnwindSafe(f));
    drop(scope);
    r.map_err(|e| {
        let msg = e
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| e.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_owned());
        msg.lines()
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect()
    })
}

/// Runs `f` to its end, turning a panic in one of its polls into `Err` with
/// its message, as [`contained`] does. The future is dropped at once then,
/// so what it owns (sockets, guards) is released. State it shares with
/// others must stay usable after a panic: plain data behind locks whose
/// poisoning is recovered. Tasks it spawns are not covered.
pub async fn contained_task<F: Future>(f: F) -> Result<F::Output, String> {
    let mut f = Some(Box::pin(f));
    std::future::poll_fn(move |cx| {
        let Some(running) = f.as_mut() else {
            return Poll::Pending;
        };
        match contained(|| running.as_mut().poll(cx)) {
            Ok(p) => p.map(Ok),
            Err(why) => {
                // Its drop runs the rest of the unwinding's clean-up; a
                // panic in there is contained too.
                let _ = contained(|| f = None);
                Poll::Ready(Err(why))
            }
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panics_become_errors_and_the_mark_is_scoped() {
        assert!(!is_contained());
        assert_eq!(contained(|| 7), Ok(7));
        let e = contained(|| {
            assert!(is_contained());
            // Nested scopes keep the mark until the outermost ends.
            let inner: Result<(), String> = contained(|| panic!("inner\nsecond line"));
            assert_eq!(inner, Err("inner".to_owned()));
            assert!(is_contained());
            panic!("{}", "x".repeat(200));
        });
        assert_eq!(e, Err("x".repeat(80)));
        assert!(!is_contained());
    }

    #[tokio::test]
    async fn a_panicking_future_is_an_error_and_is_dropped() {
        struct Dropped(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) {
                assert!(is_contained() || !std::thread::panicking());
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        assert_eq!(contained_task(async { 7 }).await, Ok(7));
        let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let guard = Dropped(gone.clone());
        let r: Result<(), String> = contained_task(async move {
            let _guard = guard;
            tokio::task::yield_now().await;
            assert!(is_contained(), "marked while it is polled");
            panic!("later poll");
        })
        .await;
        assert_eq!(r, Err("later poll".to_owned()));
        assert!(gone.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!is_contained());
    }
}
