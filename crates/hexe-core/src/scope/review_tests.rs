//! QA review of B6: bypass hunting, cross-API consistency, CIDR edges,
//! Scope-export JSON import hardening and the pass-through hooks.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use proptest::prelude::*;

use super::json::{range_to_cidrs, MAX_PORT_REGEXES};
use super::*;
use crate::proxy::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, ExchangeId, ProxyHooks,
    RequestDecision, ResponseDecision,
};
use crate::test_clock::Work;
use crate::tools::{
    AlwaysAllow, Decision, Ffuf, Nmap, TargetPolicy, ToolOptions, ToolRunner, ToolTarget,
};

fn rule(spec: &str) -> ScopeRule {
    ScopeRule::host(spec).unwrap()
}

fn scope(include: &[&str], exclude: &[&str]) -> Scope {
    Scope {
        include: include.iter().map(|h| rule(h)).collect(),
        exclude: exclude.iter().map(|h| rule(h)).collect(),
    }
}

/// `[v6]` for IPv6 literals, the host itself otherwise.
fn url_host(h: &str) -> String {
    if h.contains(':') {
        format!("[{h}]")
    } else {
        h.to_owned()
    }
}

// ---- 1. host bypasses ---------------------------------------------------------

#[test]
fn host_forms_cannot_dodge_excludes_or_sneak_in() {
    let s = scope(
        &[
            "example.com",
            "*.example.com",
            "10.0.0.0/8",
            "2001:db8::/32",
        ],
        &["admin.example.com", "10.0.0.5", "2001:db8::5"],
    );
    let cases: &[(&str, bool)] = &[
        // case, trailing dot, IDN
        ("http://EXAMPLE.com./", true),
        ("http://example.com../", false),
        ("http://ADMIN.Example.COM./", false),
        ("http://xn--bcher-kva.example.com/", true),
        ("http://bücher.example.com/", false),
        ("http://admin。example.com/", false),
        // wildcard edges
        ("http://xexample.com/", false),
        ("http://example.com.evil/", false),
        ("http://evil-example.com/", false),
        ("http://a.b.example.com/", true),
        // IPv4 spellings
        ("http://10.0.0.5/", false),
        ("http://010.0.0.5/", false),
        ("http://0x0a.0.0.5/", false),
        ("http://0x0a000005/", false),
        ("http://167772165/", false),
        ("http://10.5/", false),
        ("http://10.0.0.5./", false),
        ("http://10.0.0.6/", true),
        // IPv6 forms of 10.0.0.5: mapped is the same host, transition
        // forms are aliases that excludes must also catch
        ("http://[::ffff:10.0.0.5]/", false),
        ("http://[::ffff:a00:5]/", false),
        ("http://[::10.0.0.5]/", false),
        ("http://[64:ff9b::10.0.0.5]/", false),
        ("http://[2002:a00:5::1]/", false),
        ("http://[::ffff:10.0.0.6]/", true),
        // transition forms are not included just because 10/8 is
        ("http://[64:ff9b::10.0.0.6]/", false),
        // bracketed v6, zone ids, unbracketed v6
        ("http://[2001:db8::5]:443/", false),
        ("http://[2001:DB8:0:0::5]/", false),
        ("http://[2001:db8::6]:8443/", true),
        ("http://[2001:db8::6%25eth0]/", false),
        ("http://[fe80::1%eth0]/", false),
        ("http://2001:db8::6/", false),
        ("http://::ffff:10.0.0.6:80/", false),
        ("http://[2001:db8::6/", false),
        ("http://[2001:db8::6]x/", false),
        // userinfo, backslash, whitespace, percent-encoding
        ("http://admin.example.com@example.com/", true),
        ("http://example.com@admin.example.com/", false),
        ("http://a@b@admin.example.com/", false),
        ("http://example.com\\@admin.example.com/", false),
        ("http://example.com#@admin.example.com/", true),
        ("http://exa\tmple.com/", false),
        ("http://example.com\n/", false),
        ("http://%65xample.com/", false),
        ("http://admin%2eexample.com/", false),
        // ports
        ("http://example.com:0/", true),
        ("http://example.com:65536/", false),
        ("http://example.com:080/", true),
        ("http://example.com:+80/", false),
        ("http://example.com:/", true),
        ("http://example.com:8o/", false),
        // schemes
        ("HTTPS://example.com/", true),
        ("ftp://example.com/", false),
        ("http:example.com", false),
        ("http:///example.com", false),
    ];
    let mut bad = Vec::new();
    for (u, want) in cases {
        if s.url_in_scope(u) != *want {
            bad.push(*u);
        }
    }
    assert!(bad.is_empty(), "wrong verdicts: {bad:?}");
}

#[test]
fn url_parts_refuse_unbracketed_ipv6_with_port() {
    assert_eq!(UrlParts::parse("http://::ffff:10.0.0.6:80/"), None);
    assert_eq!(UrlParts::parse("http://2001:db8::1/"), None);
    let p = UrlParts::parse("http://[2001:db8::1]:080/x").unwrap();
    assert_eq!((p.host, p.port, p.path), ("[2001:db8::1]", 80, "/x"));
}

#[test]
fn transition_aliases() {
    let alias = |h: &str| NormHost::parse(h).unwrap().v4_alias();
    let v4 = |s: &str| Some(s.parse::<Ipv4Addr>().unwrap());
    assert_eq!(alias("::10.0.0.5"), v4("10.0.0.5"));
    assert_eq!(alias("64:ff9b::10.0.0.5"), v4("10.0.0.5"));
    assert_eq!(alias("2002:0a00:0005:1234::1"), v4("10.0.0.5"));
    assert_eq!(alias("64:ff9b:1::10.0.0.5"), None);
    assert_eq!(alias("2001:db8::10.0.0.5"), None);
    // Mapped addresses are the IPv4 host itself, not an alias.
    assert_eq!(alias("::ffff:10.0.0.5"), None);
    assert_eq!(alias("10.0.0.5"), None);
    assert_eq!(alias("example.com"), None);
    // Excludes catch aliases in every API; includes never count them.
    let s = scope(&["*"], &["10.0.0.0/24"]);
    for h in ["64:ff9b::a00:7", "::a00:7", "2002:a00:7::"] {
        assert_eq!(s.host_status(h), ScopeStatus::Excluded, "{h}");
        assert_eq!(s.connect_status(h, 443), ScopeStatus::Excluded, "{h}");
        assert_eq!(s.check(h), Decision::Denied, "{h}");
        assert!(!s.url_in_scope(&format!("https://[{h}]/")), "{h}");
    }
    assert_eq!(s.host_status("64:ff9b::b00:7"), ScopeStatus::InScope);
    let only_v4 = scope(&["10.0.0.0/8"], &[]);
    assert_eq!(
        only_v4.host_status("64:ff9b::a00:7"),
        ScopeStatus::OutOfScope
    );
    // Regex excludes see the alias too.
    let re = scope(&["*"], &[r"re:10\.0\.0\.7"]);
    assert_eq!(re.host_status("64:ff9b::a00:7"), ScopeStatus::Excluded);
    assert_eq!(
        re.target_status("64:ff9b::a00:0/120"),
        ScopeStatus::Excluded
    );
}

#[test]
fn path_encodings_cannot_dodge_an_exclude() {
    let s = Scope::new()
        .include(rule("example.com"))
        .exclude(rule("example.com").with_path("/admin").unwrap());
    let excluded = [
        "/public/..%2fadmin",
        "/public/..%2Fadmin",
        "/public/..%5cadmin",
        "/%2fadmin",
        "/x/%252e%252e/admin",
        "/x/%25252e%25252e/admin",
        "/%2561dmin",
        "/public/..;/admin",
        "/public;x=1/..;y=2/admin",
        "/admin;jsessionid=1",
        "/x/%c0%ae%c0%ae/admin",
        "/x/%c0%ae%c0%ae%c0%afadmin",
        "/x/%e0%80%ae%e0%80%ae/admin",
        "/x/%2e%2e%2fadmin",
        "/administrator",
    ];
    let host = |p| s.is_in_scope(&UrlParts::new(Scheme::Https, "example.com", 443, p));
    let slipped: Vec<_> = excluded.iter().filter(|p| host(p)).collect();
    assert!(slipped.is_empty(), "slipped past the exclude: {slipped:?}");
    for p in [
        "/public",
        "/public/%2e%2e%2e/admin",
        "/adm%2Fin",
        "/x;admin",
    ] {
        assert!(host(p), "{p} wrongly excluded");
    }
    // Paths stay case-sensitive (documented; use `re:(?i)…` for IIS).
    assert!(host("/Admin"));
    let ci = Scope::new()
        .include(rule("example.com"))
        .exclude(rule("example.com").with_path("re:(?i)/admin.*").unwrap());
    assert!(!ci.is_in_scope(&UrlParts::new(
        Scheme::Https,
        "example.com",
        443,
        "/ADMIN/x"
    )));
}

#[test]
fn include_paths_hold_in_every_view() {
    let s = Scope::new().include(rule("example.com").with_path("/api").unwrap());
    let ok = |p| s.is_in_scope(&UrlParts::new(Scheme::Https, "example.com", 443, p));
    assert!(ok("/api/x"));
    assert!(ok("/api/v1%2Fx"));
    assert!(ok("/api;v=1/x"));
    assert!(!ok("/api/..%2f..%2fsecret"));
    assert!(!ok("/api/..;/secret"));
    assert!(!ok("/api/%252e%252e/secret"));
}

#[test]
fn lenient_path_view() {
    assert_eq!(lenient_path("/a/..%2fb"), "/b");
    assert_eq!(lenient_path("/a/%252e%252e/b"), "/b");
    assert_eq!(lenient_path("/a/..;/b;c"), "/b");
    assert_eq!(lenient_path("/a%5c..%5cb"), "/b");
    assert_eq!(lenient_path("/%c0%ae%c0%ae/x"), "/x");
    assert_eq!(lenient_path("/a?/../b"), "/a");
    assert_eq!(lenient_path("/a%3f/../b"), "/b");
    // Invalid UTF-8 that is not an overlong ASCII stays replaced, no panic.
    assert_eq!(lenient_path("/%ff%c0"), "/\u{fffd}\u{fffd}");
    assert_eq!(lenient_path("/%c0"), "/\u{fffd}");
    assert_eq!(lenient_path("/%e0%80"), "/\u{fffd}\u{fffd}");
    assert_eq!(lenient_path(""), "/");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Neither path view ever panics, and both start with `/` and contain no
    /// `.`/`..` segment.
    #[test]
    fn path_views_are_resolved(raw in "[/a.;%25c0aefFx\\\\?#]{0,40}") {
        for p in [normalize_path(&raw), lenient_path(&raw)] {
            prop_assert!(p.starts_with('/'));
            prop_assert!(!p.split('/').any(|s| s == "." || s == ".."), "{raw:?} -> {p:?}");
        }
    }

    /// Whatever the encoding tricks, a path one of whose views lands under
    /// `/admin` is never in scope next to an `/admin` exclude.
    #[test]
    fn excluded_path_never_in_scope(
        segs in proptest::collection::vec(
            prop_oneof![
                Just("admin"), Just("x"), Just("."), Just(".."), Just("%2e%2e"),
                Just("..;"), Just("%252e%252e"), Just("%c0%ae%c0%ae"), Just("..%2f"),
                Just("..%5c"), Just(""), Just(";p=1"), Just("%61dmin"),
            ],
            0..8,
        )
    ) {
        let raw = format!("/{}", segs.join("/"));
        let s = Scope::new()
            .include(rule("example.com"))
            .exclude(rule("example.com").with_path("/admin").unwrap());
        let in_scope = s.is_in_scope(&UrlParts::new(Scheme::Http, "example.com", 80, &raw));
        let hits = normalize_path(&raw).starts_with("/admin")
            || lenient_path(&raw).starts_with("/admin");
        prop_assert_eq!(in_scope, !hits, "{}", raw);
    }
}

// ---- 2. consistency across APIs ----------------------------------------------

const SPECS: &[&str] = &[
    "*",
    "example.com",
    "*.example.com",
    "a.example.com",
    r"re:.*\.test",
    r"re:10\.0\.0\.[0-9]+",
    "10.0.0.0/8",
    "10.0.0.5",
    "10.0.0.0/30",
    "::ffff:10.1.0.0/112",
    "0.0.0.0/0",
    "2001:db8::/32",
    "2001:db8::5",
    "64:ff9b::/96",
    "::/0",
];

const HOSTS: &[&str] = &[
    "example.com",
    "a.example.com",
    "b.a.example.com",
    "x.test",
    "10.0.0.5",
    "10.0.0.1",
    "10.1.0.7",
    "11.0.0.1",
    "::ffff:10.0.0.5",
    "64:ff9b::a00:5",
    "::a00:5",
    "2002:a00:5::1",
    "2001:db8::5",
    "2001:db8::6",
    "fe80::1",
];

fn arb_scope() -> impl Strategy<Value = Scope> {
    let rules = || proptest::collection::vec(proptest::sample::select(SPECS), 0..4);
    (rules(), rules()).prop_map(|(i, e)| scope(&i, &e))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// With host-wide rules, every API gives the same verdict for a host.
    #[test]
    fn apis_agree_on_host_wide_rules(s in arb_scope(), host in proptest::sample::select(HOSTS)) {
        let status = s.host_status(host);
        prop_assert_eq!(s.target_status(host), status);
        prop_assert_eq!(s.connect_status(host, 443), status);
        prop_assert_eq!(s.check(host), Decision::from(status));
        let in_scope = status == ScopeStatus::InScope;
        for scheme in ["http", "https"] {
            let u = format!("{scheme}://{}:8080/any/path", url_host(host));
            prop_assert_eq!(s.url_in_scope(&u), in_scope, "{}", u);
        }
        let t = Target::new(Scheme::Https, host, 443);
        prop_assert_eq!(s.target_in_scope(&t, b"/x"), in_scope);
        // A single-address block is the address.
        let ip: Option<IpAddr> = host.parse().ok();
        if let Some(ip) = ip {
            let bits = if ip.is_ipv4() { 32 } else { 128 };
            prop_assert_eq!(s.target_status(&format!("{host}/{bits}")), status, "{}/{}", host, bits);
        }
        // Tool targets: bare host, URL with userinfo, and the runner itself.
        let runner = ToolRunner::default();
        for value in [host.to_owned(), format!("https://u:p@{}:8443/FUZZ", url_host(host))] {
            let tt = ToolTarget::parse(&value).unwrap();
            prop_assert_eq!(check_tool_target(&s, &tt), Decision::from(status), "{}", value);
        }
        let tt = ToolTarget::parse(host).unwrap();
        let p = runner.prepare(&Nmap, &tt, &ToolOptions::default(), &s).unwrap();
        prop_assert_eq!(p.decision(), Decision::from(status));
    }
}

// ---- 3. CIDR math --------------------------------------------------------------

#[test]
fn cidr_prefix_edges() {
    let net = |s: &str| s.parse::<IpNet>();
    assert_eq!(
        net("0.0.0.0/0").unwrap().range(),
        (0xffff_0000_0000, 0xffff_ffff_ffff)
    );
    assert_eq!(net("::/0").unwrap().range(), (0, u128::MAX));
    assert_eq!(
        net("10.1.2.3/32").unwrap().range().0,
        net("10.1.2.3/32").unwrap().range().1
    );
    assert_eq!(net("::1/128").unwrap().range(), (1, 1));
    assert_eq!(net("::ffff:0:0/96").unwrap(), net("0.0.0.0/0").unwrap());
    assert_eq!(
        net("::ffff:10.0.0.0/104").unwrap(),
        net("10.0.0.0/8").unwrap()
    );
    assert_eq!(net("10.255.1.2/8").unwrap().to_string(), "10.0.0.0/8");
    for bad in [
        "10.0.0.0/33",
        "::/129",
        "10.0.0.0/",
        "10.0.0.0/-1",
        "10.0.0.0/ 8",
        "10.0.0.0/+8",
        "10.0.0.0/0x8",
        "10.0.0.0/1000",
        "10.0.0/8",
        "010.0.0.0/8",
        "example.com/8",
        "::1%eth0/128",
    ] {
        assert!(net(bad).is_err(), "{bad} accepted");
    }
    // `::/0` holds all of IPv4 too; `0.0.0.0/0` holds no IPv6.
    let everything = scope(&["::/0"], &[]);
    assert_eq!(everything.target_status("10.0.0.0/8"), ScopeStatus::InScope);
    assert_eq!(everything.target_status("0.0.0.0/0"), ScopeStatus::InScope);
    let v4 = scope(&["0.0.0.0/0"], &[]);
    assert_eq!(v4.target_status("::/0"), ScopeStatus::OutOfScope);
    assert_eq!(v4.target_status("::ffff:0:0/96"), ScopeStatus::InScope);
    let ex = scope(&["::/0"], &["10.0.0.5"]);
    assert_eq!(ex.target_status("::/0"), ScopeStatus::Excluded);
    assert_eq!(ex.target_status("10.0.0.6/31"), ScopeStatus::InScope);
    assert_eq!(ex.target_status("10.0.0.4/31"), ScopeStatus::Excluded);
}

#[test]
fn overlapping_and_partial_blocks() {
    let halves = scope(&["10.0.0.0/9", "10.128.0.0/9"], &[]);
    assert_eq!(halves.target_status("10.0.0.0/8"), ScopeStatus::InScope);
    let gap = scope(&["10.0.0.0/9", "10.128.0.1/32", "10.128.0.2/31"], &[]);
    assert_eq!(gap.target_status("10.0.0.0/8"), ScopeStatus::OutOfScope);
    let nested = scope(&["10.0.0.0/8", "10.1.0.0/16", "10.1.2.3"], &[]);
    assert_eq!(nested.target_status("10.0.0.0/8"), ScopeStatus::InScope);

    let mut partial = scope(&["10.0.0.0/8"], &[]);
    partial
        .exclude
        .push(rule("10.0.0.128/25").with_ports("80").unwrap());
    assert_eq!(
        partial.target_status("10.0.0.0/24"),
        ScopeStatus::OutOfScope
    );
    assert_eq!(partial.target_status("10.0.1.0/24"), ScopeStatus::InScope);
    let wide = scope(&["10.0.0.0/8"], &["10.0.0.128/25"]);
    assert_eq!(wide.target_status("10.0.0.0/24"), ScopeStatus::Excluded);
    assert_eq!(wide.target_status("10.0.0.0/25"), ScopeStatus::InScope);
    assert_eq!(wide.target_status("10.0.0.0/23"), ScopeStatus::Excluded);
    // Path-only excludes do not touch whole hosts or ranges.
    let mut path_only = scope(&["10.0.0.0/8"], &[]);
    path_only
        .exclude
        .push(rule("10.0.0.0/8").with_path("/admin").unwrap());
    assert_eq!(path_only.target_status("10.0.0.0/24"), ScopeStatus::InScope);

    // Transition-form blocks meet an excluded IPv4 address.
    let all = scope(&["*"], &["10.0.0.0/24"]);
    assert_eq!(all.target_status("64:ff9b::/96"), ScopeStatus::Excluded);
    assert_eq!(
        all.target_status("64:ff9b::a00:0/120"),
        ScopeStatus::Excluded
    );
    assert_eq!(
        all.target_status("64:ff9b::a00:100/120"),
        ScopeStatus::InScope
    );
    assert_eq!(all.target_status("2002::/16"), ScopeStatus::Excluded);
    assert_eq!(all.target_status("2002:a00:100::/48"), ScopeStatus::InScope);
    assert_eq!(all.target_status("::/96"), ScopeStatus::Excluded);
    assert_eq!(all.target_status("2001:db8::/32"), ScopeStatus::InScope);
}

#[test]
fn regex_enumeration_cap() {
    assert_eq!(ENUMERATE_LIMIT, 1024);
    let inc = scope(&[r"re:10\.0\.[0-7]\.[0-9]+"], &[]);
    // /22 = 1024 addresses: enumerated, so the regex include counts.
    assert_eq!(inc.target_status("10.0.0.0/22"), ScopeStatus::InScope);
    // /21 = 2048: too big, a regex include never counts.
    assert_eq!(inc.target_status("10.0.0.0/21"), ScopeStatus::OutOfScope);
    let v6 = scope(&[r"re:2001:db8::[0-9a-f]*"], &[]);
    assert_eq!(v6.target_status("2001:db8::/118"), ScopeStatus::InScope);
    assert_eq!(v6.target_status("2001:db8::/117"), ScopeStatus::OutOfScope);
    // A regex exclude makes a too-big block at best OutOfScope.
    let ex = scope(&["10.0.0.0/8"], &[r"re:10\.0\.9\.9"]);
    assert_eq!(ex.target_status("10.0.0.0/22"), ScopeStatus::InScope);
    assert_eq!(ex.target_status("10.0.8.0/22"), ScopeStatus::Excluded);
    assert_eq!(ex.target_status("10.0.0.0/21"), ScopeStatus::OutOfScope);
    // Enumeration stays cheap even with many regex rules.
    let many: Vec<String> = (0..50).map(|i| format!(r"re:10\.9\.{i}\.[0-9]+")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let s = scope(&many, &many);
    let t = Work::start();
    assert_eq!(s.target_status("10.0.0.0/22"), ScopeStatus::OutOfScope);
    assert!(t.cpu() < Duration::from_secs(10));
}

// ---- 4. Scope-export JSON import ----------------------------------------------

#[test]
fn import_rejects_garbage_without_panicking() {
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    let cases = [
        "",
        "null",
        "[]",
        "\"scope\"",
        r#"{"include":{}}"#,
        r#"{"include":[1]}"#,
        r#"{"include":[{"host":{}}]}"#,
        r#"{"include":[{"host":"("}]}"#,
        r#"{"include":[{"host":"a.example","port":"abc("}]}"#,
        r#"{"include":[{"host":"a.example","protocol":"ftp"}]}"#,
        r#"{"include":[{"prefix":"javascript:alert(1)"}]}"#,
        r#"{"include":[{"prefix":"http://"}]}"#,
        r#"{"include":[{"prefix":"http://[::1"}]}"#,
        r#"{"include":[{"host":"10.0.0.9-10.0.0.1"}]}"#,
        r#"{"include":[{"host":"10.0.0.1-::1"}]}"#,
        r#"{"include":[{"host":"a.example","file":"[[["}]}"#,
        &deep,
    ];
    for c in cases {
        assert!(Scope::from_json(c).is_err(), "{c:.60} accepted");
    }
    // A numeric host is read as a regex rather than refused, never as an IP.
    let s = Scope::from_json(r#"{"include":[{"host":5}]}"#).unwrap();
    assert!(!s.host_in_scope("0.0.0.5"));
}

#[test]
fn exclude_alternation_is_not_mistaken_for_anchored() {
    let s = Scope::from_json(
        r#"{"include":[{"host":"^.*$"}],
            "exclude":[{"host":"^admin\\.|\\.internal$"},
                       {"host":"^a$|^b$","file":"^/x$|^/y"}]}"#,
    )
    .unwrap();
    for h in ["admin.example.com", "x.internal", "admin.x.internal"] {
        assert_eq!(s.host_status(h), ScopeStatus::Excluded, "{h}");
    }
    assert_eq!(s.host_status("example.com"), ScopeStatus::InScope);
    // `^/x$|^/y` read as a substring search also hits `/yz`.
    assert!(!s.url_in_scope("http://a/yz"));
    assert!(s.url_in_scope("http://c/yz"));
    // Export never writes a pseudo-anchored alternation for the source tool to misread.
    let out = Scope::new()
        .include(rule("re:a|b").with_path("re:/x|/y").unwrap())
        .to_json();
    assert!(out.contains(r#""host": "^(?:a|b)$""#), "{out}");
    assert!(out.contains(r#""file": "^(?:/x|/y)$""#), "{out}");
}

#[test]
fn port_regexes_expand_exactly_and_cheaply() {
    let ports = |json: &str, exclude: bool| {
        let s = Scope::from_json(json).unwrap();
        let rules = if exclude { s.exclude } else { s.include };
        rules.first().map(|r| r.port.clone())
    };
    let inc = ports(r#"{"include":[{"host":"a","port":"^(80|443)$"}]}"#, false).unwrap();
    assert_eq!(inc.to_string(), "80,443");
    let inc = ports(r#"{"include":[{"host":"a","port":"8080"}]}"#, false).unwrap();
    assert_eq!(inc.to_string(), "8080");
    let inc = ports(r#"{"include":[{"host":"a","port":"80[0-9]{2}"}]}"#, false).unwrap();
    assert_eq!(inc.to_string(), "8000-8099");
    // Unanchored exclude: substring, so every port containing "80".
    let ex = ports(r#"{"exclude":[{"host":"a","port":"80"}]}"#, true);
    // "80" parses as a plain port spec first.
    assert_eq!(ex.unwrap().to_string(), "80");
    let ex = ports(r#"{"exclude":[{"host":"a","port":"8[0]"}]}"#, true).unwrap();
    for p in [80, 180, 800, 8080, 18000, 65380] {
        assert!(ex.matches(p), "{p}");
    }
    assert!(!ex.matches(8) && !ex.matches(443));
    // A port regex matching nothing drops the entry.
    let s = Scope::from_json(r#"{"include":[{"host":"a","port":"^x$"}]}"#).unwrap();
    assert!(s.include.is_empty());

    // Many entries sharing one regex are expanded once.
    let entries: Vec<String> = (0..2000)
        .map(|i| format!(r#"{{"host":"^h{i}\\.example$","port":"^8[0-9]+$"}}"#))
        .collect();
    let json = format!(r#"{{"include":[{}]}}"#, entries.join(","));
    let t = Work::start();
    let s = Scope::from_json(&json).unwrap();
    assert_eq!(s.include.len(), 2000);
    assert_eq!(s.include[0].host, HostMatcher::Exact("h0.example".into()));
    assert!(t.cpu() < Duration::from_secs(10), "{:?}", t.cpu());
    // Too many distinct regexes are refused instead of stalling.
    let entries: Vec<String> = (0..=MAX_PORT_REGEXES)
        .map(|i| format!(r#"{{"host":"a","port":"^{i}[0-9]?$"}}"#))
        .collect();
    let json = format!(r#"{{"include":[{}]}}"#, entries.join(","));
    let t = Work::start();
    let err = Scope::from_json(&json).unwrap_err();
    assert!(err.to_string().contains("distinct port regexes"), "{err}");
    assert!(t.cpu() < Duration::from_secs(30), "{:?}", t.cpu());
    // Hostile patterns are refused by the size cap or stay linear.
    let hostile = r#"{"include":[{"host":"a","port":"[0-9]{1,5}(?:\\w{1,50}){1,50}"}]}"#;
    assert!(Scope::from_json(hostile).is_err());
}

#[test]
fn ip_ranges_become_minimal_cidrs() {
    let cidrs = |a: &str, b: &str| -> Vec<String> {
        range_to_cidrs(a.parse().unwrap(), b.parse().unwrap())
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(
        cidrs("10.0.0.1", "10.0.0.6"),
        ["10.0.0.1/32", "10.0.0.2/31", "10.0.0.4/31", "10.0.0.6/32"]
    );
    assert_eq!(cidrs("0.0.0.0", "255.255.255.255"), ["0.0.0.0/0"]);
    assert_eq!(cidrs("10.0.0.7", "10.0.0.7"), ["10.0.0.7/32"]);
    assert_eq!(
        cidrs("::", "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"),
        ["::/0"]
    );
    // A v6 range across the mapped block used to fail (`0.0.0.0/96`).
    assert_eq!(
        cidrs("::fffe:ffff:ffff", "::1:0:0:0"),
        ["::fffe:ffff:ffff/128", "0.0.0.0/0", "::1:0:0:0/128"]
    );
    let s = Scope::from_json(r#"{"include":[{"host":"::fffe:ffff:ffff-::1:0:0:0"}]}"#).unwrap();
    assert_eq!(s.include.len(), 3);
    assert!(s.host_in_scope("10.1.2.3"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Ranges become disjoint, contiguous, maximal blocks covering exactly
    /// `a..=b`.
    #[test]
    fn range_to_cidrs_is_exact_and_minimal(a in any::<u32>(), b in any::<u32>(), v6 in any::<bool>()) {
        let (a, b) = (a.min(b), a.max(b));
        let (lo, hi): (IpAddr, IpAddr) = if v6 {
            // Spread the range over the top bits so blocks are large.
            let f = |x: u32| IpAddr::V6(Ipv6Addr::from_bits(u128::from(x) << 96 | 7));
            (f(a), f(b))
        } else {
            (IpAddr::V4(Ipv4Addr::from(a)), IpAddr::V4(Ipv4Addr::from(b)))
        };
        let blocks = range_to_cidrs(lo, hi).unwrap();
        let bits: u32 = if v6 { 128 } else { 32 };
        prop_assert!(blocks.len() <= 2 * bits as usize);
        let mut next = host::ip_key(lo);
        for net in &blocks {
            let (s, e) = net.range();
            prop_assert_eq!(s, next);
            // Maximal: the parent block does not fit in the range.
            if net.prefix() > 0 {
                let parent = IpNet::new(net.addr(), net.prefix() - 1).unwrap().range();
                prop_assert!(parent.0 < host::ip_key(lo) || parent.1 > host::ip_key(hi));
            }
            next = e.wrapping_add(1);
        }
        prop_assert_eq!(blocks.last().unwrap().range().1, host::ip_key(hi));
    }
}

// ---- 5. regex anchoring ------------------------------------------------------

#[test]
fn regex_anchoring_cannot_be_escaped() {
    for bad in ["a)|(b", "a)|(?:b", "(?x)a|b#", r"a\", "(?x)a|b#)|(?:c", "("] {
        assert!(Pattern::new(bad, true).is_err(), "{bad:?} compiled");
    }
    let p = Pattern::new("a|b", true).unwrap();
    assert!(p.is_match("a") && p.is_match("B") && !p.is_match("ab") && !p.is_match("xa"));
    let p = Pattern::new("(?x) a \\. example # comment\n", true).unwrap();
    assert!(p.is_match("a.example") && !p.is_match("a.example.evil"));
    let p = Pattern::new("(?m)^a$", true).unwrap();
    assert!(!p.is_match("x\na"));
}

// ---- 6. ffuf FUZZ and the runner ---------------------------------------------

#[test]
fn runner_refuses_fuzz_in_scheme_or_authority_for_any_policy() {
    let runner = ToolRunner::default();
    let opts = ToolOptions {
        wordlist: Some("/lists/w.txt".into()),
        output_file: Some("/tmp/never-written.json".into()),
        ..ToolOptions::default()
    };
    let s = scope(&["*.example.com", "example.com"], &[]);
    for t in [
        "https://FUZZ@example.com/",
        "https://u:FUZZ@example.com/FUZZ",
        "FUZZ://example.com/FUZZ",
        "httpFUZZ://example.com/FUZZ",
        "https://FUZZ.example.com/",
    ] {
        let tt = ToolTarget::parse(t).unwrap();
        for policy in [&AlwaysAllow as &dyn TargetPolicy, &s] {
            let p = runner.prepare(&Ffuf, &tt, &opts, policy).unwrap();
            assert_eq!(p.decision(), Decision::Denied, "{t} with {policy:?}");
        }
        assert_eq!(check_tool_target(&s, &tt), Decision::Denied, "{t}");
    }
    // A keyword port never even parses as a target.
    assert!(ToolTarget::parse("https://example.com:FUZZ/").is_err());
    for t in [
        "https://example.com/FUZZ",
        "https://example.com/x?FUZZ#FUZZ",
    ] {
        let tt = ToolTarget::parse(t).unwrap();
        let p = runner.prepare(&Ffuf, &tt, &opts, &s).unwrap();
        assert_eq!(p.decision(), Decision::Allowed, "{t}");
    }
}

// ---- 7. ScopeHooks pass-through races ----------------------------------------

#[derive(Debug, Default)]
struct Counting {
    requests: AtomicUsize,
    responses: AtomicUsize,
    streamed: AtomicUsize,
}

impl ProxyHooks for Counting {
    fn on_request<'a>(
        &'a self,
        _ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { RequestDecision::Forward(request) })
    }

    fn on_response<'a>(
        &'a self,
        _ctx: &'a ExchangeContext,
        _request: &'a HttpMessage,
        response: HttpMessage,
    ) -> BoxFuture<'a, ResponseDecision> {
        self.responses.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { ResponseDecision::Forward(response) })
    }

    fn on_response_streamed(
        &self,
        _ctx: &ExchangeContext,
        _request: &HttpMessage,
        _response: &HttpMessage,
    ) {
        self.streamed.fetch_add(1, Ordering::SeqCst);
    }

    fn on_connect(&self, _ctx: &ConnectContext) -> ConnectDecision {
        ConnectDecision::Intercept
    }
}

fn ctx(id: u64, host: &str) -> ExchangeContext {
    ExchangeContext {
        id: ExchangeId(id),
        client_addr: "127.0.0.1:1".parse().unwrap(),
        target: Target::new(Scheme::Http, host, 80),
        client_protocol: crate::net::Protocol::Http1,
        client_tls: false,
        rewritten_by: Vec::new(),
    }
}

/// PROXY-1: a streamed response takes its request's path too, and ends the
/// bypass.
#[tokio::test]
async fn a_streamed_response_follows_its_requests_path() {
    let inner = Arc::new(Counting::default());
    let shared = SharedScope::new(scope(&["in.example"], &[]));
    let hooks = ScopeHooks::new(inner.clone(), shared).passthrough_out_of_scope(true);
    let req = HttpMessage::request(&b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"[..]);
    let resp = HttpMessage::response(&b"HTTP/1.1 200 OK\r\n\r\n"[..]);
    for (id, host, told) in [(1, "out.example", 0), (2, "in.example", 1)] {
        let ctx = ctx(id, host);
        hooks.on_request(&ctx, req.clone()).await;
        hooks.on_response_streamed(&ctx, &req, &resp);
        assert_eq!(inner.streamed.load(Ordering::SeqCst), told, "{host}");
    }
    assert!(hooks.bypassed().is_empty());
}

#[tokio::test]
async fn response_follows_its_requests_path_across_toggles() {
    let inner = Arc::new(Counting::default());
    let shared = SharedScope::new(scope(&["in.example"], &[]));
    let hooks = ScopeHooks::new(inner.clone(), shared.clone()).passthrough_out_of_scope(true);
    let req = HttpMessage::request(&b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"[..]);
    let resp = || HttpMessage::response(&b"HTTP/1.1 200 OK\r\n\r\n"[..]);
    let count = |c: &AtomicUsize| c.load(Ordering::SeqCst);

    // Bypassed request, then pass-through turned off: response still bypasses.
    let out = ctx(1, "out.example");
    hooks.on_request(&out, req.clone()).await;
    hooks.set_passthrough_out_of_scope(false);
    hooks.on_response(&out, &req, resp()).await;
    assert_eq!((count(&inner.requests), count(&inner.responses)), (0, 0));

    // Delegated request, then pass-through on: response is delegated too.
    let out2 = ctx(2, "out.example");
    hooks.on_request(&out2, req.clone()).await;
    hooks.set_passthrough_out_of_scope(true);
    hooks.on_response(&out2, &req, resp()).await;
    assert_eq!((count(&inner.requests), count(&inner.responses)), (1, 1));

    // In scope when sent, scope edited before the response: still delegated.
    let inn = ctx(3, "in.example");
    hooks.on_request(&inn, req.clone()).await;
    shared.set(Scope::new());
    hooks.on_response(&inn, &req, resp()).await;
    assert_eq!((count(&inner.requests), count(&inner.responses)), (2, 2));

    // Out of scope when sent, then brought in scope: response bypasses.
    let late = ctx(4, "late.example");
    hooks.on_request(&late, req.clone()).await;
    shared.set(scope(&["late.example"], &[]));
    hooks.on_response(&late, &req, resp()).await;
    assert_eq!((count(&inner.requests), count(&inner.responses)), (2, 2));

    // Bypassed requests that never get a response do not pile up forever.
    for id in 100..100 + 40_000 {
        hooks.on_request(&ctx(id, "out.example"), req.clone()).await;
    }
    assert!(hooks.bypassed().len() <= 16_384);
}
