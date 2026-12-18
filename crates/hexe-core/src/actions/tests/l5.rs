//! L5: the ffuf command a tester expects: `{origin}` without the default
//! port, the built-in ffuf defaults, one spelling of the target, and an
//! edited command checked like the definition's own.

use super::*;

const ORIGIN: &str = r#"
[[actions]]
id = "u.origin"
label = "origin"
tool = "ffuf"
class = "active"
match = { any = true }
args = ["-u", "{origin}/x"]
"#;

fn args_of(reg: &ActionRegistry, id: &str, h: &Host, s: &Service) -> Vec<String> {
    let fx = Fixture::new(reg);
    reg.prepare(id, h, s, &fx.env(&AlwaysAllow))
        .unwrap()
        .spec()
        .args
        .clone()
}

#[test]
fn origin_leaves_out_the_default_port_and_brackets_ipv6() {
    let reg = user(ORIGIN).unwrap();
    let ip = host(&["192.0.2.1"], &[]);
    let named = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    for (h, s, want) in [
        (&ip, service("http", 80, false), "http://192.0.2.1/x"),
        (&ip, service("http", 443, true), "https://192.0.2.1/x"),
        (&ip, service("http", 8080, false), "http://192.0.2.1:8080/x"),
        // http on 443 keeps it: 443 is https's default, not http's.
        (&ip, service("http", 443, false), "http://192.0.2.1:443/x"),
        (&ip, service("https", 80, true), "https://192.0.2.1:80/x"),
        (&named, service("http", 443, true), "https://www.example/x"),
        (
            &named,
            service("http", 8443, true),
            "https://www.example:8443/x",
        ),
    ] {
        assert_eq!(args_of(&reg, "u.origin", h, &s), ["-u", want]);
    }
    let v6 = host(&["2001:db8::1"], &[]);
    assert_eq!(
        args_of(&reg, "u.origin", &v6, &service("http", 8080, false)),
        ["-u", "http://[2001:db8::1]:8080/x"]
    );
    // A hostile best name blocks {origin} as it blocks {host}.
    let hostile = host(&["192.0.2.1"], &[("-oX /tmp/x", HostnameSource::User)]);
    let fx = Fixture::new(&reg);
    let b = reg
        .prepare(
            "u.origin",
            &hostile,
            &service("http", 80, false),
            &fx.env(&AlwaysAllow),
        )
        .unwrap_err();
    assert!(matches!(b.reason, BlockReason::UnsafeValue { .. }), "{b}");
    // {origin} names the target on its own; {origin}{port} is refused.
    assert!(user(&ORIGIN.replace("{origin}/x", "{origin}{port}")).is_err());
}

#[test]
fn builtin_ffuf_targets_the_origin_with_calibration_rate_and_threads() {
    let reg = ActionRegistry::builtin().unwrap();
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let args = args_of(&reg, "http.ffuf.common", &h, &service("http", 443, true));
    assert_eq!(
        args,
        [
            "-u",
            "https://www.example/FUZZ",
            "-w",
            "/lists/common.txt",
            "-ac",
            "-t",
            "40",
            "-rate",
            "100",
            "-of",
            "json",
            "-o",
            crate::jobs::OUTPUT_FILE,
            "-noninteractive"
        ]
    );
    // QA-192: one spelling: the name the command targets, in the label
    // the Jobs Target column shows too.
    let fx = Fixture::new(&reg);
    let p = reg
        .prepare(
            "http.ffuf.common",
            &h,
            &service("http", 443, true),
            &fx.env(&AlwaysAllow),
        )
        .unwrap();
    assert_eq!(p.target_label(), "www.example:443/tcp");
    let approved = p
        .clone()
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap();
    assert_eq!(approved.job_request().meta.target, "www.example:443/tcp");
    assert_eq!(target_spelling(&h).as_deref(), Some("www.example"));
    // An {ip} action is labelled by the address.
    let p = reg
        .prepare(
            "tls.sslscan",
            &host(&["192.0.2.1"], &[]),
            &service("http", 443, true),
            &fx.env(&AlwaysAllow),
        )
        .unwrap();
    assert_eq!(p.target_label(), "192.0.2.1:443/tcp");
    // QA-192: the confirm shows where the output goes.
    let p = reg
        .prepare(
            "http.ffuf.common",
            &h,
            &service("http", 443, true),
            &fx.env(&AlwaysAllow),
        )
        .unwrap();
    let shown = p.display_command_with_output("/tmp/hexe-job-XXXXXX/output");
    assert!(shown.contains("-o /tmp/hexe-job-XXXXXX/output "), "{shown}");
    assert!(!shown.contains("output_file"), "{shown}");
}

fn edit(args: &[&str]) -> RunOptions {
    RunOptions {
        args: Some(args.iter().map(|a| (*a).to_owned()).collect()),
        ..RunOptions::default()
    }
}

#[test]
fn an_edited_command_is_checked_like_the_definition() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let s = service("http", 443, true);
    let mut base: Vec<String> = reg.get("http.ffuf.common").unwrap().args_text();
    assert_eq!(base[1], "{origin}{path}FUZZ");
    base.extend([
        "-fc".to_owned(),
        "404".to_owned(),
        "-H".to_owned(),
        "Cookie: a=b".to_owned(),
    ]);
    let opts = RunOptions {
        args: Some(base.clone()),
        ..RunOptions::default()
    };
    let in_scope = scope(&["192.0.2.1", "www.example"], &[]);
    let p = reg
        .prepare_with("http.ffuf.common", &h, &s, &fx.env(&in_scope), &opts)
        .unwrap();
    assert!(p.edited());
    assert_eq!(p.args_text(), base.as_slice());
    assert_eq!(
        p.default_args(),
        reg.get("http.ffuf.common").unwrap().args_text()
    );
    assert!(p.spec().args.ends_with(&[
        "-fc".into(),
        "404".into(),
        "-H".into(),
        "Cookie: a=b".into()
    ]));
    assert_eq!(p.scope().decision, Decision::Allowed);
    // Always shown first, never "don't ask again", another trust key.
    assert!(p.needs_command_confirmation());
    assert!(!p.may_offer_dont_ask());
    let plain = reg
        .prepare("http.ffuf.common", &h, &s, &fx.env(&in_scope))
        .unwrap();
    assert_ne!(p.trust_key(), plain.trust_key());

    // A typed URL to another host is a scope target too (the target must
    // stay named: replacing {origin} outright is refused below).
    let mut other = base.clone();
    other.push("https://user@Other.test:8443/FUZZ?q".into());
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&in_scope),
            &RunOptions {
                args: Some(other.clone()),
                ..RunOptions::default()
            },
        )
        .unwrap();
    assert!(
        p.scope()
            .targets
            .contains(&("other.test".into(), Decision::NeedsConfirmation)),
        "{:?}",
        p.scope().targets
    );
    assert!(p.needs_scope_override());
    // Excluded: blocked.
    let excluding = scope(&["192.0.2.1", "www.example"], &["other.test"]);
    let b = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&excluding),
            &RunOptions {
                args: Some(other),
                ..RunOptions::default()
            },
        )
        .unwrap_err();
    assert_eq!(
        b.reason,
        BlockReason::ScopeDenied {
            target: "other.test".into()
        }
    );
    // A bare address typed as an argument, too.
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&in_scope),
            &edit(&[
                "-u",
                "{origin}/FUZZ",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
                "198.51.100.7:80",
            ]),
        )
        .unwrap();
    assert!(p
        .scope()
        .targets
        .iter()
        .any(|(t, d)| t == "198.51.100.7" && *d == Decision::NeedsConfirmation));
    // A header or a filter value is not a host: no scope question.
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&in_scope),
            &edit(&[
                "-u",
                "{origin}/FUZZ",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
                "X-Id:5",
                "-mc",
                "200,301",
                "key:1",
            ]),
        )
        .unwrap();
    assert_eq!(p.scope().decision, Decision::Allowed, "{:?}", p.scope());
    // Retargeting arguments need the override as in a definition (QA-153).
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&in_scope),
            &edit(&[
                "-u",
                "{origin}/FUZZ",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
                "-x",
                "http://127.0.0.1:8080",
            ]),
        )
        .unwrap();
    assert_eq!(p.retargets(), ["-x http://127.0.0.1:8080"]);
    assert!(p.needs_scope_override());

    // Refused: no target, {wordlist} or {output_file} dropped, a bad
    // placeholder, a control character, too many arguments.
    for (args, needle) in [
        (
            vec![
                "-u",
                "https://x.test/FUZZ",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
            ],
            "name the target",
        ),
        (
            vec!["-u", "{origin}/FUZZ", "-o", "{output_file}"],
            "keep {wordlist}",
        ),
        (
            vec!["-u", "{origin}/FUZZ", "-w", "{wordlist}"],
            "keep {output_file}",
        ),
        (
            vec![
                "-u",
                "{target}/FUZZ",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
            ],
            "unknown placeholder",
        ),
        (
            vec![
                "-u",
                "{origin}/FUZZ\n",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
            ],
            "control character",
        ),
        (
            vec![
                "-u",
                "{origin}{port}",
                "-w",
                "{wordlist}",
                "-o",
                "{output_file}",
            ],
            "literal text between",
        ),
        (vec![], "1-64 arguments"),
    ] {
        let b = reg
            .prepare_with("http.ffuf.common", &h, &s, &fx.env(&in_scope), &edit(&args))
            .unwrap_err();
        let why = b.reason.to_string();
        assert!(
            why.starts_with("invalid command: edited command: "),
            "{why}"
        );
        assert!(why.contains(needle), "{needle}: {why}");
    }
    let many: Vec<&str> = std::iter::once("{origin}")
        .chain(std::iter::repeat_n("-v", MAX_ARGS))
        .collect();
    let def = reg.get("tls.sslscan").unwrap();
    assert!(def
        .with_args(&many.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
        .is_err());
    // {creds.password} still needs secret_in_argv.
    let e = def
        .with_args(&["{host}:{port}".into(), "{creds.password}".into()])
        .unwrap_err();
    assert_eq!(e.index, Some(1));
    assert!(e.to_string().starts_with("argument 2: "), "{e}");
}

/// QA (L5 review): an edit can neither run a command, read a local file,
/// nor smuggle another host past the scope next to a placeholder or in a
/// spelling the scope check would not read.
#[test]
fn edited_commands_cannot_escape_the_scope_or_run_commands() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let s = service("http", 443, true);
    let in_scope = scope(&["192.0.2.1", "www.example"], &["excluded.test"]);
    let base = reg.get("http.ffuf.common").unwrap().args_text();
    let run = |change: &dyn Fn(&mut Vec<String>)| {
        let mut a = base.clone();
        change(&mut a);
        reg.prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&in_scope),
            &RunOptions {
                args: Some(a),
                ..RunOptions::default()
            },
        )
    };
    // Command execution, config and request files, local files.
    for extra in [
        ["-input-cmd", "id"],
        ["-config", "x"],
        ["-request", "r.txt"],
        ["-w", "/etc/shadow"],
        ["-H", "@h.txt"],
    ] {
        let b = run(&|a| a.extend(extra.iter().map(|x| (*x).to_owned()))).unwrap_err();
        assert!(
            b.reason
                .to_string()
                .starts_with("invalid command: edited command: "),
            "{extra:?}: {}",
            b.reason
        );
    }
    // Another host glued to a placeholder: userinfo, a suffix.
    for (url, other) in [
        ("{origin}@other.test/FUZZ", "other.test"),
        (
            "{scheme}://{host}.other.test/FUZZ",
            "www.example.other.test",
        ),
    ] {
        let p = run(&|a| a[1] = url.to_owned()).unwrap();
        assert!(
            p.scope()
                .targets
                .contains(&(other.to_owned(), Decision::NeedsConfirmation)),
            "{url}: {:?}",
            p.scope().targets
        );
        assert!(p.needs_scope_override());
    }
    let b = run(&|a| a[1] = "{origin}@excluded.test/FUZZ".to_owned()).unwrap_err();
    assert_eq!(
        b.reason,
        BlockReason::ScopeDenied {
            target: "excluded.test".into()
        }
    );
    // Spellings the scope cannot read: blocked, never skipped.
    for url in [
        "http://%65xcluded.test/FUZZ",
        "http://127.1/FUZZ",
        "http://2130706433/FUZZ",
        "http://excluded.test\\@www.example/FUZZ",
    ] {
        let b = run(&|a| a.push(url.to_owned())).unwrap_err();
        assert!(
            matches!(&b.reason, BlockReason::InvalidCommand(m) if m.contains("cannot check")),
            "{url}: {}",
            b.reason
        );
    }
    // The editor refuses them already, naming the argument.
    let mut a = base.clone();
    a.push("http://127.1/FUZZ".to_owned());
    let e = reg
        .get("http.ffuf.common")
        .unwrap()
        .with_args(&a)
        .unwrap_err();
    assert_eq!(e.index, Some(base.len()));
    let mut a = base.clone();
    a[1] = "{origin}%40other.test/FUZZ".to_owned();
    assert!(reg.get("http.ffuf.common").unwrap().with_args(&a).is_err());
    // IPv6 and a proxy are scope targets.
    let p = run(&|a| a.extend(["-x".to_owned(), "http://[2001:db8::9]:8080".to_owned()])).unwrap();
    assert!(p
        .scope()
        .targets
        .iter()
        .any(|(t, d)| t == "2001:db8::9" && *d == Decision::NeedsConfirmation));
}

/// QA L5 minor: a user action whose tool id is not `ffuf` but whose binary
/// is gets ffuf's edit rules and retargeting flags (`-r` included).
#[test]
fn edit_rules_follow_the_binary_name() {
    let reg = user(
        r#"
        [[actions]]
        id = "u.fuzz"
        label = "my fuzz"
        tool = "myfuzz"
        class = "active"
        match = { any = true }
        args = ["-u", "{origin}/FUZZ"]
        "#,
    )
    .unwrap();
    let mut fx = Fixture::new(&reg);
    fx.tools.insert(
        "myfuzz".into(),
        Availability::Present {
            path: PathBuf::from("/opt/bin/ffuf"),
            version: None,
        },
    );
    let h = host(&["192.0.2.1"], &[]);
    let s = service("http", 80, false);
    let in_scope = scope(&["192.0.2.1"], &[]);
    let refused = reg
        .prepare_with(
            "u.fuzz",
            &h,
            &s,
            &fx.env(&in_scope),
            &edit(&["-u", "{origin}/FUZZ", "-input-cmd", "id"]),
        )
        .unwrap_err();
    assert!(
        refused.reason.to_string().contains("runs a shell command"),
        "{}",
        refused.reason
    );
    let p = reg
        .prepare_with(
            "u.fuzz",
            &h,
            &s,
            &fx.env(&in_scope),
            &edit(&["-u", "{origin}/FUZZ", "-r"]),
        )
        .unwrap();
    assert_eq!(p.retargets(), ["-r"]);
    assert!(p.needs_scope_override());
}

/// L5 re-review: ffuf replaces a wordlist keyword wherever it appears in
/// `-u`, so an edit that picks a keyword inside the rendered host
/// (`-w {wordlist}:www` on `https://www.example/FUZZ`) or a `-u` that is
/// all keyword is blocked, though `-u` itself is the definition's own.
#[test]
fn ffuf_wordlist_keywords_cannot_turn_words_into_hosts() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let s = service("http", 443, true);
    let in_scope = scope(&["192.0.2.1", "www.example"], &[]);
    let base = reg.get("http.ffuf.common").unwrap().args_text();
    let run = |change: &dyn Fn(&mut Vec<String>)| {
        let mut a = base.clone();
        change(&mut a);
        reg.prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&in_scope),
            &RunOptions {
                args: Some(a),
                ..RunOptions::default()
            },
        )
    };
    for change in [
        &(|a: &mut Vec<String>| a[3] = "{wordlist}:www".into()) as &dyn Fn(&mut Vec<String>),
        &|a: &mut Vec<String>| a[3] = "{wordlist}:example".into(),
        &|a: &mut Vec<String>| a[3] = "{wordlist}:".into(),
        &|a: &mut Vec<String>| a[1] = "FUZZ".into(),
        &|a: &mut Vec<String>| a[1] = "https://FUZZ/".into(),
        &|a: &mut Vec<String>| {
            a[1] = "{scheme}://W2.{host}/FUZZ".into();
            a.extend(["-w".into(), "{wordlist}:W2".into()]);
        },
    ] {
        let b = run(change).unwrap_err();
        assert!(
            matches!(&b.reason, BlockReason::InvalidCommand(m) if m.starts_with("edited command: ")),
            "{}",
            b.reason
        );
    }
    // A keyword typed into the host is refused in the editor already.
    let mut a = base.clone();
    a[1] = "{scheme}://W2.{host}/FUZZ".into();
    a.extend(["-w".into(), "{wordlist}:W2".into()]);
    let e = reg
        .get("http.ffuf.common")
        .unwrap()
        .with_args(&a)
        .unwrap_err();
    assert_eq!(e.index, Some(1), "{}", e.message);
    // Keywords in the path stay ordinary ffuf use.
    let p = run(&|a| {
        a[1] = "{origin}/FUZZ.EXT".into();
        a.extend(["-w".into(), "{wordlist}:EXT".into()]);
    })
    .unwrap();
    assert!(p.edited());
}

/// L5 re-review (like QA-201): the retargeting arguments the confirm
/// lists (and a scope override logs) are read from the masked argv.
#[test]
fn retargets_are_shown_masked() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[]);
    let s = service("http", 80, false);
    let in_scope = scope(&["192.0.2.1"], &[]);
    let mut a = reg.get("http.ffuf.common").unwrap().args_text();
    a.extend(["-x".into(), "http://u:hunter2xyz@192.0.2.1:8080".into()]);
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&in_scope),
            &RunOptions {
                args: Some(a),
                ..RunOptions::default()
            },
        )
        .unwrap();
    assert_eq!(p.retargets().len(), 1, "{:?}", p.retargets());
    assert!(
        p.retargets()[0].starts_with("-x http://u:"),
        "{:?}",
        p.retargets()
    );
    assert!(
        !p.retargets()[0].contains("hunter2xyz"),
        "{:?}",
        p.retargets()
    );
    assert!(p.needs_scope_override());
}

/// PT-G2: the "Edit command" preview is the confirm's command line, word
/// for word, and an edit renders with this run's values.
#[test]
fn the_edit_preview_is_the_command_the_confirm_shows() {
    let reg = ActionRegistry::builtin().unwrap();
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let s = service("http", 443, true);
    let fx = Fixture::new(&reg);
    let p = reg
        .prepare("http.ffuf.common", &h, &s, &fx.env(&AlwaysAllow))
        .unwrap();
    let def = reg.get("http.ffuf.common").unwrap();
    let out = "$TMPDIR/hexe-job-XXXXXX/output.json";
    let same = p.preview(def, p.args_text(), None, out).unwrap();
    assert_eq!(same.words.join(" "), p.display_command_with_output(out));
    assert_eq!(same.program, 0);
    // An edit: its words, the wordlist named in the dialog.
    let mut args = p.args_text().to_vec();
    args.insert(4, "-fc".into());
    args.insert(5, "404".into());
    let edited = p
        .preview(def, &args, Some(("raft", "/lists/raft.txt")), out)
        .unwrap();
    let w = &edited.words;
    assert_eq!(w.get(1).map(String::as_str), Some("-u"));
    assert_eq!(
        w.get(2).map(String::as_str),
        Some("https://www.example/FUZZ")
    );
    assert_eq!(w.get(4).map(String::as_str), Some("/lists/raft.txt"));
    assert_eq!(w.get(5).map(String::as_str), Some("-fc"));
    // Refused as an edit is: the reason at the argument.
    args.push("-input-cmd".into());
    args.push("id".into());
    let e = p.preview(def, &args, None, out).unwrap_err();
    assert!(e.message.contains("shell command"), "{e}");
    assert!(e.index.is_some());
}

/// PT-G2.2: for sslscan and nxc the typed dialog's preview of an edit is
/// word for word the argv the edited run prepares (and sslscan's target
/// stays its last argument).
#[test]
fn g22_the_preview_is_the_edited_runs_argv_for_sslscan_and_nxc() {
    use crate::actions::OptionValue;
    let reg = ActionRegistry::builtin().unwrap();
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let fx = Fixture::new(&reg);
    let out = "$TMPDIR/hexe-job-XXXXXX/output";
    /// Action id, service, field values, raw words, the expected command.
    type Case<'a> = (
        &'a str,
        Service,
        &'a [(&'a str, OptionValue)],
        &'a [&'a str],
        &'a str,
    );
    let cases: [Case; 3] = [
        (
            "tls.sslscan",
            service("https", 443, true),
            &[
                ("protocols", OptionValue::Choice(1)),
                ("show-certificate", OptionValue::Bool(true)),
                ("sni-name", OptionValue::Text("vhost.example".into())),
                ("timeout", OptionValue::Text("10".into())),
            ],
            &["--bugs"],
            "/opt/bin/sslscan --no-colour --xml=- --tlsall --show-certificate \
             --sni-name=vhost.example --timeout=10 --bugs www.example:443",
        ),
        (
            "tls.sslscan.starttls-smtp",
            service("smtp", 25, false),
            &[("ip-version", OptionValue::Choice(1))],
            &[],
            "/opt/bin/sslscan --no-colour --xml=- --starttls-smtp --ipv4 www.example:25",
        ),
        (
            "smb.nxc.null-session",
            service("microsoft-ds", 445, false),
            &[
                ("timeout", OptionValue::Text("30".into())),
                ("jitter", OptionValue::Text("1-3".into())),
                ("no-smbv1", OptionValue::Bool(true)),
            ],
            &[],
            "/opt/bin/nxc smb 192.0.2.1 --port 445 -u '' -p '' --timeout 30 --jitter 1-3 \
             --no-smbv1",
        ),
    ];
    for (id, s, set, raw, want) in cases {
        let def = reg.get(id).unwrap();
        let mut values = def.options.defaults();
        for (k, v) in set {
            let i = def.options.options.iter().position(|o| o.id == *k).unwrap();
            values[i] = v.clone();
        }
        let raw: Vec<String> = raw.iter().map(|r| (*r).to_owned()).collect();
        let args = def.options.assemble(&values, &raw).args;
        let p = reg.prepare(id, &h, &s, &fx.env(&AlwaysAllow)).unwrap();
        let preview = p.preview(def, &args, None, out).unwrap();
        let edited = reg
            .prepare_with(
                id,
                &h,
                &s,
                &fx.env(&AlwaysAllow),
                &RunOptions {
                    args: Some(args.clone()),
                    ..RunOptions::default()
                },
            )
            .unwrap();
        assert!(edited.edited(), "{id}");
        assert_eq!(
            preview.words.join(" "),
            edited.display_command_with_output(out),
            "{id}"
        );
        assert_eq!(preview.words.join(" "), want, "{id}");
        if def.tool == "sslscan" {
            let last = edited.spec().args.last().cloned().unwrap_or_default();
            assert!(last.starts_with("www.example:"), "{id}: {last}");
        }
    }
}
