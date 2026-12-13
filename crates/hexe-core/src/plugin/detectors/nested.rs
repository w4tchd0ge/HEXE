//! SC7.c `nested-encoding`: a base64- or URL-encoded JSON or form blob in a
//! value gets inner points (plan §8). Each inner point is layered: its span
//! is the whole carrier value, its encoding an
//! [`Encoding::Chain`] that places the payload in the decoded document and
//! re-encodes every layer through the Transmuter. The point keeps the
//! carrier's context (so the checks offered at the carrier run inside it)
//! and is named `<carrier>><inner>` (`prefs>lang`, `c>inner>x`), at most
//! [`MAX_NESTED_DEPTH`] levels deep.
//!
//! Only an object or array (JSON) or a `k=v&k=v` form counts as a blob; a
//! JWT is the JWT detector's, never a blob.

use crate::http::HttpMessage;
use crate::insertion::{discover_with, Context, DiscoverOptions, Encoding};
use crate::plugin::scanner::{DetectedPoint, MAX_DETECTED_POINTS, MAX_NESTED_DEPTH};
use crate::transmuter::Transform;

use super::json::{self, LeafKind};
use super::{b64_layer, chain, jwt_shaped, leaf_round_trips, url_layer, MAX_CARRIER};

/// Most encoding layers peeled off one value before the blob must show.
const MAX_LAYERS: usize = 3;

/// The nested points of `msg`.
pub(crate) fn detect(msg: &HttpMessage, options: DiscoverOptions) -> Vec<DetectedPoint> {
    let carriers = discover_with(
        msg,
        DiscoverOptions {
            structural: false,
            host: false,
            ..options
        },
    )
    .points;
    let mut out = Vec::new();
    for p in carriers {
        if out.len() >= MAX_DETECTED_POINTS {
            break;
        }
        let carrier_ok = match &p.context {
            Context::CookieValue
            | Context::ParamValue
            | Context::BodyFormValue
            | Context::HeaderValue(_) => true,
            // A JSON string written without escapes (its bytes are its value).
            Context::BodyJsonValue(_) => {
                p.encoding == Encoding::JsonString && !p.base_value.contains(&b'\\')
            }
            _ => false,
        };
        if !carrier_ok || p.base_value.len() > MAX_CARRIER || jwt_shaped(&p.base_value) {
            continue;
        }
        let budget = MAX_DETECTED_POINTS - out.len();
        for (inner, encoding) in nested_points(&p.base_value, 1, budget) {
            out.push(
                DetectedPoint::new(p.span, p.context.clone(), format!("{}>{inner}", p.name))
                    .with_encoding(encoding),
            );
        }
    }
    out
}

/// A decoded blob: the document and its leaves `(name, range, encoding,
/// nestable)`.
type Leaves = Vec<(String, std::ops::Range<usize>, Encoding, bool)>;

/// The inner points of the carrier value `raw` at nesting `depth` (1 for
/// a request value): `(name below the carrier, chain encoding)`, at most
/// `budget`.
fn nested_points(raw: &[u8], depth: usize, budget: usize) -> Vec<(String, Encoding)> {
    let mut out = Vec::new();
    let Some((layers, doc)) = peel(raw) else {
        return out;
    };
    let Some(leaves) = blob_leaves(&doc, budget) else {
        return out;
    };
    for (name, range, encoding, nestable) in leaves {
        if out.len() >= budget {
            break;
        }
        let value = doc.get(range.clone()).unwrap_or_default();
        if !leaf_round_trips(&encoding, value) {
            continue;
        }
        if let Some(e) = chain(raw, &doc, range.start, range.end, encoding, &layers) {
            out.push((name.clone(), e));
        }
        if !nestable || depth >= MAX_NESTED_DEPTH || jwt_shaped(value) {
            continue;
        }
        let left = budget.saturating_sub(out.len());
        for (sub, inner) in nested_points(value, depth + 1, left) {
            if let Some(e) = chain(raw, &doc, range.start, range.end, inner, &layers) {
                out.push((format!("{name}>{sub}"), e));
            }
        }
    }
    out
}

/// Peels up to [`MAX_LAYERS`] percent / base64 layers off `raw` until a
/// blob shows: the encode steps that rebuild `raw` (innermost first) and
/// the document. At least one layer (a plain JSON value is no nesting).
fn peel(raw: &[u8]) -> Option<(Vec<Transform>, Vec<u8>)> {
    let mut cur = raw.to_vec();
    let mut layers: Vec<Transform> = Vec::new();
    for _ in 0..MAX_LAYERS {
        let (decoded, step) = url_layer(&cur).or_else(|| b64_layer(&cur))?;
        layers.insert(0, step);
        cur = decoded;
        if is_blob(&cur) {
            return Some((layers, cur));
        }
    }
    None
}

/// True if `doc` is a JSON object / array or a `k=v&k=v` form.
fn is_blob(doc: &[u8]) -> bool {
    (json::is_container(doc) && json::scan(doc, 0).is_some()) || form_pairs(doc).is_some()
}

/// The leaves of a blob, up to `budget`.
fn blob_leaves(doc: &[u8], budget: usize) -> Option<Leaves> {
    if json::is_container(doc) {
        let leaves = json::scan(doc, budget)?;
        return Some(
            leaves
                .into_iter()
                .map(|l| match l.kind {
                    LeafKind::String => {
                        // Nested only when written without escapes.
                        let plain = !doc
                            .get(l.range.clone())
                            .unwrap_or_default()
                            .contains(&b'\\');
                        (l.path, l.range, Encoding::JsonString, plain)
                    }
                    LeafKind::Raw => (l.path, l.range, Encoding::None, false),
                })
                .collect(),
        );
    }
    let pairs = form_pairs(doc)?;
    Some(
        pairs
            .into_iter()
            .take(budget)
            .map(|(name, range)| (name, range, Encoding::UrlForm, true))
            .collect(),
    )
}

/// A `k=v&k=v` form blob (at least two pairs, printable ASCII, names of
/// `[A-Za-z0-9_.\-\[\]]`): each pair's name and value range.
fn form_pairs(doc: &[u8]) -> Option<Vec<(String, std::ops::Range<usize>)>> {
    if !doc.iter().all(|&b| (0x21..0x7f).contains(&b)) {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 0usize;
    for pair in doc.split(|&b| b == b'&') {
        let eq = pair.iter().position(|&b| b == b'=')?;
        let name = pair.get(..eq)?;
        let name_ok = !name.is_empty()
            && name.iter().all(|&b| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'[' | b']')
            });
        if !name_ok {
            return None;
        }
        let start = at + eq + 1;
        out.push((
            String::from_utf8_lossy(name).into_owned(),
            start..at + pair.len(),
        ));
        at += pair.len() + 1;
    }
    (out.len() >= 2).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_pairs_need_two_named_pairs() {
        assert!(form_pairs(b"a=1&b=two").is_some());
        assert!(form_pairs(b"a=b").is_none());
        assert!(form_pairs(b"a=1&=2").is_none());
        assert!(form_pairs(b"a=1&b").is_none());
        assert!(form_pairs(b"a=1&b=x y").is_none());
        let p = form_pairs(b"a=1&bb=two").unwrap();
        assert_eq!(p[1], ("bb".to_owned(), 7..10));
    }

    #[test]
    fn peel_finds_the_layers_innermost_first() {
        // url(base64(json))
        let raw = b"eyJhIjoxfQ%3D%3D";
        let (layers, doc) = peel(raw).unwrap();
        assert_eq!(doc, br#"{"a":1}"#);
        assert_eq!(layers.len(), 2);
        assert!(matches!(layers[0], Transform::Base64Encode { .. }));
        assert!(peel(b"plain").is_none());
        assert!(peel(br#"{"a":1}"#).is_none());
    }
}
