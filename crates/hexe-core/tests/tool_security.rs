//! G4 QA: command-construction security, scope-gate bypasses, runner
//! robustness regressions and parser fuzzing. Only `sh`/`printf` and fake
//! tool scripts are executed; never a real security tool, never the network.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::time::Duration;

use hexe_core::tools::{
    parse_ffuf_json, parse_nmap_xml, parse_subfinder_jsonl, CommandSpec, Confirmation, Decision,
    DiscoveryKind, Ffuf, GenericTool, GenericToolConfig, Nmap, OutputFormat, Subfinder,
    TargetPolicy, Tool, ToolError, ToolOptions, ToolRunner, ToolTarget,
};
use proptest::prelude::*;

/// Denies exactly one host, allows the rest.
#[derive(Debug)]
struct DenyOne(&'static str);

impl TargetPolicy for DenyOne {
    fn check(&self, host: &str) -> Decision {
        if host == self.0 {
            Decision::Denied
        } else {
            Decision::Allowed
        }
    }
}

fn hosts(v: &str) -> Vec<String> {
    ToolTarget::parse(v).unwrap().hosts().to_vec()
}

fn generic(args: &[&str]) -> GenericTool {
    GenericTool::new(
        "probe",
        GenericToolConfig {
            name: None,
            binary: "probe".into(),
            args: args.iter().map(|s| (*s).to_owned()).collect(),
            output: OutputFormat::Lines,
            finding: DiscoveryKind::Note,
            field: None,
            install_hint: None,
            version_args: None,
        },
    )
    .unwrap()
}

// ---- target validation / host extraction -----------------------------------

#[test]
fn url_host_cannot_inject_options() {
    // Regression: these produced nmap argv entries `--script=vuln` / `-ox`.
    for bad in [
        "http://--script=vuln/",
        "http://-oX/x",
        "https://user@-iL/",
        "http://[-1]/",
    ] {
        assert!(
            matches!(ToolTarget::parse(bad), Err(ToolError::InvalidTarget { .. })),
            "{bad:?} accepted"
        );
    }
}

#[test]
fn ambiguous_hosts_are_refused() {
    for bad in [
        // one target that tools would expand into several hosts
        "allowed.com,evil.com",
        "10.0.0.1-254",
        "10.0.0.*",
        "a.example -oN /tmp/x",
        "http://a.example b/",
        // resolver / URL-parser normalization the policy would not see
        "http://ev%69l.com/",
        "fe80::1%eth0",
        "127.1",
        "0x7f.1",
        "0x7f000001",
        "http://allowed.com\\@evil.com/",
        "allowed.com@evil.com",
        "bücher.example",
        // empty / malformed hosts
        "http://",
        "http://:80/",
        "http://[::1",
        "http://[::1]x/",
        "http://::1/",
        "a..example",
        ".",
        "1.2.3.4:abc",
        "10.0.0.0/abc",
        "10.0.0.0/999",
        "evil.com/path",
        "//evil.com",
    ] {
        assert!(
            matches!(ToolTarget::parse(bad), Err(ToolError::InvalidTarget { .. })),
            "{bad:?} accepted with hosts {:?}",
            ToolTarget::parse(bad).map(|t| t.hosts().to_vec())
        );
    }
}

#[test]
fn hosts_are_normalized_for_policy_matching() {
    assert_eq!(hosts("http://allowed.com@evil.com/"), ["evil.com"]);
    assert_eq!(hosts("http://evil.com#@allowed.com"), ["evil.com"]);
    assert_eq!(hosts("http://evil.com?@allowed.com"), ["evil.com"]);
    assert_eq!(hosts("http://u:p:x@evil.com:8080/"), ["evil.com"]);
    assert_eq!(hosts("EVIL.Com."), ["evil.com"]);
    assert_eq!(hosts("https://EVIL.com.:443/"), ["evil.com"]);
    assert_eq!(hosts("http://[0:0:0:0:0:0:0:1]:8080/"), ["::1"]);
    assert_eq!(hosts("[::1]:22"), ["::1"]);
    assert_eq!(hosts("::1"), ["::1"]);
    assert_eq!(hosts("http://a.example:/"), ["a.example"]);
    assert_eq!(hosts("10.0.0.0/24"), ["10.0.0.0/24"]);
    assert_eq!(hosts("2001:DB8::/32"), ["2001:db8::/32"]);
    assert_eq!(hosts("_srv.a-b.example"), ["_srv.a-b.example"]);
    // URL paths and queries may contain anything that is a single argv entry.
    assert_eq!(hosts("https://a.example/FUZZ?q=a b&x=-1"), ["a.example"]);
}

#[test]
fn scope_gate_cannot_be_slipped() {
    let runner = ToolRunner::default();
    let policy = DenyOne("evil.com");
    for target in [
        vec!["http://allowed.com@evil.com/"],
        vec!["http://evil.com#@allowed.com"],
        vec!["EVIL.COM."],
        // Both name a port: nmap scans the same ports on every host (QA-2980).
        vec!["allowed.com:8443", "https://evil.com:8443/x"],
        vec!["allowed.com", "a.allowed.com", "evil.com"],
    ] {
        let t = ToolTarget::many(&target).unwrap();
        for tool in [&Nmap as &dyn Tool, &Subfinder] {
            let p = runner
                .prepare(tool, &t, &ToolOptions::default(), &policy)
                .unwrap();
            assert_eq!(p.decision(), Decision::Denied, "{target:?} {}", tool.id());
            for c in [Confirmation::Confirmed, Confirmation::NotConfirmed] {
                assert!(matches!(
                    runner.launch(&p, c),
                    Err(ToolError::NotPermitted(Decision::Denied))
                ));
            }
        }
    }
}

#[test]
fn generic_host_placeholder_is_never_option_like() {
    let tool = generic(&["{host}", "--url={target}"]);
    let t = ToolTarget::parse("http://a.example/{host}?-x").unwrap();
    let spec = tool.command(&t, &ToolOptions::default()).unwrap();
    assert_eq!(spec.args, ["a.example", "--url=http://a.example/{host}?-x"]);
}

#[test]
fn invalid_env_names_and_nul_bytes_are_refused() {
    let runner = ToolRunner::default();
    for (k, v) in [
        ("A=B", "1"),
        ("", "1"),
        ("1A", "x"),
        ("A B", "x"),
        ("A", "x\0y"),
    ] {
        let mut spec = CommandSpec::new("true");
        spec.env.push((k.into(), v.into()));
        assert!(
            matches!(runner.spawn(&spec), Err(ToolError::InvalidCommand(_))),
            "{k:?}={v:?}"
        );
    }
    let spec = CommandSpec::new("true").arg("a\0b");
    assert!(matches!(
        runner.spawn(&spec),
        Err(ToolError::InvalidCommand(_))
    ));
}

#[test]
fn program_with_equals_is_not_rendered_as_an_assignment() {
    assert_eq!(CommandSpec::new("A=b").arg("x").to_string(), "'A=b' x");
    assert_eq!(CommandSpec::new("it's=").to_string(), "'it'\\''s='");
}

// ---- rendered command == executed command ----------------------------------

/// Retries `f` while exec fails with ETXTBSY: a test writes a fake tool
/// script and runs it at once, and a sibling test thread that forks in that
/// window briefly holds the script's write handle until its child execs.
#[cfg(unix)]
#[allow(dead_code)]
fn retry_busy<T>(mut f: impl FnMut() -> Result<T, ToolError>) -> Result<T, ToolError> {
    const ETXTBSY: i32 = 26;
    for _ in 0..test_clock::polls(10) {
        match f() {
            Err(ToolError::Spawn { source, .. }) if source.raw_os_error() == Some(ETXTBSY) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            other => return other,
        }
    }
    f()
}

#[cfg(unix)]
mod display_matches_exec {
    use super::*;
    use hexe_core::tools::RunOutput;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// A fake tool printing its env marker and argv, NUL-separated.
    fn argv_dumper(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hexe-g4sec-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fake tool's=bin");
        std::fs::write(
            &path,
            "#!/bin/sh\nprintf 'ENV=%s\\0' \"${HEXE_T-unset}\"\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    async fn run(spec: &CommandSpec) -> RunOutput {
        let h = retry_busy(|| ToolRunner::default().spawn(spec)).unwrap();
        tokio::time::timeout(Duration::from_secs(10), h.wait())
            .await
            .unwrap()
            .unwrap()
    }

    async fn assert_same(spec: &CommandSpec) {
        let direct = run(spec).await;
        let via_shell = run(&CommandSpec::new("sh").arg("-c").arg(spec.to_string())).await;
        assert!(direct.exit.success, "{spec}");
        assert_eq!(
            String::from_utf8_lossy(&direct.stdout.bytes),
            String::from_utf8_lossy(&via_shell.stdout.bytes),
            "rendered: {spec}"
        );
    }

    #[tokio::test]
    async fn every_adapter_renders_what_it_runs() {
        let bin = argv_dumper("adapters");
        let opts = ToolOptions {
            binary_path: Some(bin.clone()),
            extra_args: vec![
                "it's".into(),
                "$(id)".into(),
                "a b".into(),
                "`x`".into(),
                "*".into(),
                "~".into(),
                "{a,b}".into(),
                "#c".into(),
                "!".into(),
                "\\".into(),
                String::new(),
                "ü".into(),
                "x=y".into(),
            ],
            wordlist: Some("/lists/my words.txt".into()),
            output_file: Some(bin.with_file_name("out.json")),
            env: vec![("HEXE_T".into(), "v a'l $HOME".into())],
            ..ToolOptions::default()
        };
        let urls = ToolTarget::many(["https://a.example/FUZZ?q=a b&x='1'&y=$(id)"]).unwrap();
        let hosts = ToolTarget::many(["a.example", "10.0.0.0/24", "[::1]:22"]).unwrap();
        let generic = generic(&["-u", "{target}", "--h={host}", "{target}{host}"]);
        // nmap scans one address family per run (`-6` for IPv6).
        let hosts4 = ToolTarget::many(["a.example", "10.0.0.0/24"]).unwrap();
        // Every target names its port or none does (QA-2980: `-p 22`).
        let hosts6 = ToolTarget::many(["a.example:22", "[::1]:22"]).unwrap();
        let specs = [
            Nmap.command(&hosts4, &opts).unwrap(),
            Nmap.command(&hosts6, &opts).unwrap(),
            Subfinder.command(&hosts, &opts).unwrap(),
            Ffuf.command(&urls, &opts).unwrap(),
            generic.command(&urls, &opts).unwrap(),
        ];
        for spec in &specs {
            assert_same(spec).await;
        }
        let _ = std::fs::remove_dir_all(bin.parent().unwrap());
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]
        #[test]
        fn arbitrary_args_round_trip_through_sh(
            args in proptest::collection::vec("[^\\x00]{0,12}", 0..6),
            env in "[^\\x00]{0,8}",
        ) {
            let bin = argv_dumper("prop");
            let mut spec = CommandSpec::new(bin).args(args);
            spec.env.push(("HEXE_T".into(), env));
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(assert_same(&spec));
        }
    }
}

// ---- runner robustness ------------------------------------------------------

#[cfg(unix)]
mod runner {
    use super::*;
    use hexe_core::tools::ToolEvent;

    fn sh(script: &str) -> CommandSpec {
        CommandSpec::new("sh").arg("-c").arg(script)
    }

    /// Regression: a consumer slower than the drain grace used to lose the
    /// tail of stdout from the capture without setting `truncated`.
    #[tokio::test]
    async fn slow_consumer_never_loses_captured_output() {
        let runner = ToolRunner {
            channel_capacity: 2,
            drain_grace: Duration::from_millis(50),
            ..ToolRunner::default()
        };
        // 500 lines of 1000 bytes: far more than the pipe buffer, so the
        // reader is still behind when the child exits.
        let mut h = runner
            .spawn(&sh(
                "i=0; while [ $i -lt 500 ]; do printf '%04d%0996d\\n' $i 0; i=$((i+1)); done",
            ))
            .unwrap();
        let expected: Vec<u8> = (0..500)
            .flat_map(|n| format!("{n:04}{:0996}\n", 0).into_bytes())
            .collect();
        let mut events = Vec::new();
        let collect = async {
            while let Some(ev) = h.next_event().await {
                // A deliberately slow reader.
                tokio::time::sleep(Duration::from_millis(1)).await;
                events.push(ev);
            }
        };
        tokio::time::timeout(Duration::from_secs(60), collect)
            .await
            .unwrap();
        assert!(matches!(events.last(), Some(ToolEvent::Exited(e)) if e.success));
        let out = h.wait().await.unwrap();
        assert!(!out.stdout.truncated);
        assert_eq!(out.stdout.bytes.len(), expected.len());
        assert_eq!(out.stdout.bytes, expected);
        let streamed = events
            .iter()
            .filter(|e| matches!(e, ToolEvent::Stdout(_)))
            .count();
        if streamed < 500 {
            assert!(
                events
                    .iter()
                    .any(|e| matches!(e, ToolEvent::Error(m) if m.contains("not streamed"))),
                "dropped lines must be reported"
            );
        }
    }

    #[tokio::test]
    async fn abandoned_pipes_mark_capture_truncated_and_exited_is_last() {
        let runner = ToolRunner {
            drain_grace: Duration::from_millis(100),
            ..ToolRunner::default()
        };
        let mut h = runner
            .spawn(&sh("echo hi; (sleep 1; echo late) &"))
            .unwrap();
        let mut events = Vec::new();
        while let Some(ev) = h.next_event().await {
            events.push(ev);
        }
        assert!(matches!(events.last(), Some(ToolEvent::Exited(_))));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, ToolEvent::Exited(_)))
                .count(),
            1
        );
        let out = h.wait().await.unwrap();
        assert!(out.stdout.truncated);
        assert_eq!(out.stdout.bytes, b"hi\n");
    }

    #[tokio::test]
    async fn line_cap_holds_across_read_boundaries() {
        let runner = ToolRunner {
            max_line: 4,
            ..ToolRunner::default()
        };
        let mut h = runner
            .spawn(&sh("printf ab; sleep 0.05; printf 'cdefghij\\nxy\\n'"))
            .unwrap();
        let mut lines = Vec::new();
        while let Some(ev) = h.next_event().await {
            if let ToolEvent::Stdout(l) = ev {
                lines.push(l);
            }
        }
        assert_eq!(lines, ["abcd", "efgh", "ij", "xy"]);
    }

    /// Regression: a stale result file from an earlier run was parsed when
    /// the new run failed before writing its own.
    #[tokio::test]
    async fn stale_output_file_is_removed_before_launch() {
        let dir = std::env::temp_dir().join(format!("hexe-g4sec-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out.json");
        std::fs::write(&out, br#"{"results":[{"url":"http://stale/"}]}"#).unwrap();
        let opts = ToolOptions {
            binary_path: Some("false".into()),
            wordlist: Some("/w".into()),
            output_file: Some(out.clone()),
            ..ToolOptions::default()
        };
        let t = ToolTarget::parse("http://a.example/FUZZ").unwrap();
        let spec = Ffuf.command(&t, &opts).unwrap();
        let runner = ToolRunner::default();
        let run = retry_busy(|| runner.spawn(&spec))
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert!(!run.exit.success);
        assert!(matches!(
            runner.results(&spec, run).await,
            Err(ToolError::Io(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }
}

// ---- parser fuzzing -----------------------------------------------------------

fn xmlish() -> impl Strategy<Value = String> {
    let atom = prop_oneof![
        Just("<nmaprun>".to_owned()),
        Just("</nmaprun>".to_owned()),
        Just("<host>".to_owned()),
        Just("</host>".to_owned()),
        Just("<ports>".to_owned()),
        Just("</ports>".to_owned()),
        Just("<port protocol=\"tcp\" portid=\"80\">".to_owned()),
        Just("</port>".to_owned()),
        Just("<state state=\"open\"/>".to_owned()),
        Just("<address addr=\"::1\" addrtype=\"ipv6\"/>".to_owned()),
        Just("<hostnames><hostname name=\"a\"/></hostnames>".to_owned()),
        Just("<hosthint/>".to_owned()),
        Just("<script id=\"x\" output=\"&lt;\"><elem>1</elem></script>".to_owned()),
        Just("<!DOCTYPE nmaprun>".to_owned()),
        Just("<![CDATA[x]]>".to_owned()),
        Just("&amp;&bogus;".to_owned()),
        "[^<>]{0,6}".prop_map(|s| s),
    ];
    proptest::collection::vec(atom, 0..40).prop_map(|v| v.concat())
}

proptest! {
    #[test]
    fn parsers_never_panic_on_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = parse_nmap_xml(&bytes);
        let _ = parse_ffuf_json(&bytes);
        let _ = parse_subfinder_jsonl(&bytes);
        for tool in [&Nmap as &dyn Tool, &Ffuf, &Subfinder] {
            if let Ok(r) = tool.parse(&bytes) {
                let _ = tool.into_discoveries(&r);
            }
        }
    }

    #[test]
    fn nmap_never_panics_on_xmlish(doc in xmlish()) {
        if let Ok(run) = parse_nmap_xml(doc.as_bytes()) {
            let _ = Nmap.into_discoveries(&hexe_core::tools::ToolResult::Nmap(run));
        }
    }

    #[test]
    fn json_parsers_never_panic_on_jsonish(
        lines in proptest::collection::vec(
            prop_oneof![
                Just(r#"{"host":"a.example","sources":["x",1]}"#.to_owned()),
                Just(r#"{"host":5}"#.to_owned()),
                Just(r#"{"results":[{"url":"u","status":70000,"length":-1,"input":{"F":[1]}}]}"#.to_owned()),
                Just(r#"{"results":{}}"#.to_owned()),
                Just("[]".to_owned()),
                "[ -~]{0,20}",
            ],
            0..8,
        )
    ) {
        let doc = lines.join("\n");
        let _ = parse_subfinder_jsonl(doc.as_bytes());
        let _ = parse_ffuf_json(doc.as_bytes());
    }

    /// Whatever is accepted yields hosts that are safe to put in argv.
    #[test]
    fn accepted_targets_have_safe_hosts(s in "[ -~]{0,24}", pre in prop_oneof![Just(""), Just("http://"), Just("https://u@")]) {
        let raw = format!("{pre}{s}");
        if let Ok(t) = ToolTarget::parse(&raw) {
            for h in t.hosts() {
                prop_assert!(!h.is_empty());
                prop_assert!(!h.starts_with('-'), "{raw:?} -> {h:?}");
                prop_assert!(!h.ends_with('.'));
                prop_assert!(h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()
                    || matches!(b, b'.' | b'-' | b'_' | b':' | b'/')), "{raw:?} -> {h:?}");
            }
            let spec = Nmap.command(&t, &ToolOptions::default()).unwrap();
            prop_assert!(spec.args.iter().skip_while(|a| *a != "-").skip(1).all(|a| !a.starts_with('-')));
        }
    }
}
