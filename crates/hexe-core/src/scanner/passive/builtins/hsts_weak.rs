//! `hsts-weak` (SR5 record `docs/design/scanner/checks/hsts-weak.md`;
//! info, key host): an observed HTTPS response whose
//! Strict-Transport-Security is present but weak — `max-age` below the
//! OWASP cheat-sheet minimum (one year) or `includeSubDomains` absent.
//! `max-age=0` stays with the `hsts-missing` family ("disabled"); a
//! malformed header (no `max-age`, an unparseable value) is inconclusive
//! and quiet, as is a head cut before the policy can be read.
//!
//! Duplicates: RFC 6797 §6.1 has user agents process only the FIRST STS
//! header field and ignore the rest, so this check judges the first line
//! only, consistently; a comma-combined line (RFC 9110 field combining)
//! splits directives on ',' as well as ';' so the combined form parses
//! like the separate-lines form, the first directive winning.
//!
//! Deviation from the record: its "`includeSubDomains` absent on a host
//! that has subdomains in scope" qualifier cannot be evaluated from
//! [`PassiveInput`] (no scope access), so an absent `includeSubDomains`
//! is reported on any HTTPS host at firm confidence. Natives have no
//! `verify` field, so the record's verify note rides in the detail text.

use crate::findings::Severity;
use crate::net::Scheme;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The OWASP HSTS cheat-sheet minimum `max-age`: one year in seconds.
const MIN_MAX_AGE: u64 = 31_536_000;

/// The check.
pub(super) fn check() -> Native {
    Native::new("hsts-weak", "HSTS present but weak", judge)
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    if input.target.scheme != Scheme::Https {
        return Vec::new();
    }
    let Some(resp) = input.response else {
        return Vec::new();
    };
    // RFC 6797 §6.1: only the first STS header field is processed.
    let Some(h) = util::first(resp, "strict-transport-security") else {
        return Vec::new();
    };
    let Some(policy) = parse_policy(h.value) else {
        // Malformed (no max-age, or an unparseable value): inconclusive.
        return Vec::new();
    };
    if policy.max_age == 0 {
        // "Disabled" belongs to the hsts-missing family.
        return Vec::new();
    }
    let short = policy.max_age < MIN_MAX_AGE;
    let no_subdomains = !policy.include_subdomains;
    if !short && !no_subdomains {
        return Vec::new();
    }
    let mut why = Vec::new();
    if short {
        why.push(format!(
            "max-age={} is below the recommended minimum of {MIN_MAX_AGE} (1 year)",
            policy.max_age
        ));
    }
    if no_subdomains {
        why.push("includeSubDomains is absent, so subdomains are not covered".to_owned());
    }
    // A short max-age is directly observed (certain); a missing
    // includeSubDomains is a judgement call (firm).
    let confidence = if short { 0.9 } else { 0.7 };
    vec![
        PassiveHit::new("HSTS present but weak", Severity::Info, confidence)
            .detail(format!(
                "The HTTPS response sets a weak Strict-Transport-Security policy: {}. Verify: a short max-age can be a deliberate rollout.",
                why.join("; ")
            ))
            .span(FindingSide::Response, h.line),
    ]
}

/// The parsed policy of one STS header value.
struct Policy {
    max_age: u64,
    include_subdomains: bool,
}

/// Parses one STS header value. Directives split on ';' and ',' (comma =
/// RFC 9110 field combining); names case-insensitive; `max-age` tolerates
/// surrounding quotes; the first `max-age` directive wins. `None` when
/// malformed (no `max-age`, or an unparseable value). Panic-free on
/// arbitrary bytes.
fn parse_policy(value: &[u8]) -> Option<Policy> {
    let mut max_age: Option<u64> = None;
    let mut include_subdomains = false;
    for raw in value.split(|b| *b == b';' || *b == b',') {
        let d = raw.trim_ascii();
        if d.is_empty() {
            continue;
        }
        let (name, val) = match d.iter().position(|b| *b == b'=') {
            Some(eq) => (&d[..eq], &d[eq + 1..]),
            None => (d, &[][..]),
        };
        let name = name.trim_ascii();
        if name.eq_ignore_ascii_case(b"max-age") {
            if max_age.is_some() {
                continue; // first directive wins
            }
            let v = trim_quotes(val.trim_ascii());
            let digits = std::str::from_utf8(v).ok()?;
            max_age = Some(digits.parse::<u64>().ok()?);
        } else if name.eq_ignore_ascii_case(b"includesubdomains") {
            include_subdomains = true;
        }
    }
    Some(Policy {
        max_age: max_age?,
        include_subdomains,
    })
}

/// Strips one pair of surrounding double quotes.
fn trim_quotes(b: &[u8]) -> &[u8] {
    if b.len() >= 2 && b[0] == b'"' && b[b.len() - 1] == b'"' {
        &b[1..b.len() - 1]
    } else {
        b
    }
}
