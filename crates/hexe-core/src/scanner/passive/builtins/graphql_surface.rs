//! `graphql-surface` (plan §5; info · certain): a GraphQL introspection
//! result (`"__schema":`) or field suggestions ("Did you mean …") in a JSON
//! response's errors: the schema can be read or guessed.

use std::sync::OnceLock;

use regex::bytes::Regex;

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new("graphql-surface", "GraphQL schema exposed", judge)
}

fn patterns() -> Option<&'static (Regex, Regex)> {
    static RE: OnceLock<Option<(Regex, Regex)>> = OnceLock::new();
    RE.get_or_init(|| {
        Some((
            Regex::new(r#""__schema"\s*:\s*\{"#).ok()?,
            Regex::new(r#""errors"\s*:\s*\[[^\]]{0,2048}?Did you mean"#).ok()?,
        ))
    })
    .as_ref()
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    if !util::is_json(resp) {
        return Vec::new();
    }
    let Some((schema, suggest)) = patterns() else {
        return Vec::new();
    };
    let (body, base) = util::body(resp);
    let (title, m) = if let Some(m) = schema.find(body) {
        ("GraphQL introspection enabled", m)
    } else if let Some(m) = suggest.find(body) {
        ("GraphQL field suggestions", m)
    } else {
        return Vec::new();
    };
    // The evidence is the telling part (`"__schema"` / "Did you mean").
    let (start, end) = if title.ends_with("enabled") {
        (m.start(), m.start() + 10)
    } else {
        (m.end() - "Did you mean".len(), m.end())
    };
    vec![PassiveHit::new(title, Severity::Info, 0.95)
        .detail("The GraphQL schema can be read (introspection) or guessed (suggestions).")
        .span(FindingSide::Response, Span::new(base + start, base + end))
        .item(title)]
}
