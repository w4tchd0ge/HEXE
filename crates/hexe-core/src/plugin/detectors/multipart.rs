//! SC7.c `multipart-meta`: a file part's `filename="…"`
//! (`body.multipart.filename`) and its `Content-Type` value
//! (`body.multipart.type`), named by the part's `name` (plan §8). Only
//! parts with a quoted `filename` count; a part body that merely mentions
//! one is no point. Payloads are placed with [`Encoding::PartHeader`], so
//! they can never close the quoted parameter or add a header line.

use crate::http::{HttpMessage, Span};
use crate::insertion::{Context, DiscoverOptions, Encoding};
use crate::plugin::scanner::{DetectedPoint, MAX_DETECTED_POINTS};

use super::{body_usable, leaf_round_trips};

/// The file-metadata points of `msg`.
pub(crate) fn detect(msg: &HttpMessage, _options: DiscoverOptions) -> Vec<DetectedPoint> {
    if !body_usable(msg) {
        return Vec::new();
    }
    let parsed = msg.parsed();
    let tokens;
    let multipart = match &parsed.multipart {
        Some(mp) => mp,
        None => {
            tokens = msg.body_tokens();
            match &tokens.multipart {
                Some(mp) => mp,
                None => return Vec::new(),
            }
        }
    };
    let buf = msg.as_bytes();
    let mut out = Vec::new();
    for (i, part) in multipart.parts.iter().enumerate() {
        if out.len() + 2 > MAX_DETECTED_POINTS {
            break;
        }
        let Some(filename) = part.filename else {
            continue;
        };
        // `filename="…"` only (not the RFC 5987 `filename*` form).
        let quoted = filename.start > 0
            && buf.get(filename.start - 1) == Some(&b'"')
            && buf.get(filename.end) == Some(&b'"');
        if !quoted {
            continue;
        }
        let name = part.name.map_or_else(
            || format!("part[{i}]"),
            |n| String::from_utf8_lossy(msg.span_bytes(n)).into_owned(),
        );
        // A value that would not re-encode to its own bytes is left alone.
        let round_trips = |s: Span| leaf_round_trips(&Encoding::PartHeader, msg.span_bytes(s));
        if round_trips(filename) {
            out.push(
                DetectedPoint::new(filename, Context::BodyMultipartFilename, name.clone())
                    .with_encoding(Encoding::PartHeader),
            );
        }
        if let Some(ctype) = part
            .content_type
            .filter(|s: &Span| !s.is_empty() && round_trips(*s))
        {
            out.push(
                DetectedPoint::new(ctype, Context::BodyMultipartType, name)
                    .with_encoding(Encoding::PartHeader),
            );
        }
    }
    out
}
