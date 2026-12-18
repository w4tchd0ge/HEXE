//! The bridge handshake: a mutual HMAC-SHA256 challenge over a per-launch secret.
//!
//! HEXE writes the secret into `bridge.json` inside the browser profile (0600 in a 0700
//! directory) and keeps it in memory; it never crosses the wire. Each side proves it
//! knows the secret by a MAC over both nonces, under a label of its own, so neither
//! side's MAC can be replayed as the other's (`docs/design/hexglass.md` §5).
//!
//! ```text
//! client mac = HMAC(secret, "hexe-bridge-v1 client" 0x00 nonce client_nonce)
//! server mac = HMAC(secret, "hexe-bridge-v1 server" 0x00 client_nonce nonce)
//! ```

use std::fmt;

use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};

/// Length of the secret and of both nonces, in bytes.
pub const KEY_LEN: usize = 32;
/// Label of the client's (the extension's) MAC.
pub const CLIENT_LABEL: &str = "hexe-bridge-v1 client";
/// Label of the server's (HEXE's) MAC.
pub const SERVER_LABEL: &str = "hexe-bridge-v1 server";

/// The handshake could not run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    /// The system random source failed.
    #[error("the system random source failed")]
    Rng,
    /// A hex field was not exactly 32 bytes of lower- or upper-case hex.
    #[error("`{0}` is not 32 bytes of hex")]
    BadHex(&'static str),
}

/// The per-launch shared secret. Its `Debug` never prints the bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret([u8; KEY_LEN]);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl Secret {
    /// A fresh secret from the system random source.
    pub fn generate() -> Result<Self, AuthError> {
        random_bytes().map(Self)
    }

    /// A secret from known bytes (tests and adoption of a kept browser).
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// The secret as lower-case hex, for `bridge.json` only.
    pub fn to_hex(&self) -> String {
        hex_encode(&self.0)
    }

    /// Parse the hex form written by [`Secret::to_hex`].
    pub fn from_hex(s: &str) -> Result<Self, AuthError> {
        hex_decode_32(s, "secret").map(Self)
    }

    fn key(&self) -> hmac::Key {
        hmac::Key::new(hmac::HMAC_SHA256, &self.0)
    }
}

/// A 32-byte handshake nonce (either side's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nonce([u8; KEY_LEN]);

impl Nonce {
    /// A fresh nonce from the system random source.
    pub fn generate() -> Result<Self, AuthError> {
        random_bytes().map(Self)
    }

    /// A nonce from known bytes (tests).
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Lower-case hex, as sent on the wire.
    pub fn to_hex(&self) -> String {
        hex_encode(&self.0)
    }

    /// Parse a nonce received on the wire; `field` names it in the error.
    pub fn from_hex(s: &str, field: &'static str) -> Result<Self, AuthError> {
        hex_decode_32(s, field).map(Self)
    }
}

fn message(label: &str, first: &Nonce, second: &Nonce) -> Vec<u8> {
    let mut m = Vec::with_capacity(label.len() + 1 + 2 * KEY_LEN);
    m.extend_from_slice(label.as_bytes());
    m.push(0);
    m.extend_from_slice(&first.0);
    m.extend_from_slice(&second.0);
    m
}

/// The MAC the extension sends in `hello`, as hex.
pub fn client_mac(secret: &Secret, nonce: &Nonce, client_nonce: &Nonce) -> String {
    let tag = hmac::sign(&secret.key(), &message(CLIENT_LABEL, nonce, client_nonce));
    hex_encode(tag.as_ref())
}

/// The MAC HEXE sends in `welcome`, as hex.
pub fn server_mac(secret: &Secret, nonce: &Nonce, client_nonce: &Nonce) -> String {
    let tag = hmac::sign(&secret.key(), &message(SERVER_LABEL, client_nonce, nonce));
    hex_encode(tag.as_ref())
}

/// Check the extension's MAC in constant time. Malformed hex is simply wrong.
pub fn verify_client(secret: &Secret, nonce: &Nonce, client_nonce: &Nonce, mac_hex: &str) -> bool {
    let Ok(mac) = hex_decode_32(mac_hex, "mac") else {
        return false;
    };
    hmac::verify(
        &secret.key(),
        &message(CLIENT_LABEL, nonce, client_nonce),
        &mac,
    )
    .is_ok()
}

fn random_bytes() -> Result<[u8; KEY_LEN], AuthError> {
    let mut b = [0u8; KEY_LEN];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| AuthError::Rng)?;
    Ok(b)
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    s
}

fn hex_decode_32(s: &str, field: &'static str) -> Result<[u8; KEY_LEN], AuthError> {
    let bytes = s.as_bytes();
    if bytes.len() != KEY_LEN * 2 {
        return Err(AuthError::BadHex(field));
    }
    let mut out = [0u8; KEY_LEN];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (i, [h, l]) in pairs.iter().enumerate() {
        let hi = hex_val(*h).ok_or(AuthError::BadHex(field))?;
        let lo = hex_val(*l).ok_or(AuthError::BadHex(field))?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The vectors the extension's `node --test` suite reads too.
    const VECTORS: &str = include_str!("testdata/handshake.json");

    fn vectors() -> Value {
        serde_json::from_str(VECTORS).unwrap()
    }

    fn field(v: &Value, k: &str) -> String {
        v[k].as_str().unwrap().to_owned()
    }

    #[test]
    fn shared_vectors_match() {
        let v = vectors();
        assert_eq!(field(&v, "client_label"), CLIENT_LABEL);
        assert_eq!(field(&v, "server_label"), SERVER_LABEL);
        let secret = Secret::from_hex(&field(&v, "secret")).unwrap();
        let nonce = Nonce::from_hex(&field(&v, "nonce"), "nonce").unwrap();
        let cn = Nonce::from_hex(&field(&v, "client_nonce"), "client_nonce").unwrap();
        assert_eq!(client_mac(&secret, &nonce, &cn), field(&v, "client_mac"));
        assert_eq!(server_mac(&secret, &nonce, &cn), field(&v, "server_mac"));
        assert!(verify_client(
            &secret,
            &nonce,
            &cn,
            &field(&v, "client_mac")
        ));
    }

    #[test]
    fn server_mac_is_not_a_client_mac() {
        let v = vectors();
        let secret = Secret::from_hex(&field(&v, "secret")).unwrap();
        let nonce = Nonce::from_hex(&field(&v, "nonce"), "nonce").unwrap();
        let cn = Nonce::from_hex(&field(&v, "client_nonce"), "client_nonce").unwrap();
        // Reflecting HEXE's own MAC back, even with the nonces swapped, fails.
        let server = server_mac(&secret, &nonce, &cn);
        assert!(!verify_client(&secret, &nonce, &cn, &server));
        assert!(!verify_client(&secret, &cn, &nonce, &server));
    }

    #[test]
    fn wrong_secret_nonce_or_garbage_fails() {
        let secret = Secret::from_bytes([1; KEY_LEN]);
        let nonce = Nonce::from_bytes([2; KEY_LEN]);
        let cn = Nonce::from_bytes([3; KEY_LEN]);
        let good = client_mac(&secret, &nonce, &cn);
        assert!(verify_client(&secret, &nonce, &cn, &good));
        assert!(verify_client(&secret, &nonce, &cn, &good.to_uppercase()));
        assert!(!verify_client(
            &Secret::from_bytes([9; KEY_LEN]),
            &nonce,
            &cn,
            &good
        ));
        assert!(!verify_client(
            &secret,
            &Nonce::from_bytes([4; KEY_LEN]),
            &cn,
            &good
        ));
        for bad in ["", "zz", &good[..62], &format!("{good}00"), &"g".repeat(64)] {
            assert!(!verify_client(&secret, &nonce, &cn, bad), "{bad:?}");
        }
    }

    #[test]
    fn hex_round_trip_and_debug_redacts() {
        let s = Secret::generate().unwrap();
        assert_eq!(Secret::from_hex(&s.to_hex()).unwrap(), s);
        assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
        assert_ne!(Nonce::generate().unwrap(), Nonce::generate().unwrap());
        assert_eq!(
            Nonce::from_hex("ab", "nonce"),
            Err(AuthError::BadHex("nonce"))
        );
    }
}
