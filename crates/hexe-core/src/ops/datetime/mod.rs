//! Date and time operations: UNIX timestamps, Windows FILETIME and date
//! layouts, in UTC or a fixed offset (no named time zones).
//!
//! One module per operation; [`CATALOG`] lists them in catalog order. A new
//! operation of this group adds its module and one `CATALOG` line here and
//! its known-answer tests to `tests.rs` beside this file; no other file
//! changes. `common` holds the shared layouts, offsets and exact decimals.

mod common;
mod datetime_to_unix;
mod filetime;
mod translate;
mod unix_to_datetime;

#[cfg(test)]
mod tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    unix_to_datetime::SPEC,
    datetime_to_unix::SPEC,
    translate::SPEC,
    filetime::TO_UNIX,
    filetime::FROM_UNIX,
];
