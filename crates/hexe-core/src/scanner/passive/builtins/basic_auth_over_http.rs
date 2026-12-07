//! `basic-auth-over-http` (plan §5; medium · certain): a request over plain
//! HTTP carries `Authorization: Basic` — the password, base64-encoded, in
//! clear text on the wire. The evidence stops before the credential, and
//! the issue's text never holds it.

use crate::findings::Severity;
use crate::http::Span;
use crate::net::Scheme;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "basic-auth-over-http",
        "Basic authentication over HTTP",
        judge,
    )
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    if input.target.scheme != Scheme::Http {
        return Vec::new();
    }
    for h in util::lines(input.request, "authorization") {
        let scheme_len = h
            .value
            .iter()
            .position(u8::is_ascii_whitespace)
            .unwrap_or(h.value.len());
        if !h.value[..scheme_len].eq_ignore_ascii_case(b"basic") {
            continue;
        }
        return vec![PassiveHit::new(
            "Basic authentication over HTTP",
            Severity::Medium,
            0.95,
        )
        .detail("The request sends a user name and password (base64, not encrypted) over plain HTTP.")
        .span(
            FindingSide::Request,
            Span::new(h.line.start, h.value_span.start + scheme_len),
        )];
    }
    Vec::new()
}
