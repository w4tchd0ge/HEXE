//! Extractor operations: a regular expression, strings, and the pattern
//! extractors for addresses, URLs, domains and hashes.
//!
//! One module per operation; [`CATALOG`] lists them in catalog order. A new
//! operation of this group adds its module and one `CATALOG` line here and
//! its known-answer tests to `tests.rs`; no other file changes. What the
//! operations share (compiling under the caps, scan cost, the result list
//! with its total, sort and unique) is in `common`; the address patterns
//! are in `patterns`.

mod common;
mod domains;
mod emails;
mod hashes;
mod ips;
mod patterns;
mod regular_expression;
mod strings;
mod urls;

#[cfg(test)]
mod tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    regular_expression::SPEC,
    strings::SPEC,
    ips::SPEC,
    emails::SPEC,
    urls::SPEC,
    domains::SPEC,
    hashes::SPEC,
    super::magic::SPEC,
];
