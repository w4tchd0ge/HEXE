//! `private-jwk-in-response` (SR8 record
//! `docs/design/scanner/checks/private-jwk-in-response.md`; high ·
//! certain, medium · firm for a symmetric key; key host + the key's hash): a JSON response with a JSON Web Key that
//! holds private or symmetric key material. A published key set has public
//! members only. `secret-in-response` knows PEM keys; this is the same leak
//! in JWK form. Keys under an `example` member (API descriptions) are
//! quiet, and so is a Clear Key licence, whose purpose is to hand the player
//! a content key. The key material is never recorded.
//!
//! The document is read as a stream that keeps only the members a key needs,
//! so a body of a million tiny values costs no tree.

use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use sha2::{Digest as _, Sha256};

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The most keys kept per response.
const MAX_KEYS: usize = 8;
/// The longest secret member kept (an RSA-16384 exponent has 2,731).
const MAX_SECRET: usize = 8 * 1024;

/// The check.
pub(super) fn check() -> Native {
    Native::new("private-jwk-in-response", "Secret JWK in a response", judge)
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response.filter(|r| util::is_json(r)) else {
        return Vec::new();
    };
    let (body, base) = util::body(resp);
    // Only a body that names a key type is worth reading.
    if memchr::memmem::find(body, b"\"kty\"").is_none() {
        return Vec::new();
    }
    let mut keys = Vec::new();
    // The parser bounds its own depth, so this recursion is bounded too.
    let mut json = serde_json::Deserializer::from_slice(body);
    if Scan(&mut keys).deserialize(&mut json).is_err() || json.end().is_err() {
        return Vec::new();
    }
    keys.iter()
        .map(|key| {
            let digest = Sha256::digest(key.secret.as_bytes());
            let id: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
            let hit = if key.kty == "oct" {
                PassiveHit::new("Symmetric key (JWK) in a response", Severity::Medium, 0.6).detail(
                    "A JSON response contains a symmetric JSON Web Key. Everyone who receives it can do whatever the key protects: sign, check or decrypt. Find out what it is for; if clients are not meant to have it, replace it and keep the new one on the server. The key is not recorded.",
                )
            } else {
                PassiveHit::new(
                    format!("Private {} key (JWK) in a response", key.kty),
                    Severity::High,
                    0.95,
                )
                .detail(format!(
                    "A JSON response contains a JSON Web Key of type {} with its private part. Whoever holds it can sign or decrypt as its owner: replace the key and publish the public members only. The key is not recorded.",
                    key.kty
                ))
            }
            .item(format!("sha256:{id}"));
            match memchr::memmem::find(body, key.secret.as_bytes()) {
                Some(at) => hit.span(
                    FindingSide::Response,
                    Span::new(base + at, base + at + key.secret.len()),
                ),
                None => hit,
            }
        })
        .collect()
}

/// A key with its secret member.
struct Key {
    kty: &'static str,
    secret: String,
}

/// Reads one JSON value, collects the secret keys in it, and returns the
/// value itself when it is a string of a length worth keeping.
struct Scan<'a>(&'a mut Vec<Key>);

impl<'de> DeserializeSeed<'de> for Scan<'_> {
    type Value = Option<String>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Scan<'_> {
    type Value = Option<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_str<E>(self, s: &str) -> Result<Self::Value, E> {
        Ok((s.len() <= MAX_SECRET).then(|| s.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element_seed(Scan(self.0))?.is_some() {}
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let before = self.0.len();
        let mut members = Members::default();
        while let Some(name) = map.next_key::<String>()? {
            if matches!(name.as_str(), "example" | "examples") {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            let text = map.next_value_seed(Scan(self.0))?;
            match name.as_str() {
                "kty" => members.kty = text,
                "n" => members.n = text.is_some(),
                "crv" => members.crv = text.is_some(),
                "d" => members.d = text,
                "k" => members.k = text,
                "type" => members.r#type = text,
                "keys" => members.keys = true,
                _ => {}
            }
        }
        if members.is_licence() {
            // The keys of a licence are its content, not a leak.
            let mut at = 0;
            self.0.retain(|k| {
                at += 1;
                at <= before || k.kty != "oct"
            });
        }
        if self.0.len() < MAX_KEYS {
            self.0.extend(members.secret_key());
        }
        Ok(None)
    }
}

/// The members of an object that tell whether it is a key or a licence.
#[derive(Default)]
struct Members {
    kty: Option<String>,
    n: bool,
    crv: bool,
    d: Option<String>,
    k: Option<String>,
    r#type: Option<String>,
    keys: bool,
}

impl Members {
    /// A Clear Key licence of the Encrypted Media Extensions: a key set with
    /// a session type.
    fn is_licence(&self) -> bool {
        self.keys
            && matches!(
                self.r#type.as_deref(),
                Some("temporary" | "persistent-license")
            )
    }

    /// The private or symmetric key this object is (RFC 7518 §6: `d` for EC
    /// and RSA, `k` for oct; RFC 8037: `d` for OKP).
    fn secret_key(self) -> Option<Key> {
        let (kty, secret) = match self.kty.as_deref()? {
            "RSA" if self.n => ("RSA", self.d?),
            "EC" if self.crv => ("EC", self.d?),
            "OKP" if self.crv => ("OKP", self.d?),
            "oct" => ("oct", self.k?),
            _ => return None,
        };
        // Masked (`***`), elided (`...`) or placeholder text is no key.
        let material = secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            && util::high_entropy(secret.as_bytes());
        material.then_some(Key { kty, secret })
    }
}
