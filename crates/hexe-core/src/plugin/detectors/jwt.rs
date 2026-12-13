//! SC7.c `jwt`: `jwt.claim` points on the header parameters and claims of a
//! JWS compact token in any cookie or in `Authorization: Bearer` (plan §8).
//!
//! A point's span is the segment it rebuilds (the header or the claims);
//! its [`Encoding::Chain`] places the payload in the decoded JSON and
//! re-encodes the segment base64url as the token had it, so the other two
//! segments — the signature above all — stay byte for byte. Claims are
//! named by json-path (`sub`, `exp`, `ctx.role`), header parameters
//! `header.<key>` (`header.alg`). A JWE (five parts), a segment that is not
//! a JSON object, or a header without `alg` is no token.

use crate::http::{HttpMessage, Span};
use crate::insertion::{Context, DiscoverOptions, Encoding};
use crate::plugin::scanner::{DetectedPoint, MAX_DETECTED_POINTS};

use super::json::{self, LeafKind};
use super::{b64_layer, chain, jwt_shaped, leaf_round_trips, MAX_CARRIER};

/// The claim points of every token in `msg`.
pub(crate) fn detect(msg: &HttpMessage, _options: DiscoverOptions) -> Vec<DetectedPoint> {
    let mut tokens: Vec<Span> = msg.cookies().iter().filter_map(|c| c.pair.value).collect();
    for h in msg.headers() {
        if h.separator.is_none()
            || !msg
                .span_bytes(h.name)
                .eq_ignore_ascii_case(b"authorization")
        {
            continue;
        }
        let v = msg.span_bytes(h.value);
        if v.len() > 7
            && v.get(..7)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"bearer "))
        {
            let lead = v.iter().skip(7).take_while(|&&b| b == b' ').count();
            tokens.push(Span::new(h.value.start + 7 + lead, h.value.end));
        }
    }
    let mut out = Vec::new();
    for span in tokens {
        let raw = msg.span_bytes(span);
        if raw.len() > MAX_CARRIER || !jwt_shaped(raw) {
            continue;
        }
        let mut segs = raw.split(|&b| b == b'.');
        let (Some(header), Some(claims)) = (segs.next(), segs.next()) else {
            continue;
        };
        let header_at = span.start;
        let claims_at = header_at + header.len() + 1;
        let Some(h) = segment(header, "header.") else {
            continue;
        };
        // A JOSE header names its algorithm.
        if !h.iter().any(|(name, ..)| name == "header.alg") {
            continue;
        }
        let Some(c) = segment(claims, "") else {
            continue;
        };
        let at = |start: usize, len: usize| Span::new(start, start + len);
        let points = c
            .into_iter()
            .map(|p| (at(claims_at, claims.len()), p))
            .chain(h.into_iter().map(|p| (at(header_at, header.len()), p)));
        for (span, (name, encoding)) in points {
            if out.len() >= MAX_DETECTED_POINTS {
                return out;
            }
            out.push(DetectedPoint::new(span, Context::JwtClaim, name).with_encoding(encoding));
        }
    }
    out
}

/// The points of one token segment: base64url of a JSON object. `None`
/// when the segment is not one.
fn segment(raw: &[u8], prefix: &str) -> Option<Vec<(String, Encoding)>> {
    let (doc, step) = b64_layer(raw)?;
    if doc.trim_ascii_start().first() != Some(&b'{') {
        return None;
    }
    let leaves = json::scan(&doc, MAX_DETECTED_POINTS)?;
    let mut out = Vec::new();
    for l in leaves {
        let encoding = match l.kind {
            LeafKind::String => Encoding::JsonString,
            LeafKind::Raw => Encoding::None,
        };
        let value = doc.get(l.range.clone()).unwrap_or_default();
        if !leaf_round_trips(&encoding, value) {
            continue;
        }
        if let Some(e) = chain(raw, &doc, l.range.start, l.range.end, encoding, &[step]) {
            out.push((format!("{prefix}{}", l.path), e));
        }
    }
    Some(out)
}
