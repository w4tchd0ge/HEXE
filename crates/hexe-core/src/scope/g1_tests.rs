//! QA review [G1]: rules made from site map items (literal hosts, exact
//! subtrees) and excludes holding for tools while no include exists.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;

use super::*;
use crate::tools::{Decision, TargetPolicy, ToolTarget};

#[test]
fn literal_hosts_are_never_patterns() {
    for hostile in [
        "*",
        "",
        " ",
        "*.com",
        "re:.*",
        "10.0.0.0/8",
        "a b",
        "[::1",
        "a/b",
    ] {
        assert!(HostMatcher::literal(hostile).is_err(), "{hostile:?}");
        // The spec parser would have widened them.
        if let Ok(m) = hostile.parse::<HostMatcher>() {
            assert!(!matches!(m, HostMatcher::Exact(_) | HostMatcher::Ip(_)));
        }
    }
    assert_eq!(
        HostMatcher::literal("Shop.Test.").unwrap(),
        HostMatcher::Exact("shop.test".into())
    );
    assert_eq!(
        HostMatcher::literal("[::1]").unwrap().to_string(),
        "::1",
        "IPv6, brackets or not"
    );
    assert_eq!(HostMatcher::literal("::1").unwrap().to_string(), "::1");
    assert_eq!(
        HostMatcher::literal("::ffff:10.0.0.1").unwrap().to_string(),
        "10.0.0.1"
    );
}

#[test]
fn subtree_is_the_item_and_below_never_a_sibling() {
    let m = PathMatcher::subtree("/api").unwrap();
    for p in ["/api", "/api/", "/api/v1/users"] {
        assert!(m.matches(p), "{p}");
    }
    for p in ["/apiv2", "/api-internal", "/ap", "/", "/x/api"] {
        assert!(!m.matches(p), "{p}");
    }
    // Directory index items are prefixes; the root is any path.
    assert_eq!(
        PathMatcher::subtree("/a/").unwrap(),
        PathMatcher::Prefix("/a/".into())
    );
    assert_eq!(PathMatcher::subtree("/").unwrap(), PathMatcher::Any);
    assert_eq!(PathMatcher::subtree("").unwrap(), PathMatcher::Any);
    // Views show the root again (target.md: `/api (subtree)`).
    for root in ["/api", "/a.b/c-d", "/~u/$x(1)", "/é/ü"] {
        let m = PathMatcher::subtree(root).unwrap();
        let back = m.subtree_root().unwrap_or_else(|| panic!("{m}"));
        assert_eq!(PathMatcher::subtree(&back).unwrap(), m, "{root}");
    }
    assert_eq!(
        PathMatcher::subtree("/api")
            .unwrap()
            .subtree_root()
            .as_deref(),
        Some("/api")
    );
    for other in ["re:/api.*", "re:/api(/.*)?x", "re:/a.i(/.*)?", "/api"] {
        let m: PathMatcher = other.parse().unwrap();
        assert_eq!(m.subtree_root(), None, "{other}");
    }
    assert_eq!(PathMatcher::Any.subtree_root(), None);
    // Escapes are normalised, not refused.
    assert!(PathMatcher::subtree("/%7euser")
        .unwrap()
        .matches("/~user/x"));
    // Paths whose segments normalise away are refused, not widened.
    for odd in [
        "/x/..",
        "/x/../admin",
        "/./a",
        "/a//b",
        "/a\\b",
        "/%2e%2e/a",
        "*",
        "http://evil.test/",
        "/a?b",
        "/a\n",
    ] {
        assert!(PathMatcher::subtree(odd).is_err(), "{odd:?}");
        assert!(PathMatcher::canonical_node_path(odd).is_err(), "{odd:?}");
    }
}

proptest! {
    /// Regex metacharacters in a path are literal: the rule matches the
    /// path and its subtree and nothing that only matches as a pattern.
    #[test]
    fn subtree_escapes_metacharacters(
        seg in "[a-z.+*?()\\[\\]{}|^$\\\\-]{1,8}",
        tail in "[a-z]{0,4}",
        other in "[a-z]{1,8}",
    ) {
        let path = format!("/{seg}");
        let Ok(norm) = PathMatcher::canonical_node_path(&path) else {
            return Ok(());
        };
        let m = PathMatcher::subtree(&path).unwrap();
        prop_assert!(m.matches(&norm));
        let below = format!("{norm}/{tail}");
        prop_assert!(m.matches(&below));
        let sibling = format!("{norm}{other}");
        prop_assert!(!m.matches(&sibling));
        // The path with its metacharacters swapped for a letter matches
        // only if there were none.
        let decoy: String = norm
            .char_indices()
            .map(|(i, c)| if i == 0 || c.is_ascii_alphanumeric() { c } else { 'x' })
            .collect();
        prop_assert_eq!(m.matches(&decoy), decoy == norm);
    }
}

/// Tools and Ritual use the real scope, where an excluded host is
/// denied with or without include rules (as the app's reading, T1, puts
/// it out of scope).
#[test]
fn excludes_deny_tools_without_any_include_rule() {
    let scope = Scope::new()
        .exclude(ScopeRule::host("prod.example").unwrap())
        .exclude(ScopeRule::host("10.0.0.0/24").unwrap())
        .exclude(ScopeRule::default().with_path("/logout").unwrap());
    assert!(scope.is_empty(), "no include rule");
    let shared = SharedScope::new(scope.clone());
    for policy in [&scope as &dyn TargetPolicy, &shared] {
        assert_eq!(policy.check("prod.example"), Decision::Denied);
        assert_eq!(policy.check("PROD.example."), Decision::Denied);
        assert_eq!(policy.check("10.0.0.7"), Decision::Denied);
        assert_eq!(policy.check("10.0.0.0/16"), Decision::Denied);
        assert_eq!(policy.check("other.example"), Decision::NeedsConfirmation);
        for t in [
            "https://prod.example/x",
            "https://user@prod.example:8443/",
            "prod.example",
        ] {
            let target = ToolTarget::parse(t).unwrap();
            assert_eq!(check_tool_target(policy, &target), Decision::Denied, "{t}");
        }
    }
    // Disabled includes do not change that.
    let with_off = scope
        .clone()
        .include(ScopeRule::host("prod.example").unwrap().enabled(false));
    assert_eq!(with_off.check("prod.example"), Decision::Denied);
    // Nor does an include of the same host: exclude wins.
    let both = scope.include(ScopeRule::host("prod.example").unwrap());
    assert_eq!(both.check("prod.example"), Decision::Denied);
}

/// target.md T1: the app's reading. With no enabled include, every URL no
/// enabled exclude matches is in scope; with one, it is `is_in_scope`.
#[test]
fn in_scope_or_everything_applies_excludes_without_includes() {
    fn url(s: &str) -> UrlParts<'_> {
        UrlParts::parse(s).unwrap()
    }
    let none = Scope::new();
    assert!(none.has_no_enabled_rule());
    assert!(none.in_scope_or_everything(&url("https://any.example/x")));
    assert!(!none.is_in_scope(&url("https://any.example/x")));
    let excl = Scope::new()
        .exclude(ScopeRule::default().with_path("/admin").unwrap())
        .exclude(ScopeRule::host("prod.example").unwrap());
    assert!(!excl.has_no_enabled_rule());
    for (u, want) in [
        ("https://shop.test/", true),
        ("https://shop.test/admin", false),
        ("https://shop.test/admin/x", false),
        ("https://shop.test/%61dmin", false),
        ("http://prod.example/", false),
        ("http://PROD.example./a", false),
        ("http://staging.example/a", true),
    ] {
        assert_eq!(excl.in_scope_or_everything(&url(u)), want, "{u}");
        assert!(!excl.is_in_scope(&url(u)), "strict: no include");
    }
    // A disabled exclude is no rule; a disabled include is no include.
    let off = Scope::new()
        .include(ScopeRule::host("a.example").unwrap().enabled(false))
        .exclude(
            ScopeRule::default()
                .with_path("/admin")
                .unwrap()
                .enabled(false),
        );
    assert!(off.has_no_enabled_rule());
    assert!(off.in_scope_or_everything(&url("https://b.example/admin")));
    // With an include, the reading is strict.
    let inc = excl.clone().include(ScopeRule::host("shop.test").unwrap());
    for u in [
        "https://shop.test/",
        "https://shop.test/admin",
        "https://x.test/",
    ] {
        assert_eq!(
            inc.in_scope_or_everything(&url(u)),
            inc.is_in_scope(&url(u)),
            "{u}"
        );
    }
    assert!(!inc.in_scope_or_everything(&url("https://x.test/")));
}

/// QA G1: a hostile import (or scope.toml) of many costly regex rules is
/// refused before they are compiled. Each `re:\w{20}` rule took ~1.8 MiB
/// and ~0.1 s (debug) to compile, and a 1 MiB file holds ~30 000 of them.
#[test]
fn rule_counts_are_capped_before_compiling() {
    let many = |n: usize, spec: &str| -> String {
        (0..n)
            .map(|i| format!("[[include]]\nhost = \"{spec}{i}\"\n"))
            .collect()
    };
    let started = crate::test_clock::Work::start();
    let err = Scope::from_toml(&many(MAX_REGEX_RULES + 1, "re:\\\\w{20}x")).unwrap_err();
    assert!(matches!(err, ScopeError::TooManyRules(_)), "{err}");
    assert!(started.cpu() < std::time::Duration::from_secs(2));
    let paths: String = (0..=MAX_REGEX_RULES)
        .map(|i| format!("[[exclude]]\npath = \" re:/x{i}\"\n"))
        .collect();
    assert!(matches!(
        Scope::from_toml(&paths),
        Err(ScopeError::TooManyRules(_))
    ));
    assert!(matches!(
        Scope::from_toml(&many(MAX_RULES + 1, "h")),
        Err(ScopeError::TooManyRules(_))
    ));
    // At the limits: fine.
    let ok = Scope::from_toml(&many(MAX_RULES, "h")).unwrap();
    assert_eq!(ok.include.len(), MAX_RULES);
    assert!(ok.check_limits().is_ok());
    let regexes = Scope::from_toml(&many(MAX_REGEX_RULES, "re:h")).unwrap();
    assert_eq!(regexes.include.len(), MAX_REGEX_RULES);
    assert!(ok
        .clone()
        .include(ScopeRule::host("x").unwrap())
        .check_limits()
        .is_err());
    // Scope-export JSON: every advanced entry is a regex.
    let entries: Vec<String> = (0..1000)
        .map(|i| format!("{{\"enabled\":true,\"host\":\"^h{i}[0-9]+$\"}}"))
        .collect();
    let json = format!(
        "{{\"target\":{{\"scope\":{{\"advanced_mode\":true,\"include\":[{}]}}}}}}",
        entries.join(",")
    );
    let started = crate::test_clock::Work::start();
    assert!(matches!(
        Scope::from_json(&json),
        Err(ScopeError::TooManyRules(_))
    ));
    assert!(
        started.cpu() < std::time::Duration::from_secs(60),
        "{:?}",
        started.cpu()
    );
}
