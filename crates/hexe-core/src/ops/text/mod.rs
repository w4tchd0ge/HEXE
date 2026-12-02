//! Text operations: Find & replace, case mapping, line utilities.
//!
//! One module per operation; [`CATALOG`] lists them in catalog order. A new
//! operation of this group adds its module and one `CATALOG` line here and
//! its known-answer tests to `tests.rs`; no other file changes. The line and
//! delimiter utilities share `lines` (the byte-exact splitter) and `pattern`
//! (the regex-or-string search argument); their tests are in `utils_tests.rs`.

mod case;
mod count_occurrences;
mod diff;
mod filter;
pub mod find_replace;
mod head;
mod lines;
mod lower_case;
mod pad_lines;
mod pattern;
mod remove_null_bytes;
mod remove_whitespace;
mod reverse;
mod sort;
mod split;
mod tail;
mod unique;
mod upper_case;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod utils_tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    find_replace::SPEC,
    upper_case::SPEC,
    lower_case::SPEC,
    filter::SPEC,
    sort::SPEC,
    unique::SPEC,
    reverse::SPEC,
    head::SPEC,
    tail::SPEC,
    split::SPEC,
    remove_whitespace::SPEC,
    remove_null_bytes::SPEC,
    pad_lines::SPEC,
    count_occurrences::SPEC,
    diff::SPEC,
];
