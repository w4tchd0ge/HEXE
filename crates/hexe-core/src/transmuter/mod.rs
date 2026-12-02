//! Transmuter engine: encode/decode/hash byte transforms, transform chains,
//! JWT decoding and a conservative "smart decode" guesser.
//!
//! Every transform maps bytes to bytes and never panics on arbitrary input;
//! decoders that can reject their input return a typed [`DecodeError`]. The
//! same [`Transform`] values back the Transmuter tab, the editor's
//! "URL-decode selection" action and Ritual payload processing, and they are
//! serde-serialisable so chains can be saved in project files.

mod b32;
mod b64;
mod compress;
mod hash;
mod hex;
mod hexdump;
mod html;
pub mod jwt;
pub mod selection;
mod smart;
mod unicode;
mod url;

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use jwt::{format_unix_utc, jwt_decode, JwtError, JwtNote, JwtParts, JwtSegment, TimeClaim};
pub use smart::{looks_like_jwt, smart_decode, smart_decode_within};

/// Upper bound on decompressed output, guarding against decompression bombs.
pub const MAX_DECOMPRESSED_LEN: u64 = 64 * 1024 * 1024;

/// Which way a transform goes, used to group transforms in menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Produces an encoded (or display) form of the input.
    Encode,
    /// Reverses an encoding.
    Decode,
    /// One-way digest; output is lowercase hex text.
    Hash,
}

/// Which bytes URL-encoding escapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UrlEncodeMode {
    /// Only characters with syntactic meaning in URLs, plus space, controls
    /// and non-ASCII bytes (the "key characters" set).
    KeyChars,
    /// Everything except RFC 3986 unreserved characters (`A-Za-z0-9-._~`).
    NonUnreserved,
    /// Every byte.
    AllChars,
}

/// Output alphabet and padding for base64 encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Base64Variant {
    /// RFC 4648 §4 alphabet with `=` padding.
    Standard,
    /// RFC 4648 §4 alphabet without padding.
    StandardNoPad,
    /// RFC 4648 §5 URL-safe alphabet with `=` padding.
    UrlSafe,
    /// RFC 4648 §5 URL-safe alphabet without padding (as used by JWTs).
    UrlSafeNoPad,
}

/// Which characters HTML-entity encoding escapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HtmlEncodeMode {
    /// Only `< > & " '`.
    KeyChars,
    /// `< > & " '` plus every non-ASCII character as `&#x..;`.
    NonAscii,
    /// Every character as `&#x..;`.
    AllChars,
}

/// Which characters `\uXXXX` escaping applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnicodeEscapeMode {
    /// Non-ASCII characters plus `\` (so the result decodes unambiguously).
    NonAscii,
    /// Every character.
    AllChars,
}

/// A single bytes → bytes transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Transform {
    /// Percent-encode bytes selected by `mode` (space becomes `%20`).
    UrlEncode {
        /// Which bytes are escaped.
        mode: UrlEncodeMode,
    },
    /// Percent-decode. Lenient by default: malformed `%` escapes pass through.
    UrlDecode {
        /// Reject malformed `%` escapes instead of passing them through.
        #[serde(default)]
        strict: bool,
        /// Form mode: `+` decodes to a space.
        #[serde(default)]
        form: bool,
    },
    /// Base64-encode with the given alphabet and padding.
    Base64Encode {
        /// Alphabet and padding.
        variant: Base64Variant,
    },
    /// Base64-decode. Accepts both alphabets, whitespace and missing padding.
    Base64Decode,
    /// Base32-encode (RFC 4648 §6 alphabet `A–Z2–7`, `=` padding).
    Base32Encode,
    /// Base32-decode. Accepts either case, whitespace and missing padding.
    Base32Decode,
    /// Lowercase hex, no separators.
    HexEncode,
    /// Hex-decode, tolerating whitespace, `:`/`,`/`-` separators and
    /// `0x`/`\x` prefixes.
    HexDecode,
    /// HTML-entity encode.
    HtmlEncode {
        /// Which characters are escaped.
        mode: HtmlEncodeMode,
    },
    /// Decode named and numeric HTML entities (one level only).
    HtmlDecode,
    /// `\uXXXX` escape (surrogate pairs above the BMP).
    UnicodeEscape {
        /// Which characters are escaped.
        mode: UnicodeEscapeMode,
    },
    /// Decode `\uXXXX` (incl. surrogate pairs) and `\u{X..}` escapes.
    UnicodeUnescape,
    /// Classic offset / hex / ASCII dump, for display only.
    HexDump,
    /// Gzip decompression (multi-member aware).
    GzipDecode,
    /// Deflate decompression: zlib-wrapped, falling back to raw deflate.
    DeflateDecode,
    /// MD5 digest as lowercase hex.
    Md5,
    /// SHA-1 digest as lowercase hex.
    Sha1,
    /// SHA-256 digest as lowercase hex.
    Sha256,
    /// SHA-512 digest as lowercase hex.
    Sha512,
}

impl Transform {
    /// Every transform (with every parameter combination), in menu order.
    pub const CATALOG: &'static [Transform] = &[
        Transform::UrlEncode {
            mode: UrlEncodeMode::KeyChars,
        },
        Transform::UrlEncode {
            mode: UrlEncodeMode::NonUnreserved,
        },
        Transform::UrlEncode {
            mode: UrlEncodeMode::AllChars,
        },
        Transform::UrlDecode {
            strict: false,
            form: false,
        },
        Transform::UrlDecode {
            strict: false,
            form: true,
        },
        Transform::UrlDecode {
            strict: true,
            form: false,
        },
        Transform::UrlDecode {
            strict: true,
            form: true,
        },
        Transform::Base64Encode {
            variant: Base64Variant::Standard,
        },
        Transform::Base64Encode {
            variant: Base64Variant::StandardNoPad,
        },
        Transform::Base64Encode {
            variant: Base64Variant::UrlSafe,
        },
        Transform::Base64Encode {
            variant: Base64Variant::UrlSafeNoPad,
        },
        Transform::Base64Decode,
        Transform::Base32Encode,
        Transform::Base32Decode,
        Transform::HexEncode,
        Transform::HexDecode,
        Transform::HtmlEncode {
            mode: HtmlEncodeMode::KeyChars,
        },
        Transform::HtmlEncode {
            mode: HtmlEncodeMode::NonAscii,
        },
        Transform::HtmlEncode {
            mode: HtmlEncodeMode::AllChars,
        },
        Transform::HtmlDecode,
        Transform::UnicodeEscape {
            mode: UnicodeEscapeMode::NonAscii,
        },
        Transform::UnicodeEscape {
            mode: UnicodeEscapeMode::AllChars,
        },
        Transform::UnicodeUnescape,
        Transform::HexDump,
        Transform::GzipDecode,
        Transform::DeflateDecode,
        Transform::Md5,
        Transform::Sha1,
        Transform::Sha256,
        Transform::Sha512,
    ];

    /// Stable, kebab-case identifier (for palettes and config).
    pub fn id(&self) -> &'static str {
        use Transform as T;
        match *self {
            T::UrlEncode { mode } => match mode {
                UrlEncodeMode::KeyChars => "url-encode-key",
                UrlEncodeMode::NonUnreserved => "url-encode",
                UrlEncodeMode::AllChars => "url-encode-all",
            },
            T::UrlDecode { strict, form } => match (strict, form) {
                (false, false) => "url-decode",
                (false, true) => "url-decode-form",
                (true, false) => "url-decode-strict",
                (true, true) => "url-decode-form-strict",
            },
            T::Base64Encode { variant } => match variant {
                Base64Variant::Standard => "base64-encode",
                Base64Variant::StandardNoPad => "base64-encode-nopad",
                Base64Variant::UrlSafe => "base64url-encode",
                Base64Variant::UrlSafeNoPad => "base64url-encode-nopad",
            },
            T::Base64Decode => "base64-decode",
            T::Base32Encode => "base32-encode",
            T::Base32Decode => "base32-decode",
            T::HexEncode => "hex-encode",
            T::HexDecode => "hex-decode",
            T::HtmlEncode { mode } => match mode {
                HtmlEncodeMode::KeyChars => "html-encode-key",
                HtmlEncodeMode::NonAscii => "html-encode-nonascii",
                HtmlEncodeMode::AllChars => "html-encode-all",
            },
            T::HtmlDecode => "html-decode",
            T::UnicodeEscape { mode } => match mode {
                UnicodeEscapeMode::NonAscii => "unicode-escape",
                UnicodeEscapeMode::AllChars => "unicode-escape-all",
            },
            T::UnicodeUnescape => "unicode-unescape",
            T::HexDump => "hex-dump",
            T::GzipDecode => "gzip-decode",
            T::DeflateDecode => "deflate-decode",
            T::Md5 => "md5",
            T::Sha1 => "sha1",
            T::Sha256 => "sha256",
            T::Sha512 => "sha512",
        }
    }

    /// Looks a transform up by its [`id`](Self::id).
    pub fn from_id(id: &str) -> Option<Transform> {
        Self::CATALOG.iter().copied().find(|t| t.id() == id)
    }

    /// Human-readable title for menus and pane headers.
    pub fn title(&self) -> &'static str {
        use Transform as T;
        match *self {
            T::UrlEncode { mode } => match mode {
                UrlEncodeMode::KeyChars => "URL encode (key characters)",
                UrlEncodeMode::NonUnreserved => "URL encode (all non-unreserved)",
                UrlEncodeMode::AllChars => "URL encode (all characters)",
            },
            T::UrlDecode { strict, form } => match (strict, form) {
                (false, false) => "URL decode",
                (false, true) => "URL decode (form, + as space)",
                (true, false) => "URL decode (strict)",
                (true, true) => "URL decode (form, strict)",
            },
            T::Base64Encode { variant } => match variant {
                Base64Variant::Standard => "Base64 encode",
                Base64Variant::StandardNoPad => "Base64 encode (no padding)",
                Base64Variant::UrlSafe => "Base64url encode",
                Base64Variant::UrlSafeNoPad => "Base64url encode (no padding)",
            },
            T::Base64Decode => "Base64 decode",
            T::Base32Encode => "Base32 encode",
            T::Base32Decode => "Base32 decode",
            T::HexEncode => "Hex encode",
            T::HexDecode => "Hex decode",
            T::HtmlEncode { mode } => match mode {
                HtmlEncodeMode::KeyChars => "HTML encode (key characters)",
                HtmlEncodeMode::NonAscii => "HTML encode (key + non-ASCII)",
                HtmlEncodeMode::AllChars => "HTML encode (all characters)",
            },
            T::HtmlDecode => "HTML decode",
            T::UnicodeEscape { mode } => match mode {
                UnicodeEscapeMode::NonAscii => "Unicode escape (non-ASCII)",
                UnicodeEscapeMode::AllChars => "Unicode escape (all characters)",
            },
            T::UnicodeUnescape => "Unicode unescape",
            T::HexDump => "Hex dump",
            T::GzipDecode => "Gzip decompress",
            T::DeflateDecode => "Deflate decompress",
            T::Md5 => "MD5",
            T::Sha1 => "SHA-1",
            T::Sha256 => "SHA-256",
            T::Sha512 => "SHA-512",
        }
    }

    /// Whether this transform encodes, decodes or hashes.
    pub fn direction(&self) -> Direction {
        use Transform as T;
        match self {
            T::UrlEncode { .. }
            | T::Base64Encode { .. }
            | T::Base32Encode
            | T::HexEncode
            | T::HtmlEncode { .. }
            | T::UnicodeEscape { .. }
            | T::HexDump => Direction::Encode,
            T::UrlDecode { .. }
            | T::Base64Decode
            | T::Base32Decode
            | T::HexDecode
            | T::HtmlDecode
            | T::UnicodeUnescape
            | T::GzipDecode
            | T::DeflateDecode => Direction::Decode,
            T::Md5 | T::Sha1 | T::Sha256 | T::Sha512 => Direction::Hash,
        }
    }

    /// Applies the transform. Never panics; only decoders can fail.
    pub fn apply(&self, input: &[u8]) -> Result<Vec<u8>, DecodeError> {
        use Transform as T;
        Ok(match *self {
            T::UrlEncode { mode } => url::encode(input, mode),
            T::UrlDecode { strict, form } => url::decode(input, strict, form)?,
            T::Base64Encode { variant } => b64::encode(input, variant),
            T::Base64Decode => b64::decode(input)?,
            T::Base32Encode => b32::encode(input),
            T::Base32Decode => b32::decode(input)?,
            T::HexEncode => hex::encode(input),
            T::HexDecode => hex::decode(input)?,
            T::HtmlEncode { mode } => html::encode(input, mode),
            T::HtmlDecode => html::decode(input),
            T::UnicodeEscape { mode } => unicode::encode(input, mode),
            T::UnicodeUnescape => unicode::decode(input),
            T::HexDump => hexdump::dump(input),
            T::GzipDecode => compress::gunzip(input)?,
            T::DeflateDecode => compress::inflate(input)?,
            T::Md5 => hash::md5(input),
            T::Sha1 => hash::sha1(input),
            T::Sha256 => hash::sha256(input),
            T::Sha512 => hash::sha512(input),
        })
    }

    /// [`apply`](Self::apply) for a decompressor, never inflating past
    /// `limit` bytes (so a small cap also bounds the memory used); `None`
    /// for every other transform.
    pub fn decompress_within(
        &self,
        input: &[u8],
        limit: u64,
    ) -> Option<Result<Vec<u8>, DecodeError>> {
        match *self {
            Transform::GzipDecode => Some(compress::gunzip_within(input, limit)),
            Transform::DeflateDecode => Some(compress::inflate_within(input, limit)),
            _ => None,
        }
    }
}

impl fmt::Display for Transform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.title())
    }
}

/// Why a decoding transform rejected its input.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecodeError {
    /// Strict URL decoding hit a `%` not followed by two hex digits.
    #[error("invalid percent-escape at byte {offset}")]
    InvalidPercentEscape {
        /// Offset of the offending `%` in the input.
        offset: usize,
    },
    /// The input is not valid base64 (after whitespace/padding leniency).
    #[error("invalid base64: {0}")]
    InvalidBase64(String),
    /// The input is not valid base32 (after whitespace/padding/case
    /// leniency): a character outside the alphabet, misplaced padding or an
    /// impossible length.
    #[error("invalid base32: {0}")]
    InvalidBase32(String),
    /// A byte that is neither a hex digit nor a tolerated separator/prefix.
    #[error("invalid hex digit {byte:#04x} at byte {offset}")]
    InvalidHexDigit {
        /// Offset of the offending byte in the input.
        offset: usize,
        /// The offending byte.
        byte: u8,
    },
    /// Hex input ended with a dangling nibble.
    #[error("odd number of hex digits")]
    OddHexDigits,
    /// The compressed stream is corrupt or truncated.
    #[error("decompression failed: {0}")]
    Decompress(String),
    /// The output would exceed a size limit ([`MAX_DECOMPRESSED_LEN`] for
    /// decompression).
    #[error("output exceeds {limit} bytes")]
    OutputTooLarge {
        /// The limit that was hit.
        limit: u64,
    },
}

/// An ordered list of transforms applied one after another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Chain {
    /// The steps, applied first to last.
    pub steps: Vec<Transform>,
}

impl Chain {
    /// Creates a chain from its steps.
    pub fn new(steps: Vec<Transform>) -> Self {
        Self { steps }
    }

    /// Runs the chain, collecting every step's output and stopping at the
    /// first failing step.
    pub fn apply(&self, input: &[u8]) -> ChainOutput {
        let mut outputs: Vec<Vec<u8>> = Vec::with_capacity(self.steps.len());
        for (step, transform) in self.steps.iter().enumerate() {
            let current = outputs.last().map_or(input, Vec::as_slice);
            match transform.apply(current) {
                Ok(out) => outputs.push(out),
                Err(source) => {
                    return ChainOutput {
                        outputs,
                        error: Some(ChainError {
                            step,
                            transform: *transform,
                            source,
                        }),
                    }
                }
            }
        }
        ChainOutput {
            outputs,
            error: None,
        }
    }
}

impl From<Vec<Transform>> for Chain {
    fn from(steps: Vec<Transform>) -> Self {
        Self::new(steps)
    }
}

/// Result of [`Chain::apply`]: per-step outputs up to the first failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainOutput {
    /// `outputs[i]` is the output of step `i`; shorter than the chain on error.
    pub outputs: Vec<Vec<u8>>,
    /// The first failing step, if any.
    pub error: Option<ChainError>,
}

impl ChainOutput {
    /// True when every step succeeded.
    pub fn is_ok(&self) -> bool {
        self.error.is_none()
    }

    /// Output of the last successful step (`None` if no step succeeded).
    pub fn last_output(&self) -> Option<&[u8]> {
        self.outputs.last().map(Vec::as_slice)
    }
}

/// A chain step that failed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("step {} ({transform}) failed: {source}", step + 1)]
pub struct ChainError {
    /// Zero-based index of the failing step.
    pub step: usize,
    /// The transform that failed.
    pub transform: Transform,
    /// Why it failed.
    #[source]
    pub source: DecodeError,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_ids_are_unique_and_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for t in Transform::CATALOG {
            assert!(seen.insert(t.id()), "duplicate id {}", t.id());
            assert_eq!(Transform::from_id(t.id()), Some(*t));
            assert!(!t.title().is_empty());
            assert_eq!(t.to_string(), t.title());
        }
        assert_eq!(Transform::from_id("nope"), None);
    }

    #[test]
    fn transforms_serde_round_trip() {
        for t in Transform::CATALOG {
            let json = serde_json::to_string(t).unwrap();
            let back: Transform = serde_json::from_str(&json).unwrap();
            assert_eq!(back, *t, "{json}");
        }
        let json = serde_json::to_string(&Transform::UrlEncode {
            mode: UrlEncodeMode::KeyChars,
        })
        .unwrap();
        assert_eq!(json, r#"{"op":"url_encode","mode":"key_chars"}"#);
        // Optional flags default to false.
        let t: Transform = serde_json::from_str(r#"{"op":"url_decode"}"#).unwrap();
        assert_eq!(
            t,
            Transform::UrlDecode {
                strict: false,
                form: false
            }
        );
    }

    /// Pins the on-disk JSON of every catalog transform. Project files store
    /// these; changing any line here is a breaking format change that needs a
    /// migration, not a test update.
    #[test]
    fn transform_json_format_is_pinned() {
        let expected = [
            r#"{"op":"url_encode","mode":"key_chars"}"#,
            r#"{"op":"url_encode","mode":"non_unreserved"}"#,
            r#"{"op":"url_encode","mode":"all_chars"}"#,
            r#"{"op":"url_decode","strict":false,"form":false}"#,
            r#"{"op":"url_decode","strict":false,"form":true}"#,
            r#"{"op":"url_decode","strict":true,"form":false}"#,
            r#"{"op":"url_decode","strict":true,"form":true}"#,
            r#"{"op":"base64_encode","variant":"standard"}"#,
            r#"{"op":"base64_encode","variant":"standard_no_pad"}"#,
            r#"{"op":"base64_encode","variant":"url_safe"}"#,
            r#"{"op":"base64_encode","variant":"url_safe_no_pad"}"#,
            r#"{"op":"base64_decode"}"#,
            r#"{"op":"base32_encode"}"#,
            r#"{"op":"base32_decode"}"#,
            r#"{"op":"hex_encode"}"#,
            r#"{"op":"hex_decode"}"#,
            r#"{"op":"html_encode","mode":"key_chars"}"#,
            r#"{"op":"html_encode","mode":"non_ascii"}"#,
            r#"{"op":"html_encode","mode":"all_chars"}"#,
            r#"{"op":"html_decode"}"#,
            r#"{"op":"unicode_escape","mode":"non_ascii"}"#,
            r#"{"op":"unicode_escape","mode":"all_chars"}"#,
            r#"{"op":"unicode_unescape"}"#,
            r#"{"op":"hex_dump"}"#,
            r#"{"op":"gzip_decode"}"#,
            r#"{"op":"deflate_decode"}"#,
            r#"{"op":"md5"}"#,
            r#"{"op":"sha1"}"#,
            r#"{"op":"sha256"}"#,
            r#"{"op":"sha512"}"#,
        ];
        assert_eq!(Transform::CATALOG.len(), expected.len());
        for (t, json) in Transform::CATALOG.iter().zip(expected) {
            assert_eq!(serde_json::to_string(t).unwrap(), json, "{}", t.id());
            assert_eq!(serde_json::from_str::<Transform>(json).unwrap(), *t);
        }
        // Key order inside an object is irrelevant on load.
        let t: Transform =
            serde_json::from_str(r#"{"form":true,"op":"url_decode","strict":true}"#).unwrap();
        assert_eq!(
            t,
            Transform::UrlDecode {
                strict: true,
                form: true
            }
        );
        // Unknown ops and unknown modes are rejected rather than guessed.
        assert!(serde_json::from_str::<Transform>(r#"{"op":"rot13"}"#).is_err());
        assert!(serde_json::from_str::<Transform>(r#"{"op":"url_encode","mode":"x"}"#).is_err());
        assert!(serde_json::from_str::<Transform>(r#"{"op":"url_encode"}"#).is_err());
        assert!(serde_json::from_str::<Transform>(r#""md5""#).is_err());
        // A chain in a project file is a bare JSON array.
        let chain: Chain =
            serde_json::from_str(r#"[{"op":"hex_decode"},{"op":"sha256"}]"#).unwrap();
        assert_eq!(chain.steps, vec![Transform::HexDecode, Transform::Sha256]);
        assert_eq!(serde_json::to_string(&Chain::default()).unwrap(), "[]");
    }

    #[test]
    fn chain_serialises_as_list() {
        let chain = Chain::new(vec![
            Transform::UrlDecode {
                strict: false,
                form: false,
            },
            Transform::Base64Decode,
        ]);
        let json = serde_json::to_string(&chain).unwrap();
        assert_eq!(
            json,
            r#"[{"op":"url_decode","strict":false,"form":false},{"op":"base64_decode"}]"#
        );
        let back: Chain = serde_json::from_str(&json).unwrap();
        assert_eq!(back, chain);
    }

    #[test]
    fn directions() {
        assert_eq!(Transform::Base64Decode.direction(), Direction::Decode);
        assert_eq!(Transform::HexDump.direction(), Direction::Encode);
        assert_eq!(Transform::Sha256.direction(), Direction::Hash);
    }

    #[test]
    fn chain_collects_step_outputs() {
        let chain = Chain::new(vec![
            Transform::UrlDecode {
                strict: false,
                form: false,
            },
            Transform::Base64Decode,
        ]);
        let out = chain.apply(b"aGVsbG8%3D");
        assert!(out.is_ok());
        assert_eq!(out.outputs, vec![b"aGVsbG8=".to_vec(), b"hello".to_vec()]);
        assert_eq!(out.last_output(), Some(&b"hello"[..]));
    }

    #[test]
    fn chain_stops_at_first_error() {
        let chain = Chain::new(vec![
            Transform::Base64Encode {
                variant: Base64Variant::Standard,
            },
            Transform::HexDecode,
            Transform::HexEncode,
        ]);
        let out = chain.apply(b"hi");
        assert_eq!(out.outputs, vec![b"aGk=".to_vec()]);
        assert_eq!(out.last_output(), Some(&b"aGk="[..]));
        let err = out.error.unwrap();
        assert_eq!(err.step, 1);
        assert_eq!(err.transform, Transform::HexDecode);
        assert!(matches!(err.source, DecodeError::InvalidHexDigit { .. }));
        assert!(err.to_string().starts_with("step 2 (Hex decode) failed"));
    }

    #[test]
    fn chain_failing_first_step_has_no_outputs() {
        let out = Chain::new(vec![Transform::HexDecode]).apply(b"zz");
        assert!(out.outputs.is_empty());
        assert_eq!(out.error.map(|e| e.step), Some(0));
    }

    #[test]
    fn empty_chain_is_ok() {
        let out = Chain::default().apply(b"x");
        assert!(out.is_ok());
        assert!(out.outputs.is_empty());
        assert_eq!(out.last_output(), None);
    }

    /// The 64 MiB cap is enforced through the public API on a real bomb:
    /// 65 concatenated gzip members of 1 MiB of zeros each (~70 KiB input).
    #[test]
    fn gzip_bomb_hits_cap_through_transform() {
        use flate2::write::GzEncoder;
        use std::io::Write as _;
        let mut e = GzEncoder::new(Vec::new(), flate2::Compression::best());
        e.write_all(&vec![0u8; 1 << 20]).unwrap();
        let member = e.finish().unwrap();
        let bomb: Vec<u8> = member.repeat(65);
        assert!(bomb.len() < 200 * 1024, "{}", bomb.len());
        assert_eq!(
            Transform::GzipDecode.apply(&bomb),
            Err(DecodeError::OutputTooLarge {
                limit: MAX_DECOMPRESSED_LEN
            })
        );
        // Exactly at the cap is fine.
        assert_eq!(
            Transform::GzipDecode
                .apply(&member.repeat(64))
                .map(|v| v.len() as u64),
            Ok(MAX_DECOMPRESSED_LEN)
        );
    }

    proptest::proptest! {
        /// Fragment-biased fuzzing: inputs built from the syntax every decoder
        /// cares about, so the interesting branches are actually reached.
        #[test]
        fn catalog_never_panics_on_escape_soup(
            parts in proptest::collection::vec(
                proptest::prop_oneof![
                    proptest::strategy::Just("&#".to_owned()),
                    proptest::strategy::Just("&#x".to_owned()),
                    proptest::strategy::Just("&amp;".to_owned()),
                    proptest::strategy::Just("\\u".to_owned()),
                    proptest::strategy::Just("\\u{".to_owned()),
                    proptest::strategy::Just("\\ud83d".to_owned()),
                    proptest::strategy::Just("\\udc00".to_owned()),
                    proptest::strategy::Just("%".to_owned()),
                    proptest::strategy::Just("0x".to_owned()),
                    proptest::strategy::Just("\\x".to_owned()),
                    proptest::strategy::Just("=".to_owned()),
                    proptest::strategy::Just(";".to_owned()),
                    proptest::strategy::Just("}".to_owned()),
                    proptest::strategy::Just("\u{1f}\u{8b}".to_owned()),
                    "[0-9a-fA-F]{1,9}",
                    "[A-Za-z0-9+/_-]{1,12}",
                    "\\PC",
                ],
                0..48,
            )
        ) {
            let input = parts.concat();
            for t in Transform::CATALOG {
                let _ = t.apply(input.as_bytes());
            }
            let _ = smart_decode(input.as_bytes());
            let _ = jwt_decode(&input);
        }

        /// Arbitrary short chains over arbitrary bytes never panic and always
        /// report either full success or exactly one failing step.
        #[test]
        fn arbitrary_chains_never_panic(
            idx in proptest::collection::vec(0..Transform::CATALOG.len(), 0..4),
            data in proptest::collection::vec(proptest::arbitrary::any::<u8>(), 0..64),
        ) {
            let chain = Chain::new(idx.iter().map(|&i| Transform::CATALOG[i]).collect());
            let out = chain.apply(&data);
            match &out.error {
                None => proptest::prop_assert_eq!(out.outputs.len(), chain.steps.len()),
                Some(e) => {
                    proptest::prop_assert_eq!(out.outputs.len(), e.step);
                    proptest::prop_assert_eq!(e.transform, chain.steps[e.step]);
                }
            }
        }
    }

    #[test]
    fn empty_input_only_fails_for_decompressors() {
        for t in Transform::CATALOG {
            let res = t.apply(b"");
            if !matches!(t, Transform::GzipDecode | Transform::DeflateDecode) {
                assert!(res.is_ok(), "{} failed on empty input", t.id());
            }
        }
    }
}
