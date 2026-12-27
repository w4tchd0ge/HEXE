#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use super::*;
use crate::tools::{Decision, TargetPolicy, ToolTarget};

fn rule(host: &str) -> ScopeRule {
    ScopeRule::host(host).unwrap()
}

fn scope(include: &[&str], exclude: &[&str]) -> Scope {
    Scope {
        include: include.iter().map(|h| rule(h)).collect(),
        exclude: exclude.iter().map(|h| rule(h)).collect(),
    }
}

fn url(s: &Scope, u: &str) -> bool {
    s.url_in_scope(u)
}

// ---- host matchers -----------------------------------------------------------

#[test]
fn host_spec_syntax() {
    use HostMatcher::*;
    let p = |s: &str| s.parse::<HostMatcher>().unwrap();
    assert_eq!(p(""), Any);
    assert_eq!(p("*"), Any);
    assert_eq!(p("Example.COM."), Exact("example.com".into()));
    assert_eq!(p("*.Example.com"), Wildcard("example.com".into()));
    assert_eq!(p("10.0.0.1"), Ip("10.0.0.1".parse().unwrap()));
    assert_eq!(p("[::1]"), Ip("::1".parse().unwrap()));
    assert_eq!(p("::ffff:10.0.0.1"), Ip("10.0.0.1".parse().unwrap()));
    assert_eq!(p("10.0.0.7/24").to_string(), "10.0.0.0/24");
    assert_eq!(p("2001:DB8::1/32").to_string(), "2001:db8::/32");
    assert_eq!(p("::ffff:10.0.0.0/120").to_string(), "10.0.0.0/24");
    assert_eq!(p(r"re:api\d+\.x").to_string(), r"re:api\d+\.x");
    for bad in [
        "*.10.0.0.1",
        "*.",
        "10.0.0.0/33",
        "::/129",
        "10.0.0.0/",
        "10.0.0.0/x",
        "a.example/24",
        "re:(",
        "re:a)|(b",
        "127.1",
        "0x7f.1",
        "a..b",
        "a b",
        "bücher.example",
        "fe80::1%eth0",
        "a,b",
        "ev%69l.com",
        "[::1",
    ] {
        assert!(bad.parse::<HostMatcher>().is_err(), "{bad:?} accepted");
    }
}

#[test]
fn exact_and_ip_matchers() {
    let s = scope(&["example.com", "10.0.0.1", "2001:db8::1"], &[]);
    assert!(s.host_in_scope("example.com"));
    assert!(s.host_in_scope("EXAMPLE.com."));
    assert!(!s.host_in_scope("www.example.com"));
    assert!(s.host_in_scope("10.0.0.1"));
    assert!(!s.host_in_scope("10.0.0.2"));
    assert!(s.host_in_scope("2001:DB8:0:0::1"));
    assert!(s.host_in_scope("[2001:db8::1]"));
    // An IPv4-mapped IPv6 address is the same host.
    assert!(s.host_in_scope("::ffff:10.0.0.1"));
    assert!(s.host_in_scope("[::ffff:a00:1]"));
}

#[test]
fn wildcard_boundaries() {
    let s = scope(&["*.example.com"], &[]);
    assert!(s.host_in_scope("a.example.com"));
    assert!(s.host_in_scope("a.b.example.com"));
    assert!(s.host_in_scope("A.EXAMPLE.COM."));
    // Decision: the apex is not a subdomain; include it explicitly.
    assert!(!s.host_in_scope("example.com"));
    assert!(!s.host_in_scope("example.com.evil.com"));
    assert!(!s.host_in_scope("badexample.com"));
    assert!(!s.host_in_scope("a.badexample.com"));
    assert!(!s.host_in_scope(".example.com"));
    assert!(!s.host_in_scope("a.example.co"));
    // Wildcards never match IPs.
    let s = scope(&["*.example.com"], &[]);
    assert!(!s.host_in_scope("10.0.0.1"));
}

#[test]
fn regexes_are_anchored_and_case_insensitive() {
    let s = scope(&[r"re:example\.com"], &[]);
    assert!(s.host_in_scope("example.com"));
    assert!(s.host_in_scope("Example.Com"));
    assert!(!s.host_in_scope("example.com.evil"));
    assert!(!s.host_in_scope("aexample.com"));
    assert!(!s.host_in_scope("example.com.evil.com"));
    let s = scope(&[r"re:(api|www)\.example\.com"], &[]);
    assert!(s.host_in_scope("api.example.com"));
    assert!(!s.host_in_scope("xapi.example.com"));
    assert!(!s.host_in_scope("api.example.com.x"));
    // Multiline flags cannot open the anchors either.
    let s = scope(&[r"re:(?m)example\.com$"], &[]);
    assert!(!s.host_in_scope("example.com.evil"));
    // Regexes see the canonical IP text.
    let s = scope(&[r"re:10\.0\.0\.\d+"], &[]);
    assert!(s.host_in_scope("10.0.0.9"));
    assert!(s.host_in_scope("::ffff:10.0.0.9"));
}

#[test]
fn cidr_v4_and_v6_ranges() {
    let s = scope(&["10.0.0.0/24", "2001:db8::/32"], &[]);
    assert!(s.host_in_scope("10.0.0.0"));
    assert!(s.host_in_scope("10.0.0.255"));
    assert!(!s.host_in_scope("10.0.1.0"));
    assert!(!s.host_in_scope("9.255.255.255"));
    assert!(s.host_in_scope("2001:db8:ffff::1"));
    assert!(!s.host_in_scope("2001:db9::1"));
    assert!(s.host_in_scope("::ffff:10.0.0.42"));
    // A v6 block covering the mapped space covers IPv4 too.
    let s = scope(&["::ffff:0:0/96"], &[]);
    assert!(s.host_in_scope("1.2.3.4"));
    let s = scope(&["::/0"], &["10.0.0.0/8"]);
    assert!(s.host_in_scope("2001:db8::1"));
    assert!(s.host_in_scope("11.0.0.1"));
    assert_eq!(s.host_status("10.1.2.3"), ScopeStatus::Excluded);
    // Hostnames are never matched against IP rules (no DNS).
    let s = scope(&["127.0.0.0/8"], &[]);
    assert!(!s.host_in_scope("localhost"));
}

#[test]
fn ipnet_intersections() {
    let n = |s: &str| s.parse::<IpNet>().unwrap();
    assert!(n("10.0.0.0/8").intersects(&n("10.1.0.0/16")));
    assert!(n("10.1.0.0/16").intersects(&n("10.0.0.0/8")));
    assert!(!n("10.0.0.0/24").intersects(&n("10.0.1.0/24")));
    assert!(n("2001:db8::/32").intersects(&n("2001:db8:1::/48")));
    assert!(!n("2001:db8::/32").intersects(&n("2001:db9::/32")));
    assert!(n("::/0").intersects(&n("192.168.0.0/16")));
    assert!(!n("2000::/3").intersects(&n("192.168.0.0/16")));
    assert!(n("0.0.0.0/0").contains("255.255.255.255".parse().unwrap()));
    assert!(!n("0.0.0.0/0").contains("::1".parse().unwrap()));
}

// ---- protocol, ports, paths ----------------------------------------------------

#[test]
fn protocol_port_and_path_constraints() {
    let s = Scope::new()
        .include(
            rule("example.com")
                .with_protocol(Protocol::Https)
                .with_ports("443,8443-8445")
                .unwrap()
                .with_path("/app")
                .unwrap(),
        )
        .include(
            rule("api.example.com")
                .with_path(r"re:/v[0-9]+/.*")
                .unwrap(),
        );
    assert!(url(&s, "https://example.com/app"));
    assert!(url(&s, "https://example.com/app/x?y=1"));
    assert!(url(&s, "https://example.com/apple"), "plain string prefix");
    assert!(url(&s, "https://example.com:8444/app"));
    assert!(!url(&s, "https://example.com:8446/app"));
    assert!(!url(&s, "http://example.com:443/app"));
    assert!(!url(&s, "https://example.com/"));
    assert!(
        !url(&s, "https://example.com/App"),
        "paths are case-sensitive"
    );
    assert!(url(&s, "http://api.example.com/v2/users"));
    assert!(!url(&s, "http://api.example.com/v2"));
    assert!(!url(&s, "http://api.example.com/x/v2/users"), "anchored");
    assert!(!url(&s, "ftp://example.com/app"));
    assert!(!url(&s, "not a url"));
}

#[test]
fn port_specs() {
    let p = |s: &str| s.parse::<PortMatcher>();
    assert_eq!(p("*").unwrap(), PortMatcher::Any);
    assert_eq!(p("0-65535").unwrap(), PortMatcher::Any);
    assert_eq!(p("80, 443").unwrap().to_string(), "80,443");
    assert_eq!(p("443,80,81-90,85").unwrap().to_string(), "80-90,443");
    for bad in ["x", "1-", "-1", "65536", "90-80", "1,,2", "+1", "0x50"] {
        assert!(p(bad).is_err(), "{bad:?}");
    }
    let m = p("22,8000-8080").unwrap();
    assert!(m.matches(22) && m.matches(8000) && m.matches(8080));
    assert!(!m.matches(21) && !m.matches(7999) && !m.matches(8081));
}

#[test]
fn path_normalisation_defeats_exclude_bypasses() {
    let s = Scope::new()
        .include(rule("example.com"))
        .exclude(rule("example.com").with_path("/admin").unwrap());
    for p in [
        "/admin",
        "/admin/x",
        "/./admin",
        "//admin",
        "/x/../admin",
        "/../../admin",
        "/%61dmin",
        "/%2e/admin",
        "/%2E%2E/admin",
        "\\admin",
        "/admin?x",
        "/admin#x",
    ] {
        assert!(
            !s.is_in_scope(&UrlParts::new(Scheme::Https, "example.com", 443, p)),
            "{p:?} slipped past the exclude"
        );
    }
    assert!(s.is_in_scope(&UrlParts::new(Scheme::Https, "example.com", 443, "/public")));
    // Servers that decode `%2F` (nginx location matching) read this as
    // `/admin`: the lenient view excludes it (review B6).
    assert!(!s.is_in_scope(&UrlParts::new(
        Scheme::Https,
        "example.com",
        443,
        "/%2fadmin"
    )));
    assert_eq!(normalize_path(""), "/");
    assert_eq!(normalize_path("/a/b/"), "/a/b/");
    assert_eq!(normalize_path("/a/./b/.."), "/a/");
    assert_eq!(normalize_path("/a%2fb%7e"), "/a%2Fb~");
    assert_eq!(normalize_path("/%zz%4"), "/%zz%4");
    assert_eq!(normalize_path("/\u{fffd}é"), "/\u{fffd}é");
}

#[test]
fn path_specs() {
    assert_eq!("/".parse::<PathMatcher>().unwrap(), PathMatcher::Any);
    assert_eq!(
        "/a//b/../c".parse::<PathMatcher>().unwrap(),
        PathMatcher::Prefix("/a/c".into())
    );
    for bad in ["admin", "/a?b", "/a#b", "/a\nb", "re:("] {
        assert!(bad.parse::<PathMatcher>().is_err(), "{bad:?}");
    }
}

// ---- precedence, enable/disable --------------------------------------------------

#[test]
fn exclude_wins_and_disabled_rules_are_ignored() {
    let mut s = scope(&["*.example.com", "example.com"], &["admin.example.com"]);
    assert!(url(&s, "https://www.example.com/"));
    assert!(!url(&s, "https://admin.example.com/"));
    assert_eq!(s.host_status("admin.example.com"), ScopeStatus::Excluded);
    s.exclude[0].enabled = false;
    assert!(url(&s, "https://admin.example.com/"));
    s.include.iter_mut().for_each(|r| r.enabled = false);
    assert!(s.is_empty());
    assert!(!url(&s, "https://www.example.com/"));
    assert!(!Scope::new().url_in_scope("https://example.com/"));
}

#[test]
fn partial_excludes_and_host_status() {
    let s = Scope::new()
        .include(rule("example.com"))
        .exclude(rule("example.com").with_path("/logout").unwrap());
    // Path-only excludes do not affect the host as a whole.
    assert_eq!(s.host_status("example.com"), ScopeStatus::InScope);
    let s = Scope::new()
        .include(rule("example.com"))
        .exclude(rule("example.com").with_ports("22").unwrap());
    assert_eq!(s.host_status("example.com"), ScopeStatus::OutOfScope);
    assert!(url(&s, "https://example.com/"));
    assert!(!url(&s, "https://example.com:22/"));
    let s = Scope::new()
        .include(rule("example.com"))
        .exclude(rule("example.com").with_protocol(Protocol::Http));
    assert_eq!(s.host_status("example.com"), ScopeStatus::OutOfScope);
    assert!(!url(&s, "http://example.com/"));
    assert!(url(&s, "https://example.com/"));
    assert_eq!(s.host_status("nope.example"), ScopeStatus::OutOfScope);
    assert_eq!(s.host_status("not a host"), ScopeStatus::OutOfScope);
}

#[test]
fn connect_status_is_https_and_port_aware() {
    let s = Scope::new()
        .include(rule("example.com").with_ports("443").unwrap())
        .include(rule("plain.example").with_protocol(Protocol::Http))
        .include(rule("api.example"))
        .exclude(rule("api.example").with_path("/private").unwrap())
        .exclude(rule("api.example").with_ports("8443").unwrap());
    assert!(s.connect_in_scope("example.com", 443));
    assert!(!s.connect_in_scope("example.com", 8443));
    assert!(!s.connect_in_scope("plain.example", 443));
    assert!(s.connect_in_scope("API.example.", 443));
    assert_eq!(s.connect_status("api.example", 8443), ScopeStatus::Excluded);
    assert_eq!(
        s.connect_status("evil.example", 443),
        ScopeStatus::OutOfScope
    );
    assert_eq!(s.connect_status("[::1", 443), ScopeStatus::OutOfScope);
}

/// SR8.a: one service is covered whatever the scope says about the host's
/// other ports and protocols or about a path; a rule that takes out the
/// whole service does count.
#[test]
fn a_service_is_covered_apart_from_rules_about_others() {
    let t = |scheme, port| Target::new(scheme, "app.example", port);
    let s = Scope::new()
        .include(rule("app.example"))
        .exclude(rule("app.example").with_ports("8443").unwrap())
        .exclude(rule("*").with_protocol(Protocol::Http))
        .exclude(rule("app.example").with_path("/private").unwrap());
    // The tools' reading of the host as a whole is stricter.
    assert!(!s.host_in_scope("app.example"));
    assert!(s.service_in_scope(&t(Scheme::Https, 443)));
    assert!(s.service_in_scope(&t(Scheme::Https, 9443)));
    assert!(!s.service_in_scope(&t(Scheme::Https, 8443)));
    assert!(!s.service_in_scope(&t(Scheme::Http, 80)));
    let other = Target::new(Scheme::Https, "other.example", 443);
    assert!(!s.service_in_scope(&other));
    // `*:443` puts no host in tool scope, but it covers the service.
    let any = Scope::new().include(rule("*").with_ports("443").unwrap());
    assert!(!any.host_in_scope("app.example"));
    assert!(any.service_in_scope(&t(Scheme::Https, 443)));
    assert!(!any.service_in_scope(&t(Scheme::Https, 8443)));
    // A host that cannot be read is not covered; a rule that is off covers
    // nothing.
    let bad = Target::new(Scheme::Https, "a b", 443);
    assert!(!any.service_in_scope(&bad));
    let off = Scope::new().include(rule("app.example").enabled(false));
    assert!(!off.service_in_scope(&t(Scheme::Https, 443)));
}

// ---- tool targets / CIDR ranges -------------------------------------------------

#[test]
fn denied_ip_inside_allowed_block() {
    let s = scope(&["10.0.0.0/24"], &["10.0.0.5"]);
    assert_eq!(s.target_status("10.0.0.0/24"), ScopeStatus::Excluded);
    assert_eq!(s.target_status("10.0.0.0/30"), ScopeStatus::InScope);
    assert_eq!(s.target_status("10.0.0.4/30"), ScopeStatus::Excluded);
    assert_eq!(s.target_status("10.0.0.5"), ScopeStatus::Excluded);
    assert_eq!(s.target_status("::ffff:10.0.0.5"), ScopeStatus::Excluded);
    assert_eq!(s.target_status("10.0.0.6"), ScopeStatus::InScope);
    assert_eq!(s.check("10.0.0.0/24"), Decision::Denied);
    assert_eq!(s.check("10.0.0.0/30"), Decision::Allowed);
}

#[test]
fn overlapping_cidrs_v4_and_v6() {
    // Two overlapping includes together cover the target block.
    let s = scope(&["10.0.0.0/25", "10.0.0.64/26", "10.0.0.128/25"], &[]);
    assert_eq!(s.target_status("10.0.0.0/24"), ScopeStatus::InScope);
    assert_eq!(s.target_status("10.0.0.0/23"), ScopeStatus::OutOfScope);
    // Single IPs fill gaps too.
    let s = scope(&["10.0.0.0/31", "10.0.0.2", "10.0.0.3"], &[]);
    assert_eq!(s.target_status("10.0.0.0/30"), ScopeStatus::InScope);
    let s = scope(&["2001:db8::/33", "2001:db8:8000::/33"], &[]);
    assert_eq!(s.target_status("2001:db8::/32"), ScopeStatus::InScope);
    assert_eq!(s.target_status("2001:db8::/31"), ScopeStatus::OutOfScope);
    // Exclude overlapping only part of the target block.
    let s = scope(&["2001:db8::/32"], &["2001:db8:ffff::/48"]);
    assert_eq!(s.target_status("2001:db8::/32"), ScopeStatus::Excluded);
    assert_eq!(s.target_status("2001:db8:1::/48"), ScopeStatus::InScope);
    // A v6 block that contains mapped IPv4 space meets a v4 exclude.
    let s = scope(&["::/0"], &["192.168.0.0/16"]);
    assert_eq!(s.target_status("::ffff:0:0/96"), ScopeStatus::Excluded);
    assert_eq!(s.target_status("2001:db8::/32"), ScopeStatus::InScope);
    // Everything / nothing.
    let s = scope(&["0.0.0.0/0", "::/0"], &[]);
    assert_eq!(s.target_status("::/0"), ScopeStatus::InScope);
    assert_eq!(
        scope(&[], &[]).target_status("::/0"),
        ScopeStatus::OutOfScope
    );
}

#[test]
fn regex_rules_over_ranges() {
    // Small blocks are checked address by address.
    let s = scope(&[r"re:10\.0\.0\.\d+"], &[]);
    assert_eq!(s.target_status("10.0.0.0/24"), ScopeStatus::InScope);
    let s = scope(&["10.0.0.0/24"], &[r"re:10\.0\.0\.1\d\d"]);
    assert_eq!(s.target_status("10.0.0.0/25"), ScopeStatus::Excluded);
    assert_eq!(s.target_status("10.0.0.0/26"), ScopeStatus::InScope);
    // Large blocks cannot be verified against a regex: never Allowed.
    let s = scope(&["10.0.0.0/8"], &[r"re:nothing\.example"]);
    assert_eq!(s.target_status("10.0.0.0/8"), ScopeStatus::OutOfScope);
    let s = scope(&[r"re:10\..*"], &[]);
    assert_eq!(s.target_status("10.0.0.0/8"), ScopeStatus::OutOfScope);
    // Names never meet IP ranges.
    let s = scope(&["10.0.0.0/8"], &["evil.example", "*.evil.example"]);
    assert_eq!(s.target_status("10.0.0.0/8"), ScopeStatus::InScope);
}

#[test]
fn hostname_cidr_targets_need_confirmation() {
    let s = scope(&["example.com", "10.0.0.0/8"], &["evil.example"]);
    assert_eq!(s.target_status("example.com/24"), ScopeStatus::OutOfScope);
    assert_eq!(s.target_status("evil.example/24"), ScopeStatus::Excluded);
}

#[test]
fn target_policy_adapter() {
    let s = Scope::new()
        .include(rule("example.com"))
        .include(rule("*.example.com"))
        .include(rule("10.0.0.0/24"))
        .exclude(rule("admin.example.com"))
        .exclude(rule("10.0.0.5"));
    let check = |t: &str| {
        let t = ToolTarget::parse(t).unwrap();
        check_tool_target(&s, &t)
    };
    assert_eq!(check("example.com"), Decision::Allowed);
    assert_eq!(check("https://www.example.com:8443/x"), Decision::Allowed);
    assert_eq!(check("other.example"), Decision::NeedsConfirmation);
    assert_eq!(check("admin.example.com"), Decision::Denied);
    assert_eq!(check("10.0.0.0/30"), Decision::Allowed);
    assert_eq!(check("10.0.0.0/24"), Decision::Denied);
    assert_eq!(check("10.0.0.0/16"), Decision::Denied);
    assert_eq!(check("10.0.1.0/24"), Decision::NeedsConfirmation);
    let many = ToolTarget::many(["example.com", "other.example"]).unwrap();
    assert_eq!(check_tool_target(&s, &many), Decision::NeedsConfirmation);
    // The trait itself, as the runner calls it, per host.
    assert_eq!(s.check("www.example.com"), Decision::Allowed);
    assert_eq!(s.check("10.0.0.0/24"), Decision::Denied);
    // Shared scope delegates to the current snapshot.
    let shared = SharedScope::new(s.clone());
    assert_eq!(shared.check("www.example.com"), Decision::Allowed);
    shared.update(|s| s.exclude.push(rule("www.example.com")));
    assert_eq!(shared.check("www.example.com"), Decision::Denied);
    assert_eq!(s.check("www.example.com"), Decision::Allowed);
}

#[test]
fn ffuf_fuzz_in_the_host_is_refused() {
    let s = scope(&["*.example.com", "example.com"], &[]);
    for t in [
        "https://FUZZ.example.com/",
        "https://a.FUZZ.example.com/x",
        "https://example.comFUZZ/",
        "https://FUZZ@example.com/",
        "https://u:FUZZ@example.com/",
        "FUZZ.example.com",
    ] {
        let tt = ToolTarget::parse(t).unwrap();
        assert_eq!(check_tool_target(&s, &tt), Decision::Denied, "{t}");
    }
    // The keyword is case-sensitive and checked on raw values (here and in
    // `ToolRunner::prepare`), so a literal lower-case host is just a host.
    assert_eq!(s.check("fuzz.example.com"), Decision::Allowed);
    let tt = ToolTarget::parse("https://fuzz.example.com/FUZZ").unwrap();
    assert_eq!(check_tool_target(&s, &tt), Decision::Allowed);
    // FUZZ in the path is ordinary ffuf use.
    let tt = ToolTarget::parse("https://www.example.com/FUZZ?q=FUZZ").unwrap();
    assert_eq!(check_tool_target(&s, &tt), Decision::Allowed);
}

/// Every G4 bypass of the tool gate must also fail against the scope.
#[test]
fn g4_bypasses_do_not_slip_past_scope() {
    let s = Scope::new()
        .include(rule("allowed.com"))
        .include(rule("*.allowed.com"))
        .include(rule("127.0.0.1"))
        .include(rule("10.0.0.0/24"))
        .exclude(rule("evil.com"))
        .exclude(rule("10.0.0.5"));
    // Userinfo, fragment and query tricks: the real host is evil.com.
    for u in [
        "http://allowed.com@evil.com/",
        "http://evil.com#@allowed.com",
        "http://evil.com?@allowed.com",
        "http://u:p:x@evil.com:8080/",
        "https://EVIL.com.:443/",
        "http://allowed.com.evil.com/",
    ] {
        assert!(!url(&s, u), "{u} in scope");
        let host = UrlParts::parse(u).unwrap().host;
        assert_ne!(s.host_status(host), ScopeStatus::InScope, "{u}");
    }
    // Parser-dependent authorities are refused outright.
    for u in [
        "http://allowed.com\\@evil.com/",
        "http://allowed.com evil.com/",
        "http://allowed.com:abc/",
        "http://[::1/",
        "http://[::1]x/",
    ] {
        assert!(UrlParts::parse(u).is_none(), "{u} parsed");
        assert!(!url(&s, u));
    }
    // Ambiguous host forms are never in scope, whatever they would resolve
    // to (and never accidentally match an include).
    for h in [
        "allowed.com,evil.com",
        "allowed.com evil.com",
        "127.1",
        "0x7f.1",
        "0x7f000001",
        "2130706433",
        "0177.0.0.1",
        "127.0.0.1.",
        "10.0.0.1-254",
        "10.0.0.*",
        "ev%69l.com",
        "fe80::1%eth0",
        "allowed.com@evil.com",
        "bücher.allowed.com",
        "a..allowed.com",
        "-x.allowed.com",
        "",
        ".",
    ] {
        let st = s.host_status(h);
        // `127.0.0.1.` is the one form that is a real alias: it normalises.
        if h == "127.0.0.1." {
            continue;
        }
        assert_eq!(st, ScopeStatus::OutOfScope, "{h:?}");
        assert!(!s.connect_in_scope(h, 443), "{h:?}");
        assert!(
            !s.is_in_scope(&UrlParts::new(Scheme::Http, h, 80, "/")),
            "{h:?}"
        );
    }
    // Normalised aliases of an excluded host stay excluded.
    for h in [
        "EVIL.COM.",
        "Evil.Com",
        "::ffff:10.0.0.5",
        "[::ffff:10.0.0.5]",
        "[::ffff:a00:5]",
        "0:0:0:0:0:ffff:a00:5",
    ] {
        assert_eq!(s.host_status(h), ScopeStatus::Excluded, "{h:?}");
        assert_eq!(s.connect_status(h, 443), ScopeStatus::Excluded, "{h:?}");
    }
    // The ToolTarget path: each G4 case is Denied or refused at parse.
    for t in [
        vec!["http://allowed.com@evil.com/"],
        vec!["http://evil.com#@allowed.com"],
        vec!["EVIL.COM."],
        vec!["allowed.com", "https://evil.com:8443/x"],
        vec!["allowed.com", "a.allowed.com", "evil.com"],
        vec!["10.0.0.0/24"],
        vec!["::ffff:10.0.0.5"],
    ] {
        let tt = ToolTarget::many(&t).unwrap();
        assert_eq!(check_tool_target(&s, &tt), Decision::Denied, "{t:?}");
    }
}

#[test]
fn url_parts_parse() {
    let u = UrlParts::parse("HTTPS://user@[::1]:8443/a/b?c#d").unwrap();
    assert_eq!(
        (u.scheme, u.host, u.port, u.path),
        (Scheme::Https, "[::1]", 8443, "/a/b?c#d")
    );
    let u = UrlParts::parse("http://a.example").unwrap();
    assert_eq!((u.host, u.port, u.path), ("a.example", 80, ""));
    let u = UrlParts::parse("http://a.example:/x").unwrap();
    assert_eq!(u.port, 80);
    assert!(UrlParts::parse("http://a.example:99999/").is_none());
    assert!(UrlParts::parse("ws://a.example/").is_none());
    assert!(UrlParts::parse("a.example/x").is_none());
}

#[test]
fn request_and_exchange_helpers() {
    let s = Scope::new().include(rule("a.example").with_path("/in").unwrap());
    let t = Target::new(Scheme::Http, "a.example", 80);
    let req = HttpMessage::request(&b"GET /in/x?y HTTP/1.1\r\nHost: a.example\r\n\r\n"[..]);
    assert!(s.request_in_scope(&t, &req));
    let req = HttpMessage::request(&b"GET /out HTTP/1.1\r\nHost: a.example\r\n\r\n"[..]);
    assert!(!s.request_in_scope(&t, &req));
    assert!(s.target_in_scope(&t, b"/in\xff"));
}

// ---- persistence ------------------------------------------------------------------

fn sample() -> Scope {
    Scope::new()
        .include(rule("example.com"))
        .include(
            rule("*.example.com")
                .with_protocol(Protocol::Https)
                .with_ports("443,8443-8445")
                .unwrap(),
        )
        .include(rule(r"re:api\d+\.example\.org").with_path("/v1").unwrap())
        .include(rule("10.0.0.0/24").with_ports("8080").unwrap())
        .include(rule("2001:db8::/32"))
        .include(rule("192.0.2.7").enabled(false))
        .include(ScopeRule {
            comment: "everything under /static".into(),
            ..ScopeRule::default().with_path(r"re:/static/.*").unwrap()
        })
        .exclude(rule("admin.example.com"))
        .exclude(rule("example.com").with_path("/logout").unwrap())
        .exclude(rule("10.0.0.5"))
}

const PROBES: &[&str] = &[
    "https://example.com/",
    "http://example.com/logout",
    "https://example.com/logout/now",
    "https://www.example.com/",
    "https://www.example.com:8444/",
    "http://www.example.com/",
    "https://admin.example.com/",
    "http://api7.example.org/v1/x",
    "http://api7.example.org/v2/x",
    "http://API7.example.org/v1",
    "http://10.0.0.9:8080/",
    "http://10.0.0.9/",
    "http://10.0.0.5:8080/",
    "http://[2001:db8::5]/",
    "http://192.0.2.7/",
    "http://anything.example/static/a.js",
    "http://anything.example/staticx",
];

fn verdicts(s: &Scope) -> Vec<bool> {
    PROBES.iter().map(|u| s.url_in_scope(u)).collect()
}

#[test]
fn serde_round_trips() {
    let s = sample();
    let json = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Scope>(&json).unwrap(), s);
    let toml = s.to_toml().unwrap();
    assert_eq!(Scope::from_toml(&toml).unwrap(), s);
    assert!(toml.contains("[[include]]"), "{toml}");
    assert!(toml.contains("port = 8080"), "{toml}");
}

#[test]
fn toml_list_is_hand_writable_and_validated() {
    let s = Scope::from_toml(
        r#"
        [[include]]
        host = "*.example.com"
        protocol = "https"
        port = "443,8443"

        [[include]]
        host = "10.0.0.0/24"

        [[exclude]]
        host = "admin.example.com"
        enabled = false

        [[exclude]]
        path = "/logout"
        comment = "never log out"
        "#,
    )
    .unwrap();
    assert!(s.url_in_scope("https://a.example.com:8443/"));
    assert!(s.url_in_scope("https://admin.example.com/"));
    assert!(!s.url_in_scope("https://a.example.com/logout"));
    assert!(s.url_in_scope("http://10.0.0.1/"));
    for bad in [
        "[[include]]\nhost = \"127.1\"",
        "[[include]]\nhost = \"re:(\"",
        "[[include]]\nport = 70000",
        "[[include]]\nport = \"x\"",
        "[[include]]\npath = \"nope\"",
        "[[include]]\nprotocol = \"ftp\"",
        "[[include]]\nhots = \"typo.example\"",
        "[[includes]]\nhost = \"a.example\"",
    ] {
        assert!(
            matches!(Scope::from_toml(bad), Err(ScopeError::Toml(_))),
            "{bad:?}"
        );
    }
}

#[test]
fn scope_json_round_trip_preserves_behaviour() {
    let s = sample();
    let json = s.to_json();
    let back = Scope::from_json(&json).unwrap();
    assert_eq!(verdicts(&back), verdicts(&s), "{json}\n{back:#?}");
    // Exact names and wildcards come back as such, not as regexes.
    assert_eq!(
        back.include[0].host,
        HostMatcher::Exact("example.com".into())
    );
    assert_eq!(
        back.include[1].host,
        HostMatcher::Wildcard("example.com".into())
    );
    assert_eq!(back.include[1].port, s.include[1].port);
    assert!(!back.include[5].enabled);
}

#[test]
fn scope_json_import() {
    let json = r#"{"target":{"scope":{"advanced_mode":true,
      "include":[
        {"enabled":true,"file":"^/app/.*","host":"^www\\.example\\.com$","port":"^(80|443)$","protocol":"any"},
        {"enabled":true,"host":"10.1.0.0-10.1.0.9","protocol":"http"},
        {"enabled":false,"host":"^.*\\.example\\.net$","port":"","file":""},
        {"enabled":true,"host":"example\\.org"}
      ],
      "exclude":[
        {"enabled":true,"host":"example\\.org","file":"logout"},
        {"enabled":true,"host":"^www\\.example\\.com$","port":"^99999$"}
      ]}}}"#;
    let s = Scope::from_json(json).unwrap();
    assert!(s.url_in_scope("http://www.example.com/app/x"));
    assert!(s.url_in_scope("https://www.example.com/app/x"));
    assert!(!s.url_in_scope("https://www.example.com:8443/app/x"));
    assert!(!s.url_in_scope("https://www.example.com/other"));
    assert!(s.url_in_scope("http://10.1.0.9/"));
    assert!(!s.url_in_scope("http://10.1.0.10/"));
    assert!(!s.url_in_scope("https://10.1.0.1/"));
    assert!(!s.url_in_scope("https://a.example.net/"));
    // Include regexes are whole-host; exclude regexes match substrings.
    assert!(s.url_in_scope("https://example.org/"));
    assert!(!s.url_in_scope("https://www.example.org/"));
    assert!(!s.url_in_scope("https://example.org/a/logout/b"));
    // An exclude whose port regex matches nothing is dropped.
    assert_eq!(s.exclude.len(), 1);
    // The IP range became its minimal CIDR cover.
    let cidrs: Vec<String> = s
        .include
        .iter()
        .filter(|r| matches!(r.host, HostMatcher::Cidr(_)))
        .map(|r| r.host.to_string())
        .collect();
    assert_eq!(cidrs, ["10.1.0.0/29", "10.1.0.8/31"]);
}

#[test]
fn scope_json_simple_mode_import() {
    let json = r#"{"target":{"scope":{"advanced_mode":false,
      "include":[{"enabled":true,"prefix":"https://example.com/app","include_subdomains":true},
                 {"enabled":true,"prefix":"10.0.0.1:8080"}],
      "exclude":[{"enabled":true,"prefix":"https://example.com/app/logout"}]}}}"#;
    let s = Scope::from_json(json).unwrap();
    assert!(s.url_in_scope("https://example.com/app/x"));
    assert!(s.url_in_scope("https://a.example.com:444/app/x"));
    assert!(!s.url_in_scope("http://example.com/app/x"));
    assert!(!s.url_in_scope("https://example.com/app/logout"));
    assert!(s.url_in_scope("http://10.0.0.1:8080/"));
    assert!(!s.url_in_scope("http://10.0.0.1/"));
}

#[test]
fn scope_json_rejects_garbage() {
    for bad in [
        "",
        "[]",
        "{\"target\":{\"scope\":[]}}",
        "{\"include\":{}}",
        "{\"include\":[1]}",
        "{\"include\":[{\"host\":\"(\"}]}",
        "{\"include\":[{\"host\":\"a.example\",\"protocol\":\"ftp\"}]}",
        "{\"include\":[{\"host\":\"10.0.0.9-10.0.0.1\"}]}",
        "{\"include\":[{\"host\":\"10.0.0.1-::1\"}]}",
        "{\"include\":[{\"prefix\":\"gopher://x/\"}]}",
        "{\"include\":[{\"prefix\":\"https:///x\"}]}",
        "{\"include\":[{\"host\":[\"x\"]}]}",
    ] {
        assert!(Scope::from_json(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn port_range_regex_is_exact() {
    for (lo, hi) in [
        (0, 0),
        (0, 9),
        (7, 123),
        (80, 80),
        (443, 8443),
        (1000, 1999),
        (1, 65535),
        (8000, 8100),
        (65530, 65535),
        (99, 100),
    ] {
        let alts = json::port_range_regex(lo, hi);
        let re = Pattern::new(&alts.join("|"), false).unwrap();
        for p in 0..=u16::MAX {
            assert_eq!(
                re.is_match(&p.to_string()),
                (lo..=hi).contains(&p),
                "{lo}-{hi} at {p}: {alts:?}"
            );
        }
    }
}

#[test]
fn shared_scope_snapshots() {
    let shared = SharedScope::default();
    let before = shared.get();
    shared.set(scope(&["a.example"], &[]));
    assert!(before.is_empty());
    assert!(shared.is_in_scope(&UrlParts::new(Scheme::Http, "a.example", 80, "/")));
    let clone = shared.clone();
    clone.update(|s| s.include.clear());
    assert!(!shared.is_in_scope(&UrlParts::new(Scheme::Http, "a.example", 80, "/")));
}

#[test]
fn scope_check_for_intercept() {
    use crate::intercept::ScopeCheck;
    let s = scope(&["a.example"], &[]);
    let t = Target::new(Scheme::Https, "a.example", 443);
    let req = HttpMessage::request(&b"GET / HTTP/1.1\r\nHost: a.example\r\n\r\n"[..]);
    assert!(ScopeCheck::in_scope(&s, &t, &req));
    let other = Target::new(Scheme::Https, "b.example", 443);
    assert!(!ScopeCheck::in_scope(&s, &other, &req));
    let shared = SharedScope::new(s);
    let check: std::sync::Arc<dyn ScopeCheck> = std::sync::Arc::new(shared.clone());
    assert!(check.in_scope(&t, &req));
    shared.set(Scope::new());
    assert!(!check.in_scope(&t, &req));
}

/// QA-310: a host-less include limited to a path, port or protocol puts
/// no host in tool scope, while the proxy's URL matching of it is
/// unchanged; a bare `*` include still covers every host.
#[test]
fn host_less_limited_includes_cover_urls_not_tool_hosts() {
    let path_only = ScopeRule {
        path: "/app".parse().unwrap(),
        ..ScopeRule::default()
    };
    let port_only = ScopeRule {
        port: "8443".parse().unwrap(),
        ..ScopeRule::default()
    };
    let s = Scope::new().include(path_only).include(port_only);
    // URLs: as before.
    assert!(url(&s, "https://evil.example/app/x"));
    assert!(url(&s, "https://evil.example:8443/other"));
    assert!(!url(&s, "https://evil.example/other"));
    assert_eq!(s.connect_status("evil.example", 8443), ScopeStatus::InScope);
    // Tool targets: none of them.
    for t in [
        "evil.example",
        "8.8.8.8",
        "0.0.0.0/0",
        "::/0",
        "10.0.0.0/30",
    ] {
        assert_eq!(s.target_status(t), ScopeStatus::OutOfScope, "{t}");
        assert_eq!(s.check(t), Decision::NeedsConfirmation, "{t}");
    }
    let target = ToolTarget::parse("8.8.8.8").unwrap();
    assert_eq!(check_tool_target(&s, &target), Decision::NeedsConfirmation);
    // A bare `*` include: every host, every block.
    let all = Scope::new().include(ScopeRule::default());
    assert_eq!(all.target_status("8.8.8.8"), ScopeStatus::InScope);
    assert_eq!(all.target_status("0.0.0.0/0"), ScopeStatus::InScope);
    assert_eq!(all.target_status("evil.example"), ScopeStatus::InScope);
}

// ---- SCOPE-MAN: a scope widened by one target ---------------------------------

/// A scope widened for one target lets exactly that scheme, host and port
/// in (any path); a second host, another port or scheme stays out, and an
/// exclude rule still wins.
#[test]
fn widened_for_admits_exactly_one_target() {
    let base = scope(&["in.example"], &["blocked.example"]);
    let t = Target::new(Scheme::Https, "out.example", 8443);
    let w = base.widened_for(&t).unwrap();
    assert!(w.target_in_scope(&t, b"/any/path?q=1"));
    assert!(!base.target_in_scope(&t, b"/"), "the base is unchanged");
    // Another host, port or scheme: still out.
    let other = Target::new(Scheme::Https, "second.example", 8443);
    assert!(!w.target_in_scope(&other, b"/"));
    let port = Target::new(Scheme::Https, "out.example", 443);
    assert!(!w.target_in_scope(&port, b"/"));
    let scheme = Target::new(Scheme::Http, "out.example", 8443);
    assert!(!w.target_in_scope(&scheme, b"/"));
    let sub = Target::new(Scheme::Https, "a.out.example", 8443);
    assert!(!w.target_in_scope(&sub, b"/"));
    // The old rules still hold.
    let kept = Target::new(Scheme::Https, "in.example", 443);
    assert!(w.target_in_scope(&kept, b"/"));
    // An exclude still wins over the widening.
    let ex = Target::new(Scheme::Https, "blocked.example", 443);
    assert!(!base.widened_for(&ex).unwrap().target_in_scope(&ex, b"/"));
}

/// An IP target widens to that address only.
#[test]
fn widened_for_an_ip_is_that_address() {
    let t = Target::new(Scheme::Http, "127.0.0.1", 8080);
    let w = Scope::new().widened_for(&t).unwrap();
    assert!(w.target_in_scope(&t, b"/"));
    let next = Target::new(Scheme::Http, "127.0.0.2", 8080);
    assert!(!w.target_in_scope(&next, b"/"));
}
/// The exclude rule behind a refused single cast (SCOPE-MAN): a host-wide
/// exclude names the request, a path-limited one only its subtree, and an
/// include-only scope names none.
#[test]
fn excluding_rule_names_the_matching_exclude() {
    let admin = ScopeRule {
        path: "/admin".parse().unwrap(),
        ..ScopeRule::host("in.example").unwrap()
    };
    let s = Scope::new()
        .include(ScopeRule::host("in.example").unwrap())
        .exclude(ScopeRule::host("bad.example").unwrap())
        .exclude(admin);
    let req = |path: &str| {
        HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: h\r\n\r\n").into_bytes())
    };
    let t = |h: &str| Target::new(Scheme::Https, h, 443);
    let bad = s.excluding_rule(&t("bad.example"), &req("/x")).unwrap();
    assert_eq!(bad.host.to_string(), "bad.example");
    assert!(s
        .excluding_rule(&t("in.example"), &req("/admin/users"))
        .is_some());
    assert!(s.excluding_rule(&t("in.example"), &req("/shop")).is_none());
    assert!(s.excluding_rule(&t("other.example"), &req("/")).is_none());
}
