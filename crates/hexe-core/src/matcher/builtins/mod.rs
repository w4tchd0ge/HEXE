//! The six built-in matchers (spec §5 table): [`reflect`], [`signature`],
//! [`diff`], [`time`], [`callback`], [`anomaly`]. Each is a configured,
//! stateless evaluator holding its args; the check runner (M5) builds them from
//! a `[[detect.of]]` entry, and [`register_builtins`](super::register_builtins)
//! registers one default instance of each through the plugin boundary.

pub mod anomaly;
pub mod callback;
pub mod diff;
pub mod reflect;
pub mod signature;
pub mod time;

pub use anomaly::AnomalyMatcher;
pub use callback::CallbackMatcher;
pub use diff::{DiffDimension, DiffMatcher};
pub use reflect::{ReflectMatcher, ReflectWhere};
pub use signature::{SignatureMatcher, SignaturePattern};
pub use time::TimeMatcher;

use crate::http::HttpMessage;

/// Converts a byte offset to the `u32` an [`EvidenceSpan`](super::EvidenceSpan)
/// range uses, returning `None` for an offset past `u32::MAX` (a span that big
/// is simply not recorded; the txn ref still is).
pub(crate) fn to_u32(offset: usize) -> Option<u32> {
    u32::try_from(offset).ok()
}

/// An absolute byte range `[start, start+len)` in `message`, as a `u32` range,
/// or `None` if it cannot be represented or lies out of bounds.
pub(crate) fn abs_span(
    message: &HttpMessage,
    start: usize,
    len: usize,
) -> Option<std::ops::Range<u32>> {
    let end = start.checked_add(len)?;
    if end > message.len() {
        return None;
    }
    Some(to_u32(start)?..to_u32(end)?)
}
