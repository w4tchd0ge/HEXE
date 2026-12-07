//! The CORS checks (plan §5, §17.7): `cors-reflected-origin` (medium · firm;
//! key host + path template), `cors-null-origin` (medium · firm) and
//! `cors-wildcard-credentials` (info · certain). Each needs
//! `Access-Control-Allow-Credentials: true`: without it a browser never
//! sends cookies along, so the allowed origin reads nothing private.

use crate::findings::Severity;
use crate::http::HttpMessage;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util::{self, HeaderLine};
use super::Native;

/// `cors-reflected-origin`.
pub(super) fn reflected_origin() -> Native {
    Native::new(
        "cors-reflected-origin",
        "CORS reflects the request origin with credentials",
        judge_reflected,
    )
}

/// What one exchange shows of a reflection (plan §19: a lead; seeing one
/// origin reflected does not show that any origin is).
const ONE_EXCHANGE: f64 = 0.55;

/// `cors-null-origin`.
pub(super) fn null_origin() -> Native {
    Native::new(
        "cors-null-origin",
        "CORS allows the null origin with credentials",
        judge_null,
    )
}

/// `cors-wildcard-credentials`.
pub(super) fn wildcard_credentials() -> Native {
    Native::new(
        "cors-wildcard-credentials",
        "CORS wildcard with credentials",
        judge_wildcard,
    )
}

/// The response's ACAO and ACAC lines when credentials are allowed.
fn credentialed(resp: &HttpMessage) -> Option<(HeaderLine<'_>, HeaderLine<'_>)> {
    let acac = util::first(resp, "access-control-allow-credentials")?;
    if !String::from_utf8_lossy(acac.value)
        .trim()
        .eq_ignore_ascii_case("true")
    {
        return None;
    }
    let acao = util::first(resp, "access-control-allow-origin")?;
    Some((acao, acac))
}

fn judge_reflected(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let Some((acao, acac)) = credentialed(resp) else {
        return Vec::new();
    };
    let Some(origin) = util::first(input.request, "origin") else {
        return Vec::new();
    };
    let sent = String::from_utf8_lossy(origin.value).trim().to_owned();
    let allowed = String::from_utf8_lossy(acao.value).trim().to_owned();
    if sent.is_empty() || sent == "null" || !sent.eq_ignore_ascii_case(&allowed) {
        return Vec::new();
    }
    if input
        .trusted_origins
        .iter()
        .any(|t| t.trim().trim_end_matches('/').eq_ignore_ascii_case(&sent))
    {
        return Vec::new();
    }
    let Some(origin_host) = util::url_host(&sent) else {
        return Vec::new();
    };
    if util::same_or_subdomain(&origin_host, &input.target.host) {
        return Vec::new();
    }
    vec![PassiveHit::new(
        "CORS reflects the request origin with credentials",
        Severity::Medium,
        ONE_EXCHANGE,
    )
    .detail(format!(
        "This response allowed the request's origin ({origin_host}) with credentials. If the server reflects other origins too, a page on another site can read authenticated responses: send one with another Origin to confirm."
    ))
    .span(FindingSide::Response, acao.line)
    .span(FindingSide::Response, acac.line)
    .span(FindingSide::Request, origin.line)
    .per_path()]
}

fn judge_null(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let Some((acao, acac)) = credentialed(resp) else {
        return Vec::new();
    };
    if !String::from_utf8_lossy(acao.value)
        .trim()
        .eq_ignore_ascii_case("null")
    {
        return Vec::new();
    }
    vec![PassiveHit::new(
        "CORS allows the null origin with credentials",
        Severity::Medium,
        0.75,
    )
    .detail("A sandboxed iframe or a local file has the origin `null`, so any site can read authenticated responses.")
    .span(FindingSide::Response, acao.line)
    .span(FindingSide::Response, acac.line)]
}

fn judge_wildcard(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let Some((acao, acac)) = credentialed(resp) else {
        return Vec::new();
    };
    if String::from_utf8_lossy(acao.value).trim() != "*" {
        return Vec::new();
    }
    vec![PassiveHit::new(
        "CORS wildcard with credentials",
        Severity::Info,
        0.95,
    )
    .detail("Browsers refuse `*` with credentials, so this is a misconfiguration lead: the server may reflect origins elsewhere.")
    .span(FindingSide::Response, acao.line)
    .span(FindingSide::Response, acac.line)]
}
