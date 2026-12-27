//! nmap / ffuf / subfinder adapters against recorded fixtures. The real tools
//! are never run; the end-to-end tests use a tiny `sh` stand-in that replays
//! a fixture.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::net::IpAddr;

use hexe_core::tools::{
    Discovery, Ffuf, HostOs, Nmap, OutputSource, Subfinder, Tool, ToolError, ToolOptions,
    ToolRegistry, ToolResult, ToolTarget,
};

const NMAP_XML: &[u8] = include_bytes!("fixtures/tools/nmap_multi.xml");
const FFUF_JSON: &[u8] = include_bytes!("fixtures/tools/ffuf.json");
const SUBFINDER_JSONL: &[u8] = include_bytes!("fixtures/tools/subfinder.jsonl");

fn ip(s: &str) -> Option<IpAddr> {
    s.parse().ok()
}

#[test]
fn nmap_fixture_parses() {
    let ToolResult::Nmap(run) = Nmap.parse(NMAP_XML).unwrap() else {
        panic!("wrong result kind");
    };
    assert_eq!(run.version.as_deref(), Some("7.94SVN"));
    assert!(run
        .args
        .as_deref()
        .is_some_and(|a| a.contains("--top-ports")));
    // <hosthint> is not a host; three real hosts, one down.
    assert_eq!(run.hosts.len(), 3);

    let first = &run.hosts[0];
    assert!(first.is_up());
    assert_eq!(first.ip(), ip("198.51.100.5"));
    assert_eq!(first.addresses.len(), 2);
    let names: Vec<_> = first
        .hostnames
        .iter()
        .map(|h| (h.name.as_str(), h.kind.as_deref()))
        .collect();
    assert_eq!(
        names,
        [
            ("scanme.example", Some("user")),
            ("host5.isp.example", Some("PTR"))
        ]
    );
    assert_eq!(
        first.ports[0].extrainfo.as_deref(),
        Some("Ubuntu Linux; protocol 2.0")
    );
    assert_eq!(first.ports[0].cpe.len(), 2);
    assert_eq!(run.hosts[1].ports[0].tunnel.as_deref(), Some("ssl"));
    assert_eq!(run.start, Some(1_793_268_721));
    assert_eq!(run.finished, Some(1_793_268_760));
    assert_eq!(first.ports.len(), 6);
    let ssh = &first.ports[0];
    assert_eq!(
        (ssh.port, ssh.protocol.as_str(), ssh.state.as_str()),
        (22, "tcp", "open")
    );
    assert_eq!(ssh.product.as_deref(), Some("OpenSSH"));
    assert_eq!(ssh.version.as_deref(), Some("6.6.1p1 Ubuntu 2ubuntu2.13"));

    let second = &run.hosts[1];
    assert!(second.hostnames.is_empty());
    assert_eq!(second.ports.len(), 2);
    assert!(!run.hosts[2].is_up());
}

#[test]
fn nmap_findings_are_up_hosts_and_open_ports_only() {
    let result = Nmap.parse(NMAP_XML).unwrap();
    let findings = Nmap.into_discoveries(&result);
    let port = |host: &str,
                port,
                proto: &str,
                service: &str,
                product: Option<&str>,
                version: Option<&str>| {
        Discovery::OpenPort {
            host: host.into(),
            port,
            proto: proto.into(),
            service: Some(service.into()),
            product: product.map(Into::into),
            version: version.map(Into::into),
            tunnel: None,
        }
    };
    // QA-185: the results keep nmap's `tunnel="ssl"`.
    let ssl = |mut d: Discovery| {
        if let Discovery::OpenPort { tunnel, .. } = &mut d {
            *tunnel = Some("ssl".into());
        }
        d
    };
    assert_eq!(
        findings,
        [
            Discovery::Host {
                name: Some("scanme.example".into()),
                ip: ip("198.51.100.5"),
            },
            port(
                "198.51.100.5",
                22,
                "tcp",
                "ssh",
                Some("OpenSSH"),
                Some("6.6.1p1 Ubuntu 2ubuntu2.13")
            ),
            port(
                "198.51.100.5",
                80,
                "tcp",
                "http",
                Some("Apache httpd"),
                Some("2.4.7")
            ),
            port(
                "198.51.100.5",
                9929,
                "tcp",
                "nping-echo",
                Some("Nping echo"),
                None
            ),
            Discovery::Host {
                name: None,
                ip: ip("192.0.2.10"),
            },
            ssl(port("192.0.2.10", 443, "tcp", "http", Some("nginx"), None)),
            port("192.0.2.10", 53, "udp", "domain", None, None),
        ]
    );
}

#[test]
fn ffuf_fixture_parses_and_converts() {
    let result = Ffuf.parse(FFUF_JSON).unwrap();
    let ToolResult::Ffuf(report) = &result else {
        panic!("wrong result kind");
    };
    assert_eq!(report.results.len(), 3);
    assert_eq!(report.results[0].input["FUZZ"], "admin");
    assert_eq!(report.results[0].host.as_deref(), Some("app.example"));
    assert!(report
        .commandline
        .as_deref()
        .is_some_and(|c| c.starts_with("ffuf ")));

    let findings = Ffuf.into_discoveries(&result);
    assert_eq!(
        findings[0],
        Discovery::Url {
            url: "https://app.example/admin".into(),
            status: Some(301),
            length: Some(169),
            words: Some(5),
            lines: Some(8),
            content_type: Some("text/html".into()),
            redirect: Some("https://app.example/admin/".into()),
        }
    );
    // Empty strings become None.
    assert!(matches!(
        &findings[2],
        Discovery::Url {
            status: Some(403),
            content_type: None,
            redirect: None,
            ..
        }
    ));
}

#[test]
fn subfinder_fixture_skips_and_counts_bad_lines() {
    let result = Subfinder.parse(SUBFINDER_JSONL).unwrap();
    let ToolResult::Subfinder(report) = &result else {
        panic!("wrong result kind");
    };
    // Truncated JSON, a log line and an entry without `host` are bad.
    assert_eq!(report.bad_lines, 3);
    assert_eq!(report.entries.len(), 4);
    assert_eq!(report.entries[3].ip.as_deref(), Some("203.0.113.7"));
    assert_eq!(
        Subfinder.into_discoveries(&result),
        [
            Discovery::Subdomain {
                name: "www.example.com".into(),
                source: Some("crtsh".into())
            },
            Discovery::Subdomain {
                name: "api.example.com".into(),
                source: Some("alienvault".into())
            },
            Discovery::Subdomain {
                name: "mail.example.com".into(),
                source: Some("crtsh,hackertarget".into())
            },
            Discovery::Subdomain {
                name: "vpn.example.com".into(),
                source: Some("dnsdumpster".into())
            },
        ]
    );
}

#[test]
fn adapters_ignore_foreign_results() {
    let nmap = Nmap.parse(NMAP_XML).unwrap();
    assert!(Ffuf.into_discoveries(&nmap).is_empty());
    assert!(Subfinder.into_discoveries(&nmap).is_empty());
    let sub = Subfinder.parse(SUBFINDER_JSONL).unwrap();
    assert!(Nmap.into_discoveries(&sub).is_empty());
}

#[test]
fn install_hints_mention_the_right_installer() {
    assert!(Nmap
        .install_hint(HostOs::Linux)
        .contains("apt install nmap"));
    assert!(Nmap
        .install_hint(HostOs::MacOs)
        .contains("brew install nmap"));
    assert!(Ffuf
        .install_hint(HostOs::Windows)
        .contains("go install github.com/ffuf/ffuf/v2@latest"));
    assert!(Subfinder
        .install_hint(HostOs::Linux)
        .contains("github.com/projectdiscovery/subfinder/v2/cmd/subfinder@latest"));
    for tool in ToolRegistry::builtin().iter() {
        for os in [HostOs::Linux, HostOs::MacOs, HostOs::Windows, HostOs::Other] {
            assert!(!tool.install_hint(os).is_empty());
        }
    }
}

#[test]
fn targets_with_quotes_and_spaces_render_safely() {
    let t = ToolTarget::parse("https://app.example/FUZZ?q=\"x y\"").unwrap();
    let opts = ToolOptions {
        wordlist: Some("/w/it's.txt".into()),
        output_file: Some("/tmp/o.json".into()),
        ..ToolOptions::default()
    };
    let spec = Ffuf.command(&t, &opts).unwrap();
    assert_eq!(
        spec.to_string(),
        "ffuf -u 'https://app.example/FUZZ?q=\"x y\"' -w '/w/it'\\''s.txt' \
         -noninteractive -of json -o /tmp/o.json"
    );
    // Option-like targets never reach a command line.
    assert!(matches!(
        ToolTarget::parse("--script=evil"),
        Err(ToolError::InvalidTarget { .. })
    ));
}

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
mod end_to_end {
    use super::*;
    use hexe_core::tools::{AlwaysAllow, Confirmation, ToolRunner};
    use std::path::{Path, PathBuf};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/tools")
            .join(name)
    }

    /// Writes an executable `sh` script standing in for a real tool.
    fn fake_tool(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hexe-e2e-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn nmap_stdout_pipeline() {
        let dir = scratch("nmap");
        let fake = fake_tool(
            &dir,
            "nmap",
            &format!("cat '{}'", fixture("nmap_multi.xml").display()),
        );
        let runner = ToolRunner::default();
        let opts = ToolOptions {
            binary_path: Some(fake),
            ..ToolOptions::default()
        };
        let target = ToolTarget::parse("198.51.100.5").unwrap();
        let p = runner.prepare(&Nmap, &target, &opts, &AlwaysAllow).unwrap();
        let out = retry_busy(|| runner.launch(&p, Confirmation::NotConfirmed))
            .unwrap()
            .wait()
            .await
            .unwrap();
        let bytes = runner.results(p.spec(), out).await.unwrap();
        let findings = Nmap.into_discoveries(&Nmap.parse(&bytes.bytes).unwrap());
        assert_eq!(findings.len(), 7);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Playtest I1: sslscan from the Run a tool registry, end to end
    /// against a stand-in that prints a banner and a report.
    #[tokio::test]
    async fn sslscan_stdout_pipeline() {
        let dir = scratch("sslscan");
        let report = dir.join("report.xml");
        std::fs::write(
            &report,
            r#"Version: 2.1.5
<?xml version="1.0" encoding="UTF-8"?>
<document title="SSLScan Results" version="2.1.5" web="http://github.com/rbsec/sslscan">
 <ssltest host="shop.example" sniname="shop.example" port="8443">
  <protocol type="tls" version="1.0" enabled="1" />
  <protocol type="tls" version="1.2" enabled="1" />
  <certificates>
   <certificate type="short">
    <subject><![CDATA[shop.example]]></subject>
    <altnames><![CDATA[DNS:shop.example, DNS:www.shop.example]]></altnames>
    <issuer><![CDATA[Example CA]]></issuer>
   </certificate>
  </certificates>
 </ssltest>
</document>
"#,
        )
        .unwrap();
        let fake = fake_tool(&dir, "sslscan", &format!("cat '{}'", report.display()));
        let registry = ToolRegistry::builtin();
        let tool = registry.get("sslscan").expect("a built-in").clone();
        let runner = ToolRunner::default();
        let opts = ToolOptions {
            binary_path: Some(fake),
            ..ToolOptions::default()
        };
        let target = ToolTarget::parse("shop.example:8443").unwrap();
        assert_eq!(target.hosts(), ["shop.example"]);
        let p = runner
            .prepare(tool.as_ref(), &target, &opts, &AlwaysAllow)
            .unwrap();
        let argv = p.spec().to_string();
        assert!(
            argv.ends_with("--no-colour --xml=- shop.example:8443"),
            "{argv}"
        );
        let out = retry_busy(|| runner.launch(&p, Confirmation::NotConfirmed))
            .unwrap()
            .wait()
            .await
            .unwrap();
        let bytes = runner.results(p.spec(), out).await.unwrap();
        let found = tool.into_discoveries(&tool.parse(&bytes.bytes).unwrap());
        let [Discovery::Tls(tls)] = &found[..] else {
            panic!("one TLS result: {found:?}");
        };
        assert_eq!(tls.host, "shop.example");
        assert_eq!(tls.port, Some(8443));
        assert!(!tls.issues.is_empty(), "TLS 1.0 is an issue");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn ffuf_file_pipeline() {
        let dir = scratch("ffuf");
        // Copies the fixture to whatever path follows `-o`, prints noise on stdout.
        let fake = fake_tool(
            &dir,
            "ffuf",
            &format!(
                "echo ':: Progress: [3/3]'\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = -o ]; then shift; cp '{}' \"$1\"; fi\n  shift\ndone",
                fixture("ffuf.json").display()
            ),
        );
        let out_file = dir.join("result file.json");
        let runner = ToolRunner::default();
        let opts = ToolOptions {
            binary_path: Some(fake),
            wordlist: Some(dir.join("words.txt")),
            output_file: Some(out_file.clone()),
            ..ToolOptions::default()
        };
        let target = ToolTarget::parse("https://app.example/FUZZ").unwrap();
        let p = runner.prepare(&Ffuf, &target, &opts, &AlwaysAllow).unwrap();
        assert_eq!(p.spec().output, OutputSource::File(out_file));
        let out = retry_busy(|| runner.launch(&p, Confirmation::NotConfirmed))
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert!(out.exit.success);
        let bytes = runner.results(p.spec(), out).await.unwrap();
        let findings = Ffuf.into_discoveries(&Ffuf.parse(&bytes.bytes).unwrap());
        assert_eq!(findings.len(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }
}
