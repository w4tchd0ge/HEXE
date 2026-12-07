//! `csp-weak` (plan §5; low · firm): an enforcing Content-Security-Policy
//! whose script sources allow `'unsafe-inline'` (without a nonce or hash,
//! which make browsers ignore it), `*`, `data:` or `http:`. Several
//! policies (several headers, or a comma list) all apply, so scripts are
//! weakly restricted only when every policy that restricts them is weak.

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The check.
pub(super) fn check() -> Native {
    Native::new("csp-weak", "Weak Content-Security-Policy", judge)
}

/// One policy's script sources: (token, span) pairs.
type Sources = Vec<(String, Span)>;

/// The effective script sources of each policy in `value` (at `base`):
/// `script-src`, else `default-src`; `None` for a policy that sets neither.
fn policies(value: &[u8], base: usize) -> Vec<Option<Sources>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for policy in value.split(|b| *b == b',') {
        let mut script: Option<Sources> = None;
        let mut default: Option<Sources> = None;
        let mut dstart = start;
        for directive in policy.split(|b| *b == b';') {
            let mut tokens: Sources = Vec::new();
            let mut i = 0usize;
            while i < directive.len() {
                while i < directive.len() && directive[i].is_ascii_whitespace() {
                    i += 1;
                }
                let s = i;
                while i < directive.len() && !directive[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i > s {
                    let t = String::from_utf8_lossy(&directive[s..i]).to_ascii_lowercase();
                    tokens.push((t, Span::new(base + dstart + s, base + dstart + i)));
                }
            }
            dstart += directive.len() + 1;
            let Some((name, _)) = tokens.first() else {
                continue;
            };
            let srcs: Sources = tokens.iter().skip(1).cloned().collect();
            match name.as_str() {
                "script-src" if script.is_none() => script = Some(srcs),
                "default-src" if default.is_none() => default = Some(srcs),
                _ => {}
            }
        }
        start += policy.len() + 1;
        out.push(script.or(default));
    }
    out
}

/// The weak source of a policy, if it is weak.
fn weakness(srcs: &Sources) -> Option<&(String, Span)> {
    let mitigated = srcs.iter().any(|(t, _)| {
        t.starts_with("'nonce-")
            || t.starts_with("'sha256-")
            || t.starts_with("'sha384-")
            || t.starts_with("'sha512-")
            || t == "'strict-dynamic'"
    });
    srcs.iter().find(|(t, _)| {
        (t == "'unsafe-inline'" && !mitigated)
            || t == "*"
            || t == "data:"
            || t == "http:"
            || t == "http://*"
    })
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let mut restricting = 0usize;
    let mut weak: Vec<(String, Span)> = Vec::new();
    for h in util::lines(resp, "content-security-policy") {
        for srcs in policies(h.value, h.value_span.start).into_iter().flatten() {
            restricting += 1;
            match weakness(&srcs) {
                Some(w) => weak.push(w.clone()),
                None => return Vec::new(),
            }
        }
    }
    if restricting == 0 || weak.is_empty() {
        return Vec::new();
    }
    let what: Vec<&str> = weak.iter().map(|(t, _)| t.as_str()).collect();
    let mut hit =
        PassiveHit::new("Weak Content-Security-Policy", Severity::Low, 0.75).detail(format!(
        "The policy lets scripts run from weak sources ({}): it does not stop injected scripts.",
        what.join(", ")
    ));
    for (_, span) in weak {
        hit = hit.span(FindingSide::Response, span);
    }
    vec![hit]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weak(v: &str) -> Vec<Option<String>> {
        policies(v.as_bytes(), 0)
            .into_iter()
            .map(|p| p.and_then(|s| weakness(&s).map(|w| w.0.clone())))
            .collect()
    }

    #[test]
    fn script_src_falls_back_to_default_src() {
        assert_eq!(weak("default-src 'self' data:"), [Some("data:".to_owned())]);
        assert_eq!(weak("default-src 'self'; img-src *"), [None]);
        assert_eq!(
            weak("script-src 'unsafe-inline' 'nonce-x'"),
            [None],
            "a nonce mitigates"
        );
        assert!(policies(b"img-src 'self'", 0)[0].is_none());
    }
}
