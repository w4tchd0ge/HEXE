//! The Acme demo shop: a small, deterministic web server on loopback for
//! the tutorial's example project (Q7, `docs/design/tour-demo.md` §4–§5).
//!
//! - [`shop`]: the routes, a pure `request → response` with four planted,
//!   safe flaws (stack trace, negative cart amount, echoed search input,
//!   readable foreign account).
//! - [`server`]: the listener — `127.0.0.1` only, preferred port then
//!   `+1 ..= +999`, capped, panic-contained, stopped by its handle.
//! - [`session`]: the twenty-request browsing session that seeds the
//!   example project, as data, plus a helper that plays it.
//! - [`browsing`]: a few hundred more requests and a WebSocket chat, for
//!   the full example project.
//! - [`lab`]: that project's made-up network: scans, shares, jobs, and
//!   what answers there instead of nxc.
//!
//! The shop has no filesystem access and nothing here connects anywhere
//! but to loopback; the only value that
//! may vary between runs is the `Date` header, and only when injected.

pub mod browsing;
pub mod lab;
pub mod server;
pub mod session;
pub mod shop;

use std::net::SocketAddr;

pub use server::{
    DateFn, DemoShop, ShopCaps, ShopConfig, DEFAULT_PORT, FIXED_DATE, MAX_PORT_OFFSET,
};
pub use session::{play_session, session_script, RequestForm, SessionStep};
pub use shop::{Response, ShopState, FOREIGN_ACCOUNT_MARKERS};

/// Why the demo shop could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DemoError {
    /// Started outside a tokio runtime.
    #[error("the demo shop needs a running async runtime")]
    NoRuntime,
    /// Every port from the preferred one to `+999` is taken.
    #[error("no free port on 127.0.0.1 between {first} and {last}")]
    NoFreePort {
        /// The preferred port.
        first: u16,
        /// The last port tried.
        last: u16,
    },
    /// Binding failed for a reason other than a taken port.
    #[error("cannot listen on 127.0.0.1:{port}: {source}")]
    Bind {
        /// The port being bound.
        port: u16,
        /// The socket error.
        #[source]
        source: std::io::Error,
    },
    /// The socket is not on loopback (never expected; refused, not served).
    #[error("refusing to serve on non-loopback address {0}")]
    NotLoopback(SocketAddr),
}
