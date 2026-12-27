//! `referer-leakage` (SR8 record
//! `docs/design/scanner/checks/referer-leakage.md`; medium · firm; key
//! host + referring host + parameter): the `Referer` of a request to one
//! host carries a secret from the query of a page on another, so the second
//! host (and its logs) now holds it.
//!
//! A parameter counts when it is named like a credential **and** its value
//! looks like one, or when its value is a JWT; `?token=1` and
//! `?session=building-reliable-systems` are quiet. `credentials-in-url`
//! leaves exactly the leaks reported here alone and reports the others.
//!
//! The page has to be in scope. The runner answers for the receiving host
//! only, so the page is asked about here: a secret that somebody else's site
//! puts in its URLs is not the project's finding (SCANNER-1).
//!
//! The receiving host may be out of scope (SR8.a, user decision 2026-12-23):
//! this is the one check that declares it reads such a row
//! ([`Native::reads_third_party`]), and the runner hands it only those whose
//! `Referer` is in scope. That issue is filed under the page, with the third
//! party as its item, and names the third party before the parameter: the
//! parameter's name can be any length.

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};
use crate::scope::NormHost;

use super::super::{util, MAX_KEYS_PER_ROW};
use super::{credentials_in_url, jwt, password_in_get, Native};

/// The check.
pub(super) fn check() -> Native {
    Native::new("referer-leakage", "Secret leaked in a Referer", judge)
        .reads_third_party(judge_third_party)
}

/// One secret a cross-host `Referer` carries.
pub(super) struct Leak {
    /// The host the page was on.
    from: String,
    /// The parameter, decoded and lower-cased.
    pub(super) name: String,
    confidence: f64,
    /// The pair's name.
    name_span: Span,
}

/// The secrets the first `Referer` of `input` carries to another host, one
/// for each name: what [`judge`] reports, no more than the runner books for
/// one row.
pub(super) fn leaks(input: &PassiveInput<'_>) -> Vec<Leak> {
    let Some(h) = util::first(input.request, "referer") else {
        return Vec::new();
    };
    let Some((query, off)) = util::query_of(h.value) else {
        return Vec::new();
    };
    if input.names_page_out_of_scope(h.value) {
        return Vec::new();
    }
    let Some(from) = util::url_host(&String::from_utf8_lossy(h.value)) else {
        return Vec::new();
    };
    if one_spelling(&from) == one_spelling(&input.target.host) {
        return Vec::new();
    }
    let base = h.value_span.start + off;
    let mut names: Vec<String> = Vec::new();
    util::pairs(query)
        .into_iter()
        .filter_map(|p| {
            let name = String::from_utf8_lossy(&util::percent_decode(&p.name)).to_ascii_lowercase();
            let value = util::percent_decode(&p.value);
            let confidence = secret(&name, &value)?;
            // A repeated name is the same issue.
            if names.len() >= MAX_KEYS_PER_ROW || names.contains(&name) {
                return None;
            }
            names.push(name.clone());
            Some(Leak {
                from: from.clone(),
                name,
                confidence,
                name_span: Span::new(base + p.span.start, base + p.value_span.start),
            })
        })
        .collect()
}

/// `host` as the scope compares it (lower case, no final dot, one form per
/// address); a host the scope cannot read stays as it is, in lower case.
fn one_spelling(host: &str) -> String {
    NormHost::parse(host).map_or_else(|_| host.to_ascii_lowercase(), |h| h.text())
}

/// The most characters of a parameter's name a title or a detail shows.
const MAX_NAME_CHARS: usize = 64;

/// `name` cut with `…` to [`MAX_NAME_CHARS`]: whoever made the link chose it,
/// and the rest of the sentence has to stay in view.
fn shown(name: &str) -> String {
    let mut cut: String = name.chars().take(MAX_NAME_CHARS).collect();
    if cut.len() < name.len() {
        cut.push('…');
    }
    cut
}

/// How sure it is that `name=value` is a secret; `None` when it is not one.
fn secret(name: &str, value: &[u8]) -> Option<f64> {
    if jwt::holds_token(value) {
        return Some(0.85);
    }
    if password_in_get::password_name(name) {
        return (value.len() >= 6).then_some(0.75);
    }
    if !credentials_in_url::NAMES.contains(&name) || !looks_random(value) {
        return None;
    }
    // A bare `token` may be a form's anti-CSRF token.
    Some(if name == "token" { 0.5 } else { 0.75 })
}

/// True for a random-looking value that is not words: a slug
/// (`top-10-reliable-systems`), a sentence or a camel-case name has entropy
/// enough, but every part of it is a word or a number.
fn looks_random(value: &[u8]) -> bool {
    if !util::high_entropy(value) {
        return false;
    }
    let word = |part: &[u8]| {
        // Capitals only where a word starts: never two in a row.
        part.iter().all(u8::is_ascii_alphabetic)
            && (part.iter().all(u8::is_ascii_uppercase)
                || !part
                    .windows(2)
                    .any(|w| w[0].is_ascii_uppercase() && w[1].is_ascii_uppercase()))
    };
    let parts: Vec<&[u8]> = value
        .split(|b| matches!(b, b'-' | b'_' | b'.' | b' ' | b'/' | b',' | b':'))
        .filter(|p| !p.is_empty())
        .collect();
    // One run of digits is an id; numbers between words are not.
    let has_word = parts.iter().any(|p| word(p));
    !(has_word
        && parts
            .iter()
            .all(|p| word(p) || (p.len() <= 4 && p.iter().all(u8::is_ascii_digit))))
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let host = &input.target.host;
    leaks(input)
        .into_iter()
        .map(|l| {
            let name = shown(&l.name);
            PassiveHit::new(
                format!("`{name}` leaked to another host in a Referer"),
                Severity::Medium,
                l.confidence,
            )
            .detail(format!(
                "A page on {} had `{name}` in its URL, and the browser sent that URL to {host} in the Referer header. Keep secrets out of URLs and send a Referrer-Policy that drops the query. The value is not recorded.",
                l.from
            ))
            .span(FindingSide::Request, l.name_span)
            .item(format!("{}:{}", l.from, l.name))
        })
        .collect()
}

/// [`judge`] for a receiving host out of scope: the issue belongs to the
/// page, so what tells two of its leaks apart is who received which name.
/// The receiver comes first: it is the one thing the page's entry does not
/// say. Its port is named when it is not the usual one (the scope may leave
/// out a single port of a host).
fn judge_third_party(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let host = one_spelling(&input.target.host);
    let receiver = input.target.authority().to_ascii_lowercase();
    leaks(input)
        .into_iter()
        .map(|l| {
            let name = shown(&l.name);
            PassiveHit::new(
                format!("Referer leaked to {receiver}: {name}"),
                Severity::Medium,
                l.confidence,
            )
            .detail(format!(
                "{receiver}, out of scope when this was seen, received `{name}` in a Referer header: a page on {} had it in its URL. Keep secrets out of URLs and send a Referrer-Policy that drops the query. The value is not recorded.",
                l.from
            ))
            .span(FindingSide::Request, l.name_span)
            .item(format!("to {host}:{}", l.name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_not_secrets() {
        for v in [
            &b"building-reliable-systems"[..],
            b"Building_Reliable_Systems",
            b"top-10-reliable-systems",
            b"BuildingReliableSystems",
            b"room 12, second floor",
        ] {
            assert!(!looks_random(v), "{}", String::from_utf8_lossy(v));
        }
        for v in [
            &b"0f3a9c27b1e84d65"[..],
            b"550e8400-e29b-41d4-a716-446655440000",
            b"q8Xz1LmN0pR4sT7vW2yA5bC9",
            b"kPzQWxvTRbnMYsdLfGhj",
            b"8302946175028364",
        ] {
            assert!(looks_random(v), "{}", String::from_utf8_lossy(v));
        }
    }
}
