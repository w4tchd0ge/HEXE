//! Public-key operations: X.509 certificate reports, ASN.1 DER dumps, and
//! PEM ↔ hex.
//!
//! One module per operation; [`CATALOG`] lists them in catalog order. A new
//! operation of this group adds its module and one `CATALOG` line here and
//! its known-answer tests to `tests.rs`; no other file changes.
//!
//! Everything here reads hostile input: each parser refuses input over
//! 1 MiB before parsing, nesting and element counts are capped, third-party
//! parsers run under [`crate::contain::contained`], and every report goes
//! through the run's output cap.

mod asn1_parse;
mod common;
mod pem_hex;
mod x509_parse;

#[cfg(test)]
mod tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    x509_parse::SPEC,
    asn1_parse::SPEC,
    pem_hex::TO_HEX,
    pem_hex::FROM_HEX,
];
