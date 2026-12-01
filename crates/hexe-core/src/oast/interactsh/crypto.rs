//! Client-side crypto of the interactsh protocol.
//!
//! - The client owns an RSA-2048 key pair and registers the public half
//!   (SubjectPublicKeyInfo DER, PEM-armoured with the `RSA PUBLIC KEY` label
//!   the reference client uses, then base64).
//! - The server makes one random AES-256 key per registration and returns it
//!   with every poll wrapped with RSA-OAEP (SHA-256, empty label).
//! - Each interaction is JSON encrypted with AES-256-CTR (Go's
//!   `cipher.NewCTR`: the 16-byte IV is the initial counter block,
//!   incremented as one big-endian 128-bit integer); the IV is prepended,
//!   the whole thing base64. The first block of CTR and CFB coincide, so a
//!   CFB decryptor yields a plausible `{"protocol":"dns` and garbage after.
//!
//! # Marvin (RUSTSEC-2023-0071)
//!
//! `rsa` 0.9 decryption is not constant-time. That leaks the private key to
//! an attacker who can submit very many (≈10⁵–10⁶+) chosen ciphertexts *and*
//! time our decryption precisely. Here the only ciphertext we decrypt is the
//! AES key the poll response carries, and only the poll loop's timing is
//! observable, over the network. The server generated the AES key and
//! gains nothing; a TLS man-in-the-middle could at best learn interaction
//! data the server holds in clear (and, holding the poll secret, could poll
//! it anyway). interactsh returns the same wrapped key on every poll of a
//! registration, so the client unwraps a ciphertext once and caches it,
//! and private-key operations on *changed* ciphertexts come from a token
//! bucket (burst 3, then one a minute; `AesState` in the parent module), so
//! even a server that forces re-registrations gets ~1440 oracle queries a
//! day at most, each timed through network jitter.
//! Accepted; revisit when `rsa` 0.10 (constant-time `crypto-bigint`) is
//! stable.

use aes::cipher::{BlockEncrypt, KeyInit};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use ring::rand::{SecureRandom, SystemRandom};
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use rsa::rand_core::OsRng;
use rsa::traits::PublicKeyParts;
use rsa::{Oaep, RsaPrivateKey};
use zeroize::{Zeroize, Zeroizing};

use super::super::{OastError, SecretBytes};

/// RSA modulus size for new keys (the reference client's size).
pub const RSA_BITS: usize = 2048;
/// Largest restored key we accept (bounds decryption cost).
const MAX_RSA_BITS: usize = 4096;
/// AES-256 key length.
pub const AES_KEY_LEN: usize = 32;
/// AES block / CTR IV length.
pub const IV_LEN: usize = 16;

/// The PEM label of the registered public key. The reference client uses
/// this (PKCS#1) label around SPKI DER, and servers parse the DER as SPKI.
const PUBLIC_KEY_PEM_LABEL: &str = "RSA PUBLIC KEY";

/// Crypto failures; mapped to [`OastError`] by the caller.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    /// RSA key generation or encoding failed.
    #[error("RSA key generation failed")]
    KeyGen,
    /// The stored private key does not decode or has an unsupported size.
    #[error("stored RSA private key is invalid")]
    BadPrivateKey,
    /// The wrapped AES key is not base64, does not decrypt, or has the wrong size.
    #[error("could not unwrap the server's AES key")]
    AesKeyUnwrap,
    /// An encrypted interaction is not base64 or shorter than an IV.
    #[error("malformed encrypted interaction")]
    BadCiphertext,
}

impl From<CryptoError> for OastError {
    fn from(e: CryptoError) -> Self {
        match e {
            CryptoError::KeyGen => OastError::Rng,
            CryptoError::BadPrivateKey => OastError::InvalidSecretKey(e.to_string()),
            CryptoError::AesKeyUnwrap | CryptoError::BadCiphertext => {
                OastError::Protocol(e.to_string())
            }
        }
    }
}

/// Generates a fresh RSA-2048 key. CPU-heavy: call off the async runtime.
pub fn generate_rsa() -> Result<RsaPrivateKey, CryptoError> {
    RsaPrivateKey::new(&mut OsRng, RSA_BITS).map_err(|_| CryptoError::KeyGen)
}

/// The private key as PKCS#8 DER (the persisted form).
pub fn private_key_pkcs8(key: &RsaPrivateKey) -> Result<SecretBytes, CryptoError> {
    let doc = key.to_pkcs8_der().map_err(|_| CryptoError::KeyGen)?;
    Ok(SecretBytes::new(doc.as_bytes().to_vec()))
}

/// Loads a persisted PKCS#8 DER private key, checking its size.
pub fn private_key_from_pkcs8(der: &[u8]) -> Result<RsaPrivateKey, CryptoError> {
    let key = RsaPrivateKey::from_pkcs8_der(der).map_err(|_| CryptoError::BadPrivateKey)?;
    let bits = key.size() * 8;
    if !(RSA_BITS..=MAX_RSA_BITS).contains(&bits) {
        return Err(CryptoError::BadPrivateKey);
    }
    key.validate().map_err(|_| CryptoError::BadPrivateKey)?;
    Ok(key)
}

/// The registration form of the public key: base64 of the PEM armour.
pub fn public_key_b64(key: &RsaPrivateKey) -> Result<String, CryptoError> {
    let der = key
        .to_public_key()
        .to_public_key_der()
        .map_err(|_| CryptoError::KeyGen)?;
    let pem = pem::encode(&pem::Pem::new(PUBLIC_KEY_PEM_LABEL, der.as_bytes()));
    Ok(STANDARD.encode(pem.as_bytes()))
}

/// Unwraps the server's base64, RSA-OAEP-SHA256-encrypted AES-256 key.
pub fn unwrap_aes_key(
    key: &RsaPrivateKey,
    wrapped_b64: &str,
) -> Result<Zeroizing<[u8; AES_KEY_LEN]>, CryptoError> {
    let wrapped = STANDARD
        .decode(wrapped_b64.trim().as_bytes())
        .map_err(|_| CryptoError::AesKeyUnwrap)?;
    // Wrong-size input is rejected before any private-key operation.
    if wrapped.len() != key.size() {
        return Err(CryptoError::AesKeyUnwrap);
    }
    let mut plain = key
        .decrypt(Oaep::new::<rsa::sha2::Sha256>(), &wrapped)
        .map_err(|_| CryptoError::AesKeyUnwrap)?;
    let out = <[u8; AES_KEY_LEN]>::try_from(plain.as_slice())
        .map(Zeroizing::new)
        .map_err(|_| CryptoError::AesKeyUnwrap);
    plain.zeroize();
    out
}

/// Decrypts one base64 `IV || AES-256-CTR(ciphertext)` entry.
pub fn decrypt_entry(aes_key: &[u8; AES_KEY_LEN], entry_b64: &str) -> Result<Vec<u8>, CryptoError> {
    let raw = STANDARD
        .decode(entry_b64.trim().as_bytes())
        .map_err(|_| CryptoError::BadCiphertext)?;
    if raw.len() < IV_LEN {
        return Err(CryptoError::BadCiphertext);
    }
    let (iv, body) = raw.split_at(IV_LEN);
    let iv = <[u8; IV_LEN]>::try_from(iv).map_err(|_| CryptoError::BadCiphertext)?;
    let mut out = body.to_vec();
    apply_ctr(aes_key, iv, &mut out);
    Ok(out)
}

/// XORs `data` with the AES-256-CTR keystream starting at counter block
/// `iv`, as Go's `cipher.NewCTR` does (the whole block is the counter,
/// big-endian, wrapping at 2^128). Encryption and decryption are the same.
pub(crate) fn apply_ctr(aes_key: &[u8; AES_KEY_LEN], iv: [u8; IV_LEN], data: &mut [u8]) {
    let cipher = aes::Aes256::new(aes_key.into());
    let mut counter = u128::from_be_bytes(iv);
    for chunk in data.chunks_mut(IV_LEN) {
        let mut block = aes::Block::from(counter.to_be_bytes());
        cipher.encrypt_block(&mut block);
        for (b, k) in chunk.iter_mut().zip(block.iter()) {
            *b ^= k;
        }
        block.zeroize();
        counter = counter.wrapping_add(1);
    }
}

/// A random version-4 UUID (the interactsh poll secret).
pub fn uuid_v4(rng: &dyn SecureRandom) -> Result<String, OastError> {
    let mut b = [0u8; 16];
    rng.fill(&mut b).map_err(|_| OastError::Rng)?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        hex.get(0..8).unwrap_or_default(),
        hex.get(8..12).unwrap_or_default(),
        hex.get(12..16).unwrap_or_default(),
        hex.get(16..20).unwrap_or_default(),
        hex.get(20..32).unwrap_or_default()
    ))
}

/// [`uuid_v4`] from the system CSPRNG.
pub fn new_secret_uuid() -> Result<String, OastError> {
    uuid_v4(&SystemRandom::new())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rsa::pkcs8::DecodePublicKey;
    use rsa::RsaPublicKey;
    use std::sync::OnceLock;

    /// One shared key: generation is slow in debug builds.
    pub(crate) fn test_key() -> &'static RsaPrivateKey {
        static KEY: OnceLock<RsaPrivateKey> = OnceLock::new();
        KEY.get_or_init(|| generate_rsa().unwrap())
    }

    /// Server side of the scheme (what a mock server does).
    pub(crate) fn wrap_aes_key(pubkey: &RsaPublicKey, aes: &[u8]) -> String {
        STANDARD.encode(
            pubkey
                .encrypt(&mut OsRng, Oaep::new::<rsa::sha2::Sha256>(), aes)
                .unwrap(),
        )
    }

    pub(crate) fn encrypt_entry(aes: &[u8; AES_KEY_LEN], iv: [u8; IV_LEN], plain: &[u8]) -> String {
        let mut body = plain.to_vec();
        apply_ctr(aes, iv, &mut body);
        let mut out = iv.to_vec();
        out.extend_from_slice(&body);
        STANDARD.encode(out)
    }

    #[test]
    fn public_key_registration_form() {
        let key = test_key();
        let b64 = public_key_b64(key).unwrap();
        let pem_text = String::from_utf8(STANDARD.decode(b64).unwrap()).unwrap();
        assert!(pem_text.starts_with("-----BEGIN RSA PUBLIC KEY-----"));
        let parsed = pem::parse(&pem_text).unwrap();
        let back = RsaPublicKey::from_public_key_der(parsed.contents()).unwrap();
        assert_eq!(back, key.to_public_key());
    }

    #[test]
    fn pkcs8_round_trip_and_rejects_garbage() {
        let key = test_key();
        let der = private_key_pkcs8(key).unwrap();
        assert_eq!(&private_key_from_pkcs8(der.as_bytes()).unwrap(), key);
        assert_eq!(
            private_key_from_pkcs8(b"garbage"),
            Err(CryptoError::BadPrivateKey)
        );
        let mut cut = der.as_bytes().to_vec();
        cut.truncate(cut.len() / 2);
        assert!(private_key_from_pkcs8(&cut).is_err());
    }

    #[test]
    fn small_keys_are_refused() {
        let small = RsaPrivateKey::new(&mut OsRng, 1024).unwrap();
        let der = private_key_pkcs8(&small).unwrap();
        assert_eq!(
            private_key_from_pkcs8(der.as_bytes()),
            Err(CryptoError::BadPrivateKey)
        );
    }

    #[test]
    fn aes_key_unwrap() {
        let key = test_key();
        let aes = [7u8; 32];
        let wrapped = wrap_aes_key(&key.to_public_key(), &aes);
        assert_eq!(*unwrap_aes_key(key, &wrapped).unwrap(), aes);
        // Wrong length plaintext, garbage, wrong size, not base64.
        let short = wrap_aes_key(&key.to_public_key(), &[1u8; 16]);
        for bad in [
            short,
            STANDARD.encode([0u8; 256]),
            "AAAA".into(),
            "%%".into(),
        ] {
            assert_eq!(
                unwrap_aes_key(key, &bad).map(|k| *k),
                Err(CryptoError::AesKeyUnwrap)
            );
        }
    }

    #[test]
    fn ctr_round_trip_including_partial_blocks() {
        let aes = [3u8; 32];
        for len in [0usize, 1, 15, 16, 17, 100] {
            let plain: Vec<u8> = (0..len).map(|i| i as u8).collect();
            let entry = encrypt_entry(&aes, [9; 16], &plain);
            assert_eq!(decrypt_entry(&aes, &entry).unwrap(), plain);
        }
        assert_eq!(
            decrypt_entry(&aes, &STANDARD.encode([0u8; 15])),
            Err(CryptoError::BadCiphertext)
        );
        assert_eq!(decrypt_entry(&aes, "!!"), Err(CryptoError::BadCiphertext));
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Known-answer test against NIST SP 800-38A F.5.6 (CTR-AES256.Decrypt),
    /// two blocks, so a CFB decryptor (same first block) fails it.
    #[test]
    fn ctr_known_answer() {
        let key: [u8; 32] = hex("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4")
            .try_into()
            .unwrap();
        let mut entry = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        entry.extend(hex(
            "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c5",
        ));
        assert_eq!(
            decrypt_entry(&key, &STANDARD.encode(entry)).unwrap(),
            hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51")
        );
    }

    /// The counter carries across all 16 bytes and wraps to zero.
    #[test]
    fn ctr_counter_carries_and_wraps() {
        let key = [5u8; 32];
        let keystream = |iv: [u8; 16], n: usize| {
            let mut z = vec![0u8; n];
            apply_ctr(&key, iv, &mut z);
            z
        };
        let mut low = [0u8; 16];
        low[8..].fill(0xff);
        let mut high = [0u8; 16];
        high[7] = 1;
        assert_eq!(keystream(low, 32)[16..], keystream(high, 16)[..]);
        assert_eq!(keystream([0xff; 16], 32)[16..], keystream([0; 16], 16)[..]);
    }

    #[test]
    fn uuids_are_v4() {
        let u = new_secret_uuid().unwrap();
        assert_eq!(u.len(), 36);
        let parts: Vec<&str> = u.split('-').collect();
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(parts[2].starts_with('4'));
        assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'));
        assert_ne!(u, new_secret_uuid().unwrap());
    }
}
