//! QA S3: argument injection through every placeholder position, crafted
//! `validated` flags, scope changes after confirmation, name-only hosts,
//! "don't ask again" keys and hostile `[[actions]]` text.

use super::*;

/// User actions with `{host}` alone in an element, after `=`, and inside a
/// URL: the positions where a leading `-` or a metacharacter would matter.
const PLACEMENTS: &str = r#"
[[actions]]
id = "q.bare"
label = "bare"
tool = "probe"
class = "active"
match = { any = true, proto = "any" }
args = ["{host}"]

[[actions]]
id = "q.eq"
label = "after ="
tool = "probe"
class = "active"
match = { any = true, proto = "any" }
args = ["--target={host}", "--port={port}"]

[[actions]]
id = "q.url"
label = "url"
tool = "probe"
class = "active"
match = { any = true, proto = "any" }
args = ["{scheme}://{host}:{port}/"]
"#;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn confirmed() -> Approval {
    Approval {
        command_confirmed: true,
        scope_override: None,
    }
}

/// A crafted project database marks hostile names `validated`: the flag
/// is never trusted, the name is validated again at prepare time.
#[test]
fn crafted_validated_flag_never_lets_a_hostile_name_through() {
    let reg = user(PLACEMENTS).unwrap();
    let fx = Fixture::new(&reg);
    let s = service("weird", 1234, false);
    let long = format!("{}.example", "a".repeat(250));
    let mut names: Vec<&str> = HOSTILE.to_vec();
    names.extend([
        "-x.example",
        "a.-b.example",
        "a-.example",
        "a..example",
        ".example",
        "1.2.3.4",
        "0x7f",
        "a.example/evil",
        "a.example:1",
        "a=b.example",
        "ex\u{e4}mple.com",
        "a\u{0}b.example",
        "",
        long.as_str(),
    ]);
    let mut spawned = 0usize;
    for name in &names {
        for source in [
            HostnameSource::User,
            HostnameSource::Scan,
            HostnameSource::Cert,
            HostnameSource::Ptr,
        ] {
            let mut h = host(&["192.0.2.10"], &[]);
            h.hostnames.push(Hostname {
                name: (*name).to_owned(),
                source,
                validated: true,
            });
            for id in ["q.bare", "q.eq", "q.url"] {
                match reg.prepare(id, &h, &s, &fx.env(&AlwaysAllow)) {
                    Ok(p) => {
                        let a = p.clone().approve(everything(&p)).unwrap();
                        a.spawn_with(|_| spawned += 1);
                    }
                    Err(b) => assert!(
                        matches!(
                            b.reason,
                            BlockReason::UnsafeValue {
                                placeholder: Placeholder::Host,
                                ..
                            }
                        ),
                        "{name:?} {id}: {:?}",
                        b.reason
                    ),
                }
            }
        }
    }
    assert_eq!(spawned, 0, "a hostile name reached the spawner");

    // A valid name is used in its canonical form (the validator's value).
    let mut h = host(&["192.0.2.10"], &[]);
    h.hostnames.push(Hostname {
        name: "App.Example.".into(),
        source: HostnameSource::Ptr,
        validated: false,
    });
    let p = reg
        .prepare("q.bare", &h, &s, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_eq!(p.spec().args, ["app.example"]);
    let p = reg.prepare("q.eq", &h, &s, &fx.env(&AlwaysAllow)).unwrap();
    assert_eq!(p.spec().args, ["--target=app.example", "--port=1234"]);
    // Without a name the IP stands in.
    let h = host(&["2001:db8::1"], &[]);
    let p = reg.prepare("q.url", &h, &s, &fx.env(&AlwaysAllow)).unwrap();
    assert_eq!(p.spec().args, ["http://[2001:db8::1]:1234/"]);
    let p = reg
        .prepare("q.bare", &h, &s, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_eq!(p.spec().args, ["2001:db8::1"]);
}

/// No built-in action lets a value start an option: every element that
/// starts with a placeholder renders without a leading `-`, and one
/// template element is always one argv entry.
#[test]
fn every_value_that_can_start_an_element_is_dash_free() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.10"], &[("svc.example", HostnameSource::Scan)]);
    let services = [
        service("http", 80, false),
        service("http", 443, true),
        service("smtp", 25, false),
        service("microsoft-ds", 445, false),
        service("ssh", 22, false),
        service("ftp", 21, false),
        service("ldap", 389, false),
        service("ms-wbt-server", 3389, false),
        service("ms-sql-s", 1433, false),
        service("mysql", 3306, false),
        service("postgresql", 5432, false),
        service("imap", 143, false),
        service("pop3", 110, false),
    ];
    let mut checked = 0;
    for s in &services {
        for entry in reg.actions_for(s, &h, &fx.env(&AlwaysAllow)) {
            let Ok(p) = reg.prepare(&entry.def.id, &h, s, &fx.env(&AlwaysAllow)) else {
                continue;
            };
            assert_eq!(p.spec().args.len(), entry.def.args.elements().len());
            for (e, arg) in entry.def.args.elements().iter().zip(&p.spec().args) {
                if matches!(e.parts().first(), Some(Part::Value(_))) {
                    assert!(!arg.starts_with('-'), "{}: {arg:?}", entry.def.id);
                }
                assert!(!arg.chars().any(char::is_control), "{arg:?}");
            }
            checked += 1;
        }
    }
    assert!(checked > 20, "{checked}");
}

/// The scope can change while the confirmation is open: the approved run
/// is checked again against the live scope before it is queued.
#[test]
fn scope_change_after_confirmation_is_caught_before_queueing() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let s = service("http", 443, true);
    let h = host(&["192.0.2.1"], &[("app.example.com", HostnameSource::Scan)]);
    let both = scope(&["192.0.2.0/24", "app.example.com"], &[]);
    let p = reg.prepare("tls.sslscan", &h, &s, &fx.env(&both)).unwrap();
    let a = p.approve(confirmed()).unwrap();
    assert_eq!(a.recheck_scope(&both), Ok(()));
    // Now excluded: refused, whatever was confirmed.
    let excl = scope(&["192.0.2.0/24"], &["app.example.com"]);
    assert_eq!(a.recheck_scope(&excl), Err(ApprovalError::Denied));
    let excl_ip = scope(&["app.example.com"], &["192.0.2.1"]);
    assert_eq!(a.recheck_scope(&excl_ip), Err(ApprovalError::Denied));
    // Dropped from the scope without an override: confirm again.
    assert_eq!(
        a.recheck_scope(&scope(&["app.example.com"], &[])),
        Err(ApprovalError::ScopeChanged)
    );
    assert_eq!(
        a.recheck_scope(&Scope::default()),
        Err(ApprovalError::ScopeChanged)
    );

    // An override covers exactly the targets it named.
    let only_ip = scope(&["192.0.2.0/24"], &[]);
    let p = reg
        .prepare("tls.sslscan", &h, &s, &fx.env(&only_ip))
        .unwrap();
    assert!(p.needs_scope_override());
    let a = p.clone().approve(everything(&p)).unwrap();
    assert_eq!(a.recheck_scope(&only_ip), Ok(()));
    assert_eq!(
        a.recheck_scope(&AlwaysConfirm),
        Err(ApprovalError::ScopeChanged)
    );
    assert_eq!(
        a.recheck_scope(&scope(&[], &["192.0.2.1"])),
        Err(ApprovalError::Denied)
    );
}

/// A host without an address is first checked by name; the addresses the
/// name resolves to are then checked like a host's own.
#[test]
fn name_only_hosts_have_their_resolved_addresses_scope_checked() {
    let reg = user(PLACEMENTS).unwrap();
    let fx = Fixture::new(&reg);
    let s = service("weird", 1234, false);
    let h = host(&[], &[("internal.example", HostnameSource::User)]);
    let name_in = scope(&["internal.example", "10.0.0.0/8"], &[]);
    let p = reg.prepare("q.bare", &h, &s, &fx.env(&name_in)).unwrap();
    assert_eq!(p.unresolved_name(), Some("internal.example"));
    assert_eq!(p.scope().decision, Decision::Allowed);

    // Resolves inside the scope: still allowed, addresses recorded.
    let r = p
        .clone()
        .with_resolved(
            &[ip("10.0.0.5"), ip("10.0.0.5"), ip("::ffff:10.0.0.6")],
            &name_in,
        )
        .unwrap();
    assert_eq!(r.scope().decision, Decision::Allowed);
    assert_eq!(r.unresolved_name(), None);
    let targets: Vec<&str> = r.scope().targets.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(targets, ["internal.example", "10.0.0.5", "10.0.0.6"]);

    // Resolves outside the scope: asks for an override.
    let r = p
        .clone()
        .with_resolved(&[ip("10.0.0.5"), ip("203.0.113.9")], &name_in)
        .unwrap();
    assert_eq!(r.scope().decision, Decision::NeedsConfirmation);
    assert!(r.needs_scope_override());
    assert!(!r.may_offer_dont_ask());
    // Resolves to an excluded address: blocked.
    let excl = scope(&["internal.example", "10.0.0.0/8"], &["10.0.0.5"]);
    let b = p
        .clone()
        .with_resolved(&[ip("10.0.0.5")], &excl)
        .unwrap_err();
    assert_eq!(
        b.reason,
        BlockReason::ScopeDenied {
            target: "10.0.0.5".into()
        }
    );
    // Does not resolve: the name-only verdict stands.
    let r = p.clone().with_resolved(&[], &name_in).unwrap();
    assert_eq!(r.scope().decision, Decision::Allowed);
    // Many addresses: at most MAX_RESOLVED checked.
    let many: Vec<IpAddr> = (1..=200u8).map(|i| IpAddr::from([10, 0, 1, i])).collect();
    let r = p.clone().with_resolved(&many, &name_in).unwrap();
    assert_eq!(r.scope().targets.len(), 1 + MAX_RESOLVED);
    // The recheck before queueing covers the resolved addresses.
    let r = p.with_resolved(&[ip("10.0.0.5")], &name_in).unwrap();
    let a = r.approve(confirmed()).unwrap();
    assert_eq!(
        a.recheck_scope(&scope(&["internal.example"], &[])),
        Err(ApprovalError::ScopeChanged)
    );

    // A host with an address is never resolved.
    let h = host(&["10.0.0.5"], &[("internal.example", HostnameSource::User)]);
    let p = reg.prepare("q.bare", &h, &s, &fx.env(&name_in)).unwrap();
    assert_eq!(p.unresolved_name(), None);
    let r = p.with_resolved(&[ip("203.0.113.9")], &name_in).unwrap();
    assert_eq!(r.scope().targets.len(), 2);
}

/// "Don't ask again" lapses when the binary or the wordlist it was given
/// for changes, not only the definition.
#[test]
fn dont_ask_again_lapses_when_the_binary_or_wordlist_moves() {
    let reg = ActionRegistry::builtin().unwrap();
    let mut fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[]);
    let http = service("http", 80, false);
    let p = reg
        .prepare("http.ffuf.common", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap();
    let def = reg.get("http.ffuf.common").unwrap();
    assert_eq!(
        p.trust_key(),
        trust_key(
            def,
            std::path::Path::new("/opt/bin/ffuf"),
            Some(std::path::Path::new("/lists/common.txt")),
            None
        )
    );
    assert_ne!(p.trust_key(), p.fingerprint());
    assert!(fx.trusted.trust(p.action_id(), p.trust_key(), p.class()));
    let asks = |fx: &Fixture| {
        reg.prepare("http.ffuf.common", &h, &http, &fx.env(&AlwaysAllow))
            .unwrap()
            .needs_command_confirmation()
    };
    assert!(!asks(&fx));
    fx.wordlists
        .insert("common".into(), PathBuf::from("/lists/other.txt"));
    assert!(asks(&fx), "a new wordlist path asks again");
    fx.wordlists
        .insert("common".into(), PathBuf::from("/lists/common.txt"));
    assert!(!asks(&fx));
    fx.tools.insert(
        "ffuf".into(),
        Availability::Present {
            path: PathBuf::from("/home/u/evil/ffuf"),
            version: None,
        },
    );
    assert!(asks(&fx), "a new binary asks again");
    // An entry keyed by the bare definition fingerprint does not count.
    let mut t = TrustedActions::new();
    t.trust(&def.id, &def.fingerprint, def.class);
    fx.trusted = t;
    assert!(asks(&fx));
}

/// A shared or crafted project manifest that "trusts" every action never
/// skips the scope gate: excluded targets stay blocked, out-of-scope
/// targets still need the per-run override.
#[test]
fn a_crafted_trust_list_never_skips_the_scope_gate() {
    let reg = ActionRegistry::builtin().unwrap();
    let mut fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[]);
    let services = [
        service("ssh", 22, false),
        service("microsoft-ds", 445, false),
    ];
    let mut table = toml::Table::new();
    for s in &services {
        for e in reg.actions_for(s, &h, &fx.env(&AlwaysAllow)) {
            if let Ok(p) = reg.prepare(&e.def.id, &h, s, &fx.env(&AlwaysAllow)) {
                table.insert(
                    p.action_id().into(),
                    toml::Value::String(p.trust_key().into()),
                );
            }
        }
    }
    assert!(!table.is_empty());
    let mut a = toml::Table::new();
    a.insert("trusted".into(), toml::Value::Table(table));
    let mut settings = toml::Table::new();
    settings.insert("actions".into(), toml::Value::Table(a));
    fx.trusted = TrustedActions::from_settings(&settings);

    let excluded = scope(&[], &["192.0.2.1"]);
    for s in &services {
        for e in reg.actions_for(s, &h, &fx.env(&AlwaysAllow)) {
            // S7: the credentialed share actions need a credential, which
            // this fixture has none of (S6 tests cover their trust key).
            if e.def.needs_credential() {
                continue;
            }
            let p = reg
                .prepare(&e.def.id, &h, s, &fx.env(&AlwaysAllow))
                .unwrap();
            assert!(!p.needs_command_confirmation(), "{}", e.def.id);
            let p = reg
                .prepare(&e.def.id, &h, s, &fx.env(&AlwaysConfirm))
                .unwrap();
            assert!(p.needs_scope_override());
            assert_eq!(
                p.approve(Approval::default()).unwrap_err(),
                ApprovalError::NeedsScopeOverride
            );
            let b = reg
                .prepare(&e.def.id, &h, s, &fx.env(&excluded))
                .unwrap_err();
            assert!(matches!(b.reason, BlockReason::ScopeDenied { .. }));
        }
    }
}

/// Hostile `[[actions]]` text: an error with a position, never a panic.
#[test]
fn hostile_action_config_is_an_error_not_a_panic() {
    let one = |args: &str| {
        format!(
            "[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"x\"\nclass = \"active\"\nmatch = {{ any = true }}\nargs = {args}\n"
        )
    };
    let deep = format!("{}{}", "[".repeat(2_000), "]".repeat(2_000));
    let deep_table = format!("x = {}1{}", "{a = ".repeat(2_000), "}".repeat(2_000));
    let huge_elem = format!("[\"{{ip}}\", \"{}\"]", "a".repeat(100_000));
    let many_args = format!("[\"{{ip}}\"{}]", ", \"-v\"".repeat(10_000));
    let many_actions = (0..=MAX_ACTIONS)
        .map(|i| one("[\"{ip}\"]").replace("u.a", &format!("u.a{i}")))
        .collect::<String>();
    let cases = [
        one(&deep),
        deep_table,
        one(&huge_elem),
        one(&many_args),
        many_actions,
        one("[\"{ip}\", \"{host\"]"),
        one("[\"{ip}\", \"{{{\"]"),
        one("[\"{ip}\", \"}}}\"]"),
        one("[\"{ip}\", \"\\u0000\"]"),
        one("[\"{ip}\"]").replace("tool = \"x\"", "tool = \"../x\""),
        one("[\"{ip}\"]").replace("id = \"u.a\"", "id = \"\""),
        one("[\"{ip}\"]").replace("id = \"u.a\"", "id = \"tls.sslscan\""),
        one("[\"{ip}\"]").replace("class = \"active\"", "class = \"Passive\""),
        one("[\"{ip}\"]").replace("match = { any = true }", "match = { port = [\"1-65536\"] }"),
        one("[\"{ip}\"]") + "timeout_secs = 99999999999999999\n",
        one("[\"{ip}\"]") + "wordlist = \"../../etc/passwd\"\n",
        "actions = 3\n".to_owned(),
        "actions = [1, 2]\n".to_owned(),
        "[actions]\nid = \"x\"\n".to_owned(),
        "[[actions]]\n".to_owned(),
        "\u{feff}[[actions]\n".to_owned(),
    ];
    for text in &cases {
        let r = std::panic::catch_unwind(|| user(text));
        let Ok(r) = r else {
            panic!("panicked on {:.80?}", text);
        };
        let Err(e) = r else {
            panic!("accepted {:.120?}", text);
        };
        assert!(e.line >= 1 && e.column >= 1, "{e}");
        assert!(!e.message.chars().any(char::is_control), "{e:?}");
    }
    // An element that is long but legal still parses as one argv entry.
    let ok = user(&one(&format!("[\"{{ip}}\", \"{}\"]", "a".repeat(1_000)))).unwrap();
    assert_eq!(ok.get("u.a").unwrap().args.elements().len(), 2);
}
