//! UUIDv7 identifiers of findings and evidence items.
//!
//! Version 7 (RFC 9562 §5.7): 48 bits of Unix milliseconds, then random
//! bits from the system CSPRNG, so ids sort by creation time and stay
//! unique across machines (Coven sync). Written lowercase and hyphenated.

use std::fmt;
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Why an id could not be made or read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// The system has no randomness.
    #[error("no system randomness for a new id")]
    NoRandomness,
    /// Not a hyphenated UUID.
    #[error("malformed id")]
    Malformed,
}

/// Sixteen bytes of a UUIDv7.
fn new_v7(now: SystemTime) -> Result<[u8; 16], IdError> {
    use ring::rand::SecureRandom as _;
    let mut b = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| IdError::NoRandomness)?;
    let ms = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
        .min((1u128 << 48) - 1);
    let ms = ms.to_be_bytes();
    // The low six bytes of the big-endian u128 are the 48-bit timestamp.
    b[..6].copy_from_slice(&ms[10..16]);
    b[6] = (b[6] & 0x0f) | 0x70;
    b[8] = (b[8] & 0x3f) | 0x80;
    Ok(b)
}

fn format_uuid(b: &[u8; 16], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for (i, byte) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            f.write_str("-")?;
        }
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

fn parse_uuid(s: &str) -> Result<[u8; 16], IdError> {
    let raw = s.as_bytes();
    if raw.len() != 36 {
        return Err(IdError::Malformed);
    }
    let mut out = [0u8; 16];
    let mut nibbles = 0usize;
    for (i, &c) in raw.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return Err(IdError::Malformed);
            }
            continue;
        }
        let v = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => return Err(IdError::Malformed),
        };
        let slot = out.get_mut(nibbles / 2).ok_or(IdError::Malformed)?;
        *slot = (*slot << 4) | v;
        nibbles += 1;
    }
    Ok(out)
}

macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; 16]);

        impl $name {
            /// A fresh UUIDv7 for the current time.
            pub fn generate() -> Result<Self, IdError> {
                new_v7(SystemTime::now()).map(Self)
            }

            /// A fresh UUIDv7 for time `at` (tests, imports).
            pub fn generate_at(at: SystemTime) -> Result<Self, IdError> {
                new_v7(at).map(Self)
            }

            /// The sixteen bytes.
            pub fn as_bytes(&self) -> &[u8; 16] {
                &self.0
            }

            /// From sixteen bytes (any UUID version is accepted).
            pub fn from_bytes(b: [u8; 16]) -> Self {
                Self(b)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                format_uuid(&self.0, f)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({self})", stringify!($name))
            }
        }

        impl FromStr for $name {
            type Err = IdError;
            fn from_str(s: &str) -> Result<Self, IdError> {
                parse_uuid(s).map(Self)
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = std::borrow::Cow::<'de, str>::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

uuid_id!(
    /// Stable identity of a finding (UUIDv7).
    FindingId
);
uuid_id!(
    /// Stable identity of an evidence item (UUIDv7).
    EvidenceId
);

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn v7_layout_and_order() {
        let t = UNIX_EPOCH + Duration::from_millis(0x0123_4567_89ab);
        let a = FindingId::generate_at(t).unwrap();
        let s = a.to_string();
        assert_eq!(s.len(), 36);
        assert!(s.starts_with("01234567-89ab-7"), "{s}");
        assert!(matches!(s.as_bytes()[19], b'8' | b'9' | b'a' | b'b'), "{s}");
        let later = FindingId::generate_at(t + Duration::from_millis(1)).unwrap();
        assert!(later > a);
        assert_ne!(FindingId::generate_at(t).unwrap(), a);
    }

    #[test]
    fn round_trips_text_and_serde() {
        let id = EvidenceId::generate().unwrap();
        assert_eq!(id.to_string().parse::<EvidenceId>().unwrap(), id);
        assert_eq!(
            id.to_string().to_uppercase().parse::<EvidenceId>().unwrap(),
            id
        );
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(serde_json::from_str::<EvidenceId>(&json).unwrap(), id);
    }

    #[test]
    fn rejects_malformed() {
        for bad in [
            "",
            "0123",
            "01234567-89ab-7cde-8f01-23456789abc",
            "01234567-89ab-7cde-8f01-23456789abcg",
            "0123456789ab-7cde-8f01-23456789abcd-",
            "01234567x89ab-7cde-8f01-23456789abc",
            "é1234567-89ab-7cde-8f01-23456789ab",
        ] {
            assert_eq!(bad.parse::<FindingId>(), Err(IdError::Malformed), "{bad:?}");
        }
    }
}
