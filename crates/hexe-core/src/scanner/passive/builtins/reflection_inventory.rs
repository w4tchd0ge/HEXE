//! `reflection-inventory` (plan §5; info · firm; key host + path template +
//! parameter): a request parameter's value (at least six characters, not a
//! common word or a short number) shows up in the response body, as is or
//! URL-encoded. A value the same path's page already showed without it (a
//! constant like a navigation label) is skipped. The inventory feeds the
//! insertion-point dropdown ranking (SC8.c).

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// Shortest value reported.
const MIN_LEN: usize = 6;
/// The most pages remembered (host + path).
const MAX_PAGES: usize = 512;
/// The most body bytes remembered per page.
const PAGE_BYTES: usize = 64 * 1024;

/// Values too common to mean anything.
const COMMON: &[&str] = &[
    "true",
    "false",
    "null",
    "undefined",
    "none",
    "yes",
    "no",
    "on",
    "off",
    "default",
];

/// A remembered page: the query it was asked with and (the start of) its
/// body.
struct Page {
    query: Vec<u8>,
    body: Vec<u8>,
}

/// The check (remembers the last page of each path).
pub(super) fn check() -> Native {
    let pages: Mutex<HashMap<(String, Vec<u8>), Page>> = Mutex::new(HashMap::new());
    Native::new("reflection-inventory", "Input reflected", move |input| {
        judge(input, &pages)
    })
}

fn judge(
    input: &PassiveInput<'_>,
    pages: &Mutex<HashMap<(String, Vec<u8>), Page>>,
) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let req = input.request;
    let Some(line) = req.request_line() else {
        return Vec::new();
    };
    let path = req.span_bytes(line.path).to_vec();
    let query = line
        .target
        .and_then(|t| util::query_of(req.span_bytes(t)).map(|(q, _)| q.to_vec()))
        .unwrap_or_default();
    let (body, base) = util::body(resp);
    let key = (input.target.host.to_ascii_lowercase(), path);
    let mut out = Vec::new();
    {
        let pages = pages.lock().unwrap_or_else(PoisonError::into_inner);
        let before = pages.get(&key);
        for p in util::request_query(req) {
            let value = util::percent_decode(&p.value);
            if value.len() < MIN_LEN {
                continue;
            }
            let text = String::from_utf8_lossy(&value).to_ascii_lowercase();
            if COMMON.contains(&text.as_str())
                || (value.iter().all(u8::is_ascii_digit) && value.len() < 4)
            {
                continue;
            }
            let encoded = util::percent_encode(&value);
            let (at, len, form) = match util::find(body, &value) {
                Some(at) => (at, value.len(), "as is"),
                None => match util::find_ci(body, &encoded) {
                    Some(at) if encoded != value => (at, encoded.len(), "URL-encoded"),
                    _ => continue,
                },
            };
            // The same page showed the value without being asked for it.
            if before.is_some_and(|b| {
                util::find(&b.query, &p.value).is_none() && util::find(&b.body, &value).is_some()
            }) {
                continue;
            }
            let name = String::from_utf8_lossy(&util::percent_decode(&p.name)).into_owned();
            out.push(
                PassiveHit::new(format!("Input reflected: `{name}`"), Severity::Info, 0.75)
                    .detail(format!(
                        "The value of `{name}` comes back in the response body ({form})."
                    ))
                    .span(FindingSide::Request, p.value_span)
                    .span(FindingSide::Response, Span::new(base + at, base + at + len))
                    .item(name)
                    .per_path(),
            );
        }
    }
    let mut pages = pages.lock().unwrap_or_else(PoisonError::into_inner);
    if pages.len() >= MAX_PAGES && !pages.contains_key(&key) {
        pages.clear();
    }
    pages.insert(
        key,
        Page {
            query,
            body: body[..body.len().min(PAGE_BYTES)].to_vec(),
        },
    );
    out
}
