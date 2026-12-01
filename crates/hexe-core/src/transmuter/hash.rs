//! Message digests (MD5, SHA-1, SHA-256, SHA-512) rendered as lowercase hex.

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};

fn hex_digest<D: Digest>(input: &[u8]) -> Vec<u8> {
    super::hex::encode(D::digest(input).as_slice())
}

/// MD5 digest as lowercase hex.
pub(super) fn md5(input: &[u8]) -> Vec<u8> {
    hex_digest::<Md5>(input)
}

/// SHA-1 digest as lowercase hex.
pub(super) fn sha1(input: &[u8]) -> Vec<u8> {
    hex_digest::<Sha1>(input)
}

/// SHA-256 digest as lowercase hex.
pub(super) fn sha256(input: &[u8]) -> Vec<u8> {
    hex_digest::<Sha256>(input)
}

/// SHA-512 digest as lowercase hex.
pub(super) fn sha512(input: &[u8]) -> Vec<u8> {
    hex_digest::<Sha512>(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors() {
        assert_eq!(md5(b""), b"d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5(b"abc"), b"900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(sha1(b"abc"), b"a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            sha256(b"abc"),
            b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha512(b"abc"),
            b"ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
              2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
                .as_slice()
        );
    }
}
