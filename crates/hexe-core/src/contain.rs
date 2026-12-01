//! Containing panics of third-party code run on hostile input (R3 QA).
//!
//! The front end's panic hook treats every panic as fatal: it restores the
//! terminal and the app shuts down. That is right for hexe's own bugs,
//! but a decoder or rasteriser (`image`, `resvg`, `tiny-skia`) that
//! panics on a crafted response body must cost one render, not the
//! session. [`contained`] runs such code under `catch_unwind` and marks
//! the thread while it does; the hook asks [`is_contained`] and, when
//! set, only logs (it must not print either: the terminal is in raw mode
//! on the alternate screen).

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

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
}
