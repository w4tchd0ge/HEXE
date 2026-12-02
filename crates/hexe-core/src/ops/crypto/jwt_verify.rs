//! `jwt-verify`: check a JSON Web Token's signature with a key and an
//! algorithm the operator names, and write its payload.
//!
//! The algorithm is the argument's, never the token's: a token whose `alg`
//! header says anything else is refused before its signature is looked at
//! (algorithm confusion), and `alg: none` is refused always.

use std::fmt;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::Value;

use super::jwt_decode::{decode_cost, parse};
use super::jwt_key::{verify_key, Alg, VerifyKey, MAX_KEY, VERIFY_ALGS};
use super::{invalid, typed};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Cost, OpError, OpGroup, OpSpec, Operation,
};

/// The last second of the year 9999, the largest "now".
const MAX_NOW: i64 = 253_402_300_799;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "key",
        label: "Key",
        help: "The HMAC secret, or the public key as PEM, DER or a JWK",
        secret: true,
        required: true,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_KEY,
            formats: &[ByteFormat::Utf8, ByteFormat::Hex, ByteFormat::Base64],
            default_format: ByteFormat::Utf8,
            default: "",
        },
    },
    ArgSpec {
        key: "algorithm",
        label: "Algorithm",
        help: "The algorithm the token must be signed with, whatever its header says",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: VERIFY_ALGS,
            default: "hs256",
        },
    },
    ArgSpec {
        key: "now",
        label: "Now",
        help: "Unix seconds to check `exp` and `nbf` against; 0 does not check them",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: MAX_NOW,
            default: 0,
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "jwt-verify",
    title: "JWT verify",
    group: OpGroup::Crypto,
    help: "Check a JSON Web Token's signature, write its payload",
    description: "Verifies the signature of a JSON Web Token in compact form (RFC 7515) and \
        writes its payload as JSON indented by four spaces. The algorithm is the one chosen \
        here: HS256/384/512 with a secret (an empty secret is allowed), RS256/384/512 and \
        PS256/384/512 with an RSA public key, ES256 and ES384 with an EC public key, EdDSA with \
        an Ed25519 public key; ES512 is not available. A token whose `alg` header differs from \
        the chosen algorithm is refused, and so is `alg: none`, always. Public keys are read as \
        PEM (`PUBLIC KEY`, `RSA PUBLIC KEY`, `CERTIFICATE`), DER or a JWK. RS256 and RS512 \
        accept RSA keys from 1024 bits, RS384 and PS256/384/512 from 2048 (a smaller key is \
        refused when the step is built). Each segment must be canonical base64url (no padding, \
        no `+` or `/`, no whitespace, unused bits zero), or the token is refused. `exp` and \
        `nbf` are checked only against the `now` argument, and a non-numeric one is then \
        refused: no clock is read. A refusal gives no output. The token \
        must be UTF-8 and at most 256 KiB.",
    names: &[],
    keywords: &[
        "json web token",
        "jws",
        "signature",
        "hmac",
        "rsa",
        "ecdsa",
        "bearer",
    ],
    args: ARGS,
    build,
    summary: None,
};

/// A built `jwt-verify`.
struct Verify {
    alg: Alg,
    key: VerifyKey,
    /// 0: time claims are not checked.
    now: i64,
}

impl fmt::Debug for Verify {
    /// Never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JwtVerify")
            .field("alg", &self.alg)
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let alg = Alg::from_choice(args.choice("algorithm"));
    let key = verify_key(alg, args.bytes("key")).map_err(|reason| invalid("key", reason))?;
    Ok(Box::new(Verify {
        alg,
        key,
        now: args.int("now"),
    }))
}

/// A header value quoted for a message: it is the token's, so it is cut
/// short and escaped.
fn quoted(value: &str) -> String {
    let short: String = value.chars().take(24).collect();
    format!("{short:?}")
}

impl Operation for Verify {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn cost(&self, input_len: usize) -> Cost {
        let mut cost = decode_cost(input_len);
        cost.work = cost.work.saturating_add(self.alg.work(false));
        cost
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let token = parse(input)?;
        let refused = |why: String| Err(OpError::Refused(why));
        let expected = self.alg.name();
        match token.parts.alg.as_deref() {
            Some(alg) if alg.eq_ignore_ascii_case("none") => {
                return refused(
                    "the token is unsigned (alg \"none\"): it is never accepted".to_owned(),
                );
            }
            Some(alg) if alg == expected => {}
            Some(alg) => {
                return refused(format!(
                    "the token's alg is {}, not the expected {expected}",
                    quoted(alg)
                ));
            }
            None => {
                return refused(format!(
                    "the token's header has no alg; {expected} is expected"
                ));
            }
        }
        // What is checked is the token exactly as written: each segment must
        // be canonical base64url (RFC 7515 §2: no padding, no `+` or `/`, no
        // whitespace, unused trailing bits zero). The lenient decoder the
        // display shares would accept a token another verifier refuses.
        let mut segments = token.signing_input.splitn(2, '.');
        let named = [
            ("header", segments.next().unwrap_or_default()),
            ("payload", segments.next().unwrap_or_default()),
            ("signature", token.signature_segment),
        ];
        let mut signature = Vec::new();
        for (name, segment) in named {
            match URL_SAFE_NO_PAD.decode(segment) {
                Ok(bytes) if name == "signature" => signature = bytes,
                Ok(_) => {}
                Err(_) => {
                    return refused(format!(
                        "the token's {name} is not canonical base64url (no padding, \
                         no + or /, no whitespace)"
                    ));
                }
            }
        }
        if !self
            .key
            .verifies(self.alg, token.signing_input.as_bytes(), &signature)
        {
            return refused("the signature does not verify".to_owned());
        }
        if self.now > 0 {
            for name in ["exp", "nbf"] {
                let present = token
                    .parts
                    .payload
                    .as_ref()
                    .and_then(|p| p.get(name))
                    .is_some();
                if present && token.parts.time_claim(name).is_none() {
                    return refused(format!(
                        "the signature verifies but `{name}` is not a number of seconds, \
                         so it cannot be checked against now"
                    ));
                }
            }
            let when = |name: &str| token.parts.time_claim(name).map(|c| c.unix);
            if let Some(exp) = when("exp").filter(|exp| *exp <= self.now) {
                return refused(format!(
                    "the signature verifies but the token expired (exp {exp}, now {})",
                    self.now
                ));
            }
            if let Some(nbf) = when("nbf").filter(|nbf| *nbf > self.now) {
                return refused(format!(
                    "the signature verifies but the token is not valid yet (nbf {nbf}, now {})",
                    self.now
                ));
            }
        }
        token.payload_out(limit)
    }
}
