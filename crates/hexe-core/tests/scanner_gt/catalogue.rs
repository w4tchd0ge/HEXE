//! The whole fixture catalogue: every SC1 check (plan §4) and every SC2
//! passive check (plan §5), in plan order.

use crate::checks;
use crate::fixture::Fixture;
use crate::passive::PassiveFixture;

/// The SC2 passive checks (plan §5 table order).
pub const PASSIVE_CHECKS: &[&str] = &[
    "hsts-missing",
    "csp-missing",
    "csp-weak",
    "framing-missing",
    "referrer-policy-missing",
    "http-no-https-redirect",
    "cookie-flags",
    "cookie-domain-broad",
    "cookie-prefix-violation",
    "cors-reflected-origin",
    "cors-null-origin",
    "cors-wildcard-credentials",
    "cacheable-sensitive",
    "version-banner",
    "error-text-in-traffic",
    "internal-address-disclosure",
    "source-map-reference",
    "directory-listing",
    "secret-in-response",
    "credentials-in-url",
    "jwt-in-query",
    "jwt-weak-claims",
    "basic-auth-over-http",
    "password-in-get",
    "form-without-csrf-token",
    "reflection-inventory",
    "graphql-surface",
    "api-description-exposed",
    "broad-allow",
];

/// Every passive fixture, freshly built.
pub fn passive() -> Vec<PassiveFixture> {
    checks::passive::all()
}

/// The SC1 checks: the 20 shipped built-ins plus the new `time-delay`.
pub const SC1_CHECKS: &[&str] = &[
    "reflected-input",
    "reflection-context",
    "header-reflection",
    "open-redirect",
    "host-injection",
    "error-dialect-sql",
    "error-dialect-xml",
    "error-dialect-template",
    "error-dialect-stacktrace",
    "path-traversal",
    "json-type-confusion",
    "cache-key-candidate",
    "boundary-input",
    "time-blind",
    "time-delay",
    "oob-interaction",
    "session-not-enforced",
    "auth-header-not-enforced",
    "csrf-token-not-validated",
    "origin-not-validated",
    "identifier-enumeration",
];

/// Every catalogued fixture, freshly built (stateful apps start clean).
pub fn all() -> Vec<Fixture> {
    let mut v = Vec::new();
    v.extend(checks::reflection::reflected_input());
    v.extend(checks::reflection::reflection_context());
    v.extend(checks::reflection::header_reflection());
    v.extend(checks::redirect::open_redirect());
    v.extend(checks::redirect::host_injection());
    v.extend(checks::dialect::all());
    v.extend(checks::files::path_traversal());
    v.extend(checks::files::json_type_confusion());
    v.extend(checks::files::cache_key_candidate());
    v.extend(checks::files::boundary_input());
    v.extend(checks::timing::all());
    v.extend(checks::oob::fixtures());
    v.extend(checks::access::all());
    v.extend(checks::adversarial::all());
    v
}

#[test]
fn every_sc1_check_is_catalogued_and_ids_are_unique() {
    let all = all();
    for c in SC1_CHECKS {
        assert!(
            all.iter()
                .any(|f| f.check == *c && f.case == crate::fixture::Case::Tp),
            "{c}: no TP fixture"
        );
    }
    let mut ids: Vec<&str> = all.iter().map(|f| f.id.as_str()).collect();
    ids.sort_unstable();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "duplicate fixture ids");
    // The 20 shipped checks exist; only `time-delay` is new in SC1.
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    for c in SC1_CHECKS.iter().filter(|c| **c != "time-delay") {
        assert!(reg.get(c).is_some(), "shipped check `{c}` is missing");
    }
}

#[test]
fn every_passive_check_is_catalogued_and_ids_are_unique() {
    let all = passive();
    for c in PASSIVE_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
    }
    for f in &all {
        assert!(
            PASSIVE_CHECKS.contains(&f.check),
            "{}: not a plan §5 check",
            f.id
        );
    }
    let mut ids: Vec<&str> = all.iter().map(|f| f.id.as_str()).collect();
    ids.sort_unstable();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "duplicate passive fixture ids");
    // No passive id collides with an active check.
    for c in PASSIVE_CHECKS {
        assert!(!SC1_CHECKS.contains(c), "{c} is also an active check");
    }
}
