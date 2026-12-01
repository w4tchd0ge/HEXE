//! The client secret key: 32 CSPRNG bytes that both scope which payloads a
//! client owns (via the derived [`CorrelationId`]) and authenticate polls.
//!
//! The key is a credential. `Debug` redacts it, there is deliberately no
//! `Display`, and comparison is constant-time. Serialise it only into
//! owner-only storage (K4 persists it alongside the project).

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use ring::digest;
use ring::rand::{SecureRandom, SystemRandom};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::payload::{encode_base32hex, CORRELATION_LEN};
use super::OastError;

/// Length of a secret key in bytes.
pub const SECRET_KEY_LEN: usize = 32;

/// Domain-separation prefix for the correlation-id hash. The id is derived
/// from the stored secret on every start, so changing this tag would orphan
/// every payload already handed out.
const CORRELATION_TAG: &[u8] = b"hexe-oast-correlation-v1\0";

/// A 32-byte client secret.
#[derive(Clone)]
pub struct SecretKey([u8; SECRET_KEY_LEN]);

impl SecretKey {
    /// Generates a fresh key from the system CSPRNG.
    pub fn generate() -> Result<Self, OastError> {
        Self::generate_with(&SystemRandom::new())
    }

    /// Generates a fresh key from `rng`.
    pub fn generate_with(rng: &dyn SecureRandom) -> Result<Self, OastError> {
        let mut bytes = [0u8; SECRET_KEY_LEN];
        rng.fill(&mut bytes).map_err(|_| OastError::Rng)?;
        Ok(Self(bytes))
    }

    /// Builds a key from raw bytes (exactly 32).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, OastError> {
        let arr: [u8; SECRET_KEY_LEN] = bytes.try_into().map_err(|_| {
            OastError::InvalidSecretKey(format!("expected 32 bytes, got {}", bytes.len()))
        })?;
        Ok(Self(arr))
    }

    /// Decodes a standard (padded) base64 key; surrounding whitespace is ignored.
    pub fn from_base64(encoded: &str) -> Result<Self, OastError> {
        let bytes = STANDARD
            .decode(encoded.trim().as_bytes())
            // No decoder detail: it can quote a symbol of the (near-)key.
            .map_err(|_| OastError::InvalidSecretKey("not valid base64".into()))?;
        Self::from_bytes(&bytes)
    }

    /// The key as standard padded base64 (the persisted / wire form).
    pub fn to_base64(&self) -> String {
        STANDARD.encode(self.0)
    }

    /// The raw key bytes.
    pub fn as_bytes(&self) -> &[u8; SECRET_KEY_LEN] {
        &self.0
    }

    /// Constant-time equality (no early exit on the first differing byte).
    pub fn ct_eq(&self, other: &Self) -> bool {
        let diff = self
            .0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        std::hint::black_box(diff) == 0
    }

    /// The public correlation id derived from this key: a one-way hash, so
    /// payloads reveal which client they belong to without revealing the key.
    ///
    /// The id is the first 96 bits of the hash in `rs/xid` text form
    /// (base32hex, 20 chars, last char `0` or `g`): interactsh servers with
    /// the default `-cidl 20` only accept correlation ids that parse as an
    /// xid (`xid.FromString`), and other servers only need `[a-z0-9]{20}`.
    pub fn correlation_id(&self) -> CorrelationId {
        let mut ctx = digest::Context::new(&digest::SHA256);
        ctx.update(CORRELATION_TAG);
        ctx.update(&self.0);
        let hash = digest::Context::finish(ctx);
        let mut out = encode_base32hex(hash.as_ref().get(..12).unwrap_or_default());
        out.truncate(CORRELATION_LEN);
        CorrelationId(out)
    }
}

impl PartialEq for SecretKey {
    fn eq(&self, other: &Self) -> bool {
        self.ct_eq(other)
    }
}

impl Eq for SecretKey {}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey(<redacted>)")
    }
}

impl Serialize for SecretKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_base64())
    }
}

impl<'de> Deserialize<'de> for SecretKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::from_base64(&s).map_err(D::Error::custom)
    }
}

/// The per-key public prefix of every payload id (20 base32hex chars, 96
/// bits, a valid `rs/xid` string; see [`SecretKey::correlation_id`]).
///
/// Servers group interactions by this prefix; a poll authenticated with the
/// key returns exactly the interactions whose payload starts with it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CorrelationId(String);

impl CorrelationId {
    /// The id as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CorrelationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn generated_keys_are_unique() {
        let keys: HashSet<[u8; 32]> = (0..1000)
            .map(|_| *SecretKey::generate().unwrap().as_bytes())
            .collect();
        assert_eq!(keys.len(), 1000);
    }

    #[test]
    fn base64_round_trip() {
        let key = SecretKey::generate().unwrap();
        let enc = key.to_base64();
        assert_eq!(enc.len(), 44);
        let back = SecretKey::from_base64(&format!("  {enc}\n")).unwrap();
        assert_eq!(back, key);
        assert_eq!(back.as_bytes(), key.as_bytes());
    }

    #[test]
    fn rejects_bad_keys() {
        assert!(matches!(
            SecretKey::from_base64("not base64!!"),
            Err(OastError::InvalidSecretKey(_))
        ));
        assert!(matches!(
            SecretKey::from_base64(&STANDARD.encode([1u8; 31])),
            Err(OastError::InvalidSecretKey(_))
        ));
        assert!(matches!(
            SecretKey::from_base64(&STANDARD.encode([1u8; 33])),
            Err(OastError::InvalidSecretKey(_))
        ));
        assert!(SecretKey::from_base64("").is_err());
    }

    #[test]
    fn debug_redacts() {
        let key = SecretKey::from_bytes(&[0xab; 32]).unwrap();
        let dbg = format!("{key:?}");
        assert_eq!(dbg, "SecretKey(<redacted>)");
        assert!(!dbg.contains(&key.to_base64()));
        assert!(!dbg.to_lowercase().contains("abab"));
    }

    /// Errors for a mistyped key and the `Debug` of every client type must
    /// not echo key material.
    #[tokio::test]
    async fn key_never_leaks_via_errors_or_client_debug() {
        use crate::oast::{ClientState, DisabledBackend, MemoryBackend, OastBackend};
        let key = SecretKey::from_bytes(&[0x5a; 32]).unwrap();
        let enc = key.to_base64();
        // Last symbol changed so the trailing bits are non-zero ("invalid
        // last symbol" errors quote the symbol), and a stray char mid-key.
        let typo_last = format!("{}b=", &enc[..42]);
        let typo_mid = format!("{}!{}", &enc[..20], &enc[21..]);
        for bad in [typo_last, typo_mid] {
            let msg = SecretKey::from_base64(&bad).unwrap_err().to_string();
            assert!(!msg.contains(&enc[..8]) && !msg.contains("98"), "{msg}");
        }
        let mem = MemoryBackend::default()
            .restore_client(ClientState::new(key.clone()))
            .await
            .unwrap();
        let dis = DisabledBackend
            .restore_client(ClientState::new(key.clone()))
            .await
            .unwrap();
        for dbg in [format!("{mem:?}"), format!("{mem:#?}"), format!("{dis:?}")] {
            assert!(!dbg.contains(&enc), "{dbg}");
            assert!(!dbg.contains("90, 90"), "{dbg}");
            assert!(dbg.contains("<redacted>"), "{dbg}");
        }
    }

    #[test]
    fn constant_time_eq() {
        let a = SecretKey::from_bytes(&[7; 32]).unwrap();
        let mut other = [7u8; 32];
        other[31] = 8;
        let b = SecretKey::from_bytes(&other).unwrap();
        assert!(a.ct_eq(&a.clone()));
        assert!(!a.ct_eq(&b));
        assert_ne!(a, b);
    }

    #[test]
    fn serde_as_base64() {
        let key = SecretKey::generate().unwrap();
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(json, format!("\"{}\"", key.to_base64()));
        let back: SecretKey = serde_json::from_str(&json).unwrap();
        assert_eq!(back, key);
        assert!(serde_json::from_str::<SecretKey>("\"AAAA\"").is_err());
    }

    #[test]
    fn correlation_is_stable_and_dns_safe() {
        let key = SecretKey::from_bytes(&[1; 32]).unwrap();
        let c1 = key.correlation_id();
        let c2 = key.clone().correlation_id();
        assert_eq!(c1, c2);
        assert_eq!(c1.as_str().len(), CORRELATION_LEN);
        assert!(c1
            .as_str()
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        let other = SecretKey::from_bytes(&[2; 32]).unwrap().correlation_id();
        assert_ne!(c1, other);
    }

    /// What `rs/xid`'s `FromString` (v1.5) accepts: 20 chars of `0-9a-v`
    /// whose last char has its low 4 bits clear (it carries 1 bit).
    pub(crate) fn is_xid(s: &str) -> bool {
        const ENC: &[u8] = b"0123456789abcdefghijklmnopqrstuv";
        let b = s.as_bytes();
        b.len() == 20 && b.iter().all(|c| ENC.contains(c)) && matches!(b.last(), Some(b'0' | b'g'))
    }

    /// Regression (K2 review): interactsh servers validate the 20-char
    /// correlation part of a hit with `xid.FromString`; base32 (`a-z2-7`)
    /// ids failed that ~99.6% of the time, so hits were never recorded.
    #[test]
    fn correlation_is_a_valid_xid() {
        assert!(is_xid("9m4e2mr0ui3e8a215n4g"));
        assert!(!is_xid("9m4e2mr0ui3e8a215n4h"));
        assert!(!is_xid("wm4e2mr0ui3e8a215n4g"));
        for _ in 0..2000 {
            let c = SecretKey::generate().unwrap().correlation_id();
            assert!(is_xid(c.as_str()), "{c}");
        }
        // Both values of the final bit occur.
        let last: std::collections::HashSet<u8> = (0..200u8)
            .map(|i| {
                let c = SecretKey::from_bytes(&[i; 32]).unwrap().correlation_id();
                c.as_str().as_bytes()[19]
            })
            .collect();
        assert_eq!(last.len(), 2);
    }
}
