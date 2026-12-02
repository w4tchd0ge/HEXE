//! Crypto operations: XOR, rotation ciphers, AES, JWT, key derivation, the
//! legacy ciphers (DES, Triple DES, Blowfish, RC4) and the classical ones.
//!
//! One module per operation; [`CATALOG`] lists them in catalog order. A new
//! operation of this group adds its module and one `CATALOG` line here and
//! its known-answer tests to `tests.rs`; no other file changes.
//!
//! Nothing here draws randomness or reads a clock: an IV, a salt and "now"
//! are arguments, so a run is a pure function of the recipe and the input.
//! Keys, passphrases and JWT secrets are `secret` arguments; no error text
//! and no `Debug` output of an operation of this group carries one.

mod a1z26;
mod aes;
mod affine;
mod atbash;
mod bacon;
mod block64;
mod blowfish;
mod cipher_io;
mod des;
mod jwt_decode;
mod jwt_key;
mod jwt_sign;
mod jwt_verify;
mod pbkdf2;
mod rail_fence;
mod rc4;
mod rot13;
mod rot47;
mod triple_des;
mod vigenere;
mod xor;
mod xor_brute_force;

#[cfg(test)]
mod tests;

use serde_json::Value;

use super::{ArgSpec, Args, ArgsError, Capped, OpError, OpSpec};

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    xor::SPEC,
    xor_brute_force::SPEC,
    rot13::SPEC,
    rot47::SPEC,
    aes::ENCRYPT,
    aes::DECRYPT,
    jwt_decode::SPEC,
    jwt_verify::SPEC,
    jwt_sign::SPEC,
    pbkdf2::SPEC,
    des::ENCRYPT,
    des::DECRYPT,
    triple_des::ENCRYPT,
    triple_des::DECRYPT,
    blowfish::ENCRYPT,
    blowfish::DECRYPT,
    rc4::SPEC,
    vigenere::ENCODE,
    vigenere::DECODE,
    affine::ENCODE,
    affine::DECODE,
    rail_fence::ENCODE,
    rail_fence::DECODE,
    a1z26::ENCODE,
    a1z26::DECODE,
    bacon::ENCODE,
    bacon::DECODE,
    atbash::SPEC,
];

/// How much input a loop handles between two cancellation checks.
const CHECK_EVERY: usize = 64 * 1024;

/// The typed arguments of an operation of this group: validated against
/// `specs`, defaults filled in, a withheld secret refused.
fn typed(specs: &[ArgSpec<'_>], raw: &Value) -> Result<Args, ArgsError> {
    let args = Args::parse(specs, raw)?;
    match args.missing() {
        Some(key) => Err(ArgsError::Missing {
            key: key.to_owned(),
        }),
        None => Ok(args),
    }
}

/// An [`ArgsError::Invalid`] for `key`. `reason` must never quote a secret.
fn invalid(key: &str, reason: impl Into<String>) -> ArgsError {
    ArgsError::Invalid {
        key: key.to_owned(),
        reason: reason.into(),
    }
}

/// Appends `bytes` to `out` as lower-case hex without separators.
fn push_hex(out: &mut Capped, bytes: &[u8]) -> Result<(), OpError> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for chunk in bytes.chunks(CHECK_EVERY) {
        let mut text = Vec::with_capacity(chunk.len() * 2);
        for b in chunk {
            text.push(DIGITS[usize::from(b >> 4)]);
            text.push(DIGITS[usize::from(b & 0x0F)]);
        }
        out.push(&text)?;
    }
    Ok(())
}
