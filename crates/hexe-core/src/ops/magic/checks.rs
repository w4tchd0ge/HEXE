//! The built-in operations' Magic detection checks (design §16), in one
//! table keyed by operation id so no operation module carries them.
//!
//! Each row says "an input matching this pattern is probably this
//! operation's input; run it with these arguments". The patterns are
//! `regex::bytes` with Unicode off and start with `^`; they are HEXE's own,
//! written after the behaviour of CyberChef's decoders' `checks` (read
//! 2026-12-02), not copied. A test pins that every id exists, every
//! pattern compiles and every `args` builds.

use crate::ops::MagicCheck;

/// A decimal byte value, 0 to 255.
macro_rules! byte_dec {
    () => {
        r"(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[0-9]{1,2})"
    };
}

/// An octal byte value, 0 to 377.
macro_rules! byte_oct {
    () => {
        r"(?:[0-3][0-7]{2}|[0-7]{1,2})"
    };
}

/// An A1Z26 letter number, 1 to 26 (a leading zero allowed).
macro_rules! a1z26 {
    () => {
        r"(?:0?[1-9]|1[0-9]|2[0-6])"
    };
}

const BASE64: &[MagicCheck<'static>] = &[
    MagicCheck::new(
        r"^\s*(?:[A-Za-z0-9+/]{4})+(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?\s*$",
        "{}",
    ),
    // URL-safe, often without padding: long runs only.
    MagicCheck::new(r"^\s*[A-Za-z0-9_-]{20,}={0,2}\s*$", "{}"),
];

const BASE32: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^\s*(?:[A-Z2-7]{8})+(?:[A-Z2-7]{2}={6}|[A-Z2-7]{4}={4}|[A-Z2-7]{5}={3}|[A-Z2-7]{7}=)?\s*$",
    "{}",
)];

const BASE58: &[MagicCheck<'static>] = &[MagicCheck::new(r"^[1-9A-HJ-NP-Za-km-z]{20,}$", "{}")];

const BASE85: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^\s*(?:<~)?[\s!-uz]*[!-uz]{15}[\s!-uz]*(?:~>)?\s*$",
    "{}",
)];

const HEX: &[MagicCheck<'static>] = &[MagicCheck::new(
    // Pairs, bare or between the separators the decoder skips (space,
    // newline, `:`, `,`, `-`), each optionally prefixed 0x or \x.
    r"^\s*(?:0x|\\x)?[0-9A-Fa-f]{2}(?:(?:[ :,\-]|, |\r?\n)?(?:0x|\\x)?[0-9A-Fa-f]{2})*\s*$",
    "{}",
)];

const CHARCODE: &[MagicCheck<'static>] = &[MagicCheck::new(
    // Decimal code points with at least one above 255 (else it is decimal).
    r"^(?:[0-9]{1,7} )*(?:[3-9][0-9]{2}|2[6-9][0-9]|25[6-9]|[1-9][0-9]{3,6})(?: [0-9]{1,7})*$",
    r#"{"base": 10}"#,
)];

const DECIMAL: &[MagicCheck<'static>] = &[
    MagicCheck::new(concat!("^", byte_dec!(), "(?: ", byte_dec!(), ")*$"), "{}"),
    MagicCheck::new(
        concat!("^", byte_dec!(), "(?:,", byte_dec!(), ")*$"),
        r#"{"delimiter": ","}"#,
    ),
];

const BINARY: &[MagicCheck<'static>] = &[
    MagicCheck::new(r"^[01]{8}(?: [01]{8})*$", "{}"),
    MagicCheck::new(r"^(?:[01]{8})+$", r#"{"delimiter": ""}"#),
];

const OCTAL: &[MagicCheck<'static>] = &[MagicCheck::new(
    concat!("^", byte_oct!(), "(?: ", byte_oct!(), ")*$"),
    "{}",
)];

const URL: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^[\x21-\x7e]*%[0-9A-Fa-f]{2}[\x21-\x7e]*$",
    "{}",
)];

const HTML: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"(?s)^.*&(?:#[0-9]{2,7}|#[xX][0-9A-Fa-f]{2,6}|[A-Za-z]{2,8});",
    "{}",
)];

const QUOTED_PRINTABLE: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^[\x20-\x3c\x3e-\x7e\t]{0,76}(?:=[0-9A-F]{2}|=\r?\n)(?:[\x20-\x3c\x3e-\x7e\t\r\n]|=[0-9A-F]{2}|=\r?\n)*$",
    "{}",
)
.ci()];

const PUNYCODE: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^\s*(?:[a-z0-9-]+\.)*xn--[a-z0-9-]+(?:\.[a-z0-9-]+)*\.?\s*$",
    r#"{"idn": true}"#,
)
.ci()];

const UNICODE: &[MagicCheck<'static>] = &[MagicCheck::new(r"(?s)^.*\\u[0-9A-Fa-f]{4}", "{}")];

const HEXDUMP: &[MagicCheck<'static>] = &[MagicCheck::new(
    // A first line of an offset and at least four byte pairs.
    r"^[0-9A-Fa-f]{6,16}:?[ \t]{1,3}(?:[0-9A-Fa-f]{2}[ \t\-]{1,2}){4}",
    "{}",
)];

const GZIP: &[MagicCheck<'static>] = &[MagicCheck::new(r"^\x1f\x8b\x08", "{}")];

const ZLIB: &[MagicCheck<'static>] = &[MagicCheck::new(r"^\x78[\x01\x5e\x9c\xda]", "{}")];

const DEFLATE: &[MagicCheck<'static>] = &[MagicCheck::entropy(7.5, 8.0, "{}")];

const BZIP2: &[MagicCheck<'static>] = &[MagicCheck::new(r"^BZh[1-9]1AY&SY", "{}")];

const LZMA: &[MagicCheck<'static>] = &[
    MagicCheck::new(r"^\xfd7zXZ\x00", r#"{"format": "xz"}"#),
    MagicCheck::new(r"^\x5d\x00\x00", r#"{"format": "lzma"}"#),
];

const LZ4: &[MagicCheck<'static>] = &[MagicCheck::new(r"^\x04\x22\x4d\x18", "{}")];

const JWT: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^\s*ey[A-Za-z0-9_-]+\.ey[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*\s*$",
    "{}",
)];

const PEM: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^\s*-----BEGIN [A-Z][A-Z0-9 ]*-----",
    "{}",
)];

const X509: &[MagicCheck<'static>] =
    &[MagicCheck::new(r"^\s*-----BEGIN CERTIFICATE-----", "{}").useful()];

const A1Z26: &[MagicCheck<'static>] = &[
    MagicCheck::new(
        concat!(r"^\s*(?:", a1z26!(), " )+", a1z26!(), r"\s*$"),
        "{}",
    ),
    MagicCheck::new(
        concat!(r"^\s*(?:", a1z26!(), ",)+", a1z26!(), r"\s*$"),
        r#"{"delimiter": ","}"#,
    ),
];

const BACON: &[MagicCheck<'static>] = &[
    MagicCheck::new(r"^\s*(?:[01]{5}\s?)+$", "{}"),
    MagicCheck::new(r"^\s*(?:[AB]{5}\s?)+$", r#"{"translation": "letters"}"#),
];

const UNIX_TIME: &[MagicCheck<'static>] = &[
    MagicCheck::new(r"^1?[0-9]{9}$", "{}"),
    MagicCheck::new(r"^1?[0-9]{12}$", r#"{"units": "ms"}"#),
    MagicCheck::new(r"^1?[0-9]{15}$", r#"{"units": "us"}"#),
    MagicCheck::new(r"^1?[0-9]{18}$", r#"{"units": "ns"}"#),
];

const DEFANG_IP: &[MagicCheck<'static>] = &[MagicCheck::new(
    r"^\s*(?:(?:[0-9]{1,3}\.){3}[0-9]{1,3}|(?:[0-9a-f]{4}:){7}[0-9a-f]{4})\s*$",
    "{}",
)
.ci()
.output(r"^\s*(?:(?:[0-9]{1,3}\[\.\]){3}[0-9]{1,3}|(?:[0-9a-f]{4}\[:\]){7}[0-9a-f]{4})\s*$")];

/// Every built-in operation with checks, in the order Magic tries them.
pub(super) const TABLE: &[(&str, &[MagicCheck<'static>])] = &[
    ("base64-decode", BASE64),
    ("base32-decode", BASE32),
    ("base58-decode", BASE58),
    ("base85-decode", BASE85),
    ("hex-decode", HEX),
    ("charcode-decode", CHARCODE),
    ("decimal-decode", DECIMAL),
    ("binary-decode", BINARY),
    ("octal-decode", OCTAL),
    ("url-decode", URL),
    ("html-decode", HTML),
    ("quoted-printable-decode", QUOTED_PRINTABLE),
    ("punycode-decode", PUNYCODE),
    ("unicode-unescape", UNICODE),
    ("hexdump-decode", HEXDUMP),
    ("defang-ip", DEFANG_IP),
    ("gzip-decode", GZIP),
    ("zlib-decode", ZLIB),
    ("deflate-decode", DEFLATE),
    ("bzip2-decode", BZIP2),
    ("lzma-decode", LZMA),
    ("lz4-decode", LZ4),
    ("jwt-decode", JWT),
    ("pem-to-hex", PEM),
    ("x509-parse", X509),
    ("a1z26-decode", A1Z26),
    ("bacon-decode", BACON),
    ("unix-to-datetime", UNIX_TIME),
];

/// The checks of built-in operation `id` (empty when it has none).
pub fn builtin_checks(id: &str) -> &'static [MagicCheck<'static>] {
    TABLE
        .iter()
        .find(|(op, _)| *op == id)
        .map_or(&[], |(_, checks)| checks)
}
