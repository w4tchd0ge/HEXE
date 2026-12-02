//! `jwt-decode`: the payload (or header, or signature) of a JSON Web Token,
//! without checking the signature. An adapter over
//! [`jwt_decode`](crate::transmuter::jwt::jwt_decode), which also serves
//! `jwt-verify` its token parsing.

use serde::Serialize;
use serde_json::Value;

use super::{push_hex, typed};
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, Capped, Choice, Cost, OpError, OpGroup, OpSpec, Operation,
};
use crate::transmuter::jwt::{jwt_decode, JwtParts};
use crate::transmuter::Transform;

/// Largest token the JWT operations take. Real tokens are a few KiB; the
/// decoder holds the parsed JSON and an indented copy, which deep nesting
/// makes up to 128 times the token.
pub(super) const MAX_TOKEN: usize = 256 * 1024;

/// What decoding a token of `input_len` bytes costs (see [`MAX_TOKEN`]).
pub(super) fn decode_cost(input_len: usize) -> Cost {
    let held = u64::try_from(input_len.min(MAX_TOKEN)).unwrap_or(u64::MAX);
    Cost {
        work: Cost::linear(input_len).work.saturating_mul(4),
        memory: held.saturating_mul(128),
    }
}

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "part",
    label: "Part",
    help: "What to write: the payload, the header, or the signature as hex",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "payload",
                label: "Payload",
            },
            Choice {
                value: "header",
                label: "Header",
            },
            Choice {
                value: "signature",
                label: "Signature",
            },
        ],
        default: "payload",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "jwt-decode",
    title: "JWT decode",
    group: OpGroup::Crypto,
    help: "Show a JSON Web Token's payload; no signature check",
    description: "Decodes a JSON Web Token in compact form (RFC 7519, RFC 7515): \
        `header.payload.signature`, each part base64url. Writes the payload as JSON indented by \
        four spaces (a payload that is not JSON is written as its bytes), or the header, or the \
        signature as hex. The signature is not checked and `alg` is not judged: use JWT verify \
        for that. Surrounding whitespace and a `Bearer ` prefix are ignored. The token must be \
        UTF-8 (a byte that is not fails with its offset) and at most 256 KiB.",
    names: &[],
    keywords: &["json web token", "jws", "claims", "bearer"],
    args: ARGS,
    build,
    summary: None,
};

/// A token taken apart.
pub(super) struct Token<'a> {
    /// The decoded parts.
    pub(super) parts: JwtParts,
    /// `header.payload` exactly as written: what a signature covers.
    pub(super) signing_input: &'a str,
    /// The signature segment exactly as written (`jwt-verify` decodes it
    /// strictly; the decoder above is lenient).
    pub(super) signature_segment: &'a str,
    /// The payload segment decoded, byte for byte.
    payload: Vec<u8>,
}

/// Takes a compact JWS apart. Whitespace around it and a `Bearer ` prefix
/// are ignored, as the decoder does.
pub(super) fn parse(input: &[u8]) -> Result<Token<'_>, OpError> {
    if input.len() > MAX_TOKEN {
        return Err(OpError::Invalid {
            offset: MAX_TOKEN,
            message: "a token is at most 256 KiB; this input goes on".to_owned(),
        });
    }
    let text = std::str::from_utf8(input).map_err(|e| OpError::NotUtf8 {
        offset: e.valid_up_to(),
    })?;
    let trimmed = text.trim();
    let mut token = trimmed;
    if token
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("bearer "))
    {
        token = token.get(7..).unwrap_or_default().trim();
    }
    // Where the token starts in the input: `token` is the end of `trimmed`.
    let start = text.len() - text.trim_start().len() + (trimmed.len() - token.len());
    let parts = jwt_decode(token).map_err(|e| OpError::Invalid {
        offset: start,
        message: format!("not a JSON Web Token ({e}); it starts"),
    })?;
    // Three segments, or the decoder had refused it.
    let (signing_input, signature_segment) = token.rsplit_once('.').unwrap_or((token, ""));
    let segment = signing_input.split_once('.').map_or("", |(_, p)| p);
    let payload = Transform::Base64Decode
        .apply(segment.as_bytes())
        .unwrap_or_else(|_| parts.payload_pretty.clone().into_bytes());
    Ok(Token {
        parts,
        signing_input,
        signature_segment,
        payload,
    })
}

/// A writer that stops at the output cap (indenting deep JSON grows it).
struct Limited(Capped);

impl std::io::Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .push(buf)
            .map(|()| buf.len())
            .map_err(|_| std::io::Error::other("over the output cap"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `value` as JSON indented by four spaces (CyberChef's JSON output), in at
/// most `limit` bytes.
fn pretty(value: &Value, limit: usize) -> Result<Vec<u8>, OpError> {
    let mut out = Limited(Capped::new(limit, 0));
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    // The only failure of writing a `Value` is the writer's: the cap.
    value
        .serialize(&mut serializer)
        .map_err(|_| OpError::OutputTooLarge { limit })?;
    Ok(out.0.into_inner())
}

impl Token<'_> {
    /// The payload as indented JSON, or as its bytes when it is not JSON, in
    /// at most `limit` bytes.
    pub(super) fn payload_out(&self, limit: usize) -> Result<Vec<u8>, OpError> {
        match &self.parts.payload {
            Some(value) => pretty(value, limit),
            None => {
                let mut out = Capped::new(limit, self.payload.len());
                out.push(&self.payload)?;
                Ok(out.into_inner())
            }
        }
    }
}

/// Which part `jwt-decode` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Payload,
    Header,
    Signature,
}

/// A built `jwt-decode`.
#[derive(Debug, Clone, Copy)]
struct Decode {
    part: Part,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    Ok(Box::new(Decode {
        part: match args.choice("part") {
            "header" => Part::Header,
            "signature" => Part::Signature,
            _ => Part::Payload,
        },
    }))
}

impl Operation for Decode {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn cost(&self, input_len: usize) -> Cost {
        decode_cost(input_len)
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let token = parse(input)?;
        match self.part {
            Part::Payload => token.payload_out(limit),
            Part::Header => pretty(&token.parts.header, limit),
            Part::Signature => {
                let mut out = Capped::new(limit, 0);
                push_hex(&mut out, &token.parts.signature)?;
                Ok(out.into_inner())
            }
        }
    }
}
