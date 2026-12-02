//! The digest algorithms of this group in one place, with the pieces every
//! hashing operation shares: a cancellable streaming digest, HMAC over any
//! of them, lower-case hex output and the strict argument reader.
//!
//! Nothing here implements a hash: every algorithm is the `digest` 0.11
//! implementation of its crate (`md-5`, `sha1`, `sha2`, `sha3`, `ripemd`),
//! and HMAC is the `hmac` crate's.

use ::hmac::{Hmac, KeyInit, Mac, SimpleHmac};
use serde_json::Value;
use sha2::Digest;

use crate::ops::{check_len, ArgSpec, Args, ArgsError, OpCx, OpError};

/// Bytes hashed between two cancel checks.
pub(super) const CHUNK: usize = 64 * 1024;

/// A digest algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Algo {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
    Sha512_224,
    Sha512_256,
    Sha3_224,
    Sha3_256,
    Sha3_384,
    Sha3_512,
    Keccak224,
    Keccak256,
    Keccak384,
    Keccak512,
    Ripemd128,
    Ripemd160,
    Ripemd256,
    Ripemd320,
}

/// Every algorithm with the snake_case name it has as a choice value.
pub(super) const NAMED: &[(&str, Algo)] = &[
    ("md5", Algo::Md5),
    ("sha1", Algo::Sha1),
    ("sha224", Algo::Sha224),
    ("sha256", Algo::Sha256),
    ("sha384", Algo::Sha384),
    ("sha512", Algo::Sha512),
    ("sha512_224", Algo::Sha512_224),
    ("sha512_256", Algo::Sha512_256),
    ("sha3_224", Algo::Sha3_224),
    ("sha3_256", Algo::Sha3_256),
    ("sha3_384", Algo::Sha3_384),
    ("sha3_512", Algo::Sha3_512),
    ("keccak224", Algo::Keccak224),
    ("keccak256", Algo::Keccak256),
    ("keccak384", Algo::Keccak384),
    ("keccak512", Algo::Keccak512),
    ("ripemd128", Algo::Ripemd128),
    ("ripemd160", Algo::Ripemd160),
    ("ripemd256", Algo::Ripemd256),
    ("ripemd320", Algo::Ripemd320),
];

impl Algo {
    /// The algorithm with this choice value.
    pub(super) fn named(name: &str) -> Option<Algo> {
        NAMED.iter().find(|(n, _)| *n == name).map(|(_, a)| *a)
    }

    /// The raw digest of `input`.
    pub(super) fn digest(self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        match self {
            Self::Md5 => hash::<md5::Md5>(input, cx),
            Self::Sha1 => hash::<sha1::Sha1>(input, cx),
            Self::Sha224 => hash::<sha2::Sha224>(input, cx),
            Self::Sha256 => hash::<sha2::Sha256>(input, cx),
            Self::Sha384 => hash::<sha2::Sha384>(input, cx),
            Self::Sha512 => hash::<sha2::Sha512>(input, cx),
            Self::Sha512_224 => hash::<sha2::Sha512_224>(input, cx),
            Self::Sha512_256 => hash::<sha2::Sha512_256>(input, cx),
            Self::Sha3_224 => hash::<sha3::Sha3_224>(input, cx),
            Self::Sha3_256 => hash::<sha3::Sha3_256>(input, cx),
            Self::Sha3_384 => hash::<sha3::Sha3_384>(input, cx),
            Self::Sha3_512 => hash::<sha3::Sha3_512>(input, cx),
            Self::Keccak224 => hash::<sha3::Keccak224>(input, cx),
            Self::Keccak256 => hash::<sha3::Keccak256>(input, cx),
            Self::Keccak384 => hash::<sha3::Keccak384>(input, cx),
            Self::Keccak512 => hash::<sha3::Keccak512>(input, cx),
            Self::Ripemd128 => hash::<ripemd::Ripemd128>(input, cx),
            Self::Ripemd160 => hash::<ripemd::Ripemd160>(input, cx),
            Self::Ripemd256 => hash::<ripemd::Ripemd256>(input, cx),
            Self::Ripemd320 => hash::<ripemd::Ripemd320>(input, cx),
        }
    }

    /// The raw HMAC (RFC 2104) of `input` under `key`, any key length.
    ///
    /// The SHA-3 and Keccak types of `sha3` 0.12 do not expose the block
    /// API `Hmac` needs, so they go through `SimpleHmac`, which gives the
    /// same bytes.
    pub(super) fn hmac(self, key: &[u8], input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        match self {
            Self::Md5 => mac::<Hmac<md5::Md5>>(key, input, cx),
            Self::Sha1 => mac::<Hmac<sha1::Sha1>>(key, input, cx),
            Self::Sha224 => mac::<Hmac<sha2::Sha224>>(key, input, cx),
            Self::Sha256 => mac::<Hmac<sha2::Sha256>>(key, input, cx),
            Self::Sha384 => mac::<Hmac<sha2::Sha384>>(key, input, cx),
            Self::Sha512 => mac::<Hmac<sha2::Sha512>>(key, input, cx),
            Self::Sha512_224 => mac::<Hmac<sha2::Sha512_224>>(key, input, cx),
            Self::Sha512_256 => mac::<Hmac<sha2::Sha512_256>>(key, input, cx),
            Self::Sha3_224 => mac::<SimpleHmac<sha3::Sha3_224>>(key, input, cx),
            Self::Sha3_256 => mac::<SimpleHmac<sha3::Sha3_256>>(key, input, cx),
            Self::Sha3_384 => mac::<SimpleHmac<sha3::Sha3_384>>(key, input, cx),
            Self::Sha3_512 => mac::<SimpleHmac<sha3::Sha3_512>>(key, input, cx),
            Self::Keccak224 => mac::<SimpleHmac<sha3::Keccak224>>(key, input, cx),
            Self::Keccak256 => mac::<SimpleHmac<sha3::Keccak256>>(key, input, cx),
            Self::Keccak384 => mac::<SimpleHmac<sha3::Keccak384>>(key, input, cx),
            Self::Keccak512 => mac::<SimpleHmac<sha3::Keccak512>>(key, input, cx),
            Self::Ripemd128 => mac::<Hmac<ripemd::Ripemd128>>(key, input, cx),
            Self::Ripemd160 => mac::<Hmac<ripemd::Ripemd160>>(key, input, cx),
            Self::Ripemd256 => mac::<Hmac<ripemd::Ripemd256>>(key, input, cx),
            Self::Ripemd320 => mac::<Hmac<ripemd::Ripemd320>>(key, input, cx),
        }
    }
}

fn hash<D: Digest>(input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
    let mut hasher = D::new();
    for chunk in input.chunks(CHUNK) {
        cx.check()?;
        hasher.update(chunk);
    }
    Ok(hasher.finalize().to_vec())
}

fn mac<M: Mac + KeyInit>(key: &[u8], input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
    // HMAC takes a key of any length (a long one is hashed first), so this
    // never fails; the error is mapped rather than unwrapped all the same.
    let mut mac = <M as KeyInit>::new_from_slice(key)
        .map_err(|_| OpError::Refused("hmac: the key was not accepted".to_owned()))?;
    for chunk in input.chunks(CHUNK) {
        cx.check()?;
        mac.update(chunk);
    }
    Ok(mac.finalize().into_bytes().to_vec())
}

/// `bytes` as lower-case hex text, within `limit`.
pub(super) fn hex(bytes: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if bytes.len().saturating_mul(2) > limit {
        return Err(OpError::OutputTooLarge { limit });
    }
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for b in bytes {
        // A nibble is always below 16: the index cannot miss.
        out.push(DIGITS[usize::from(b >> 4)]);
        out.push(DIGITS[usize::from(b & 0x0f)]);
    }
    Ok(out)
}

/// `bytes` as they are (`raw`) or as hex text, within `limit`.
pub(super) fn emit(bytes: Vec<u8>, raw: bool, limit: usize) -> Result<Vec<u8>, OpError> {
    if raw {
        check_len(bytes, limit)
    } else {
        hex(&bytes, limit)
    }
}

/// The length of the text [`emit`] writes for `len` bytes.
pub(super) fn emitted_len(len: usize, raw: bool) -> usize {
    if raw {
        len
    } else {
        len.saturating_mul(2)
    }
}

/// Validates the wire arguments against `specs`; a secret that is still a
/// placeholder is refused.
pub(super) fn read_args(specs: &[ArgSpec<'_>], raw: &Value) -> Result<Args, ArgsError> {
    let args = Args::parse(specs, raw)?;
    match args.missing() {
        Some(key) => Err(ArgsError::Missing {
            key: key.to_owned(),
        }),
        None => Ok(args),
    }
}

/// An argument refusal that names the argument and never its value.
pub(super) fn invalid(key: &str, reason: impl Into<String>) -> ArgsError {
    ArgsError::Invalid {
        key: key.to_owned(),
        reason: reason.into(),
    }
}

/// A whole-number argument as `u32` (0 when it is negative, which the
/// argument's own range already excludes).
pub(super) fn int_u32(args: &Args, key: &str) -> u32 {
    u32::try_from(args.int(key)).unwrap_or(0)
}
