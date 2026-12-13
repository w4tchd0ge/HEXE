//! The SC7.c insertion detectors' logic (plan §8): nested encodings, JWT
//! claims, XML text / attributes / prolog, GraphQL argument literals and
//! multipart file metadata. Each is wrapped as an
//! [`InsertionDetector`](super::InsertionDetector) in [`super::scanner`] and
//! registers through the plugin boundary like a third-party detector.
//!
//! Every detector is bounded on hostile input: carriers above a size cap
//! are not decoded, JSON / GraphQL nesting is depth-capped, every walk is
//! linear, and at most [`MAX_DETECTED_POINTS`](super::MAX_DETECTED_POINTS)
//! points come out per request. Layered points carry an
//! [`Encoding::Chain`](crate::insertion::Encoding::Chain) whose untouched
//! value re-encodes byte for byte; a candidate that does not round-trip is
//! not offered.

pub(super) mod graphql;
pub(super) mod json;
pub(super) mod jwt;
pub(super) mod multipart;
pub(super) mod nested;
pub(super) mod xml;

use crate::http::HttpMessage;
use crate::insertion::{ChainEncoding, Encoding};
use crate::transmuter::{Base64Variant, Chain, Transform, UrlEncodeMode};

/// The largest carrier value the nested-encoding and JWT detectors decode
/// (every layered point keeps a copy of the decoded document).
pub(super) const MAX_CARRIER: usize = 16 * 1024;

/// The largest GraphQL document the GraphQL detector parses.
pub(super) const MAX_GRAPHQL_DOC: usize = 64 * 1024;

/// The largest XML body the XML detector walks.
pub(super) const MAX_XML_BODY: usize = 4 * 1024 * 1024;

/// The request's media type (`application/xml`), lower-cased, parameters
/// dropped.
pub(super) fn media_type(msg: &HttpMessage) -> Option<String> {
    let raw = msg.header_value("content-type")?;
    let main = raw.split(|&b| b == b';').next().unwrap_or_default();
    let text = String::from_utf8_lossy(main.trim_ascii()).to_ascii_lowercase();
    (!text.is_empty()).then_some(text)
}

/// True when the body can carry points: present, neither content-encoded
/// nor chunked (offsets would not be the server's).
pub(super) fn body_usable(msg: &HttpMessage) -> bool {
    if msg.body_span().is_empty() {
        return false;
    }
    let d = msg.body_detection();
    !d.is_encoded() && !d.chunked
}

/// One percent-encoding layer of `raw`: the decoded bytes and the
/// `UrlEncode` step that rebuilds `raw` byte for byte. `None` without a
/// valid `%XX` escape, or when no encoding mode round-trips.
pub(super) fn url_layer(raw: &[u8]) -> Option<(Vec<u8>, Transform)> {
    if !raw.contains(&b'%') {
        return None;
    }
    let decoded = Transform::UrlDecode {
        strict: true,
        form: false,
    }
    .apply(raw)
    .ok()?;
    [
        UrlEncodeMode::NonUnreserved,
        UrlEncodeMode::KeyChars,
        UrlEncodeMode::AllChars,
    ]
    .into_iter()
    .map(|mode| Transform::UrlEncode { mode })
    .find(|t| t.apply(&decoded).ok().as_deref() == Some(raw))
    .map(|t| (decoded, t))
}

/// One base64 layer of `raw` (either alphabet, padded or not): the decoded
/// bytes and the `Base64Encode` step that rebuilds `raw` byte for byte.
pub(super) fn b64_layer(raw: &[u8]) -> Option<(Vec<u8>, Transform)> {
    if raw.len() < 4 || !is_b64(raw) {
        return None;
    }
    let decoded = Transform::Base64Decode.apply(raw).ok()?;
    [
        Base64Variant::Standard,
        Base64Variant::StandardNoPad,
        Base64Variant::UrlSafe,
        Base64Variant::UrlSafeNoPad,
    ]
    .into_iter()
    .map(|variant| Transform::Base64Encode { variant })
    .find(|t| t.apply(&decoded).ok().as_deref() == Some(raw))
    .map(|t| (decoded, t))
}

/// True if `raw` is only base64 characters (one alphabet), padding only at
/// the end.
fn is_b64(raw: &[u8]) -> bool {
    let body = raw
        .strip_suffix(b"==")
        .or_else(|| raw.strip_suffix(b"="))
        .unwrap_or(raw);
    let std = body
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    let url = body
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    !body.is_empty() && (std || url)
}

/// The layered encoding for a value at `inner[start..end]` placed with
/// `inner_encoding` and rebuilt through `layers`; `None` unless placing the
/// untouched value rebuilds `carrier` byte for byte.
pub(super) fn chain(
    carrier: &[u8],
    inner: &[u8],
    start: usize,
    end: usize,
    inner_encoding: Encoding,
    layers: &[Transform],
) -> Option<Encoding> {
    if start > end || end > inner.len() {
        return None;
    }
    let c = ChainEncoding {
        inner: inner.to_vec(),
        start,
        end,
        inner_encoding,
        layers: Chain::new(layers.to_vec()),
    };
    let own = c.inner_value();
    let e = Encoding::Chain(Box::new(c));
    (e.apply(&own) == carrier).then_some(e)
}

/// True if `value` encoded with `encoding` after decoding gives `value`
/// back (the leaf can be placed without changing its neighbours).
pub(super) fn leaf_round_trips(encoding: &Encoding, value: &[u8]) -> bool {
    encoding.apply(&encoding.decode(value)) == value
}

/// True if `raw` has the shape of a JWS compact token (three base64url
/// segments, the first two non-empty).
pub(super) fn jwt_shaped(raw: &[u8]) -> bool {
    let mut parts = 0;
    for (i, seg) in raw.split(|&b| b == b'.').enumerate() {
        parts += 1;
        let ok = seg
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'='));
        if !ok || (i < 2 && seg.is_empty()) || parts > 3 {
            return false;
        }
    }
    parts == 3
}

#[cfg(test)]
mod tests {
    //! The composed round-trip guard in [`chain`] on its own: every
    //! detector also checks each layer, so no detector input reaches it
    //! (SC7 phase 4 mutation run: it survived every end-to-end test).
    use super::*;

    #[test]
    fn chain_refuses_a_composition_that_does_not_rebuild_the_carrier() {
        // Placing the untouched value gives `xyz`, not the carrier `abc`.
        assert_eq!(chain(b"abc", b"xyz", 0, 3, Encoding::None, &[]), None);
        // The same chain over its own bytes is kept.
        assert!(chain(b"xyz", b"xyz", 0, 3, Encoding::None, &[]).is_some());
        // A reversed or out-of-bounds range is refused before anything else.
        assert_eq!(chain(b"xyz", b"xyz", 2, 1, Encoding::None, &[]), None);
        assert_eq!(chain(b"xyz", b"xyz", 0, 9, Encoding::None, &[]), None);
    }
}
