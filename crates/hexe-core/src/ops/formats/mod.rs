//! Format operations: JSON, XML and SQL beautify and minify.
//!
//! One module per operation; [`CATALOG`] lists them in catalog order. A new
//! operation of this group adds its module and one `CATALOG` line here and
//! its known-answer tests to `tests.rs`; no other file changes.
//!
//! Not built (TX-T16): `html-beautify` and `html-minify` (no whitespace rule
//! is safe without a full HTML and CSS model), CSS and JavaScript
//! beautify/minify (outside the backlog).

mod common;
mod json_beautify;
pub mod json_fmt;
mod json_minify;
pub mod pretty_view;
mod sql_beautify;
mod sql_lex;
mod sql_minify;
mod xml_beautify;
mod xml_fmt;
mod xml_minify;

#[cfg(test)]
mod tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    json_beautify::SPEC,
    json_minify::SPEC,
    xml_beautify::SPEC,
    xml_minify::SPEC,
    sql_beautify::SPEC,
    sql_minify::SPEC,
];
