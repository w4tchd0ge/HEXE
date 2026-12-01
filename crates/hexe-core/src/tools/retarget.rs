//! Arguments that point a tool somewhere other than its vetted target
//! (G4+, QA B6): a second `-u`, a `Host:` header, a proxy, a target list.
//!
//! Scope is checked on the target the adapter was given; arguments the
//! user (or an action template) adds can still send the run elsewhere.
//! [`retargeting_args`] finds the known ones so the confirmation can name
//! them and a run carrying any is never treated as plainly in scope (it
//! needs the explicit override). This is a list of known flags, not a
//! proof: an unknown tool's arguments are not inspected.

/// Flags of `tool` that retarget a run, each with its value
/// (`-x http://127.0.0.1:8080`, `-H Host: evil.example`). The adapter's
/// own first `-u` (ffuf) and `-d` (subfinder) are not counted.
pub fn retargeting_args(tool: &str, args: &[String]) -> Vec<String> {
    // Flags with a value, flags without one, the tool's own target flag.
    let (flags, bare, own): (&[&str], &[&str], Option<&str>) = match tool {
        // `-r` follows redirects: wherever the site points (QA L5 minor).
        "ffuf" => (
            &["u", "x", "replay-proxy", "request", "H"],
            &["r"],
            Some("u"),
        ),
        // `--resolve-all` scans every address the name resolves to, not
        // just the scope-checked one (L5 re-review).
        "nmap" => (
            &["iL", "iR", "proxies", "proxy", "b", "resume"],
            &["resolve-all"],
            None,
        ),
        "subfinder" => (&["d", "dL", "list", "proxy"], &[], Some("d")),
        _ => return Vec::new(),
    };
    let mut found = Vec::new();
    let mut seen_own = false;
    let mut i = 0;
    while i < args.len() {
        let Some(arg) = args.get(i) else { break };
        i += 1;
        // Go flags take `-x`, `--x`, `-x=v`; nmap long options `--x=v`.
        let Some(body) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
            continue;
        };
        let (name, inline) = match body.split_once('=') {
            Some((n, v)) => (n, Some(v.to_owned())),
            None => (body, None),
        };
        // nmap (getopt_long_only) takes unambiguous abbreviations of long
        // options: `--prox`, `--resolve-a` (L5 re-review).
        let name = match tool {
            "nmap" if name.len() >= 3 => flags
                .iter()
                .chain(bare)
                .find(|f| f.len() > 2 && f.starts_with(name))
                .copied()
                .unwrap_or(name),
            _ => name,
        };
        // A bare flag counts unless explicitly off: Go reads `-r=true`,
        // `-r=1`, `-r=T` as on (L5 re-review).
        if bare.contains(&name) {
            let off = inline
                .as_deref()
                .is_some_and(|v| matches!(v, "0" | "f" | "F" | "false" | "FALSE" | "False"));
            if !off {
                found.push(arg.clone());
            }
            continue;
        }
        if !flags.contains(&name) {
            continue;
        }
        let had_inline = inline.is_some();
        let value = match inline {
            Some(v) => v,
            None => {
                let v = args.get(i).cloned().unwrap_or_default();
                i += 1;
                v
            }
        };
        if name == "H" {
            let header = value.trim_start();
            let is_host = header
                .split_once(':')
                .is_some_and(|(n, _)| n.trim().eq_ignore_ascii_case("host"));
            if !is_host {
                continue;
            }
        }
        if Some(name) == own && !seen_own {
            seen_own = true;
            continue;
        }
        found.push(if had_inline {
            arg.clone()
        } else {
            format!("{arg} {value}").trim_end().to_owned()
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn ffuf_adapter_args_are_clean_and_extras_are_found() {
        let base = v(&[
            "-u",
            "https://a.test/FUZZ",
            "-w",
            "/w.txt",
            "-noninteractive",
            "-of",
            "json",
            "-o",
            "{output_file}",
        ]);
        assert!(retargeting_args("ffuf", &base).is_empty());
        let mut extra = base.clone();
        extra.extend(v(&[
            "-H",
            "X-Forwarded-For: 1.2.3.4",
            "-H",
            "host: evil.test",
            "-x",
            "http://127.0.0.1:8080",
            "--u=https://evil.test/FUZZ",
            "-replay-proxy",
            "http://p:1",
        ]));
        assert_eq!(
            retargeting_args("ffuf", &extra),
            [
                "-H host: evil.test",
                "-x http://127.0.0.1:8080",
                "--u=https://evil.test/FUZZ",
                "-replay-proxy http://p:1"
            ]
        );
    }

    /// QA L5 minor: ffuf `-r` follows redirects off the target.
    #[test]
    fn ffuf_follow_redirects_retargets() {
        assert_eq!(
            retargeting_args("ffuf", &v(&["-u", "https://a/FUZZ", "-r", "-rate", "100"])),
            ["-r"]
        );
        assert!(retargeting_args("ffuf", &v(&["-u", "https://a/FUZZ", "-recursion"])).is_empty());
        // L5 re-review: Go's bool syntax.
        for on in ["-r=true", "--r=1", "-r=T", "-r=True"] {
            assert_eq!(retargeting_args("ffuf", &v(&[on])), [on], "{on}");
        }
        for off in ["-r=false", "-r=0", "--r=F"] {
            assert!(retargeting_args("ffuf", &v(&[off])).is_empty(), "{off}");
        }
    }

    /// L5 re-review: nmap's `--resolve-all` and abbreviated long options.
    #[test]
    fn nmap_resolve_all_and_abbreviations() {
        assert_eq!(
            retargeting_args(
                "nmap",
                &v(&["--resolve-all", "--prox", "socks4://x:1", "--resolve-a"])
            ),
            ["--resolve-all", "--prox socks4://x:1", "--resolve-a"]
        );
        assert!(retargeting_args("nmap", &v(&["--reason", "-sV"])).is_empty());
    }

    #[test]
    fn nmap_and_subfinder_flags() {
        assert_eq!(
            retargeting_args(
                "nmap",
                &v(&["-sV", "-iL", "hosts.txt", "--proxies=socks4://x:1"])
            ),
            ["-iL hosts.txt", "--proxies=socks4://x:1"]
        );
        assert!(retargeting_args("nmap", &v(&["-sV", "-T4", "-oX", "-", "10.0.0.1"])).is_empty());
        assert_eq!(
            retargeting_args("subfinder", &v(&["-d", "a.test", "-oJ", "-d", "b.test"])),
            ["-d b.test"]
        );
        assert!(retargeting_args("other", &v(&["-x", "y"])).is_empty());
        // A trailing flag without its value does not panic.
        assert_eq!(retargeting_args("ffuf", &v(&["-x"])), ["-x"]);
    }
}
