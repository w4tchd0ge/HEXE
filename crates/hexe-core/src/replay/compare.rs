//! How an identity's answer compares with the original one: the same, or
//! different and where. Never a verdict on what that means.

use super::apply::{Item, Place};
use std::collections::BTreeMap;

use crate::http::decode::{decode_body, DecodeLimits};
use crate::http::{HttpMessage, SetCookie};
use crate::matcher::util::body_similarity;

/// Most lines [`mentions`] gives.
pub const MAX_MENTIONS: usize = 32;

/// Where two answers differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Difference {
    /// Another status.
    pub status: bool,
    /// Another `Location`.
    pub location: bool,
    /// Neither has a body here (a `HEAD`, a `304`), and what they say of it
    /// is not the same: `Content-Length` or `Content-Type`.
    pub described: bool,
    /// Another body, with how alike the two are in percent (at most 99).
    pub body: Option<u8>,
}

/// An answer next to the original one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compared {
    /// Status, `Location` and body (decoded) are the same; without a body,
    /// what the headers say of it.
    Same,
    /// They are not.
    Differs(Difference),
    /// The original has no answer to compare with.
    NoOriginal,
    /// One of the two was cut short when it was recorded, and what is there
    /// is the same.
    CutShort,
}

/// Compares `answer` with `original`; the flags say which of them was cut
/// short when it was recorded.
pub fn compare(
    original: Option<(&HttpMessage, bool)>,
    answer: &HttpMessage,
    answer_cut: bool,
) -> Compared {
    let Some((original, original_cut)) = original else {
        return Compared::NoOriginal;
    };
    let limits = DecodeLimits::default();
    let (a, b) = (decode_body(original, &limits), decode_body(answer, &limits));
    // A body over the decoder's cap is not whole here either.
    let a_cut = original_cut || !a.is_complete();
    let b_cut = answer_cut || !b.is_complete();
    let (a, b) = (a.bytes, b.bytes);
    // A cut body goes on: a whole one that is shorter is another one.
    let same_body = match (a_cut, b_cut) {
        (false, false) => a == b,
        (true, false) => b.starts_with(&a),
        (false, true) => a.starts_with(&b),
        (true, true) => a.starts_with(&b) || b.starts_with(&a),
    };
    let cut = a_cut || b_cut;
    let bodiless = original.body().is_empty() && answer.body().is_empty();
    let d = Difference {
        status: original.status_code() != answer.status_code(),
        location: original.header_value("location") != answer.header_value("location"),
        described: bodiless
            && (length(original) != length(answer) || media(original) != media(answer)),
        body: (!same_body).then(|| {
            // Rounded down: 100 would read as the same.
            let pct = (body_similarity(&a, &b) * 100.0).clamp(0.0, 99.0);
            pct as u8
        }),
    };
    if d != Difference::default() {
        Compared::Differs(d)
    } else if cut {
        Compared::CutShort
    } else {
        Compared::Same
    }
}

/// The length an answer without a body gives; none is none.
fn length(m: &HttpMessage) -> Vec<u8> {
    let v = m.header_value("content-length").unwrap_or_default();
    let v = v.trim_ascii();
    let zeros = v.iter().take_while(|b| **b == b'0').count();
    v.get(zeros..).unwrap_or_default().to_vec()
}

fn media(m: &HttpMessage) -> Vec<u8> {
    let v = m.header_value("content-type").unwrap_or_default();
    let v = v.iter().filter(|b| !b.is_ascii_whitespace());
    v.map(u8::to_ascii_lowercase).collect()
}

/// What a cookie line of an answer does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sets {
    Value,
    Deleted,
}

/// What else differs between two answers, in words. Said and never a
/// difference by itself: a server sets cookies when it likes. At most
/// [`MAX_MENTIONS`].
pub fn mentions(original: &HttpMessage, answer: &HttpMessage) -> Vec<String> {
    let (a, b) = (cookies(original), cookies(answer));
    let mut out = Vec::new();
    let bodiless = original.body().is_empty() && answer.body().is_empty();
    if bodiless && original.header_value("etag") != answer.header_value("etag") {
        out.push("another ETag".to_owned());
    }
    for (name, now) in &b {
        match (a.get(name), now) {
            (Some(was), _) if was == now => {}
            (_, Sets::Deleted) => out.push(format!("deletes {name}")),
            (_, Sets::Value) => out.push(format!("sets {name}")),
        }
    }
    let gone = a.keys().filter(|n| !b.contains_key(*n));
    out.extend(gone.map(|n| format!("leaves {n} alone")));
    out.truncate(MAX_MENTIONS);
    out
}

/// The cookies `m` sets or deletes; the last line of a name counts.
fn cookies(m: &HttpMessage) -> BTreeMap<String, Sets> {
    let one = |c: &SetCookie| {
        let empty = c.pair.value.is_none_or(|v| v.is_empty());
        let over = c.attributes.iter().any(|a| {
            let name = m.span_text(a.name).to_ascii_lowercase();
            let value = a.value.map(|v| m.span_text(v)).unwrap_or_default();
            match name.as_str() {
                "max-age" => value.starts_with('-') || value.trim_start_matches('0').is_empty(),
                // Servers delete with a date long gone, mostly 1970.
                "expires" => value
                    .split([' ', '-'])
                    .filter(|w| w.len() == 4)
                    .filter_map(|w| w.parse::<u16>().ok())
                    .any(|year| year < 2020),
                _ => false,
            }
        });
        let what = if empty || over {
            Sets::Deleted
        } else {
            Sets::Value
        };
        // A cookie that is only a value is not told by it.
        let name = m.span_text(c.pair.name);
        let item = match c.pair.value {
            Some(v) => Item::named(Place::Cookie, name.trim(), m.span_bytes(v)),
            None => Item::unnamed(Place::Cookie, name.len()),
        };
        (item.to_string(), what)
    };
    m.set_cookies().iter().map(one).collect()
}
