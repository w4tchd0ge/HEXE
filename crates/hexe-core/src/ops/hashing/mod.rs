//! Hashing operations: digests, HMAC, CRC-32 and the password hashes.
//!
//! One module per operation (or per family that differs only in the
//! algorithm); [`CATALOG`] lists them in catalog order. A new operation of
//! this group adds its module and one `CATALOG` line here and its
//! known-answer tests to `tests.rs`; no other file changes.
//!
//! `algo` holds what they share (the digest algorithms, HMAC, hex output),
//! `kdf` what the password hashes share (the explicit salt, the declared
//! cost).

mod algo;
mod argon2;
mod bcrypt;
mod crc32;
mod digests;
mod hash;
mod hmac;
mod kdf;
mod scrypt;

#[cfg(test)]
mod tests;

use super::OpSpec;

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    hash::MD5,
    hash::SHA1,
    digests::SHA224,
    hash::SHA256,
    digests::SHA384,
    hash::SHA512,
    digests::SHA512_224,
    digests::SHA512_256,
    digests::SHA3,
    digests::KECCAK,
    digests::RIPEMD,
    hmac::SPEC,
    crc32::SPEC,
    bcrypt::SPEC,
    scrypt::SPEC,
    argon2::SPEC,
];
