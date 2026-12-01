//! Action registry tests: built-ins, config validation, matching,
//! hostile values (design §8), scope gate, confirmations.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::cell::Cell;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::PathBuf;

static NO_PROBLEMS: BTreeMap<String, &str> = BTreeMap::new();
use std::time::SystemTime;

use super::*;
use crate::assets::{Host, HostId, Hostname, HostnameSource, Proto, Service, ServiceId, Tunnel};
use crate::scope::{Scope, ScopeRule};
use crate::tools::{AlwaysAllow, AlwaysConfirm, Decision, GenericToolConfig, TargetPolicy};

fn host(addrs: &[&str], names: &[(&str, HostnameSource)]) -> Host {
    Host {
        id: HostId(1),
        addresses: addrs.iter().map(|a| a.parse::<IpAddr>().unwrap()).collect(),
        mac: None,
        hostnames: names
            .iter()
            .map(|(n, s)| Hostname {
                name: (*n).to_owned(),
                source: *s,
                validated: crate::assets::validate::hostname(n).is_ok(),
            })
            .collect(),
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".into(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        notes: String::new(),
    }
}

fn service(name: &str, port: u16, tls: bool) -> Service {
    Service {
        source: None,
        id: ServiceId(7),
        host_id: HostId(1),
        proto: Proto::Tcp,
        port,
        state: "open".into(),
        name: Some(name.to_owned()),
        product: None,
        version: None,
        extrainfo: None,
        ostype: None,
        tunnel: tls.then_some(Tunnel::Ssl),
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        seen_in_last_import: true,
    }
}

/// Every tool present at `/opt/bin/<id>`, every wordlist configured.
struct Fixture {
    tools: BTreeMap<String, Availability>,
    wordlists: BTreeMap<String, PathBuf>,
    trusted: TrustedActions,
}

impl Fixture {
    fn new(reg: &ActionRegistry) -> Self {
        let tools = reg
            .tools()
            .map(|t| {
                (
                    t.id.clone(),
                    Availability::Present {
                        path: PathBuf::from(format!("/opt/bin/{}", t.id)),
                        version: Some("1.0".into()),
                    },
                )
            })
            .collect();
        let wordlists = ["common", "raft-small-directories", "smtp-users"]
            .iter()
            .map(|w| ((*w).to_owned(), PathBuf::from(format!("/lists/{w}.txt"))))
            .collect();
        Self {
            tools,
            wordlists,
            trusted: TrustedActions::new(),
        }
    }

    fn env<'a>(&'a self, policy: &'a dyn TargetPolicy) -> PrepareEnv<'a> {
        PrepareEnv {
            session: None,
            policy,
            tools: &self.tools,
            wordlists: &self.wordlists,
            wordlist_problems: &NO_PROBLEMS,
            trusted: &self.trusted,
            creds: CredEnv::NONE,
        }
    }
}

fn user(text: &str) -> Result<ActionRegistry, ActionConfigError> {
    ActionRegistry::load(Some(text), &BTreeMap::new())
}

/// Every approval the UI could give: confirmed, with an override.
fn everything(p: &PreparedAction) -> Approval {
    Approval {
        command_confirmed: true,
        scope_override: Some(ScopeOverride::now(p)),
    }
}

// --- built-ins ---------------------------------------------------------------

#[test]
fn builtins_parse_and_none_is_intrusive() {
    let reg = ActionRegistry::builtin().unwrap();
    assert!(reg.actions().len() >= 20);
    for d in reg.actions() {
        assert_ne!(d.class, ActionClass::Intrusive, "{} is intrusive", d.id);
        assert_eq!(d.origin, ActionOrigin::Builtin);
        assert!(reg.tool(&d.tool).is_some(), "{}", d.id);
    }
    // The same check over the raw file, independent of the registry.
    let raw: toml::Table = toml::from_str(DEFAULT_ACTIONS_TOML).unwrap();
    let list = raw["actions"].as_array().unwrap();
    assert_eq!(list.len(), reg.actions().len());
    for a in list {
        assert_ne!(a["class"].as_str(), Some("intrusive"));
    }
    let mut fps: Vec<&str> = reg
        .actions()
        .iter()
        .map(|d| d.fingerprint.as_str())
        .collect();
    fps.sort_unstable();
    fps.dedup();
    // Two ffuf actions differ only by wordlist: still distinct.
    assert_eq!(fps.len(), reg.actions().len());
}

#[test]
fn builtins_cover_the_design_services() {
    let reg = ActionRegistry::builtin().unwrap();
    let ids =
        |s: &Service| -> Vec<String> { reg.matching(s).iter().map(|d| d.id.clone()).collect() };
    let has = |s: &Service, tool: &str| reg.matching(s).iter().any(|d| d.tool == tool);
    assert!(has(&service("http", 80, false), "ffuf"));
    assert!(!has(&service("http", 80, false), "sslscan"));
    assert!(has(&service("http", 443, true), "sslscan"));
    assert!(has(&service("https", 8443, false), "sslscan"));
    assert!(has(&service("http-proxy", 8080, false), "ffuf"));
    assert!(has(&service("microsoft-ds", 445, false), "nxc"));
    assert!(has(&service("netbios-ssn", 139, false), "nxc"));
    // By port when nmap names it oddly.
    assert!(has(&service("unknown", 445, false), "nxc"));
    assert!(has(&service("smtp", 25, false), "swaks"));
    assert!(has(&service("smtp", 25, false), "smtp-user-enum"));
    assert!(has(&service("ssh", 22, false), "nmap"));
    assert!(has(&service("ftp", 21, false), "nmap"));
    assert!(ids(&service("ftp", 21, false)).contains(&"tls.sslscan.starttls-ftp".to_owned()));
    assert!(has(&service("ldap", 389, false), "nmap"));
    assert!(has(&service("ms-wbt-server", 3389, false), "nmap"));
    assert!(has(&service("ms-sql-s", 1433, false), "nmap"));
    assert!(has(&service("mysql", 3306, false), "nmap"));
    assert!(
        ids(&service("postgresql", 5432, false)).contains(&"tls.sslscan.starttls-psql".to_owned())
    );
    // Grouped by class, then in definition order (UX §15.17 #1).
    let m = reg.matching(&service("smtp", 25, false));
    let pos = |id: &str| reg.actions().iter().position(|d| d.id == id);
    assert!(m
        .windows(2)
        .all(|w| (w[0].class, pos(&w[0].id)) <= (w[1].class, pos(&w[1].id))));
}

// --- matching ----------------------------------------------------------------

#[test]
fn service_matching_rules() {
    let reg = user(
        r#"
        [[actions]]
        id = "t.ssl"
        label = "ssl http"
        tool = "probe"
        class = "passive"
        match = { service = ["ssl/http"] }
        args = ["{ip}"]

        [[actions]]
        id = "t.range"
        label = "range"
        tool = "probe"
        class = "passive"
        match = { port = ["8000-8100", 9000], proto = "any" }
        args = ["{ip}"]

        [[actions]]
        id = "t.udp"
        label = "udp"
        tool = "probe"
        class = "passive"
        match = { service = ["snmp"], proto = "udp" }
        args = ["{ip}"]

        [[actions]]
        id = "t.plain"
        label = "plain only"
        tool = "probe"
        class = "passive"
        match = { any = true, tls = "no" }
        args = ["{ip}"]
        "#,
    )
    .unwrap();
    let ids = |s: &Service| -> Vec<&str> {
        reg.matching(s)
            .iter()
            .filter(|d| d.origin == ActionOrigin::User)
            .map(|d| d.id.as_str())
            .collect()
    };
    assert_eq!(ids(&service("http", 443, true)), ["t.ssl"]);
    assert_eq!(ids(&service("ssl/http", 443, false)), ["t.ssl"]);
    assert_eq!(ids(&service("HTTP", 80, false)), ["t.plain"]);
    let mut s = service("x", 8050, false);
    // Definition order within a class (UX §15.17 #1).
    assert_eq!(ids(&s), ["t.range", "t.plain"]);
    s.proto = Proto::Udp;
    assert_eq!(ids(&s), ["t.range"]);
    let mut snmp = service("snmp", 161, false);
    assert!(ids(&snmp).is_empty() || ids(&snmp) == ["t.plain"]);
    snmp.proto = Proto::Udp;
    assert_eq!(ids(&snmp), ["t.udp"]);
    // Closed and filtered ports get nothing; open|filtered does.
    let mut closed = service("x", 9000, false);
    closed.state = "closed".into();
    assert!(ids(&closed).is_empty());
    closed.state = "filtered".into();
    assert!(ids(&closed).is_empty());
    closed.state = "open|filtered".into();
    assert_eq!(ids(&closed), ["t.range", "t.plain"]);
    // A service without a name matches by port only.
    let mut anon = service("x", 9000, false);
    anon.name = None;
    assert_eq!(ids(&anon), ["t.range", "t.plain"]);
}

// --- config validation -------------------------------------------------------

#[test]
fn config_errors_carry_line_and_column() {
    let base = |args: &str, extra: &str| {
        format!(
            "[ui]\ntheme = \"dark\"\n\n[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"probe\"\nclass = \"active\"\nmatch = {{ any = true }}\nargs = {args}\n{extra}"
        )
    };
    let cases: &[(String, usize, &str)] = &[
        (
            base(r#"["-u", "{target}"]"#, ""),
            10,
            "unknown placeholder {target}",
        ),
        (
            base(r#"["{host}", "x={creds.password}"]"#, ""),
            10,
            "puts the secret in argv",
        ),
        (base(r#"["{host}{port}"]"#, ""), 10, "literal text between"),
        (base(r#"["-v"]"#, ""), 10, "{host}, {ip} or {origin}"),
        (base(r#"[]"#, ""), 10, "1-64"),
        (
            base(r#"["{ip}", "{wordlist}"]"#, ""),
            10,
            "names no wordlist",
        ),
        (
            base(r#"["{ip}"]"#, "wordlist = \"common\"\n"),
            11,
            "never use {wordlist}",
        ),
        (
            base(r#"["{ip}"]"#, "output = \"xml\"\n"),
            11,
            "output must be",
        ),
        (
            base(r#"["{ip}"]"#, "timeout_secs = 0\n"),
            11,
            "timeout_secs",
        ),
        (base(r#"["{ip}"]"#, "bogus = 1\n"), 11, "unknown field"),
        (base(r#"["{ip}", "a\u0007"]"#, ""), 10, "control character"),
    ];
    for (text, line, needle) in cases {
        let e = user(text).unwrap_err();
        assert_eq!(e.line, *line, "{needle}: {e}");
        assert!(e.message.contains(needle), "{needle}: {e}");
        assert!(e.column >= 1);
    }
    // Errors in other fields point at them.
    let e = user("[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"/bin/sh\"\nclass = \"active\"\nmatch = { any = true }\nargs = [\"{ip}\"]\n").unwrap_err();
    assert_eq!((e.line, e.column), (4, 8), "{e}");
    let e = user("[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"x\"\nclass = \"evil\"\nmatch = { any = true }\nargs = [\"{ip}\"]\n").unwrap_err();
    assert_eq!(e.line, 5, "{e}");
    let e = user("[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"x\"\nclass = \"active\"\nmatch = {}\nargs = [\"{ip}\"]\n").unwrap_err();
    assert_eq!(e.line, 6, "{e}");
    assert!(e.message.contains("any = true"));
    let e = user("[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"x\"\nclass = \"active\"\nmatch = { port = [0] }\nargs = [\"{ip}\"]\n").unwrap_err();
    assert_eq!(e.line, 6, "{e}");
    let e = user("[[actions]]\nid = \"Bad Id\"\nlabel = \"A\"\ntool = \"x\"\nclass = \"active\"\nmatch = { any = true }\nargs = [\"{ip}\"]\n").unwrap_err();
    assert_eq!((e.line, e.column), (2, 6), "{e}");
    // Duplicates, and reusing a built-in id.
    let one = "[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"x\"\nclass = \"active\"\nmatch = { any = true }\nargs = [\"{ip}\"]\n";
    let e = user(&format!("{one}{one}")).unwrap_err();
    assert_eq!(e.line, 9, "{e}");
    assert!(e.message.contains("duplicate"));
    let e = user(&one.replace("u.a", "http.ffuf.common")).unwrap_err();
    assert_eq!(e.line, 2, "{e}");
    assert!(e.message.contains("built-in"));
    // Wrong types are TOML errors with a position too.
    let e = user("[[actions]]\nid = 3\n").unwrap_err();
    assert_eq!(e.line, 2, "{e}");
    // Other config keys are none of our business.
    let reg = user("[ui]\ntheme = \"dark\"\n[tools.x]\nbinary = \"x\"\n").unwrap();
    assert_eq!(
        reg.actions().len(),
        ActionRegistry::builtin().unwrap().actions().len()
    );
}

#[test]
fn generic_tools_supply_binary_and_hint() {
    let mut generic = BTreeMap::new();
    generic.insert(
        "httpx".to_owned(),
        GenericToolConfig {
            name: None,
            binary: "/opt/pd/httpx".into(),
            args: vec!["-u".into(), "{target}".into()],
            output: crate::tools::OutputFormat::Lines,
            finding: crate::tools::DiscoveryKind::Url,
            field: None,
            install_hint: Some("go install httpx".into()),
            version_args: Some(vec!["-version".into()]),
        },
    );
    let text = "[[actions]]\nid = \"u.httpx\"\nlabel = \"httpx\"\ntool = \"httpx\"\nclass = \"passive\"\nmatch = { service = [\"http*\"] }\nargs = [\"-u\", \"{scheme}://{host}:{port}\"]\n";
    let reg = ActionRegistry::load(Some(text), &generic).unwrap();
    let t = reg.tool("httpx").unwrap();
    assert_eq!(t.binary, "/opt/pd/httpx");
    assert_eq!(t.install_hint, "go install httpx");
    assert_eq!(t.version_args, ["-version"]);
    // `[tools.*]` entries are not offered as actions by themselves.
    let other = ActionRegistry::load(None, &generic).unwrap();
    assert!(other.actions().iter().all(|d| d.tool != "httpx"));
}

// --- hostile values (design §8) ----------------------------------------------

const HOSTILE: &[&str] = &[
    "-oX /tmp/x",
    ";rm -rf ~",
    "--script=evil",
    "a\x1b]52;c;aGVsbG8=\x07",
    "foo bar",
    "$(id).example",
    "a`id`.example",
];

#[test]
fn hostile_hostnames_block_and_never_spawn() {
    let long = "a".repeat(300);
    let mut names: Vec<&str> = HOSTILE.to_vec();
    names.push(&long);
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let services = [
        service("http", 80, false),
        service("http", 443, true),
        service("smtp", 25, false),
        service("microsoft-ds", 445, false),
        service("ssh", 22, false),
        service("ftp", 21, false),
    ];
    let spawned = Cell::new(0usize);
    for name in &names {
        for source in [HostnameSource::Ptr, HostnameSource::User] {
            let h = host(&["192.0.2.10"], &[(name, source)]);
            for s in &services {
                for entry in reg.actions_for(s, &h, &fx.env(&AlwaysAllow)) {
                    let uses_host = entry.def.args.uses(Placeholder::Host);
                    let result = reg.prepare(&entry.def.id, &h, s, &fx.env(&AlwaysAllow));
                    if uses_host {
                        let b = result.as_ref().unwrap_err();
                        assert!(
                            matches!(
                                b.reason,
                                BlockReason::UnsafeValue {
                                    placeholder: Placeholder::Host,
                                    ..
                                }
                            ),
                            "{name:?} {}: {:?}",
                            entry.def.id,
                            b.reason
                        );
                        assert_eq!(entry.blocked_reason.as_ref(), Some(&b.reason));
                        // The reason is printable: no raw control bytes.
                        let text = b.reason.to_string();
                        assert!(!text.chars().any(char::is_control), "{text:?}");
                        assert!(text.chars().count() < 200, "{text}");
                    }
                    // Whatever is approved, the hostile text never reaches
                    // a spawned argv; {host} actions never spawn.
                    if let Ok(p) = result {
                        let approved = p.clone().approve(everything(&p)).unwrap();
                        approved.spawn_with(|spec| {
                            assert!(!uses_host, "{} spawned", entry.def.id);
                            for a in &spec.args {
                                assert!(!a.contains(name), "{a:?}");
                            }
                            spawned.set(spawned.get() + 1);
                        });
                    }
                }
            }
        }
    }
    // Only the {ip}-only actions ran (nmap, nxc, smtp-user-enum).
    assert!(spawned.get() > 0);
}

#[test]
fn hostile_name_with_host_only_actions_spawns_nothing() {
    let reg = user(
        r#"
        [[actions]]
        id = "u.host"
        label = "by name"
        tool = "probe"
        class = "active"
        match = { any = true, proto = "any" }
        args = ["--target", "{host}"]

        [[actions]]
        id = "u.url"
        label = "by url"
        tool = "probe"
        class = "active"
        match = { any = true, proto = "any" }
        args = ["{scheme}://{host}:{port}/"]
        "#,
    )
    .unwrap();
    let fx = Fixture::new(&reg);
    let long = "b".repeat(300);
    let mut names: Vec<&str> = HOSTILE.to_vec();
    names.push(&long);
    let mut spawned = 0;
    for name in names {
        let h = host(&["192.0.2.10"], &[(name, HostnameSource::Ptr)]);
        let s = service("weird", 1234, false);
        for id in ["u.host", "u.url"] {
            match reg.prepare(id, &h, &s, &fx.env(&AlwaysAllow)) {
                Ok(p) => {
                    let a = p.clone().approve(everything(&p)).unwrap();
                    a.spawn_with(|_| spawned += 1);
                }
                Err(b) => assert!(matches!(b.reason, BlockReason::UnsafeValue { .. })),
            }
        }
    }
    assert_eq!(spawned, 0, "the spawner must never be called");
}

#[test]
fn values_are_canonical_and_one_element_is_one_arg() {
    let reg = user(
        r#"
        [[actions]]
        id = "u.all"
        label = "all"
        tool = "probe"
        class = "passive"
        match = { any = true }
        args = ["{host}:{port}", "{ip}", "{scheme}://{ip}/x", "--out={output_file}", "-w", "{wordlist}", "{{literal}}"]
        output = "lines"
        wordlist = "common"
        "#,
    )
    .unwrap();
    let fx = Fixture::new(&reg);
    let s = service("http", 443, true);
    // Upper-case name, trailing root dot: the validator's value is used.
    let h = host(
        &["192.0.2.1"],
        &[("WWW.Example.COM.", HostnameSource::User)],
    );
    let p = reg.prepare("u.all", &h, &s, &fx.env(&AlwaysAllow)).unwrap();
    assert_eq!(
        p.spec().args,
        [
            "www.example.com:443",
            "192.0.2.1",
            "https://192.0.2.1/x",
            "--out={output_file}",
            "-w",
            "/lists/common.txt",
            "{literal}"
        ]
    );
    assert_eq!(p.spec().program, PathBuf::from("/opt/bin/probe"));
    assert_eq!(p.output_file(), Some(std::path::Path::new("{output_file}")));
    assert_eq!(
        p.display_command(),
        "/opt/bin/probe www.example.com:443 192.0.2.1 https://192.0.2.1/x '--out={output_file}' -w /lists/common.txt '{literal}'"
    );
    assert_eq!(p.argv_redacted()[0], "/opt/bin/probe");
    // IPv6: bracketed inside an element, bare alone; RFC 5952 form;
    // IPv4-mapped becomes IPv4.
    let h6 = host(&["2001:DB8:0:0:0:0:0:1"], &[]);
    let p = reg
        .prepare("u.all", &h6, &s, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_eq!(p.spec().args[0], "[2001:db8::1]:443");
    assert_eq!(p.spec().args[1], "2001:db8::1");
    assert_eq!(p.spec().args[2], "https://[2001:db8::1]/x");
    assert_eq!(p.target_label(), "[2001:db8::1]:443/tcp");
    let mapped = host(&["::ffff:192.0.2.9"], &[]);
    let p = reg
        .prepare("u.all", &mapped, &s, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_eq!(p.spec().args[1], "192.0.2.9");
    // Plain HTTP → http scheme.
    let p = reg
        .prepare(
            "u.all",
            &h,
            &service("http", 80, false),
            &fx.env(&AlwaysAllow),
        )
        .unwrap();
    assert_eq!(p.spec().args[2], "http://192.0.2.1/x");
}

#[test]
fn best_ranked_name_is_used_and_never_silently_replaced() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let s = service("http", 443, true);
    // A user-given name beats a hostile PTR.
    let h = host(
        &["192.0.2.1"],
        &[
            ("-oX", HostnameSource::Ptr),
            ("app.example.com", HostnameSource::User),
        ],
    );
    let p = reg
        .prepare("tls.sslscan", &h, &s, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_eq!(p.spec().args.last().unwrap(), "app.example.com:443");
    // With only the hostile PTR, no fallback to the IP: blocked.
    let h = host(&["192.0.2.1"], &[("-oX", HostnameSource::Ptr)]);
    let b = reg
        .prepare("tls.sslscan", &h, &s, &fx.env(&AlwaysAllow))
        .unwrap_err();
    assert!(
        b.reason.to_string().contains("starts with '-'"),
        "{}",
        b.reason
    );
    // No names at all: the IP.
    let h = host(&["192.0.2.1"], &[]);
    let p = reg
        .prepare("tls.sslscan", &h, &s, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_eq!(p.spec().args.last().unwrap(), "192.0.2.1:443");
    // No address and only {ip} in the template: blocked.
    let h = host(&[], &[("a.example", HostnameSource::User)]);
    let b = reg
        .prepare(
            "ssh.nmap.enum",
            &h,
            &service("ssh", 22, false),
            &fx.env(&AlwaysAllow),
        )
        .unwrap_err();
    assert_eq!(b.reason, BlockReason::NoAddress);
}

// --- availability, wordlists, credentials -------------------------------------

#[test]
fn missing_tools_wordlists_and_credentials_block_with_reasons() {
    let reg = user(
        r#"
        [[actions]]
        id = "u.creds"
        label = "creds"
        tool = "nxc"
        class = "active"
        match = { any = true }
        args = ["smb", "{ip}", "-u", "{creds.user}", "-p", "{creds.file}"]
        "#,
    )
    .unwrap();
    let mut fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[]);
    let http = service("http", 80, false);
    let b = reg
        .prepare("u.creds", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap_err();
    assert_eq!(b.reason, BlockReason::NoCredentials);

    fx.tools.insert(
        "ffuf".into(),
        Availability::Missing {
            hint: "go install ffuf".into(),
        },
    );
    let entries = reg.actions_for(&http, &h, &fx.env(&AlwaysAllow));
    let ffuf = entries
        .iter()
        .find(|e| e.def.id == "http.ffuf.common")
        .unwrap();
    assert!(matches!(ffuf.availability, Availability::Missing { .. }));
    let why = ffuf.blocked_reason.as_ref().unwrap().to_string();
    assert_eq!(why, "ffuf is not installed · go install ffuf");

    fx.tools.insert("ffuf".into(), Availability::Unknown);
    let b = reg
        .prepare("http.ffuf.common", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap_err();
    assert!(matches!(b.reason, BlockReason::ToolUnchecked { .. }));

    fx.tools.insert(
        "ffuf".into(),
        Availability::Present {
            path: "/usr/bin/ffuf".into(),
            version: None,
        },
    );
    fx.wordlists.remove("common");
    let b = reg
        .prepare("http.ffuf.common", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap_err();
    assert!(b.reason.to_string().contains("[wordlists]"), "{}", b.reason);
    fx.wordlists.insert("common".into(), "relative.txt".into());
    let b = reg
        .prepare("http.ffuf.common", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap_err();
    assert!(matches!(b.reason, BlockReason::WordlistInvalid { .. }));

    // Unknown action, foreign service, inapplicable service.
    assert!(matches!(
        reg.prepare("nope", &h, &http, &fx.env(&AlwaysAllow))
            .unwrap_err()
            .reason,
        BlockReason::UnknownAction(_)
    ));
    let mut foreign = http.clone();
    foreign.host_id = HostId(99);
    assert_eq!(
        reg.prepare("tls.sslscan", &h, &foreign, &fx.env(&AlwaysAllow))
            .unwrap_err()
            .reason,
        BlockReason::ServiceNotOnHost
    );
    assert_eq!(
        reg.prepare("tls.sslscan", &h, &http, &fx.env(&AlwaysAllow))
            .unwrap_err()
            .reason,
        BlockReason::NotApplicable
    );
}

/// L3 (QA-144): a wordlist the engine found unusable (no file, a
/// directory) blocks with that reason; another configured list can be
/// picked for one run, and an unknown one is "not configured".
#[test]
fn wordlist_problems_block_and_a_run_may_pick_another_list() {
    let reg = ActionRegistry::builtin().unwrap();
    let mut fx = Fixture::new(&reg);
    fx.wordlists
        .insert("big".into(), PathBuf::from("/lists/big.txt"));
    let h = host(&["192.0.2.1"], &[]);
    let http = service("http", 80, false);
    let mut problems = BTreeMap::new();
    problems.insert("common".to_owned(), "it is a directory, not a file");
    let env = PrepareEnv {
        session: None,
        wordlist_problems: &problems,
        ..fx.env(&AlwaysAllow)
    };
    let b = reg
        .prepare("http.ffuf.common", &h, &http, &env)
        .unwrap_err();
    assert_eq!(
        b.reason,
        BlockReason::WordlistInvalid {
            name: "common".into(),
            why: "it is a directory, not a file"
        }
    );
    assert_eq!(
        b.reason.to_string(),
        "wordlist `common`: it is a directory, not a file"
    );
    // The run picks `big` instead: its path in argv, and it says so.
    let pick = RunOptions {
        wordlist: Some("big".into()),
        ..RunOptions::default()
    };
    let p = reg
        .prepare_with("http.ffuf.common", &h, &http, &env, &pick)
        .unwrap();
    assert!(p.spec().args.contains(&"/lists/big.txt".to_owned()));
    assert_eq!(p.wordlist(), Some(("big", "/lists/big.txt")));
    assert_eq!(p.options(), &pick);
    // Another list is another command: "don't ask again" asks again.
    let plain = reg
        .prepare("http.ffuf.common", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_ne!(plain.trust_key(), p.trust_key());
    let unknown = RunOptions {
        wordlist: Some("nope".into()),
        ..RunOptions::default()
    };
    assert_eq!(
        reg.prepare_with("http.ffuf.common", &h, &http, &env, &unknown)
            .unwrap_err()
            .reason,
        BlockReason::WordlistMissing {
            name: "nope".into()
        }
    );
    // An action without {wordlist} ignores the pick.
    let p = reg
        .prepare_with("tls.sslscan", &h, &service("https", 443, true), &env, &pick)
        .unwrap();
    assert_eq!(p.wordlist(), None);
}

#[tokio::test]
async fn detection_reports_missing_tools_with_their_hint() {
    let info = ToolInfo {
        id: "ghost".into(),
        binary: "hexe-definitely-not-a-real-binary-91c2".into(),
        version_args: vec!["--version".into()],
        install_hint: "summon it".into(),
    };
    let found = detect_tools([&info], VERSION_PROBE_TIMEOUT).await;
    assert_eq!(
        found.get("ghost"),
        Some(&Availability::Missing {
            hint: "summon it".into()
        })
    );
}

// --- scope gate --------------------------------------------------------------

fn scope(include: &[&str], exclude: &[&str]) -> Scope {
    Scope {
        include: include
            .iter()
            .map(|h| ScopeRule::host(h).unwrap())
            .collect(),
        exclude: exclude
            .iter()
            .map(|h| ScopeRule::host(h).unwrap())
            .collect(),
    }
}

#[test]
fn scope_gate_checks_ip_and_hostname() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let s = service("http", 443, true);
    let h = host(&["192.0.2.1"], &[("app.example.com", HostnameSource::Ptr)]);

    // Both in scope.
    let sc = scope(&["192.0.2.0/24", "app.example.com"], &[]);
    let p = reg.prepare("tls.sslscan", &h, &s, &fx.env(&sc)).unwrap();
    assert_eq!(p.scope().decision, Decision::Allowed);
    assert_eq!(
        p.scope().targets,
        [
            ("192.0.2.1".to_owned(), Decision::Allowed),
            ("app.example.com".to_owned(), Decision::Allowed)
        ]
    );
    assert!(!p.needs_scope_override());

    // QA-2352: the name is in scope and the argv carries only the name
    // (`{host}:{port}`): the tool resolves it itself, so the address not
    // being included does not make the run out of scope; only the name is
    // a target.
    let sc = scope(&["app.example.com"], &[]);
    let p = reg.prepare("tls.sslscan", &h, &s, &fx.env(&sc)).unwrap();
    assert_eq!(p.scope().decision, Decision::Allowed);
    assert_eq!(
        p.scope().targets,
        [("app.example.com".to_owned(), Decision::Allowed)]
    );
    // ...but the name never brings the address into scope for an argv
    // that passes the address (`{ip}`): that still asks.
    let ssh = service("ssh", 22, false);
    let p = reg
        .prepare("ssh.nmap.enum", &h, &ssh, &fx.env(&sc))
        .unwrap();
    assert_eq!(p.scope().decision, Decision::NeedsConfirmation);
    // ...and an excluded address blocks the name-only argv too.
    let sc = scope(&["app.example.com"], &["192.0.2.1"]);
    let b = reg
        .prepare("tls.sslscan", &h, &s, &fx.env(&sc))
        .unwrap_err();
    assert!(b.reason.to_string().contains("excluded from scope"));
    // The IP is in scope, the name points elsewhere: still asks.
    let sc = scope(&["192.0.2.1"], &[]);
    let p = reg.prepare("tls.sslscan", &h, &s, &fx.env(&sc)).unwrap();
    assert_eq!(p.scope().decision, Decision::NeedsConfirmation);
    // An {ip}-only action checks the IP alone.
    let ssh = service("ssh", 22, false);
    let p = reg
        .prepare("ssh.nmap.enum", &h, &ssh, &fx.env(&sc))
        .unwrap();
    assert_eq!(p.scope().decision, Decision::Allowed);
    assert_eq!(p.scope().targets.len(), 1);

    // Excluded: blocked, whatever is approved.
    let sc = scope(&["192.0.2.0/24"], &["app.example.com"]);
    let b = reg
        .prepare("tls.sslscan", &h, &s, &fx.env(&sc))
        .unwrap_err();
    assert_eq!(
        b.reason,
        BlockReason::ScopeDenied {
            target: "app.example.com".into()
        }
    );
    let sc = scope(&[], &["192.0.2.1"]);
    let b = reg
        .prepare("ssh.nmap.enum", &h, &ssh, &fx.env(&sc))
        .unwrap_err();
    assert!(b.reason.to_string().contains("excluded from scope"));
}

/// QA-310: an include rule with a path (or port) but no host does not put
/// an action's target in scope: it needs the logged override.
#[test]
fn a_host_less_limited_include_does_not_cover_an_action_target() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["8.8.8.8"], &[]);
    let ssh = service("ssh", 22, false);
    for limit in ["path", "port"] {
        let mut r = ScopeRule::default();
        match limit {
            "path" => r.path = "/app".parse().unwrap(),
            _ => r.port = "22".parse().unwrap(),
        }
        let sc = Scope::new().include(r);
        let p = reg
            .prepare("ssh.nmap.enum", &h, &ssh, &fx.env(&sc))
            .unwrap();
        assert_eq!(p.scope().decision, Decision::NeedsConfirmation, "{limit}");
        assert!(p.needs_scope_override(), "{limit}");
    }
    // A bare `*` include still covers it.
    let sc = Scope::new().include(ScopeRule::default());
    let p = reg
        .prepare("ssh.nmap.enum", &h, &ssh, &fx.env(&sc))
        .unwrap();
    assert_eq!(p.scope().decision, Decision::Allowed);
}

#[test]
fn out_of_scope_needs_an_explicit_logged_override() {
    let reg = ActionRegistry::builtin().unwrap();
    let mut fx = Fixture::new(&reg);
    let ssh = service("ssh", 22, false);
    let h = host(&["198.51.100.7"], &[]);
    let def = reg.get("ssh.nmap.enum").unwrap().clone();
    let key = trust_key(&def, std::path::Path::new("/opt/bin/nmap"), None, None);
    fx.trusted.trust(&def.id, &key, def.class);
    let p = reg
        .prepare("ssh.nmap.enum", &h, &ssh, &fx.env(&AlwaysConfirm))
        .unwrap();
    assert!(p.needs_scope_override());
    // Trusted ("don't ask again") does not skip the override, nor is it
    // offered on an override dialog.
    assert!(!p.needs_command_confirmation());
    assert!(!p.may_offer_dont_ask());
    let err = p
        .clone()
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap_err();
    assert_eq!(err, ApprovalError::NeedsScopeOverride);
    let o = ScopeOverride::now(&p);
    assert_eq!(o.targets, ["198.51.100.7"]);
    assert!(!o.by.is_empty());
    let a = p
        .approve(Approval {
            command_confirmed: false,
            scope_override: Some(o.clone()),
        })
        .unwrap();
    assert_eq!(a.scope_override(), Some(&o));
    // In scope: an override given anyway is not recorded.
    let p = reg
        .prepare("ssh.nmap.enum", &h, &ssh, &fx.env(&AlwaysAllow))
        .unwrap();
    let a = p
        .approve(Approval {
            command_confirmed: true,
            scope_override: Some(o),
        })
        .unwrap();
    assert_eq!(a.scope_override(), None);
}

/// QA-153: arguments that point the run elsewhere make an in-scope run
/// need the explicit override, even when trusted, never "don't ask again",
/// and the job runs under `NeedsConfirmation` with the override recorded.
#[test]
fn retargeting_arguments_need_an_override_like_out_of_scope() {
    let reg = user(
        r#"
        [[actions]]
        id = "qa.retarget"
        label = "qa: retargeting ffuf"
        tool = "ffuf"
        class = "active"
        match = { port = [80] }
        args = ["-u", "{scheme}://{ip}:{port}/FUZZ", "-x", "http://127.0.0.1:8080", "-H", "Host: evil.test"]
        output = "none"

        [[actions]]
        id = "qa.plain"
        label = "qa: plain ffuf"
        tool = "ffuf"
        class = "active"
        match = { port = [80] }
        args = ["-u", "{scheme}://{ip}:{port}/FUZZ"]
        output = "none"
        "#,
    )
    .unwrap();
    let mut fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[]);
    let http = service("http", 80, false);
    let def = reg.get("qa.retarget").unwrap().clone();
    let key = trust_key(&def, std::path::Path::new("/opt/bin/ffuf"), None, None);
    assert!(fx.trusted.trust(&def.id, &key, def.class));
    let p = reg
        .prepare("qa.retarget", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap();
    assert_eq!(
        p.scope().decision,
        Decision::Allowed,
        "the target is in scope"
    );
    assert_eq!(
        p.retargets(),
        ["-x http://127.0.0.1:8080", "-H Host: evil.test"]
    );
    assert!(p.needs_scope_override());
    assert!(!p.may_offer_dont_ask());
    assert_eq!(p.run_decision(), Decision::NeedsConfirmation);
    assert_eq!(
        p.clone()
            .approve(Approval {
                command_confirmed: true,
                scope_override: None,
            })
            .unwrap_err(),
        ApprovalError::NeedsScopeOverride
    );
    let a = p.clone().approve(everything(&p)).unwrap();
    assert!(a.recheck_scope(&AlwaysAllow).is_ok());
    let job = a.job_request();
    assert_eq!(job.meta.scope.decision, Decision::NeedsConfirmation);
    assert!(job.meta.scope.permits());
    let o = job.meta.scope.overridden.unwrap();
    assert!(o.reason.contains("point the run elsewhere"), "{}", o.reason);
    // The same job as the Tools tab sees it.
    assert_eq!(
        crate::jobs::vet(&a.job_request(), &AlwaysAllow),
        Decision::NeedsConfirmation
    );
    // Without retargeting arguments nothing changes.
    let p = reg
        .prepare("qa.plain", &h, &http, &fx.env(&AlwaysAllow))
        .unwrap();
    assert!(p.retargets().is_empty());
    assert!(!p.needs_scope_override());
    assert!(p.may_offer_dont_ask());
}

/// QA-152: the stored and logged forms of a prepared command mask an
/// inline secret; the confirmation shows it.
#[test]
fn prepared_secrets_are_masked_outside_the_confirmation() {
    let reg = user(
        r#"
        [[actions]]
        id = "qa.secret"
        label = "qa: secret header"
        tool = "ffuf"
        class = "active"
        match = { port = [80] }
        args = ["-H", "Authorization: Bearer CANARY-77", "{scheme}://{ip}:{port}/"]
        output = "lines"
        "#,
    )
    .unwrap();
    let fx = Fixture::new(&reg);
    let p = reg
        .prepare(
            "qa.secret",
            &host(&["192.0.2.1"], &[]),
            &service("http", 80, false),
            &fx.env(&AlwaysAllow),
        )
        .unwrap();
    assert!(p.display_command().contains("CANARY-77"));
    for stored in [p.redacted_command(), p.argv_redacted().join(" ")] {
        assert!(!stored.contains("CANARY"), "{stored}");
        assert!(stored.contains("Authorization: «redacted»"), "{stored}");
    }
}

// --- confirmations -----------------------------------------------------------

#[test]
fn first_run_confirmation_and_dont_ask_again() {
    let reg = user(
        r#"
        [[actions]]
        id = "u.spray"
        label = "spray"
        tool = "nxc"
        class = "intrusive"
        match = { any = true }
        args = ["smb", "{ip}"]
        "#,
    )
    .unwrap();
    let mut fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[]);
    let smb = service("microsoft-ds", 445, false);

    let p = reg
        .prepare("smb.nxc.info", &h, &smb, &fx.env(&AlwaysAllow))
        .unwrap();
    assert!(p.needs_command_confirmation());
    assert!(p.may_offer_dont_ask());
    assert_eq!(
        p.clone().approve(Approval::default()).unwrap_err(),
        ApprovalError::NeedsConfirmation
    );
    assert!(p
        .clone()
        .approve(Approval {
            command_confirmed: true,
            scope_override: None
        })
        .is_ok());
    // Don't ask again: this definition, this project.
    assert!(fx.trusted.trust(p.action_id(), p.trust_key(), p.class()));
    let p = reg
        .prepare("smb.nxc.info", &h, &smb, &fx.env(&AlwaysAllow))
        .unwrap();
    assert!(!p.needs_command_confirmation());
    assert!(p.approve(Approval::default()).is_ok());
    // Another action still asks.
    let p = reg
        .prepare("smb.nxc.shares", &h, &smb, &fx.env(&AlwaysAllow))
        .unwrap();
    assert!(p.needs_command_confirmation());

    // Intrusive: always asks, never offers "don't ask again", cannot be
    // trusted even by a forged settings entry.
    let p = reg
        .prepare("u.spray", &h, &smb, &fx.env(&AlwaysAllow))
        .unwrap();
    assert!(!p.may_offer_dont_ask());
    assert!(!fx.trusted.trust(p.action_id(), p.trust_key(), p.class()));
    let mut forged: toml::Table = toml::Table::new();
    let mut t = toml::Table::new();
    t.insert("u.spray".into(), toml::Value::String(p.trust_key().into()));
    let mut a = toml::Table::new();
    a.insert("trusted".into(), toml::Value::Table(t));
    forged.insert("actions".into(), toml::Value::Table(a));
    fx.trusted = TrustedActions::from_settings(&forged);
    let p = reg
        .prepare("u.spray", &h, &smb, &fx.env(&AlwaysAllow))
        .unwrap();
    assert!(p.needs_command_confirmation());
    assert_eq!(
        p.approve(Approval::default()).unwrap_err(),
        ApprovalError::NeedsConfirmation
    );
}

#[test]
fn editing_an_action_asks_again() {
    let v1 = "[[actions]]\nid = \"u.a\"\nlabel = \"A\"\ntool = \"x\"\nclass = \"active\"\nmatch = { any = true }\nargs = [\"{ip}\"]\n";
    let v2 = v1.replace("[\"{ip}\"]", "[\"-v\", \"{ip}\"]");
    let a = user(v1).unwrap().get("u.a").unwrap().fingerprint.clone();
    let b = user(&v2).unwrap().get("u.a").unwrap().fingerprint.clone();
    let relabelled = user(&v1.replace("label = \"A\"", "label = \"B\""))
        .unwrap()
        .get("u.a")
        .unwrap()
        .fingerprint
        .clone();
    assert_ne!(a, b);
    assert_eq!(a, relabelled, "the label does not change the command");
}

#[test]
fn guard_refuses_what_validators_must_never_pass() {
    for (v, colon) in [
        ("-x", false),
        ("a b", false),
        ("a;b", false),
        ("a\u{7}", false),
        ("a:b", false),
        ("a/b", false),
        ("", false),
        ("ü", false),
    ] {
        assert!(guard(v, colon).is_err(), "{v:?}");
    }
    assert!(guard("2001:db8::1", true).is_ok());
    assert!(guard("www.example.com", false).is_ok());
}

/// QA S3: adversarial regression tests.
mod qa;

/// S6: stored credentials.
mod creds;

/// L5: `{origin}`, the ffuf defaults, edited commands.
mod l5;

/// L11: ffuf with your session.
mod l11;
