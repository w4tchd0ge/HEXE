//! subfinder adapter (G4c): passive subdomain enumeration, JSON lines on stdout.
//!
//! `subfinder -d <domains> -all -oJ -silent` prints one JSON object per line
//! (`host`, `input`, `source`, or `sources` with `-cs`). `-all` (one dash,
//! subfinder's own spelling) asks every source instead of the default
//! subset: slower, more names (playtest B5). It is an ordinary argument of
//! the command, so the review dialog and the job row show it; it is the
//! adapter's default argument, which `ToolOptions::args` replaces (the Run a
//! tool form's `All sources (slower)` checkbox, PT-G2.2). Lines that are not
//! valid entries are skipped and counted rather than failing the parse.

use serde::Deserialize;

use super::command::CommandSpec;
use super::discovery::Discovery;
use super::error::ToolError;
use super::target::ToolTarget;
use super::{base_args, program_for, HostOs, Tool, ToolOptions, ToolResult};

/// The subfinder adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct Subfinder;

/// A parsed subfinder JSON-lines report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubfinderReport {
    /// Valid entries in output order.
    pub entries: Vec<SubfinderEntry>,
    /// Non-empty lines that were not valid entries.
    pub bad_lines: usize,
}

/// One discovered subdomain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubfinderEntry {
    /// The subdomain.
    pub host: String,
    /// The root domain it was found for.
    pub input: Option<String>,
    /// Sources that reported it.
    pub sources: Vec<String>,
    /// Resolved IP (with `-ip`).
    pub ip: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawEntry {
    host: String,
    #[serde(default)]
    input: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(default)]
    ip: Option<String>,
}

/// Parses subfinder `-oJ` output, skipping and counting bad lines.
pub fn parse_subfinder_jsonl(output: &[u8]) -> SubfinderReport {
    let text = String::from_utf8_lossy(output);
    let mut report = SubfinderReport::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match serde_json::from_str::<RawEntry>(line) {
            Ok(raw) if !raw.host.trim().is_empty() => {
                let mut sources = raw.sources;
                if let Some(s) = raw.source.filter(|s| !s.is_empty()) {
                    if !sources.contains(&s) {
                        sources.insert(0, s);
                    }
                }
                report.entries.push(SubfinderEntry {
                    host: raw.host.trim().to_owned(),
                    input: raw.input,
                    sources,
                    ip: raw.ip.filter(|s| !s.is_empty()),
                });
            }
            _ => report.bad_lines += 1,
        }
    }
    report
}

/// subfinder's flag for "use every source" (one dash; playtest B5).
const ALL_SOURCES: &str = "-all";

impl Tool for Subfinder {
    fn id(&self) -> &str {
        "subfinder"
    }

    fn display_name(&self) -> &str {
        "subfinder"
    }

    fn binary(&self) -> &str {
        "subfinder"
    }

    fn install_hint(&self, os: HostOs) -> String {
        let go = "go install -v github.com/projectdiscovery/subfinder/v2/cmd/subfinder@latest";
        match os {
            HostOs::MacOs => format!("brew install subfinder  (or: {go})"),
            _ => go.to_owned(),
        }
    }

    fn version_args(&self) -> Vec<String> {
        vec!["-version".to_owned()]
    }

    fn command(&self, target: &ToolTarget, opts: &ToolOptions) -> Result<CommandSpec, ToolError> {
        // `-all` is the default argument `opts.args` replaces (PT-G2.2:
        // the Run a tool form's `All sources (slower)` checkbox, unticked,
        // gives `Some([])`); the output flags stay.
        let sources = opts
            .args
            .clone()
            .unwrap_or_else(|| vec![ALL_SOURCES.to_owned()]);
        let extra = ToolOptions {
            args: None,
            ..opts.clone()
        };
        let mut spec = CommandSpec::new(program_for(self, opts))
            .args(["-d".to_owned(), target.hosts().join(",")])
            .args(sources)
            .args(["-oJ", "-silent"])
            .args(base_args(&extra, &[]));
        spec.env.clone_from(&opts.env);
        Ok(spec)
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        Ok(ToolResult::Subfinder(parse_subfinder_jsonl(output)))
    }

    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery> {
        let ToolResult::Subfinder(report) = result else {
            return Vec::new();
        };
        report
            .entries
            .iter()
            .map(|e| Discovery::Subdomain {
                name: e.host.clone(),
                source: (!e.sources.is_empty()).then(|| e.sources.join(",")),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_joins_domains() {
        let t = ToolTarget::many(["Example.com", "https://other.example/"]).unwrap();
        let spec = Subfinder.command(&t, &ToolOptions::default()).unwrap();
        // Playtest B5: every source by default, spelt with one dash and
        // shown in the command like any other argument.
        assert_eq!(
            spec.to_string(),
            "subfinder -d example.com,other.example -all -oJ -silent"
        );
        assert_eq!(ALL_SOURCES, "-all");
        assert_eq!(spec.args.iter().filter(|a| *a == "-all").count(), 1);
        assert!(!spec.args.iter().any(|a| a == "--all"));
        let opts = ToolOptions {
            extra_args: vec!["-recursive".into()],
            ..ToolOptions::default()
        };
        let spec = Subfinder.command(&t, &opts).unwrap();
        assert_eq!(spec.args.last().map(String::as_str), Some("-recursive"));
        // PT-G2.2: the form's checkbox, unticked, leaves `-all` out and
        // keeps the output flags.
        let opts = ToolOptions {
            args: Some(Vec::new()),
            ..ToolOptions::default()
        };
        let spec = Subfinder.command(&t, &opts).unwrap();
        assert_eq!(
            spec.to_string(),
            "subfinder -d example.com,other.example -oJ -silent"
        );
    }

    #[test]
    fn non_utf8_and_blank_lines() {
        let r = parse_subfinder_jsonl(b"\xff\xfe\n\n{\"host\":\"a.example\"}\n{\"host\":\"  \"}\n");
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.bad_lines, 2);
    }
}
