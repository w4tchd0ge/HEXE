//! `jwt-sign`: make a JSON Web Token from a payload, a key and an algorithm.
//!
//! Only algorithms whose signature is a function of the key and the message
//! are offered (HMAC, RSASSA-PKCS1-v1_5, Ed25519, and `none`): `ring` signs
//! ECDSA and RSA-PSS with fresh randomness, which a recipe must not depend
//! on. No `iat` is added: no clock is read.

use std::fmt;

use serde_json::{json, Map, Value};

use super::jwt_key::{b64url, sign_key, Alg, SignKey, MAX_KEY, SIGN_ALGS};
use super::{invalid, typed};
use crate::ops::{
    lookup, ArgKind, ArgSpec, ArgsError, ByteFormat, Capped, Choice, Cost, OpCx, OpError, OpGroup,
    OpSpec, Operation,
};

/// Cap on the header argument, in bytes.
const MAX_HEADER: usize = 4096;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "key",
        label: "Key",
        help: "The HMAC secret, or the private key as PEM, DER or a JWK; it has no default, \
               and none signs with no key (give an empty one, which is then ignored)",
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
        help: "Signs with it and writes it as `alg`; none writes an unsigned token",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: SIGN_ALGS,
            default: "hs256",
        },
    },
    ArgSpec {
        key: "header",
        label: "Header",
        help: "A JSON object merged over `alg` and `typ`; null removes a member",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_HEADER,
            default: "{}",
        },
    },
    ArgSpec {
        key: "payload",
        label: "Payload",
        help: "Minify the input as JSON first, or sign its bytes exactly as they are",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "json",
                    label: "JSON, minified",
                },
                Choice {
                    value: "raw",
                    label: "Bytes as they are",
                },
            ],
            default: "json",
        },
    },
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "jwt-sign",
    title: "JWT sign",
    group: OpGroup::Crypto,
    help: "Sign the input as a JSON Web Token",
    description: "Makes a JSON Web Token in compact form (RFC 7515) with the input as payload. \
        Algorithms: HS256/384/512 with a secret (an empty secret is allowed), RS256/384/512 with \
        an RSA private key of at least 2048 bits (PEM `PRIVATE KEY` or `RSA PRIVATE KEY`, DER, \
        or a JWK), EdDSA with an Ed25519 private key (PKCS#8 or a JWK), and none, which writes \
        an unsigned token with an empty signature (the key is required by every algorithm, so \
        that a key is never assumed; with none give an empty key, which is ignored). ES256/384/512 and PS256/384/512 are not \
        available: their signatures need fresh randomness, and a recipe draws none. The header \
        is `alg` and `typ: JWT` with the header argument merged over them: a member set to null \
        is removed, and a header that names another `alg` is written as given while the chosen \
        algorithm still signs. The payload \
        is the input minified as JSON (invalid JSON fails), or its bytes exactly as they are, \
        which need not be text. No `iat` is added.",
    names: &[],
    keywords: &[
        "json web token",
        "jws",
        "signature",
        "hmac",
        "rsa",
        "forge",
        "bearer",
    ],
    args: ARGS,
    build,
    summary: None,
};

/// A built `jwt-sign`.
struct Sign {
    alg: Alg,
    key: SignKey,
    /// The header segment, already base64url.
    header: String,
    /// Minifies the payload; `None` signs the bytes as they are.
    minify: Option<Box<dyn Operation>>,
}

impl fmt::Debug for Sign {
    /// Never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JwtSign")
            .field("alg", &self.alg)
            .field("minify", &self.minify.is_some())
            .finish_non_exhaustive()
    }
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let alg = Alg::from_choice(args.choice("algorithm"));
    let key = sign_key(alg, args.bytes("key")).map_err(|reason| invalid("key", reason))?;

    let mut header = Map::new();
    header.insert("alg".to_owned(), json!(alg.name()));
    header.insert("typ".to_owned(), json!("JWT"));
    match serde_json::from_str::<Value>(args.text("header")) {
        Ok(Value::Object(extra)) => {
            for (name, value) in extra {
                if value.is_null() {
                    // `shift_remove` keeps the order of the others.
                    header.shift_remove(&name);
                } else {
                    header.insert(name, value);
                }
            }
        }
        _ => return Err(invalid("header", "expected a JSON object such as {}")),
    }
    let header = b64url(Value::Object(header).to_string().as_bytes());

    let minify = if args.choice("payload") == "raw" {
        None
    } else {
        let spec = lookup("json-minify")
            .ok_or_else(|| invalid("payload", "the JSON minifier is not available"))?;
        Some((spec.build)(&json!({}))?)
    };
    Ok(Box::new(Sign {
        alg,
        key,
        header,
        minify,
    }))
}

/// Characters of `n` bytes in base64url without padding.
fn b64_len(n: usize) -> usize {
    n.saturating_mul(4).div_ceil(3)
}

impl Operation for Sign {
    fn id(&self) -> &str {
        SPEC.id
    }

    /// Minifying, encoding and hashing each read the payload once; the
    /// minified payload and its base64url text are held besides the output.
    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: Cost::linear(input_len)
                .work
                .saturating_mul(3)
                .saturating_add(self.alg.work(true)),
            memory: u64::try_from(b64_len(input_len).saturating_add(input_len))
                .unwrap_or(u64::MAX)
                .saturating_add(8192),
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let minified;
        let payload: &[u8] = match &self.minify {
            // A JSON payload must be a JSON value: `json-minify` passes an
            // empty input through (CyberChef's rule there), a token never
            // signs nothing in place of claims (TX-INT2).
            Some(_) if input.iter().all(u8::is_ascii_whitespace) => {
                return Err(OpError::Json(crate::ops::JsonError::Syntax {
                    offset: input.len(),
                    reason: "expected a value",
                }));
            }
            Some(op) => {
                minified = op.apply_within(input, cx.limit)?;
                &minified
            }
            None => input,
        };
        // The token is longer than its payload: refused before encoding it.
        let body = self
            .header
            .len()
            .saturating_add(1)
            .saturating_add(b64_len(payload.len()));
        if body > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        let mut out = Capped::new(cx.limit, body.saturating_add(700));
        out.push(self.header.as_bytes())?;
        out.push_byte(b'.')?;
        out.push(b64url(payload).as_bytes())?;
        cx.check()?;
        let signing_input = out.len();
        let mut token = out.into_inner();
        let signature = self
            .key
            .sign(self.alg, token.get(..signing_input).unwrap_or_default())
            .ok_or_else(|| OpError::Refused("unable to sign with this key".to_owned()))?;
        let signature = b64url(&signature);
        if signature.len().saturating_add(1) > cx.limit.saturating_sub(token.len()) {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        token.push(b'.');
        token.extend_from_slice(signature.as_bytes());
        Ok(token)
    }
}
