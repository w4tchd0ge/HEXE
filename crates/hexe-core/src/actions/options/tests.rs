//! Tests of typed options (playtest G2): the loader's checks, assembling
//! and reading back, the raw splitter, and hostile definitions.

#![allow(clippy::unwrap_used)]

use proptest::prelude::*;

use super::*;
use crate::actions::{parse_actions, ActionDef, ActionOrigin, ActionRegistry};

fn builtin(id: &str) -> ActionDef {
    ActionRegistry::builtin()
        .unwrap()
        .get(id)
        .unwrap()
        .as_ref()
        .clone()
}

fn value(def: &ActionDef, id: &str) -> usize {
    def.options.options.iter().position(|o| o.id == id).unwrap()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_owned()).collect()
}

/// One action with `options` (TOML for `[[actions.options]]` entries).
fn action(args: &str, options: &str) -> Result<Vec<ActionDef>, crate::actions::ActionConfigError> {
    let text = format!(
        "[[actions]]\nid = \"t\"\nlabel = \"T\"\ntool = \"ffuf\"\nclass = \"active\"\n\
         match = {{ any = true }}\nargs = {args}\n{options}"
    );
    parse_actions(&text, ActionOrigin::User)
}

#[test]
fn builtin_defaults_assemble_to_the_actions_own_command() {
    for id in [
        "http.ffuf.common",
        "http.ffuf.raft-small",
        "ssh.nmap.enum",
        "ftp.nmap.anon",
        "ldap.nmap.rootdse",
        "rdp.nmap.enum",
        "mssql.nmap.info",
        "mysql.nmap.info",
        // PT-G2.2.
        "tls.sslscan",
        "tls.sslscan.starttls-smtp",
        "tls.sslscan.starttls-ftp",
        "tls.sslscan.starttls-ldap",
        "tls.sslscan.starttls-imap",
        "tls.sslscan.starttls-pop3",
        "tls.sslscan.starttls-mysql",
        "tls.sslscan.starttls-psql",
        "tls.sslscan.rdp",
        "smb.nxc.info",
        "smb.nxc.signing",
        "smb.nxc.null-session",
        "smb.nxc.guest-session",
        "smb.nxc.shares",
        "smb.nxc.shares.password",
        "smb.nxc.shares.hash",
    ] {
        let def = builtin(id);
        assert!(!def.options.is_empty(), "{id} has options");
        let a = def.options.assemble(&def.options.defaults(), &[]);
        assert_eq!(a.args, def.args_text(), "{id}");
        let back = def.options.read_back(&def.args_text()).unwrap();
        assert_eq!(back.values, def.options.defaults(), "{id}");
        assert!(back.raw.is_empty(), "{id}");
    }
    // Actions without options keep the list editor.
    assert!(builtin("smtp.swaks.banner").options.is_empty());
}

/// Every action of a tool offers the same fields (one set per tool).
#[test]
fn sslscan_and_nxc_actions_share_one_set_of_fields() {
    let ids = |id: &str| -> Vec<String> {
        builtin(id)
            .options
            .options
            .iter()
            .map(|o| o.id.clone())
            .collect()
    };
    let registry = ActionRegistry::builtin().unwrap();
    for (tool, first) in [("sslscan", "tls.sslscan"), ("nxc", "smb.nxc.info")] {
        let want = ids(first);
        assert!(want.len() >= 4, "{tool}: {want:?}");
        let mut n = 0;
        // MAP-SRC2: nxc's NFS and FTP actions have no SMB fields.
        for def in registry.actions().iter().filter(|d| d.tool == tool) {
            if tool == "nxc" && !def.id.starts_with("smb.") {
                assert_eq!(ids(&def.id), ["timeout", "jitter"], "{}", def.id);
                continue;
            }
            assert_eq!(ids(&def.id), want, "{}: same fields as {first}", def.id);
            n += 1;
        }
        assert!(n >= 7, "{tool}: {n} actions");
    }
}

/// PT-G2.2: sslscan reads its target only as its last argument, so
/// options and raw arguments go before it (`options_before`).
#[test]
fn sslscan_options_and_raw_go_before_the_target() {
    let def = builtin("tls.sslscan.starttls-smtp");
    let mut values = def.options.defaults();
    values[value(&def, "protocols")] = OptionValue::Choice(1);
    values[value(&def, "show-certificate")] = OptionValue::Bool(true);
    values[value(&def, "no-heartbleed")] = OptionValue::Bool(true);
    values[value(&def, "sni-name")] = OptionValue::Text("vhost.example".into());
    values[value(&def, "timeout")] = OptionValue::Text("10".into());
    values[value(&def, "ip-version")] = OptionValue::Choice(1);
    let a = def.options.assemble(&values, &s(&["--bugs"]));
    assert_eq!(
        a.args,
        s(&[
            "--no-colour",
            "--xml=-",
            "--starttls-smtp",
            "--tlsall",
            "--show-certificate",
            "--no-heartbleed",
            "--sni-name=vhost.example",
            "--ipv4",
            "--timeout=10",
            "--bugs",
            "{host}:{port}",
        ])
    );
    def.with_args(&a.args).unwrap();
    let back = def.options.read_back(&a.args).unwrap();
    assert_eq!(back.values, values);
    assert_eq!(back.raw, s(&["--bugs"]));
    // A typed local path is still refused by the edit rules.
    let mut bad = values.clone();
    bad[value(&def, "sni-name")] = OptionValue::Text("/etc/hosts".into());
    let a = def.options.assemble(&bad, &[]);
    assert!(def.with_args(&a.args).is_err());
}

#[test]
fn nxc_options_follow_the_fixed_command() {
    let def = builtin("smb.nxc.null-session");
    let mut values = def.options.defaults();
    values[value(&def, "timeout")] = OptionValue::Text("30".into());
    values[value(&def, "jitter")] = OptionValue::Text("1-3".into());
    values[value(&def, "no-smbv1")] = OptionValue::Bool(true);
    let a = def.options.assemble(&values, &[]);
    assert_eq!(
        a.args,
        s(&[
            "smb",
            "{ip}",
            "--port",
            "{port}",
            "-u",
            "",
            "-p",
            "",
            "--timeout",
            "30",
            "--jitter",
            "1-3",
            "--no-smbv1",
        ])
    );
    def.with_args(&a.args).unwrap();
    assert_eq!(def.options.read_back(&a.args).unwrap().values, values);
    let jitter = &def.options.options[value(&def, "jitter")];
    assert!(jitter.check(&OptionValue::Text("3-1".into())).is_err());
    // A command-running flag in raw words is still the edit rules' call.
    let a = def.options.assemble(&values, &s(&["-x", "whoami"]));
    assert!(def.with_args(&a.args).is_err());
}

/// One action with `options_before` and `options`.
fn action_before(
    args: &str,
    before: &str,
    options: &str,
) -> Result<Vec<ActionDef>, crate::actions::ActionConfigError> {
    let text = format!(
        "[[actions]]\nid = \"t\"\nlabel = \"T\"\ntool = \"sslscan\"\nclass = \"active\"\n\
         match = {{ any = true }}\nargs = {args}\noptions_before = {before:?}\n{options}"
    );
    parse_actions(&text, ActionOrigin::User)
}

#[test]
fn options_before_names_one_element_right_after_the_defaults() {
    let args = "[\"--no-colour\", \"--ocsp\", \"{host}:{port}\"]";
    let ocsp = "[[actions.options]]\nid = \"o\"\nlabel = \"O\"\nkind = \"bool\"\nflag = \"--ocsp\"\ndefault = true\n";
    let off =
        "[[actions.options]]\nid = \"o\"\nlabel = \"O\"\nkind = \"bool\"\nflag = \"--bugs\"\n";
    // Good: a default right before it, or none.
    let d = action_before(args, "{host}:{port}", ocsp).unwrap();
    let set = &d[0].options;
    let a = set.assemble(&[OptionValue::Bool(false)], &s(&["--bugs"]));
    assert_eq!(a.args, s(&["--no-colour", "--bugs", "{host}:{port}"]));
    let d = action_before(args, "{host}:{port}", off).unwrap();
    let a = d[0].options.assemble(&[OptionValue::Bool(true)], &[]);
    assert_eq!(
        a.args,
        s(&["--no-colour", "--ocsp", "--bugs", "{host}:{port}"])
    );
    // Refused: not in args, twice in args, defaults elsewhere, no options.
    for (args, before, options, why) in [
        (args, "{host}", ocsp, "exactly one element"),
        (
            "[\"{host}\", \"-x\", \"{host}\"]",
            "{host}",
            off,
            "exactly one element",
        ),
        (args, "--no-colour", ocsp, "right before options_before"),
        (args, "{host}:{port}", "", "needs [[actions.options]]"),
    ] {
        let e = action_before(args, before, options).unwrap_err();
        assert!(e.message.contains(why), "{before}: {}", e.message);
        assert!(e.line > 0);
    }
}

#[test]
fn ffuf_values_render_in_place_and_raw_goes_before_the_fixed_tail() {
    let def = builtin("http.ffuf.common");
    let mut values = def.options.defaults();
    values[value(&def, "threads")] = OptionValue::Text("10".into());
    values[value(&def, "hide-codes")] = OptionValue::Text("404,500-599".into());
    values[value(&def, "auto-calibrate")] = OptionValue::Bool(false);
    values[value(&def, "follow")] = OptionValue::Bool(true);
    let a = def.options.assemble(&values, &s(&["-H", "X-Test: 1"]));
    assert_eq!(
        a.args,
        s(&[
            "-u",
            "{origin}{path}FUZZ",
            "-w",
            "{wordlist}",
            "-fc",
            "404,500-599",
            "-t",
            "10",
            "-rate",
            "100",
            "-r",
            "-H",
            "X-Test: 1",
            "-of",
            "json",
            "-o",
            "{output_file}",
            "-noninteractive",
        ])
    );
    assert_eq!(
        a.sources.get(4),
        Some(&Source::Option(value(&def, "hide-codes")))
    );
    assert_eq!(a.sources.get(11), Some(&Source::Raw(0)));
    assert_eq!(a.sources.first(), Some(&Source::Fixed));
    // The whole command is still a valid edit.
    def.with_args(&a.args).unwrap();
    // And it reads back to the same fields.
    let back = def.options.read_back(&a.args).unwrap();
    assert_eq!(back.values, values);
    assert_eq!(back.raw, s(&["-H", "X-Test: 1"]));
}

#[test]
fn a_hand_edited_list_maps_back_and_keeps_unknown_options_verbatim() {
    let def = builtin("http.ffuf.common");
    // An old list-editor edit: options moved around, an unknown flag, the
    // fixed part in its place.
    let args = s(&[
        "-u",
        "{origin}{path}FUZZ",
        "-mc",
        "200,301",
        "-w",
        "{wordlist}",
        "-x-custom",
        "a b",
        "-t",
        "5",
        "-of",
        "json",
        "-o",
        "{output_file}",
        "-noninteractive",
    ]);
    let back = def.options.read_back(&args).unwrap();
    assert_eq!(
        back.values[value(&def, "match-codes")],
        OptionValue::Text("200,301".into())
    );
    assert_eq!(
        back.values[value(&def, "threads")],
        OptionValue::Text("5".into())
    );
    assert_eq!(
        back.values[value(&def, "rate")],
        OptionValue::Text(String::new())
    );
    assert_eq!(
        back.values[value(&def, "auto-calibrate")],
        OptionValue::Bool(false)
    );
    assert_eq!(back.raw, s(&["-x-custom", "a b"]));
    // A second -t stays raw; a value with a placeholder stays raw.
    let mut args2 = def.args_text();
    args2.insert(4, "-t".into());
    args2.insert(5, "9".into());
    args2.insert(4, "-e".into());
    args2.insert(5, "{host}".into());
    let back = def.options.read_back(&args2).unwrap();
    assert!(back.raw.contains(&"{host}".to_owned()), "{:?}", back.raw);
    assert!(back.raw.contains(&"40".to_owned()) || back.raw.contains(&"9".to_owned()));
    // The fixed part removed: not representable (the list editor opens).
    let mut gone = def.args_text();
    gone.retain(|a| a != "-noninteractive");
    assert_eq!(def.options.read_back(&gone), None);
}

#[test]
fn typed_values_are_literal_and_checked_by_kind() {
    let def = builtin("http.ffuf.common");
    let opt = |id: &str| def.options.options[value(&def, id)].clone();
    let t = |v: &str| OptionValue::Text(v.into());
    assert!(opt("threads").check(&t("0")).unwrap_err().contains("1-200"));
    assert!(opt("threads")
        .check(&t("4x"))
        .unwrap_err()
        .contains("whole number"));
    assert!(opt("hide-sizes")
        .check(&t("12,abc"))
        .unwrap_err()
        .contains("\"abc\""));
    assert!(opt("hide-codes")
        .check(&t("404,,500"))
        .unwrap_err()
        .contains("empty item"));
    assert!(opt("hide-codes").check(&t("999")).is_err());
    assert!(opt("match-codes").check(&t("all")).is_ok());
    assert!(opt("extensions")
        .check(&t("php"))
        .unwrap_err()
        .contains(".php"));
    assert!(opt("delay").check(&t("0.1-2")).is_ok());
    assert!(opt("delay").check(&t("2-0.1")).is_err());
    assert!(opt("threads").check(&t("")).is_ok(), "empty leaves it out");
    // Braces are doubled: a typed `{host}` is text, not a placeholder.
    let f = opt("extensions").fragment(&t(".{x}"));
    assert_eq!(f, s(&["-e", ".{{x}}"]));
    assert_eq!(unescape_braces(".{{x}}").as_deref(), Some(".{x}"));
    assert_eq!(unescape_braces("{host}"), None);
}

#[test]
fn nmap_options_follow_each_actions_own_command() {
    let ssh = builtin("ssh.nmap.enum");
    let ldap = builtin("ldap.nmap.rootdse");
    let v = |d: &ActionDef| d.options.defaults()[value(d, "versions")].clone();
    assert_eq!(v(&ssh), OptionValue::Bool(true));
    assert_eq!(v(&ldap), OptionValue::Bool(false));
    let mut values = ldap.options.defaults();
    values[value(&ldap, "timing")] = OptionValue::Choice(5);
    values[value(&ldap, "versions")] = OptionValue::Bool(true);
    values[value(&ldap, "host-timeout")] = OptionValue::Text("30m".into());
    let a = ldap.options.assemble(&values, &[]);
    assert_eq!(
        a.args.get(..6).unwrap(),
        &s(&["-T4", "--host-timeout", "30m", "-Pn", "-sV", "-p"])[..]
    );
    ldap.with_args(&a.args).unwrap();
    assert_eq!(ldap.options.read_back(&a.args).unwrap().values, values);
}

#[test]
fn the_loader_refuses_bad_option_definitions() {
    let base = "[\"-u\", \"{origin}/FUZZ\", \"-t\", \"40\"]";
    let one = |o: &str| action(base, &format!("[[actions.options]]\n{o}\n"));
    for (bad, why) in [
        ("id = \"t\"\nlabel = \"T\"\nkind = \"int\"\nflag = \"-t\"\ndefault = 41", "defaults"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"int\"\nflag = \"-t\"\ndefault = 40\nmax = 10", "default"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"nope\"", "kind must be"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"bool\"", "exactly one"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"bool\"\nflag = \"-x\"\nsep = \",\"", "does not apply"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"text\"\nflag = \"-config\"", "edit rules"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"path\"\nsource = \"wordlists\"", "wordlist"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"path\"\nsource = \"/etc\"", "source"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"text\"\nargs = [\"-x\"]", "{value}"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"text\"\nflag = \"-x y\"", "flag"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"int\"\nflag = \"-t\"\nfoo = 1", "unknown field"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"enum\"\nvalues = [{ label = \"a\", args = [\"-A\"] }]", "default"),
        ("id = \"t\"\nlabel = \"T\"\nkind = \"enum\"\nvalues = [{ label = \"a\", args = [\"{nope}\"] }]", "placeholder"),
    ] {
        let e = one(bad).unwrap_err();
        assert!(e.message.contains(why), "{bad}: {}", e.message);
        assert!(e.line > 0);
    }
    // A good one, and an option flag also in the fixed part is refused.
    one("id = \"t\"\nlabel = \"T\"\nkind = \"int\"\nflag = \"-t\"\ndefault = 40").unwrap();
    let e = action(
        "[\"-u\", \"{origin}/FUZZ\", \"-r\", \"-x\", \"-r\"]",
        "[[actions.options]]\nid = \"r\"\nlabel = \"R\"\nkind = \"bool\"\nflag = \"-r\"\ndefault = true\n",
    );
    assert!(e.is_err());
}

#[test]
fn raw_words_split_without_a_shell() {
    assert_eq!(
        split_words(r#"-H "X-Test: 1" -b 'a=1; b=2' \$HOME x\ y"#).unwrap(),
        s(&["-H", "X-Test: 1", "-b", "a=1; b=2", "$HOME", "x y"])
    );
    assert_eq!(split_words("  ").unwrap(), Vec::<String>::new());
    assert_eq!(split_words("''").unwrap(), s(&[""]));
    assert!(split_words("\"open").is_err());
    assert!(split_words("'open").is_err());
    assert!(split_words("end\\").is_err());
}

#[test]
fn counts_are_short_with_a_dot() {
    assert_eq!(short_count(512), "512");
    assert_eq!(short_count(4_746), "4.7k");
    assert_eq!(short_count(4_000), "4k");
    assert_eq!(short_count(250_000), "250k");
    assert_eq!(short_count(999_499), "999k");
    assert_eq!(short_count(1_200_000), "1.2M");
    assert_eq!(short_count(14_344_391), "14.3M");
}

proptest! {
    /// Any words join and split back unchanged.
    #[test]
    fn join_then_split_is_identity(words in prop::collection::vec(".{0,12}", 0..8)) {
        let joined = join_words(&words);
        prop_assert_eq!(split_words(&joined).unwrap(), words);
    }

    /// The splitter never panics on any line.
    #[test]
    fn split_never_panics(line in ".{0,80}") {
        let _ = split_words(&line);
    }

    /// Any values of the ffuf options, with any raw words, read back to
    /// what was assembled (or the list editor is offered: never a panic).
    #[test]
    fn ffuf_values_read_back(
        threads in prop::option::of(1u32..=200),
        codes in prop::option::of("[1-5][0-9][0-9](,[1-5][0-9][0-9]){0,3}"),
        ac in any::<bool>(),
        follow in any::<bool>(),
        raw in prop::collection::vec("[-a-zA-Z0-9 :{}]{0,8}", 0..4),
    ) {
        let def = builtin("http.ffuf.common");
        let mut values = def.options.defaults();
        values[value(&def, "threads")] = OptionValue::Text(threads.map(|t| t.to_string()).unwrap_or_default());
        values[value(&def, "hide-codes")] = OptionValue::Text(codes.unwrap_or_default());
        values[value(&def, "auto-calibrate")] = OptionValue::Bool(ac);
        values[value(&def, "follow")] = OptionValue::Bool(follow);
        let a = def.options.assemble(&values, &raw);
        if let Some(back) = def.options.read_back(&a.args) {
            // Same command again (raw words may have been claimed by an
            // option they spell).
            let again = def.options.assemble(&back.values, &back.raw).args;
            let (mut x, mut y) = (again, a.args.clone());
            x.sort();
            y.sort();
            prop_assert_eq!(x, y);
        }
    }

    /// Any values of the sslscan options, with any raw words, keep the
    /// target last and read back to the same command.
    #[test]
    fn sslscan_values_keep_the_target_last(
        protocols in 0usize..8,
        ip in 0usize..3,
        bools in prop::collection::vec(any::<bool>(), 8),
        timeout in prop::option::of(1u32..=600),
        sni in prop::option::of("[a-z]{1,8}(\\.[a-z]{1,8}){0,2}"),
        raw in prop::collection::vec("[-a-zA-Z0-9 :{}=]{0,8}", 0..4),
    ) {
        let def = builtin("tls.sslscan");
        let mut values = def.options.defaults();
        values[value(&def, "protocols")] = OptionValue::Choice(protocols);
        values[value(&def, "ip-version")] = OptionValue::Choice(ip);
        for (id, b) in [
            "show-certificate", "ocsp", "show-sigs", "no-heartbleed",
            "no-renegotiation", "no-compression", "no-fallback", "no-groups",
        ].iter().zip(&bools) {
            values[value(&def, id)] = OptionValue::Bool(*b);
        }
        values[value(&def, "timeout")] = OptionValue::Text(timeout.map(|t| t.to_string()).unwrap_or_default());
        values[value(&def, "sni-name")] = OptionValue::Text(sni.unwrap_or_default());
        let a = def.options.assemble(&values, &raw);
        prop_assert_eq!(a.args.last().map(String::as_str), Some("{host}:{port}"));
        if raw.is_empty() {
            prop_assert!(def.with_args(&a.args).is_ok(), "{:?}", a.args);
            let back = def.options.read_back(&a.args).unwrap();
            prop_assert_eq!(back.values, values);
        }
        if let Some(back) = def.options.read_back(&a.args) {
            let again = def.options.assemble(&back.values, &back.raw).args;
            let (mut x, mut y) = (again, a.args.clone());
            x.sort();
            y.sort();
            prop_assert_eq!(x, y);
        }
    }

    /// Hostile `options_before` values never panic the loader.
    #[test]
    fn hostile_options_before_never_panics(
        before in "[-a-z{}:]{0,12}",
        args in prop::sample::select(vec![
            "[\"{host}:{port}\"]",
            "[\"--ocsp\", \"{host}:{port}\"]",
            "[]",
        ]),
        default in any::<bool>(),
    ) {
        let o = format!("[[actions.options]]\nid = \"o\"\nlabel = \"O\"\nkind = \"bool\"\nflag = \"--ocsp\"\ndefault = {default}\n");
        if let Ok(defs) = action_before(args, &before, &o) {
            for d in defs {
                let a = d.options.assemble(&d.options.defaults(), &[]);
                prop_assert_eq!(a.args, d.args_text());
            }
        }
    }

    /// Hostile `[[actions.options]]` entries never panic the loader.
    #[test]
    fn hostile_option_definitions_never_panic(
        kind in prop::sample::select(vec!["bool", "int", "enum", "list", "path", "text", "x", ""]),
        flag in "[-a-z{}= ]{0,6}",
        default in prop::sample::select(vec!["1", "true", "\"x\"", "\"\"", "-9223372036854775808", "[1]"]),
        min in prop::option::of(any::<i64>()),
        max in prop::option::of(any::<i64>()),
        width in prop::option::of(any::<i64>()),
        sep in prop::option::of("[,;:| ]{0,2}"),
        item in prop::option::of("[a-z]{0,8}"),
        value_args in prop::collection::vec("[-a-z{}]{0,6}", 0..3),
        args in prop::sample::select(vec![
            "[\"{origin}\"]",
            "[\"-t\", \"40\", \"{host}\"]",
            "[\"{host}\", \"-x\", \"1\", \"-x\", \"1\"]",
        ]),
    ) {
        let mut o = format!("[[actions.options]]\nid = \"o\"\nlabel = \"O\"\nkind = \"{kind}\"\nflag = {flag:?}\ndefault = {default}\n");
        if let Some(m) = min { o.push_str(&format!("min = {m}\n")); }
        if let Some(m) = max { o.push_str(&format!("max = {m}\n")); }
        if let Some(w) = width { o.push_str(&format!("width = {w}\n")); }
        if let Some(sp) = &sep { o.push_str(&format!("sep = {sp:?}\n")); }
        if let Some(i) = &item { o.push_str(&format!("item = {i:?}\n")); }
        if kind == "enum" {
            o.push_str(&format!("values = [{{ label = \"a\", args = {value_args:?} }}, {{ label = \"b\" }}]\n"));
        }
        if let Ok(defs) = action(args, &o) {
            for d in defs {
                let a = d.options.assemble(&d.options.defaults(), &[]);
                prop_assert_eq!(a.args, d.args_text());
            }
        }
    }
}
