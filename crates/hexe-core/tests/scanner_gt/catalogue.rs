//! The whole fixture catalogue: every SC1 check (plan §4), in plan order.

use crate::checks;
use crate::fixture::Fixture;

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
