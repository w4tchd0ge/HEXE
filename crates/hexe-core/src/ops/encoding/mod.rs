//! Encoding operations: Base64, Base32, Base58, Base85, URL, hex, number
//! lists (charcode, decimal, binary, octal), HTML entities, Unicode escapes,
//! quoted-printable, Punycode, hex dumps, IP address formats and
//! defanging.
//!
//! One module per operation; [`CATALOG`] lists them in catalog order. A new
//! operation of this group adds its module and one `CATALOG` line here and
//! its known-answer tests to `tests.rs`; no other file changes.

mod base32_decode;
mod base32_encode;
mod base58;
mod base64_decode;
mod base64_encode;
mod base85;
mod binary;
mod charcode;
mod common;
mod decimal;
mod defang;
mod hex_decode;
mod hex_encode;
mod hexdump;
mod html_decode;
mod html_encode;
mod ip_format;
mod octal;
mod punycode;
mod qp;
mod unicode;
mod url_decode;
mod url_encode;

#[cfg(test)]
mod tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    base64_encode::SPEC,
    base64_decode::SPEC,
    base32_encode::SPEC,
    base32_decode::SPEC,
    base58::ENCODE,
    base58::DECODE,
    base85::ENCODE,
    base85::DECODE,
    url_encode::SPEC,
    url_decode::SPEC,
    hex_encode::SPEC,
    hex_decode::SPEC,
    charcode::ENCODE,
    charcode::DECODE,
    decimal::ENCODE,
    decimal::DECODE,
    binary::ENCODE,
    binary::DECODE,
    octal::ENCODE,
    octal::DECODE,
    html_encode::SPEC,
    html_decode::SPEC,
    unicode::ESCAPE,
    unicode::UNESCAPE,
    qp::ENCODE,
    qp::DECODE,
    punycode::ENCODE,
    punycode::DECODE,
    hexdump::ENCODE,
    hexdump::DECODE,
    ip_format::SPEC,
    defang::DEFANG_IP,
    defang::FANG_IP,
    defang::DEFANG_URL,
    defang::FANG_URL,
];
