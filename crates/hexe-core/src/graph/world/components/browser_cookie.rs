//! What HEXE's browser captured of a cookie (BX6, G4): on the cookie's
//! `Param(Cookie)` entity, beside what traffic says of it.

use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// A cookie as the latest browser capture of its origin showed it. The value
/// is there only when the operator chose "Capture values" (D4), cut to
/// [`MAX_VALUE_CHARS`]. `merge` replaces: the latest capture wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserCookie {
    /// The value's length in bytes.
    pub size: u64,
    /// SHA-256 of the value, 64 lowercase hex.
    pub sha256: String,
    /// `HttpOnly`.
    pub http_only: bool,
    /// `Secure`.
    pub secure: bool,
    /// The value (page-reported, a secret: shown masked).
    pub value: Option<String>,
    /// When it was captured, Unix milliseconds.
    pub at_ms: i64,
}

/// Longest captured value the world keeps (chars).
pub const MAX_VALUE_CHARS: usize = 512;

impl Component for BrowserCookie {
    const NAME: &'static str = "browser_cookie";
}

/// Registers [`BrowserCookie`].
pub(super) fn register(r: &mut Registry) {
    r.component::<BrowserCookie>().titled("Browser cookie");
}
