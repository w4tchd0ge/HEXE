//! Config-registered tools: add a tool without writing code.
//!
//! ```toml
//! [tools.httpx]
//! binary = "httpx"
//! args = ["-u", "{target}", "-silent"]
//! output = "lines"   # lines | jsonl | none
//! finding = "url"    # host | url | note
//! ```
//!
//! Placeholders: `{target}` is the primary target value, `{host}` its host.
//! Each template element is one argv entry, so substitution can never inject
//! extra arguments or shell syntax.

use serde::{Deserialize, Serialize};

use super::command::{CommandSpec, OutputSource};
use super::discovery::{Discovery, MAX_LINE_RESULTS};
use super::error::ToolError;
use super::target::ToolTarget;
use super::{program_for, HostOs, Tool, ToolOptions, ToolResult};

/// JSON fields tried (in order) when a `jsonl` tool has no `field` configured.
const DEFAULT_JSON_FIELDS: [&str; 6] = ["url", "host", "name", "domain", "ip", "input"];

/// How a generic tool's stdout is interpreted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    /// One entry per non-empty line.
    #[default]
    Lines,
    /// One JSON object per line; an entry is taken from `field`.
    Jsonl,
    /// Output is only streamed, never parsed.
    None,
}

/// What each parsed entry becomes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryKind {
    /// [`Discovery::Host`] (IP or name).
    Host,
    /// [`Discovery::Url`].
    Url,
    /// [`Discovery::Note`].
    #[default]
    Note,
}

/// One `[tools.<id>]` config entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenericToolConfig {
    /// Display name; defaults to the id.
    #[serde(default)]
    pub name: Option<String>,
    /// Executable name or path.
    pub binary: String,
    /// Argument template; must mention `{target}` or `{host}`.
    #[serde(default)]
    pub args: Vec<String>,
    /// How stdout is parsed.
    #[serde(default)]
    pub output: OutputFormat,
    /// What parsed entries become.
    #[serde(default)]
    pub finding: DiscoveryKind,
    /// For `jsonl`: the string field holding the entry.
    #[serde(default)]
    pub field: Option<String>,
    /// Install hint shown when the binary is missing.
    #[serde(default)]
    pub install_hint: Option<String>,
    /// Arguments that print the version (default `--version`).
    #[serde(default)]
    pub version_args: Option<Vec<String>>,
}

/// Parsed output of a generic tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GenericResult {
    /// Extracted entries, in output order, at most [`MAX_LINE_RESULTS`].
    pub entries: Vec<String>,
    /// Lines that could not be parsed (jsonl only) and were skipped.
    pub bad_lines: usize,
    /// Lines after the cap was reached: counted, not read.
    pub over_cap: usize,
}

/// A tool defined entirely by a [`GenericToolConfig`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericTool {
    id: String,
    display_name: String,
    config: GenericToolConfig,
}

impl GenericTool {
    /// Validates `config` and builds the tool under `id`.
    pub fn new(id: &str, config: GenericToolConfig) -> Result<Self, ToolError> {
        let err = |message: &str| ToolError::Config {
            id: id.to_owned(),
            message: message.to_owned(),
        };
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(err("id must be non-empty [A-Za-z0-9_-]"));
        }
        if config.binary.trim().is_empty() {
            return Err(err("`binary` must not be empty"));
        }
        if !config
            .args
            .iter()
            .any(|a| a.contains("{target}") || a.contains("{host}"))
        {
            return Err(err("`args` must contain {target} or {host}"));
        }
        let display_name = config.name.clone().unwrap_or_else(|| id.to_owned());
        Ok(Self {
            id: id.to_owned(),
            display_name,
            config,
        })
    }

    /// The validated config.
    pub fn config(&self) -> &GenericToolConfig {
        &self.config
    }

    fn extract(&self, line: &str) -> Option<String> {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        let obj = value.as_object()?;
        match &self.config.field {
            Some(field) => obj.get(field)?.as_str().map(str::to_owned),
            None => DEFAULT_JSON_FIELDS
                .iter()
                .find_map(|f| obj.get(*f).and_then(serde_json::Value::as_str))
                .map(str::to_owned),
        }
    }
}

/// Replaces `{target}` / `{host}` in one pass, so placeholder-looking text
/// inside the substituted values is never expanded again.
fn substitute(template: &str, target: &str, host: &str) -> String {
    let mut out = String::with_capacity(template.len() + target.len());
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(rest.get(..i).unwrap_or_default());
        let tail = rest.get(i..).unwrap_or_default();
        if let Some(after) = tail.strip_prefix("{target}") {
            out.push_str(target);
            rest = after;
        } else if let Some(after) = tail.strip_prefix("{host}") {
            out.push_str(host);
            rest = after;
        } else {
            out.push('{');
            rest = tail.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out
}

impl Tool for GenericTool {
    fn id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        &self.display_name
    }

    fn binary(&self) -> &str {
        &self.config.binary
    }

    fn install_hint(&self, _os: HostOs) -> String {
        self.config.install_hint.clone().unwrap_or_else(|| {
            format!(
                "install `{}` and make sure it is on PATH",
                self.config.binary
            )
        })
    }

    fn version_args(&self) -> Vec<String> {
        self.config
            .version_args
            .clone()
            .unwrap_or_else(|| vec!["--version".to_owned()])
    }

    fn command(&self, target: &ToolTarget, opts: &ToolOptions) -> Result<CommandSpec, ToolError> {
        let host = target
            .hosts()
            .first()
            .map(String::as_str)
            .unwrap_or_default();
        let template = opts.args.as_ref().unwrap_or(&self.config.args);
        let mut spec = CommandSpec::new(program_for(self, opts))
            .args(template.iter().map(|a| substitute(a, target.value(), host)))
            .args(opts.extra_args.iter().cloned());
        spec.env.clone_from(&opts.env);
        spec.output = match self.config.output {
            OutputFormat::None => OutputSource::None,
            _ => OutputSource::Stdout,
        };
        Ok(spec)
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        let text = String::from_utf8_lossy(output);
        let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        let mut result = GenericResult::default();
        match self.config.output {
            OutputFormat::None => {}
            OutputFormat::Lines | OutputFormat::Jsonl => {
                for line in lines {
                    if result.entries.len() >= MAX_LINE_RESULTS {
                        result.over_cap += 1;
                        continue;
                    }
                    let entry = match self.config.output {
                        OutputFormat::Jsonl => self.extract(line),
                        _ => Some(line.to_owned()),
                    };
                    match entry {
                        Some(entry) => result.entries.push(entry),
                        None => result.bad_lines += 1,
                    }
                }
            }
        }
        Ok(ToolResult::Generic(result))
    }

    fn line_based(&self) -> bool {
        true
    }

    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery> {
        let ToolResult::Generic(result) = result else {
            return Vec::new();
        };
        result
            .entries
            .iter()
            .map(|e| match self.config.finding {
                DiscoveryKind::Host => Discovery::host_from(e),
                DiscoveryKind::Url => Discovery::bare_url(e.as_str()),
                DiscoveryKind::Note => Discovery::Note { text: e.clone() },
            })
            .chain(Discovery::lines_over_cap(result.over_cap))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(args: &[&str], output: OutputFormat, finding: DiscoveryKind) -> GenericToolConfig {
        GenericToolConfig {
            name: None,
            binary: "probe".into(),
            args: args.iter().map(|s| (*s).to_owned()).collect(),
            output,
            finding,
            field: None,
            install_hint: None,
            version_args: None,
        }
    }

    fn generic(r: Result<ToolResult, ToolError>) -> GenericResult {
        match r {
            Ok(ToolResult::Generic(g)) => g,
            other => panic!("expected generic result, got {other:?}"),
        }
    }

    #[test]
    fn validates_config() {
        let ok = cfg(&["-u", "{target}"], OutputFormat::Lines, DiscoveryKind::Url);
        assert!(GenericTool::new("probe", ok.clone()).is_ok());
        assert!(matches!(
            GenericTool::new("bad id", ok.clone()),
            Err(ToolError::Config { .. })
        ));
        let no_placeholder = cfg(&["-u", "x"], OutputFormat::Lines, DiscoveryKind::Url);
        assert!(GenericTool::new("p", no_placeholder).is_err());
        let mut no_binary = ok;
        no_binary.binary = " ".into();
        assert!(GenericTool::new("p", no_binary).is_err());
    }

    #[test]
    fn substitutes_placeholders_as_single_args() {
        let tool = GenericTool::new(
            "probe",
            cfg(
                &["-u", "{target}", "--host={host}"],
                OutputFormat::Lines,
                DiscoveryKind::Url,
            ),
        )
        .unwrap();
        let target = ToolTarget::parse("http://A.example/it's here").unwrap();
        let opts = ToolOptions {
            extra_args: vec!["-v".into()],
            ..ToolOptions::default()
        };
        let spec = tool.command(&target, &opts).unwrap();
        assert_eq!(
            spec.args,
            ["-u", "http://A.example/it's here", "--host=a.example", "-v"]
        );
        assert_eq!(
            spec.to_string(),
            "probe -u 'http://A.example/it'\\''s here' --host=a.example -v"
        );
    }

    #[test]
    fn substitution_is_single_pass() {
        assert_eq!(
            substitute("{target}", "http://a/{host}", "a"),
            "http://a/{host}"
        );
        assert_eq!(substitute("x={host}{target}{", "t", "h"), "x=ht{");
        assert_eq!(substitute("{{target}}", "t", "h"), "{t}");
        assert_eq!(substitute("ünï{host}", "t", "h"), "ünïh");
    }

    #[test]
    fn parses_lines_and_jsonl() {
        let lines = GenericTool::new(
            "l",
            cfg(&["{target}"], OutputFormat::Lines, DiscoveryKind::Host),
        )
        .unwrap();
        let r = lines.parse(b"10.0.0.1\n\n  a.example \r\n\xff\n").unwrap();
        let findings = lines.into_discoveries(&r);
        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0], Discovery::host_from("10.0.0.1"));
        assert_eq!(findings[1], Discovery::host_from("a.example"));

        let mut c = cfg(&["{target}"], OutputFormat::Jsonl, DiscoveryKind::Url);
        let jl = GenericTool::new("j", c.clone()).unwrap();
        let input = b"{\"url\":\"http://a/\"}\nnot json\n{\"x\":1}\n{\"host\":\"b\"}\n";
        let r = generic(jl.parse(input));
        assert_eq!(r.entries, ["http://a/", "b"]);
        assert_eq!(r.bad_lines, 2);

        c.field = Some("x".into());
        let jl = GenericTool::new("j", c).unwrap();
        let r = generic(jl.parse(b"{\"x\":\"v\"}\n{\"x\":1}"));
        assert_eq!((r.entries.len(), r.bad_lines), (1, 1));
    }

    #[test]
    fn none_output_parses_to_nothing() {
        let t = GenericTool::new(
            "n",
            cfg(&["{host}"], OutputFormat::None, DiscoveryKind::Note),
        )
        .unwrap();
        let spec = t
            .command(&ToolTarget::parse("a").unwrap(), &ToolOptions::default())
            .unwrap();
        assert_eq!(spec.output, OutputSource::None);
        let r = t.parse(b"anything").unwrap();
        assert!(t.into_discoveries(&r).is_empty());
    }

    #[test]
    fn deserializes_from_toml() {
        #[derive(Deserialize)]
        struct File {
            tools: std::collections::BTreeMap<String, GenericToolConfig>,
        }
        let f: File = toml::from_str(
            r#"
            [tools.httpx]
            binary = "httpx"
            args = ["-u", "{target}", "-silent"]
            output = "jsonl"
            finding = "url"
            field = "url"
            "#,
        )
        .unwrap();
        let c = &f.tools["httpx"];
        assert_eq!(
            (c.output, c.finding),
            (OutputFormat::Jsonl, DiscoveryKind::Url)
        );
        assert!(toml::from_str::<File>("[tools.x]\nbinary=\"x\"\nbogus=1").is_err());
    }

    /// CRASHTOOLS-1: a `[tools.<id>]` tool that floods its output (up to
    /// 64 MiB is captured) must not turn every line into a stored result.
    #[test]
    fn a_flood_of_lines_is_capped_and_the_rest_counted() {
        let doc: String = (0..200_000).map(|i| format!("http://a/{i}\n")).collect();
        let t = GenericTool::new(
            "l",
            cfg(&["{target}"], OutputFormat::Lines, DiscoveryKind::Url),
        )
        .unwrap();
        let d = t.into_discoveries(&t.parse(doc.as_bytes()).unwrap());
        let kept = d.iter().filter(|d| d.is_result()).count();
        assert_eq!(kept, MAX_LINE_RESULTS, "{kept} lines kept");
        assert_eq!(
            d.last(),
            Discovery::lines_over_cap(200_000 - MAX_LINE_RESULTS).as_ref()
        );
    }

    proptest::proptest! {
        #[test]
        fn hostile_output_never_panics(
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
            text in "([{}\":,a-z\\[\\]\\x00-\\x1f]{0,30}\n){0,8}",
        ) {
            for output in [OutputFormat::Lines, OutputFormat::Jsonl, OutputFormat::None] {
                for finding in [DiscoveryKind::Host, DiscoveryKind::Url, DiscoveryKind::Note] {
                    let t = GenericTool::new("x", cfg(&["{target}"], output, finding)).unwrap();
                    for doc in [bytes.as_slice(), text.as_bytes()] {
                        let _ = t.into_discoveries(&t.parse(doc).unwrap());
                    }
                }
            }
        }

        #[test]
        fn substitution_never_panics_and_keeps_plain_text(
            template in "[{}a-zü]{0,20}", target in "\\PC{0,20}",
        ) {
            let out = substitute(&template, &target, "h");
            if !template.contains("{target}") && !template.contains("{host}") {
                proptest::prop_assert_eq!(out, template);
            }
        }
    }
}
