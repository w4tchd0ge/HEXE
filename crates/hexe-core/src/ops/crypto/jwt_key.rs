//! What `jwt-verify` and `jwt-sign` share: the algorithms, reading a key in
//! the formats people have them in (a secret, PEM, DER, a JWK), and the
//! signature primitives, all of them `ring`'s.
//!
//! A key is read once, when the operation is built. No message, and no
//! `Debug` output, carries key material: a refusal names the format and the
//! field, never a value.

use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{self, Ed25519KeyPair, RsaKeyPair, RsaPublicKeyComponents};
use ring::{hmac, rsa};
use serde_json::Value;
use x509_parser::prelude::FromDer;
use x509_parser::public_key::RSAPublicKey;
use x509_parser::x509::SubjectPublicKeyInfo;

use crate::ops::Choice;

/// Cap on a key argument: a 16,384-bit RSA private key in PEM fits.
pub(super) const MAX_KEY: usize = 32 * 1024;

const OID_RSA: &str = "1.2.840.113549.1.1.1";
const OID_EC: &str = "1.2.840.10045.2.1";
const OID_ED25519: &str = "1.3.101.112";

/// A JWS signature algorithm (RFC 7518 §3.1, RFC 8037).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Alg {
    Hs256,
    Hs384,
    Hs512,
    Rs256,
    Rs384,
    Rs512,
    Ps256,
    Ps384,
    Ps512,
    Es256,
    Es384,
    EdDsa,
    /// Unsigned. `jwt-sign` writes it; `jwt-verify` never accepts it.
    None,
}

/// The family an algorithm's key belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Hmac,
    Rsa,
    Ec,
    Ed,
    None,
}

/// The algorithms `jwt-verify` offers.
pub(super) const VERIFY_ALGS: &[Choice] = &[
    Choice {
        value: "hs256",
        label: "HS256",
    },
    Choice {
        value: "hs384",
        label: "HS384",
    },
    Choice {
        value: "hs512",
        label: "HS512",
    },
    Choice {
        value: "rs256",
        label: "RS256",
    },
    Choice {
        value: "rs384",
        label: "RS384",
    },
    Choice {
        value: "rs512",
        label: "RS512",
    },
    Choice {
        value: "ps256",
        label: "PS256",
    },
    Choice {
        value: "ps384",
        label: "PS384",
    },
    Choice {
        value: "ps512",
        label: "PS512",
    },
    Choice {
        value: "es256",
        label: "ES256",
    },
    Choice {
        value: "es384",
        label: "ES384",
    },
    Choice {
        value: "eddsa",
        label: "EdDSA",
    },
];

/// The algorithms `jwt-sign` offers: the ones whose signature is a function
/// of the key and the message alone.
pub(super) const SIGN_ALGS: &[Choice] = &[
    Choice {
        value: "hs256",
        label: "HS256",
    },
    Choice {
        value: "hs384",
        label: "HS384",
    },
    Choice {
        value: "hs512",
        label: "HS512",
    },
    Choice {
        value: "rs256",
        label: "RS256",
    },
    Choice {
        value: "rs384",
        label: "RS384",
    },
    Choice {
        value: "rs512",
        label: "RS512",
    },
    Choice {
        value: "eddsa",
        label: "EdDSA",
    },
    Choice {
        value: "none",
        label: "none (unsigned)",
    },
];

impl Alg {
    /// The algorithm of a choice value of [`VERIFY_ALGS`] / [`SIGN_ALGS`].
    pub(super) fn from_choice(value: &str) -> Alg {
        match value {
            "hs384" => Alg::Hs384,
            "hs512" => Alg::Hs512,
            "rs256" => Alg::Rs256,
            "rs384" => Alg::Rs384,
            "rs512" => Alg::Rs512,
            "ps256" => Alg::Ps256,
            "ps384" => Alg::Ps384,
            "ps512" => Alg::Ps512,
            "es256" => Alg::Es256,
            "es384" => Alg::Es384,
            "eddsa" => Alg::EdDsa,
            "none" => Alg::None,
            _ => Alg::Hs256,
        }
    }

    /// The `alg` header value.
    pub(super) fn name(self) -> &'static str {
        match self {
            Alg::Hs256 => "HS256",
            Alg::Hs384 => "HS384",
            Alg::Hs512 => "HS512",
            Alg::Rs256 => "RS256",
            Alg::Rs384 => "RS384",
            Alg::Rs512 => "RS512",
            Alg::Ps256 => "PS256",
            Alg::Ps384 => "PS384",
            Alg::Ps512 => "PS512",
            Alg::Es256 => "ES256",
            Alg::Es384 => "ES384",
            Alg::EdDsa => "EdDSA",
            Alg::None => "none",
        }
    }

    fn family(self) -> Family {
        match self {
            Alg::Hs256 | Alg::Hs384 | Alg::Hs512 => Family::Hmac,
            Alg::Rs256 | Alg::Rs384 | Alg::Rs512 | Alg::Ps256 | Alg::Ps384 | Alg::Ps512 => {
                Family::Rsa
            }
            Alg::Es256 | Alg::Es384 => Family::Ec,
            Alg::EdDsa => Family::Ed,
            Alg::None => Family::None,
        }
    }

    fn hmac(self) -> hmac::Algorithm {
        match self {
            Alg::Hs384 => hmac::HMAC_SHA384,
            Alg::Hs512 => hmac::HMAC_SHA512,
            _ => hmac::HMAC_SHA256,
        }
    }

    /// Bytes of an uncompressed point on the algorithm's curve.
    fn point_len(self) -> usize {
        if self == Alg::Es384 {
            97
        } else {
            65
        }
    }

    /// Work units of one signature check or signature beyond hashing the
    /// message (a rough figure: an RSA private-key operation is the dear one).
    pub(super) fn work(self, signing: bool) -> u64 {
        match (self.family(), signing) {
            (Family::Rsa, true) => 8192,
            (Family::Rsa, false) | (Family::Ed, _) => 256,
            (Family::Ec, _) => 1024,
            (Family::Hmac | Family::None, _) => 4,
        }
    }
}

/// Base64url without padding (RFC 7515 §2).
pub(super) fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A key `jwt-verify` checks signatures with.
pub(super) enum VerifyKey {
    /// An HMAC secret.
    Hmac(hmac::Key),
    /// An RSA public key as big-endian numbers without leading zeros.
    Rsa { n: Vec<u8>, e: Vec<u8> },
    /// An EC public key as an uncompressed point.
    Ec(Vec<u8>),
    /// An Ed25519 public key.
    Ed(Vec<u8>),
}

impl fmt::Debug for VerifyKey {
    /// The kind only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            VerifyKey::Hmac(_) => "VerifyKey::Hmac",
            VerifyKey::Rsa { .. } => "VerifyKey::Rsa",
            VerifyKey::Ec(_) => "VerifyKey::Ec",
            VerifyKey::Ed(_) => "VerifyKey::Ed",
        })
    }
}

/// A key `jwt-sign` signs with.
pub(super) enum SignKey {
    /// No signature (`alg: none`).
    None,
    /// An HMAC secret.
    Hmac(hmac::Key),
    /// An RSA private key.
    Rsa(Box<RsaKeyPair>),
    /// An Ed25519 private key.
    Ed(Box<Ed25519KeyPair>),
}

impl fmt::Debug for SignKey {
    /// The kind only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SignKey::None => "SignKey::None",
            SignKey::Hmac(_) => "SignKey::Hmac",
            SignKey::Rsa(_) => "SignKey::Rsa",
            SignKey::Ed(_) => "SignKey::Ed",
        })
    }
}

/// How a key was written.
enum Written<'a> {
    /// A JSON Web Key (RFC 7517).
    Jwk(serde_json::Map<String, Value>),
    /// PEM: the label and the DER inside.
    Pem(String, Vec<u8>),
    /// Anything else: DER, or a raw key.
    Der(&'a [u8]),
}

/// Tells JWK, PEM and DER apart. The reason of a refusal names the format.
fn written(key: &[u8]) -> Result<Written<'_>, String> {
    let trimmed = key.trim_ascii();
    if trimmed.is_empty() {
        return Err("a key is needed: PEM, DER or a JWK".to_owned());
    }
    if trimmed.starts_with(b"{") {
        return match serde_json::from_slice::<Value>(trimmed) {
            Ok(Value::Object(map)) => Ok(Written::Jwk(map)),
            _ => Err("it starts like a JWK but is not a JSON object".to_owned()),
        };
    }
    if trimmed.starts_with(b"-----BEGIN") {
        return match pem::parse(trimmed) {
            Ok(block) => Ok(Written::Pem(block.tag().to_owned(), block.into_contents())),
            Err(_) => Err("the PEM block is malformed".to_owned()),
        };
    }
    Ok(Written::Der(key))
}

/// A base64url member of a JWK as bytes, leading zeros removed.
fn jwk_number(jwk: &serde_json::Map<String, Value>, member: &str) -> Result<Vec<u8>, String> {
    let text = jwk
        .get(member)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the JWK has no \"{member}\""))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .map_err(|_| format!("the JWK's \"{member}\" is not base64url"))?;
    Ok(strip_zeros(&bytes).to_vec())
}

/// A base64url member of a JWK as bytes of exactly `len` bytes.
fn jwk_bytes(
    jwk: &serde_json::Map<String, Value>,
    member: &str,
    len: usize,
) -> Result<Vec<u8>, String> {
    let text = jwk
        .get(member)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the JWK has no \"{member}\""))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .map_err(|_| format!("the JWK's \"{member}\" is not base64url"))?;
    if bytes.len() != len {
        return Err(format!("the JWK's \"{member}\" is not {len} bytes"));
    }
    Ok(bytes)
}

/// Checks a JWK's `kty` (and `crv`).
fn jwk_kind(
    jwk: &serde_json::Map<String, Value>,
    kty: &str,
    crv: Option<&str>,
) -> Result<(), String> {
    let member = |name: &str| jwk.get(name).and_then(Value::as_str);
    if member("kty") != Some(kty) {
        return Err(format!("the JWK's \"kty\" is not \"{kty}\""));
    }
    match crv {
        Some(crv) if member("crv") != Some(crv) => {
            Err(format!("the JWK's \"crv\" is not \"{crv}\""))
        }
        _ => Ok(()),
    }
}

fn strip_zeros(bytes: &[u8]) -> &[u8] {
    let zeros = bytes.iter().take_while(|b| **b == 0).count();
    bytes.get(zeros..).unwrap_or_default()
}

/// The smallest RSA modulus, in bits, `ring` verifies `alg` with: RS256 and
/// RS512 have 1024-bit legacy parameters (tokens in the wild still carry such
/// keys), RS384 and every PS variant start at 2048
/// (`RSA_PKCS1_2048_8192_SHA384`, `RSA_PSS_2048_8192_*`). `ring` compares
/// the modulus length rounded up to whole bytes.
fn rsa_min_bits(alg: Alg) -> usize {
    match alg {
        Alg::Rs256 | Alg::Rs512 => 1024,
        _ => 2048,
    }
}

/// An RSA public key from its numbers, after a check of their sizes against
/// what `ring` takes for `alg` (it checks the rest when it verifies): a key
/// it would refuse is refused here, at build, not reported later as a
/// signature that does not verify.
fn rsa_public(alg: Alg, n: &[u8], e: &[u8]) -> Result<VerifyKey, String> {
    let (n, e) = (strip_zeros(n), strip_zeros(e));
    let min = rsa_min_bits(alg);
    if n.len() * 8 < min {
        return Err(format!(
            "{} takes an RSA key of at least {min} bits; this one has {}",
            alg.name(),
            n.len() * 8
        ));
    }
    if n.len() > 1024 || e.is_empty() || e.len() > 8 {
        return Err(format!(
            "the RSA public key is not between {min} and 8192 bits"
        ));
    }
    Ok(VerifyKey::Rsa {
        n: n.to_vec(),
        e: e.to_vec(),
    })
}

/// An EC public key for `alg` from an uncompressed point.
fn ec_public(alg: Alg, point: &[u8]) -> Result<VerifyKey, String> {
    if point.len() != alg.point_len() || point.first() != Some(&4) {
        let curve = if alg == Alg::Es384 { "P-384" } else { "P-256" };
        return Err(format!(
            "{} takes an uncompressed point on {curve}; this key is not one",
            alg.name()
        ));
    }
    Ok(VerifyKey::Ec(point.to_vec()))
}

fn ed_public(key: &[u8]) -> Result<VerifyKey, String> {
    if key.len() != 32 {
        return Err("an Ed25519 public key is 32 bytes".to_owned());
    }
    Ok(VerifyKey::Ed(key.to_vec()))
}

/// A public key for `alg` from a SubjectPublicKeyInfo.
fn from_spki(alg: Alg, spki: &SubjectPublicKeyInfo<'_>) -> Result<VerifyKey, String> {
    let oid = spki.algorithm.algorithm.to_id_string();
    let data: &[u8] = &spki.subject_public_key.data;
    match (alg.family(), oid.as_str()) {
        (Family::Rsa, OID_RSA) => {
            let (_, key) = RSAPublicKey::from_der(data)
                .map_err(|_| "the RSA public key is malformed".to_owned())?;
            rsa_public(alg, key.modulus, key.exponent)
        }
        (Family::Ec, OID_EC) => ec_public(alg, data),
        (Family::Ed, OID_ED25519) => ed_public(data),
        _ => Err(format!("this is not a key for {}", alg.name())),
    }
}

/// Reads the key `jwt-verify` checks `alg` signatures with: the secret for
/// HMAC; otherwise a public key as PEM (`PUBLIC KEY`, `RSA PUBLIC KEY`,
/// `CERTIFICATE`), DER (the same three, or a raw point / Ed25519 key) or a
/// JWK. The error is the reason, without the argument's name.
pub(super) fn verify_key(alg: Alg, key: &[u8]) -> Result<VerifyKey, String> {
    if alg.family() == Family::Hmac {
        return Ok(VerifyKey::Hmac(hmac::Key::new(alg.hmac(), key)));
    }
    let spki = |der: &[u8]| -> Option<Result<VerifyKey, String>> {
        match SubjectPublicKeyInfo::from_der(der) {
            Ok(([], spki)) => Some(from_spki(alg, &spki)),
            _ => None,
        }
    };
    let pkcs1 = |der: &[u8]| -> Option<Result<VerifyKey, String>> {
        match RSAPublicKey::from_der(der) {
            Ok(([], key)) => Some(rsa_public(alg, key.modulus, key.exponent)),
            _ => None,
        }
    };
    let certificate = |der: &[u8]| -> Option<Result<VerifyKey, String>> {
        x509_parser::parse_x509_certificate(der)
            .ok()
            .map(|(_, cert)| from_spki(alg, cert.public_key()))
    };
    match written(key)? {
        // Only the public members of a JWK are read, so a private JWK
        // verifies too.
        Written::Jwk(jwk) => match alg.family() {
            Family::Rsa => {
                jwk_kind(&jwk, "RSA", None)?;
                rsa_public(alg, &jwk_number(&jwk, "n")?, &jwk_number(&jwk, "e")?)
            }
            Family::Ec => {
                let (crv, len) = if alg == Alg::Es384 {
                    ("P-384", 48)
                } else {
                    ("P-256", 32)
                };
                jwk_kind(&jwk, "EC", Some(crv))?;
                let mut point = vec![4u8];
                point.extend(jwk_bytes(&jwk, "x", len)?);
                point.extend(jwk_bytes(&jwk, "y", len)?);
                ec_public(alg, &point)
            }
            _ => {
                jwk_kind(&jwk, "OKP", Some("Ed25519"))?;
                ed_public(&jwk_bytes(&jwk, "x", 32)?)
            }
        },
        Written::Pem(label, der) => match label.as_str() {
            "PUBLIC KEY" => {
                spki(&der).unwrap_or_else(|| Err("the public key is malformed".to_owned()))
            }
            "RSA PUBLIC KEY" if alg.family() == Family::Rsa => {
                pkcs1(&der).unwrap_or_else(|| Err("the RSA public key is malformed".to_owned()))
            }
            "CERTIFICATE" => {
                certificate(&der).unwrap_or_else(|| Err("the certificate is malformed".to_owned()))
            }
            label if label.ends_with("PRIVATE KEY") => {
                Err("this is a private key; a signature is checked with the public key".to_owned())
            }
            _ => Err(format!(
                "a PEM block of this kind is not a key for {}",
                alg.name()
            )),
        },
        Written::Der(der) => spki(der)
            .or_else(|| certificate(der))
            .or_else(|| (alg.family() == Family::Rsa).then(|| pkcs1(der)).flatten())
            .unwrap_or_else(|| match alg.family() {
                Family::Ec => ec_public(alg, der),
                Family::Ed => ed_public(der),
                _ => Err("not a public key in PEM, DER or JWK form".to_owned()),
            }),
    }
}

impl VerifyKey {
    /// Whether `signature` is `alg`'s signature of `message` under this key.
    /// The comparison is `ring`'s (constant time for HMAC).
    pub(super) fn verifies(&self, alg: Alg, message: &[u8], signature: &[u8]) -> bool {
        match self {
            VerifyKey::Hmac(key) => hmac::verify(key, message, signature).is_ok(),
            VerifyKey::Rsa { n, e } => {
                // RS256 and RS512 also take 1024-bit keys, which tokens in
                // the wild still carry; `ring` has no such variant for the
                // others, which need 2048 bits.
                let params: &signature::RsaParameters = match alg {
                    Alg::Rs256 => &signature::RSA_PKCS1_1024_8192_SHA256_FOR_LEGACY_USE_ONLY,
                    Alg::Rs384 => &signature::RSA_PKCS1_2048_8192_SHA384,
                    Alg::Rs512 => &signature::RSA_PKCS1_1024_8192_SHA512_FOR_LEGACY_USE_ONLY,
                    Alg::Ps256 => &signature::RSA_PSS_2048_8192_SHA256,
                    Alg::Ps384 => &signature::RSA_PSS_2048_8192_SHA384,
                    Alg::Ps512 => &signature::RSA_PSS_2048_8192_SHA512,
                    _ => return false,
                };
                RsaPublicKeyComponents { n, e }
                    .verify(params, message, signature)
                    .is_ok()
            }
            VerifyKey::Ec(point) => {
                let params: &signature::EcdsaVerificationAlgorithm = match alg {
                    Alg::Es256 => &signature::ECDSA_P256_SHA256_FIXED,
                    Alg::Es384 => &signature::ECDSA_P384_SHA384_FIXED,
                    _ => return false,
                };
                signature::UnparsedPublicKey::new(params, point)
                    .verify(message, signature)
                    .is_ok()
            }
            VerifyKey::Ed(key) => {
                alg == Alg::EdDsa
                    && signature::UnparsedPublicKey::new(&signature::ED25519, key)
                        .verify(message, signature)
                        .is_ok()
            }
        }
    }
}

/// Reads the key `jwt-sign` signs `alg` with: the secret for HMAC; an RSA
/// private key as PEM (`PRIVATE KEY`, `RSA PRIVATE KEY`), DER (PKCS#8 or
/// PKCS#1) or a JWK; an Ed25519 private key as PKCS#8 (PEM or DER) or a JWK.
/// The error is the reason, without the argument's name.
pub(super) fn sign_key(alg: Alg, key: &[u8]) -> Result<SignKey, String> {
    let rejected = |what: &str, e: ring::error::KeyRejected| {
        // `KeyRejected` is a fixed word for the reason (`TooSmall`).
        format!("the {what} private key was rejected ({e})")
    };
    match alg.family() {
        Family::None => Ok(SignKey::None),
        Family::Hmac => Ok(SignKey::Hmac(hmac::Key::new(alg.hmac(), key))),
        Family::Ec => Err(format!("{} cannot be signed here", alg.name())),
        Family::Rsa => {
            let pair = match written(key)? {
                Written::Jwk(jwk) => {
                    jwk_kind(&jwk, "RSA", None)?;
                    let number = |member| jwk_number(&jwk, member);
                    RsaKeyPair::from_components(&rsa::KeyPairComponents {
                        public_key: rsa::PublicKeyComponents {
                            n: number("n")?,
                            e: number("e")?,
                        },
                        d: number("d")?,
                        p: number("p")?,
                        q: number("q")?,
                        dP: number("dp")?,
                        dQ: number("dq")?,
                        qInv: number("qi")?,
                    })
                }
                Written::Pem(label, der) => match label.as_str() {
                    "PRIVATE KEY" => RsaKeyPair::from_pkcs8(&der),
                    "RSA PRIVATE KEY" => RsaKeyPair::from_der(&der),
                    "PUBLIC KEY" | "RSA PUBLIC KEY" | "CERTIFICATE" => {
                        return Err("this is a public key; signing takes the private key".to_owned())
                    }
                    _ => {
                        return Err("a PEM block of this kind is not an RSA private key".to_owned())
                    }
                },
                Written::Der(der) => RsaKeyPair::from_pkcs8(der).or_else(|first| {
                    // PKCS#1 is the other DER form; report the PKCS#8 reason
                    // when neither reads.
                    RsaKeyPair::from_der(der).map_err(|_| first)
                }),
            };
            pair.map(|pair| SignKey::Rsa(Box::new(pair)))
                .map_err(|e| rejected("RSA", e))
        }
        Family::Ed => {
            let pair = match written(key)? {
                Written::Jwk(jwk) => {
                    jwk_kind(&jwk, "OKP", Some("Ed25519"))?;
                    let seed = jwk_bytes(&jwk, "d", 32)?;
                    if jwk.contains_key("x") {
                        Ed25519KeyPair::from_seed_and_public_key(&seed, &jwk_bytes(&jwk, "x", 32)?)
                    } else {
                        Ed25519KeyPair::from_seed_unchecked(&seed)
                    }
                }
                Written::Pem(label, der) => match label.as_str() {
                    "PRIVATE KEY" => Ed25519KeyPair::from_pkcs8_maybe_unchecked(&der),
                    "PUBLIC KEY" | "CERTIFICATE" => {
                        return Err("this is a public key; signing takes the private key".to_owned())
                    }
                    _ => {
                        return Err(
                            "a PEM block of this kind is not an Ed25519 private key".to_owned()
                        )
                    }
                },
                Written::Der(der) => Ed25519KeyPair::from_pkcs8_maybe_unchecked(der),
            };
            pair.map(|pair| SignKey::Ed(Box::new(pair)))
                .map_err(|e| rejected("Ed25519", e))
        }
    }
}

impl SignKey {
    /// `alg`'s signature of `message`. RSASSA-PKCS1-v1_5 and Ed25519 are
    /// deterministic: the generator `ring`'s RSA call takes does not reach
    /// the bytes. `None` when `ring` refuses to sign.
    pub(super) fn sign(&self, alg: Alg, message: &[u8]) -> Option<Vec<u8>> {
        match self {
            SignKey::None => Some(Vec::new()),
            SignKey::Hmac(key) => Some(hmac::sign(key, message).as_ref().to_vec()),
            SignKey::Rsa(pair) => {
                let padding: &'static dyn signature::RsaEncoding = match alg {
                    Alg::Rs256 => &signature::RSA_PKCS1_SHA256,
                    Alg::Rs384 => &signature::RSA_PKCS1_SHA384,
                    Alg::Rs512 => &signature::RSA_PKCS1_SHA512,
                    _ => return None,
                };
                let mut out = vec![0u8; pair.public().modulus_len()];
                pair.sign(padding, &SystemRandom::new(), message, &mut out)
                    .ok()
                    .map(|()| out)
            }
            SignKey::Ed(pair) => Some(pair.sign(message).as_ref().to_vec()),
        }
    }
}
