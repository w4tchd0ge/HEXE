//! The whole fixture catalogue: every SC1 check (plan §4), every SC2
//! passive check (plan §5) and every SC3 out-of-band check (plan §6), in
//! plan order.

use crate::checks;
use crate::fixture::Fixture;
use crate::passive::PassiveFixture;

/// The SC2 passive checks (plan §5 table order).
pub const PASSIVE_CHECKS: &[&str] = &[
    "hsts-missing",
    "hsts-weak",
    "csp-missing",
    "csp-weak",
    "framing-missing",
    "referrer-policy-missing",
    "content-sniffing-allowed",
    "permissions-policy-missing",
    "http-no-https-redirect",
    "mixed-content-observed",
    "cookie-flags",
    "cookie-domain-broad",
    "cookie-prefix-violation",
    "cookie-sent-over-http",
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
    "serialized-object-observed",
    "debug-page",
    "viewstate-without-mac",
    "referer-leakage",
    "csv-formula-cell",
    "private-jwk-in-response",
    "password-over-http",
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

/// The SC3 out-of-band checks (plan §6).
pub const SC3_CHECKS: &[&str] = &[
    "external-interaction",
    "blind-injection-oast",
    "rendered-fetch",
    "mail-interaction",
    "canary-oracle",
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
    v.extend(checks::sc3::all());
    v.extend(checks::structural::all());
    v.extend(checks::sc5::all());
    v.extend(checks::sc6::all());
    v.extend(checks::sc7::all());
    v.extend(checks::sr2::all());
    v.extend(checks::sr3::all());
    v.extend(checks::sr3_xpath::all());
    v.extend(checks::sr3_crlf::all());
    v.extend(checks::sr3_deser::all());
    v.extend(checks::sr3_ssti::all());
    v.extend(checks::sr3_ssti_error::all());
    v.extend(checks::sr4_gql::all());
    v.extend(checks::sr4_negative::all());
    v.extend(checks::sr4_ssrf::all());
    v.extend(checks::sr4_xxe::all());
    v.extend(checks::sr4_wcd::all());
    v
}

/// The SC7 detector checks (plan §8).
pub use checks::sc7::SC7_CHECKS;

/// The SR2 safe host/URL surface checks (roadmap §5 M2).
pub use checks::sr2::SR2_CHECKS;

/// The SR3 injection signal family (roadmap §5 M3).
pub use checks::sr3::SR3_CHECKS;

#[test]
fn every_sr3_check_is_catalogued_with_tp_and_twin() {
    let all = all();
    for c in SR3_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
        assert!(
            !SC1_CHECKS.contains(c)
                && !PASSIVE_CHECKS.contains(c)
                && !SC4_CHECKS.contains(c)
                && !SC5_CHECKS.contains(c)
                && !SC6_CHECKS.contains(c)
                && !SC7_CHECKS.contains(c)
                && !SR2_CHECKS.contains(c),
            "{c}: id clash"
        );
        assert_ne!(
            crate::fixture::budget(c),
            usize::MAX,
            "{c}: no stated budget"
        );
    }
}

#[test]
fn every_sr2_check_is_catalogued_with_tp_and_twin() {
    let all = all();
    for c in SR2_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
        assert!(
            !SC1_CHECKS.contains(c)
                && !PASSIVE_CHECKS.contains(c)
                && !SC4_CHECKS.contains(c)
                && !SC5_CHECKS.contains(c)
                && !SC6_CHECKS.contains(c)
                && !SC7_CHECKS.contains(c),
            "{c}: id clash"
        );
        assert_ne!(
            crate::fixture::budget(c),
            usize::MAX,
            "{c}: no stated budget"
        );
    }
}

#[test]
fn every_sc7_check_is_catalogued_with_tp_and_twin() {
    let all = all();
    for c in SC7_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
        assert!(
            !SC1_CHECKS.contains(c)
                && !PASSIVE_CHECKS.contains(c)
                && !SC4_CHECKS.contains(c)
                && !SC5_CHECKS.contains(c)
                && !SC6_CHECKS.contains(c),
            "{c}: id clash"
        );
        assert_ne!(
            crate::fixture::budget(c),
            usize::MAX,
            "{c}: no stated budget"
        );
    }
}

/// The SC6 race and rate checks (plan §7).
pub use checks::sc6::SC6_CHECKS;

#[test]
fn every_sc6_check_is_catalogued_with_tp_and_twin() {
    let all = all();
    for c in SC6_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
        assert!(
            !SC1_CHECKS.contains(c)
                && !PASSIVE_CHECKS.contains(c)
                && !SC4_CHECKS.contains(c)
                && !SC5_CHECKS.contains(c),
            "{c}: id clash"
        );
        assert_ne!(
            crate::fixture::budget(c),
            usize::MAX,
            "{c}: no stated budget"
        );
    }
}

/// The SC5 checks (plan §7).
pub use checks::sc5::SC5_CHECKS;

#[test]
fn every_sc5_check_is_catalogued_with_tp_and_twin() {
    let all = all();
    for c in SC5_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
        assert!(
            !SC1_CHECKS.contains(c) && !PASSIVE_CHECKS.contains(c) && !SC4_CHECKS.contains(c),
            "{c}: id clash"
        );
        assert_ne!(
            crate::fixture::budget(c),
            usize::MAX,
            "{c}: no stated budget"
        );
    }
}

/// The SC4 structural-point checks (plan §7).
pub use checks::structural::SC4_CHECKS;

#[test]
fn every_sc4_check_is_catalogued_with_tp_and_twin() {
    let all = all();
    for c in SC4_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
        assert!(
            !SC1_CHECKS.contains(c) && !PASSIVE_CHECKS.contains(c),
            "{c}: id clash"
        );
        assert_ne!(
            crate::fixture::budget(c),
            usize::MAX,
            "{c}: no stated budget"
        );
    }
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

#[test]
fn every_sc3_check_is_catalogued() {
    let all = all();
    for c in SC3_CHECKS {
        for case in [crate::fixture::Case::Tp, crate::fixture::Case::Twin] {
            assert!(
                all.iter().any(|f| f.check == *c && f.case == case),
                "{c}: no {case:?} fixture"
            );
        }
        assert!(!SC1_CHECKS.contains(c), "{c} is also an SC1 check");
        assert!(!PASSIVE_CHECKS.contains(c), "{c} is also a passive check");
        assert!(
            crate::fixture::budget(c) != usize::MAX,
            "{c}: no stated budget"
        );
    }
}

/// The SC3 checks are built-ins (fails `unknown check` until SC3 ships them).
#[test]
fn every_sc3_check_is_a_builtin() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    let missing: Vec<&str> = SC3_CHECKS
        .iter()
        .copied()
        .filter(|c| reg.get(c).is_none())
        .collect();
    assert!(missing.is_empty(), "unknown check: {missing:?}");
}
