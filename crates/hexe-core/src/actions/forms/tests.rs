//! Tests of the tool forms' typed options (PT-G2.3, playtest H2): the
//! built-in definitions, preview = argv, the edit rules, the loader.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use proptest::prelude::*;

use super::*;
use crate::actions::{OptionKind, OptionValue, SCAN_PROFILES};
use crate::tools::{Ffuf, Nmap, Sslscan, Subfinder, NMAP_DEFAULT_ARGS};

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_owned()).collect()
}

fn form(tool: &str) -> Arc<FormDef> {
    form_for(tool).unwrap()
}

fn adapter(tool: &str) -> Arc<dyn Tool> {
    match tool {
        "nmap" => Arc::new(Nmap),
        "ffuf" => Arc::new(Ffuf),
        "subfinder" => Arc::new(Subfinder),
        _ => Arc::new(Sslscan),
    }
}

fn target(tool: &str) -> ToolTarget {
    ToolTarget::parse(match tool {
        "nmap" => "10.0.0.0/28",
        "ffuf" => "https://app.test/FUZZ",
        "subfinder" => "example.com",
        _ => "app.test:443",
    })
    .unwrap()
}

fn opts(tool: &str) -> ToolOptions {
    match tool {
        "ffuf" => ToolOptions {
            wordlist: Some("/usr/share/wordlists/common.txt".into()),
            output_file: Some("{output_file}".into()),
            ..ToolOptions::default()
        },
        _ => ToolOptions::default(),
    }
}

fn run(tool: &str) -> FormRun {
    FormRun::new(
        form(tool),
        adapter(tool),
        target(tool),
        opts(tool),
        None,
        tool,
    )
}

const TOOLS: [&str; 4] = ["nmap", "ffuf", "subfinder", "sslscan"];

/// The forms load; their `args` are each adapter's own defaults, so an
/// unedited dialog shows exactly what the form runs today.
#[test]
fn builtin_forms_are_the_adapters_own_commands() {
    parse_forms(DEFAULT_FORMS_TOML).unwrap();
    assert_eq!(builtin_forms().len(), 4);
    assert_eq!(form("nmap").args, NMAP_DEFAULT_ARGS.map(str::to_owned));
    assert_eq!(form("subfinder").args, s(&["-all"]));
    assert!(form("ffuf").args.is_empty() && form("sslscan").args.is_empty());
    for tool in TOOLS {
        let f = form(tool);
        let a = f.options.assemble(&f.options.defaults(), &[]);
        assert_eq!(a.args, f.args, "{tool}: defaults assemble to args");
        let r = run(tool);
        let unedited = adapter(tool).command(&target(tool), &opts(tool)).unwrap();
        assert_eq!(r.spec(r.args_text()).unwrap(), unedited, "{tool}");
        let p = r.preview(r.args_text()).unwrap();
        assert_eq!(p.words, unedited.words(), "{tool}: preview = argv");
        assert_eq!(p.words.get(p.program).map(String::as_str), Some(tool));
    }
    assert!(
        form_for("nxc").is_none(),
        "nxc is not in the Run a tool form"
    );
}

/// B5: subfinder's `All sources` is a checkbox, ticked by default; cleared
/// it leaves `-all` out, as the form's own checkbox does.
#[test]
fn subfinder_all_sources_is_on_by_default() {
    let f = form("subfinder");
    let o = &f.options.options[0];
    assert_eq!(
        (o.id.as_str(), &o.default),
        ("all-sources", &OptionValue::Bool(true))
    );
    let r = run("subfinder");
    let mut v = f.options.defaults();
    v[0] = OptionValue::Bool(false);
    let args = f.options.assemble(&v, &s(&["-recursive"])).args;
    assert_eq!(
        r.spec(&args).unwrap().args,
        s(&["-d", "example.com", "-recursive", "-oJ", "-silent"])
    );
}

/// H2: every "Scan with nmap…" profile reads back into the nmap fields,
/// with nothing left in Raw arguments, and its preview is its command.
#[test]
fn scan_profiles_read_back_into_the_nmap_fields() {
    let f = form("nmap");
    let ports = f
        .options
        .options
        .iter()
        .position(|o| o.id == "ports")
        .unwrap();
    let scripts = f
        .options
        .options
        .iter()
        .position(|o| o.id == "scripts")
        .unwrap();
    let label = |i: usize, v: &OptionValue| match (&f.options.options[i].kind, v) {
        (OptionKind::Enum(values), OptionValue::Choice(k)) => values[*k].label.clone(),
        _ => String::new(),
    };
    let expect = [
        ("nmap.scan.quick", "Top 1000", "None"),
        ("nmap.scan.all_tcp", "All TCP", "None"),
        (
            "nmap.scan.default_scripts",
            "nmap default",
            "Default set (-sC)",
        ),
        ("nmap.scan.udp_top100", "UDP top 100 (root)", "None"),
    ];
    for (id, port, script) in expect {
        let p = SCAN_PROFILES.iter().find(|p| p.id == id).unwrap();
        let back = f.options.read_back(&p.args_vec()).unwrap();
        assert!(back.raw.is_empty(), "{id}: {:?}", back.raw);
        assert_eq!(label(ports, &back.values[ports]), port, "{id}");
        assert_eq!(label(scripts, &back.values[scripts]), script, "{id}");
        let r = FormRun::new(
            Arc::clone(&f),
            adapter("nmap"),
            target("nmap"),
            ToolOptions {
                args: Some(p.args_vec()),
                ..ToolOptions::default()
            },
            Some(p.args_vec()),
            p.label(),
        );
        let spec = r.spec(r.args_text()).unwrap();
        let mut want = p.args_vec();
        want.extend(s(&["-oX", "-", "10.0.0.0/28"]));
        assert_eq!(spec.args, want, "{id}");
        assert_eq!(r.default_args(), p.args_vec());
    }
}

/// The edit rules judge every word: the `Scripts` profile is the
/// definition's, a script category in Raw arguments is not; files, other
/// targets' lists and output files are refused per tool.
#[test]
fn edit_rules_judge_the_form_command() {
    let nmap = run("nmap");
    assert!(
        nmap.literal(&s(&["-sC", "-sV", "-T4"])).is_ok(),
        "the profile"
    );
    for bad in [
        s(&["--script", "vuln"]),
        s(&["--script=default,broadcast-ping"]),
        s(&["-sCV"]),
        s(&["-A"]),
        s(&["-iL", "/etc/hosts"]),
        s(&["-oN", "out.txt"]),
        s(&["-oX", "/tmp/x.xml"]),
    ] {
        assert!(nmap.literal(&bad).is_err(), "{bad:?}");
    }
    let sub = run("subfinder");
    for bad in [
        s(&["-dL", "domains.txt"]),
        s(&["-o", "out"]),
        s(&["-pc", "keys.yaml"]),
        s(&["-up"]),
    ] {
        assert!(sub.literal(&bad).is_err(), "{bad:?}");
    }
    let ffuf = run("ffuf");
    for bad in [
        s(&["-input-cmd", "id"]),
        s(&["-w", "/etc/passwd"]),
        s(&["-o", "/tmp/x"]),
        s(&["-request", "req.txt"]),
    ] {
        assert!(ffuf.literal(&bad).is_err(), "{bad:?}");
    }
    let ssl = run("sslscan");
    assert!(ssl.literal(&s(&["--targets=/etc/hosts"])).is_err());
    assert!(ssl.literal(&s(&["--tls12", "--ocsp"])).is_ok());
}

/// A form command has no placeholders: `{host}` is refused, a doubled
/// brace is a literal one.
#[test]
fn form_commands_are_literal() {
    let r = run("ffuf");
    let e = r.literal(&s(&["-H", "X: {host}"])).unwrap_err();
    assert_eq!(e.index, Some(1));
    assert_eq!(
        r.literal(&s(&["-H", "X: {{1}}"])).unwrap(),
        s(&["-H", "X: {1}"])
    );
    let spec = r.spec(&s(&["-mr", "a{{2}}"])).unwrap();
    assert!(spec.args.contains(&"a{2}".to_owned()));
}

/// QA-2980: an nmap target that names a port starts from `-sV -T4`; a
/// port preset then is a problem the dialog shows (the adapter's words).
#[test]
fn nmap_with_a_port_starts_from_the_port_arguments() {
    let t = ToolTarget::parse("10.0.0.5:8080").unwrap();
    let r = FormRun::new(
        form("nmap"),
        adapter("nmap"),
        t,
        ToolOptions::default(),
        None,
        "nmap",
    );
    assert_eq!(r.args_text(), s(&["-sV", "-T4"]));
    let spec = r.spec(r.args_text()).unwrap();
    assert_eq!(
        spec.args,
        s(&["-sV", "-T4", "-p", "8080", "-oX", "-", "10.0.0.5"])
    );
    let e = r.spec(&s(&["--top-ports", "100"])).unwrap_err();
    assert!(e.message.contains("names a port"), "{}", e.message);
    // Read back: Ports is `nmap default` (the target's port).
    let back = r.form.options.read_back(r.args_text()).unwrap();
    assert!(back.raw.is_empty());
}

/// The trust in enum profiles is the built-in forms' only: a user
/// `[[actions]]` choice that adds `-sC` is still refused when loading.
#[test]
fn user_action_enums_are_still_judged() {
    let text = "[[actions]]\nid = \"t\"\nlabel = \"T\"\ntool = \"nmap\"\nclass = \"active\"\n\
         match = { any = true }\nargs = [\"-sV\", \"{host}\"]\n\
         [[actions.options]]\nid = \"s\"\nlabel = \"S\"\nkind = \"enum\"\n\
         values = [{ label = \"None\", args = [] }, { label = \"Default\", args = [\"-sC\"] }]\n";
    let e = crate::actions::parse_actions(text, crate::actions::ActionOrigin::User).unwrap_err();
    assert!(e.message.contains("edit rules"), "{}", e.message);
}

#[test]
fn loader_refuses_bad_forms() {
    let ok = "[[forms]]\ntool = \"nmap\"\nlabel = \"nmap\"\nargs = [\"-sV\"]\n";
    assert_eq!(parse_forms(ok).unwrap().len(), 1);
    assert!(parse_forms("").unwrap().is_empty());
    for (bad, why) in [
        (format!("{ok}extra = 1\n"), "unknown key"),
        (format!("{ok}{ok}"), "duplicate"),
        (
            "[[forms]]\ntool = \"nmap\"\nlabel = \"nmap\"\nargs = [\"{host}\"]\n".to_owned(),
            "literal",
        ),
        (
            "[[forms]]\ntool = \"../x\"\nlabel = \"x\"\nargs = []\n".to_owned(),
            "tool id",
        ),
        (
            "[[forms]]\ntool = \"x\"\nlabel = \"\"\nargs = []\n".to_owned(),
            "label",
        ),
        (
            format!(
                "{ok}[[forms.options]]\nid = \"v\"\nlabel = \"V\"\nkind = \"bool\"\nflag = \"-sV\"\n"
            ),
            "fixed part",
        ),
        (
            format!(
                "{ok}[[forms.options]]\nid = \"v\"\nlabel = \"V\"\nkind = \"bool\"\nflag = \"-sV\"\ndefault = true\nbogus = 1\n"
            ),
            "unknown",
        ),
    ] {
        let e = parse_forms(&bad).unwrap_err();
        assert!(
            e.message.contains(why) || e.message.contains("unknown field"),
            "{why}: {}",
            e.message
        );
    }
}

proptest! {
    /// The loader never panics on hostile text.
    #[test]
    fn parse_forms_never_panics(text in "\\PC{0,400}") {
        let _ = parse_forms(&text);
    }

    /// Any field values and Raw words of the nmap form either preview as
    /// the adapter's command word for word, or are refused; values read
    /// back as they were set.
    #[test]
    fn nmap_values_preview_as_the_adapters_command(
        picks in proptest::collection::vec(0usize..8, 13),
        raw in proptest::collection::vec("[-a-zA-Z0-9=,./{}]{1,12}", 0..3),
    ) {
        let f = form("nmap");
        let values: Vec<OptionValue> = f
            .options
            .options
            .iter()
            .zip(&picks)
            .map(|(o, k)| match &o.kind {
                OptionKind::Bool => OptionValue::Bool(k % 2 == 0),
                OptionKind::Enum(v) => OptionValue::Choice(k % v.len()),
                OptionKind::Int { min, .. } => OptionValue::Text(if k % 3 == 0 {
                    String::new()
                } else {
                    (min + *k as i64).to_string()
                }),
                OptionKind::List { .. } => OptionValue::Text(if k % 2 == 0 {
                    String::new()
                } else {
                    format!("{},{}", 20 + k, 8000 + k)
                }),
                _ => OptionValue::Text(if k % 2 == 0 { String::new() } else { format!("{k}m") }),
            })
            .collect();
        for (o, v) in f.options.options.iter().zip(&values) {
            prop_assert!(o.check(v).is_ok());
        }
        let args = f.options.assemble(&values, &[]).args;
        let back = f.options.read_back(&args).unwrap();
        prop_assert_eq!(&back.values, &values);
        let r = run("nmap");
        let spec = r.spec(&args);
        if let Ok(spec) = &spec {
            let p = r.preview(&args).unwrap();
            prop_assert_eq!(&p.words, &spec.words());
            let mut want = r.literal(&args).unwrap();
            want.extend(s(&["-oX", "-", "10.0.0.0/28"]));
            prop_assert_eq!(&spec.args, &want);
        }
        let mut with_raw = args.clone();
        with_raw.extend(raw);
        if let Ok(spec) = r.spec(&with_raw) {
            prop_assert_eq!(r.preview(&with_raw).unwrap().words, spec.words());
        }
    }
}

/// sslscan's `--sni-name` names a host the form's scope check does not
/// see: refused in the form (a service action's confirm checks it).
#[test]
fn an_sni_name_is_refused_in_the_form() {
    let r = run("sslscan");
    for bad in [
        &["--sni-name=evil.test"][..],
        &["--sni-name", "evil.test"],
        &["-sni-name=x"],
    ] {
        let e = r.literal(&s(bad)).unwrap_err();
        assert_eq!(e.index, Some(0), "{bad:?}");
        assert!(e.message.contains("SNI name"), "{}", e.message);
    }
    assert!(r.literal(&s(&["--show-certificate"])).is_ok());
}
