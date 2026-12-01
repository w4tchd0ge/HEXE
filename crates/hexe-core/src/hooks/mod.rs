//! Hook points (P0.3): ordered, toggleable **pre-send** and **post-receive**
//! hooks over requests and responses, defined in plain TOML.
//!
//! A *pre-send* hook mutates a request just before it goes on the wire (set
//! a header, remove a header, a regex replace over the whole request); a
//! *post-receive* hook observes a recorded exchange and raises a flag when a
//! regex matches (the flag is a finding draft: nothing writes findings
//! directly). A post-receive hook may name a Rhai `script` instead of a
//! `match` (P0.5, [`script`]): it runs off the insert task, sandboxed,
//! and returns its own findings. Later kinds (capture rules, match &
//! replace on proxied traffic, user passive checks, pre-send scripts) are
//! further [`HookAction`] variants over the same file, order and toggle.
//!
//! ```toml
//! [[hook]]
//! id = "pentest-header"
//! on = "pre-send"
//! host = "api.example.com"            # optional: exact, or "*.example.com"
//! tools = ["recast", "scanner"]       # optional: history source tags
//! set_header = { name = "X-Pentest", value = "elisa" }
//!
//! [[hook]]
//! id = "stack-trace"
//! on = "post-receive"
//! match = "(?i)traceback|stack trace"
//! in = "response"                      # or "request"
//! finding = { title = "Stack trace in response", severity = "low" }
//! ```
//!
//! **Order:** hooks run in file order, the global file's first, then the
//! project's. **Loading** is all or nothing per file: a file with one bad
//! hook loads none of its hooks and the error names every bad hook with its
//! line (a half-loaded file would run a different chain than the one
//! written, e.g. without the hook that strips a header). Unknown keys are
//! refused; size and count are capped before parsing; a hostile file never
//! panics.
//!
//! **Header safety:** a `set_header` name or value with CR or LF is refused
//! at load. A user variable (`{{name}}`, P0.2) in a value is filled in only
//! for a hook with a `host` filter, so a token is never added to a request
//! to a host the user did not name; a hook without `host` that names one is
//! refused at load. A filled-in value with CR or LF skips that hook for that
//! request (reported, never sent).

mod edit;
mod observer;
pub mod script;

#[cfg(test)]
mod tests;

use std::ops::Range;
use std::sync::{Arc, PoisonError, RwLock};

use regex::bytes::{Regex, RegexBuilder};
use serde::Deserialize;

pub use edit::set_enabled_in_toml;
pub use observer::HookObserver;
pub use script::{HookScript, NoScripts, ScriptDir, ScriptSource, SCRIPT_API_VERSION};

use crate::findings::{Severity, Side};
use crate::history::{HistoryId, ToolSource};
use crate::http::{HttpMessage, HttpVersion};
use crate::net::Target;
use crate::send::{is_seeded, placeholders};

/// Largest hooks file read.
pub const MAX_FILE: usize = 256 * 1024;
/// Most hooks one file may hold.
pub const MAX_HOOKS: usize = 256;
/// Longest regex pattern, in bytes.
pub const MAX_PATTERN: usize = 4 * 1024;
/// Compiled size limit of one regex (the `regex` crate's own guard, so a
/// pattern cannot blow up memory or time at load).
pub const REGEX_SIZE_LIMIT: usize = 1 << 20;
/// Longest header value or replacement, in bytes.
pub const MAX_VALUE: usize = 8 * 1024;
/// Longest finding title, in characters.
pub const MAX_TITLE: usize = 200;
/// Most a `replace` may grow a request, in bytes: a replacement of up to
/// [`MAX_VALUE`] for every match could otherwise multiply a large body
/// (a single cast prepares on the UI thread). A larger result skips the
/// hook, reported.
pub const MAX_REPLACE_GROWTH: usize = 1024 * 1024;
/// How much of each side a post-receive hook scans: the first 1 MiB. The
/// store's insert observer must be quick; a match past it is not flagged.
pub const SCAN_LIMIT: usize = 1024 * 1024;

/// The history source tags a `tools` filter may name.
pub const TOOL_TAGS: [&str; 6] = [
    "proxy",
    "recast",
    "ritual",
    "scanner",
    "apprentice",
    "extension",
];

/// When a hook runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum HookPhase {
    /// On a request just before it is sent.
    #[serde(rename = "pre-send")]
    PreSend,
    /// On an exchange as it is recorded.
    #[serde(rename = "post-receive")]
    PostReceive,
}

impl HookPhase {
    /// `pre-send` / `post-receive`.
    pub fn label(self) -> &'static str {
        match self {
            HookPhase::PreSend => "pre-send",
            HookPhase::PostReceive => "post-receive",
        }
    }
}

/// Which hooks file a hook comes from (global hooks run first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HookOrigin {
    /// The user's file (`<config>/hooks.toml`), every project.
    Global,
    /// The project's file (`<project>/hooks.toml`).
    Project,
}

impl HookOrigin {
    /// `global` / `project`.
    pub fn label(self) -> &'static str {
        match self {
            HookOrigin::Global => "global",
            HookOrigin::Project => "project",
        }
    }
}

/// One bad hook in a file: where and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookProblem {
    /// The 1-based line its `[[hook]]` table starts on.
    pub line: usize,
    /// Its id, when it has a readable one.
    pub id: Option<String>,
    /// What is wrong.
    pub why: String,
}

impl std::fmt::Display for HookProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.id {
            Some(id) => write!(f, "line {}, hook `{id}`: {}", self.line, self.why),
            None => write!(f, "line {}: {}", self.line, self.why),
        }
    }
}

/// Why a hooks file, or an edit to one, was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum HookError {
    /// The file is larger than [`MAX_FILE`].
    #[error("the hooks file is larger than {kib} KiB", kib = MAX_FILE / 1024)]
    TooLarge,
    /// Not valid TOML, or an unknown key (the `toml` error, positioned).
    #[error("{0}")]
    Parse(String),
    /// More than [`MAX_HOOKS`] hooks.
    #[error("more than {MAX_HOOKS} hooks")]
    TooMany,
    /// One or more hooks are invalid; every one is listed.
    #[error("{}", join_problems(.0))]
    Invalid(Vec<HookProblem>),
    /// [`set_enabled_in_toml`]: the file has no hook with that id.
    #[error("no hook `{0}` in the file")]
    NoSuchHook(String),
}

fn join_problems(problems: &[HookProblem]) -> String {
    problems
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// A `host` filter: one exact host, or `*.example.com` (its subdomains, not
/// `example.com` itself). Compared case-insensitively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFilter {
    /// Exactly this host.
    Exact(String),
    /// Any subdomain of this domain (stored without the `*.`).
    Subdomains(String),
}

impl HostFilter {
    /// Parses `api.example.com` or `*.example.com`.
    fn parse(text: &str) -> Result<Self, String> {
        let t = text.trim().to_ascii_lowercase();
        let (wild, name) = match t.strip_prefix("*.") {
            Some(rest) => (true, rest.to_owned()),
            None => (false, t),
        };
        let ok = !name.is_empty()
            && name.len() <= 253
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':'))
            && !name.starts_with('.')
            && !name.ends_with('.');
        if !ok {
            return Err(format!(
                "`host` must be a host name (`api.example.com` or `*.example.com`), not `{}`",
                text.chars().take(80).collect::<String>()
            ));
        }
        Ok(if wild {
            HostFilter::Subdomains(name)
        } else {
            HostFilter::Exact(name)
        })
    }

    /// True when `host` passes the filter.
    pub fn matches(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match self {
            HostFilter::Exact(h) => host == *h,
            HostFilter::Subdomains(d) => host
                .strip_suffix(d.as_str())
                .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.')),
        }
    }

    /// As written in the file.
    pub fn label(&self) -> String {
        match self {
            HostFilter::Exact(h) => h.clone(),
            HostFilter::Subdomains(d) => format!("*.{d}"),
        }
    }
}

/// What a hook does.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum HookAction {
    /// Pre-send: set the first header of that name (added when absent).
    SetHeader {
        /// The header name.
        name: String,
        /// The value (user variables filled in only with a `host` filter).
        value: String,
    },
    /// Pre-send: remove every header of that name.
    RemoveHeader {
        /// The header name.
        name: String,
    },
    /// Pre-send: replace every match of a regex over the whole request.
    Replace {
        /// The compiled pattern.
        pattern: Regex,
        /// The replacement (`$1`, `${name}` expand; `$$` is a `$`).
        with: Vec<u8>,
        /// Rewrite `Content-Length` to the new body length afterwards.
        fix_length: bool,
    },
    /// Post-receive (P0.5): a Rhai script's `post_receive(ex)` returns
    /// the flags; run off the insert task ([`script`]).
    Script {
        /// The compiled script and its fault state.
        script: Arc<HookScript>,
    },
    /// Post-receive: flag the exchange when a regex matches.
    Flag {
        /// The compiled pattern.
        pattern: Regex,
        /// Which message it searches.
        side: Side,
        /// The flag's title.
        title: String,
        /// The flag's severity.
        severity: Severity,
    },
}

/// One hook as loaded.
#[derive(Debug, Clone)]
pub struct Hook {
    /// Its id (unique in its file).
    pub id: String,
    /// Whether it runs.
    pub enabled: bool,
    /// Only requests to this host, when set.
    pub host: Option<HostFilter>,
    /// Only traffic of these history sources ([`ToolSource::as_db`]), when
    /// set.
    pub tools: Option<Vec<String>>,
    /// What it does.
    pub action: HookAction,
}

impl Hook {
    /// When it runs.
    pub fn phase(&self) -> HookPhase {
        match self.action {
            HookAction::Flag { .. } | HookAction::Script { .. } => HookPhase::PostReceive,
            _ => HookPhase::PreSend,
        }
    }

    /// A short description of the action: `set X-Pentest`, `remove
    /// X-Forwarded-For`, `replace /foo/`, `/traceback/`.
    pub fn summary(&self) -> String {
        match &self.action {
            HookAction::SetHeader { name, .. } => format!("set {name}"),
            HookAction::RemoveHeader { name } => format!("remove {name}"),
            HookAction::Replace { pattern, .. } => format!("replace /{}/", pattern.as_str()),
            HookAction::Flag { pattern, .. } => format!("/{}/", pattern.as_str()),
            HookAction::Script { script } => format!("script {}", script.name()),
        }
    }

    /// True when it applies to traffic of `tool` to `host`.
    fn applies(&self, tool: &ToolSource, host: &str) -> bool {
        self.enabled && self.filters_match(tool, host)
    }

    /// True when its `host` and `tools` filters pass `tool` and `host`,
    /// whether it is enabled or not.
    fn filters_match(&self, tool: &ToolSource, host: &str) -> bool {
        self.host.as_ref().is_none_or(|h| h.matches(host))
            && self
                .tools
                .as_ref()
                .is_none_or(|t| t.iter().any(|x| *x == tool.as_db()))
    }
}

// ---- the file ---------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    hook: Vec<toml::Spanned<RawHook>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHook {
    id: String,
    on: HookPhase,
    #[serde(default = "yes")]
    enabled: bool,
    host: Option<String>,
    tools: Option<Vec<String>>,
    set_header: Option<RawSetHeader>,
    remove_header: Option<String>,
    replace: Option<RawReplace>,
    #[serde(rename = "match")]
    pattern: Option<String>,
    #[serde(rename = "in")]
    side: Option<Side>,
    finding: Option<RawFinding>,
    script: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSetHeader {
    name: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReplace {
    pattern: String,
    with: String,
    #[serde(default)]
    fix_length: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFinding {
    title: String,
    #[serde(default = "info")]
    severity: Severity,
}

fn info() -> Severity {
    Severity::Info
}

/// The hooks of one file, in file order.
#[derive(Debug, Clone, Default)]
pub struct HookFile {
    /// The hooks, in file order.
    pub hooks: Vec<Hook>,
}

/// An RFC 9110 token (a header name).
fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

/// Compiles a hook regex under the size limits; refuses one that matches
/// the empty string (it would flag every exchange, or insert everywhere).
fn compile(pattern: &str, key: &str) -> Result<Regex, String> {
    if pattern.is_empty() {
        return Err(format!("`{key}` is empty"));
    }
    if pattern.len() > MAX_PATTERN {
        return Err(format!("`{key}` is longer than {} KiB", MAX_PATTERN / 1024));
    }
    let re = RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|e| {
            let first = e.to_string();
            let last = first.lines().last().unwrap_or("").trim().to_owned();
            format!("`{key}` is not a valid regex: {last}")
        })?;
    if re.is_match(b"") {
        return Err(format!("`{key}` matches the empty string"));
    }
    Ok(re)
}

/// The names in `value` that would be user variables (`{{token}}`): valid
/// variable names other than the engine's `target.*`.
fn user_variables(value: &str) -> Vec<String> {
    placeholders(value.as_bytes())
        .into_iter()
        .filter(|p| !is_seeded(p.name) && crate::vars::check_name(p.name).is_ok())
        .map(|p| p.name.to_owned())
        .collect()
}

/// `pattern.replace_all(bytes, with)` (`$1` / `${name}` expanded), or
/// `None` once the result grows past [`MAX_REPLACE_GROWTH`] (QA-2453: the
/// growth is checked as it is built, so it never allocates past the cap).
fn replace_capped(pattern: &Regex, bytes: &[u8], with: &[u8]) -> Option<Vec<u8>> {
    let limit = bytes.len().saturating_add(MAX_REPLACE_GROWTH);
    let mut out = Vec::with_capacity(bytes.len());
    let mut last = 0;
    for caps in pattern.captures_iter(bytes) {
        let Some(m) = caps.get(0) else {
            continue;
        };
        out.extend_from_slice(bytes.get(last..m.start()).unwrap_or_default());
        caps.expand(with, &mut out);
        last = m.end();
        if out.len() > limit {
            return None;
        }
    }
    out.extend_from_slice(bytes.get(last..).unwrap_or_default());
    (out.len() <= limit).then_some(out)
}

/// Checks one raw hook and builds it, reading a `script` from `scripts`.
fn build(raw: RawHook, scripts: &dyn ScriptSource) -> Result<Hook, String> {
    crate::vars::check_name(&raw.id).map_err(|_| {
        "`id` must be letters, digits, `_`, `-`, `.`, starting with a letter or `_` \
         (at most 64)"
            .to_owned()
    })?;
    let host = raw.host.as_deref().map(HostFilter::parse).transpose()?;
    let tools = match raw.tools {
        None => None,
        Some(list) if list.is_empty() => return Err("`tools` is empty".to_owned()),
        Some(list) => {
            for t in &list {
                if !TOOL_TAGS.contains(&t.as_str()) && !t.starts_with("tool:") {
                    return Err(format!(
                        "`tools` names `{}`; use {}",
                        t.chars().take(40).collect::<String>(),
                        TOOL_TAGS.join(", ")
                    ));
                }
            }
            Some(list)
        }
    };
    let action = match raw.on {
        HookPhase::PreSend => {
            if raw.script.is_some() {
                return Err(
                    "`script` hooks run post-receive only (pre-send scripts are not built yet)"
                        .to_owned(),
                );
            }
            for (set, key) in [
                (raw.pattern.is_some(), "match"),
                (raw.side.is_some(), "in"),
                (raw.finding.is_some(), "finding"),
            ] {
                if set {
                    return Err(format!("`{key}` is for post-receive hooks"));
                }
            }
            let count = usize::from(raw.set_header.is_some())
                + usize::from(raw.remove_header.is_some())
                + usize::from(raw.replace.is_some());
            if count != 1 {
                return Err(
                    "a pre-send hook needs exactly one of `set_header`, `remove_header`, \
                     `replace`"
                        .to_owned(),
                );
            }
            if let Some(s) = raw.set_header {
                if !is_token(&s.name) {
                    return Err("`set_header.name` is not a header name".to_owned());
                }
                if s.value.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
                    return Err("`set_header.value` holds a line break".to_owned());
                }
                if s.value.len() > MAX_VALUE {
                    return Err(format!(
                        "`set_header.value` is longer than {} KiB",
                        MAX_VALUE / 1024
                    ));
                }
                if host.is_none() {
                    if let Some(name) = user_variables(&s.value).first() {
                        return Err(format!(
                            "`{{{{{name}}}}}` needs a `host` filter: a variable is only \
                             filled in for a host you name"
                        ));
                    }
                }
                HookAction::SetHeader {
                    name: s.name,
                    value: s.value,
                }
            } else if let Some(name) = raw.remove_header {
                if !is_token(&name) {
                    return Err("`remove_header` is not a header name".to_owned());
                }
                HookAction::RemoveHeader { name }
            } else if let Some(r) = raw.replace {
                if r.with.len() > MAX_VALUE {
                    return Err(format!(
                        "`replace.with` is longer than {} KiB",
                        MAX_VALUE / 1024
                    ));
                }
                HookAction::Replace {
                    pattern: compile(&r.pattern, "replace.pattern")?,
                    with: r.with.into_bytes(),
                    fix_length: r.fix_length,
                }
            } else {
                // `count == 1` above: one of the three is set.
                return Err("no action".to_owned());
            }
        }
        HookPhase::PostReceive => {
            for (set, key) in [
                (raw.set_header.is_some(), "set_header"),
                (raw.remove_header.is_some(), "remove_header"),
                (raw.replace.is_some(), "replace"),
            ] {
                if set {
                    return Err(format!("`{key}` is for pre-send hooks"));
                }
            }
            if let Some(name) = raw.script {
                for (set, key) in [
                    (raw.pattern.is_some(), "match"),
                    (raw.side.is_some(), "in"),
                    (raw.finding.is_some(), "finding"),
                ] {
                    if set {
                        return Err(format!(
                            "`{key}` does not go with `script` (the script returns its findings)"
                        ));
                    }
                }
                let script = HookScript::load(&name, scripts)?;
                return Ok(Hook {
                    id: raw.id,
                    enabled: raw.enabled,
                    host,
                    tools,
                    action: HookAction::Script { script },
                });
            }
            let Some(pattern) = raw.pattern else {
                return Err("a post-receive hook needs `match` or `script`".to_owned());
            };
            let pattern = compile(&pattern, "match")?;
            let (title, severity) = match raw.finding {
                Some(f) => {
                    let title = f.title.trim().to_owned();
                    if title.is_empty() || title.chars().count() > MAX_TITLE {
                        return Err(format!(
                            "`finding.title` must be 1 to {MAX_TITLE} characters"
                        ));
                    }
                    if title.chars().any(char::is_control) {
                        return Err("`finding.title` holds a control character".to_owned());
                    }
                    (title, f.severity)
                }
                None => (format!("Hook {} matched", raw.id), Severity::Info),
            };
            HookAction::Flag {
                pattern,
                side: raw.side.unwrap_or(Side::Response),
                title,
                severity,
            }
        }
    };
    Ok(Hook {
        id: raw.id,
        enabled: raw.enabled,
        host,
        tools,
        action,
    })
}

/// The 1-based line of byte `offset` in `text`.
fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes()
        .get(..offset.min(text.len()))
        .map_or(1, |b| b.iter().filter(|&&c| c == b'\n').count() + 1)
}

impl HookFile {
    /// Reads a hooks file: capped, unknown keys refused, every hook checked.
    /// One bad hook refuses the file, naming every bad hook with its line.
    /// A hook naming a `script` is refused (no `scripts/` folder): see
    /// [`HookFile::from_toml_in`].
    pub fn from_toml(text: &str) -> Result<Self, HookError> {
        Self::from_toml_in(text, &NoScripts)
    }

    /// [`HookFile::from_toml`] reading and compiling every `script` from
    /// `scripts` (the [`ScriptDir`] beside the file); a script that is
    /// missing, outside the folder, too large or does not compile is a bad
    /// hook like any other.
    pub fn from_toml_in(text: &str, scripts: &dyn ScriptSource) -> Result<Self, HookError> {
        if text.len() > MAX_FILE {
            return Err(HookError::TooLarge);
        }
        let raw: RawFile = toml::from_str(text).map_err(|e| HookError::Parse(e.to_string()))?;
        if raw.hook.len() > MAX_HOOKS {
            return Err(HookError::TooMany);
        }
        let mut hooks: Vec<Hook> = Vec::with_capacity(raw.hook.len());
        let mut problems = Vec::new();
        for spanned in raw.hook {
            let line = line_of(text, spanned.span().start);
            let raw = spanned.into_inner();
            let id = Some(raw.id.chars().take(64).collect::<String>());
            if hooks.iter().any(|h| h.id == raw.id) {
                problems.push(HookProblem {
                    line,
                    id,
                    why: "the id is used twice".to_owned(),
                });
                continue;
            }
            match build(raw, scripts) {
                Ok(hook) => hooks.push(hook),
                Err(why) => problems.push(HookProblem { line, id, why }),
            }
        }
        if problems.is_empty() {
            Ok(Self { hooks })
        } else {
            Err(HookError::Invalid(problems))
        }
    }
}

// ---- running them -----------------------------------------------------------

/// What a pre-send hook needs to know about the send.
#[derive(Debug, Clone, Copy)]
pub struct HookCx<'a> {
    /// The tool sending ([`ToolSource::as_db`] is what `tools` names).
    pub tool: &'a ToolSource,
    /// Where it goes.
    pub target: &'a Target,
    /// The user's variables, for a `host`-filtered hook's `{{name}}`.
    pub vars: Option<&'a crate::vars::SharedVars>,
}

/// A hook that applied but was not run on one request, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookSkip {
    /// The hook's id.
    pub hook: String,
    /// Why it was skipped.
    pub reason: String,
}

/// A request after the pre-send hooks.
#[derive(Debug, Clone)]
pub struct PreSend {
    /// The request as it is sent (the same buffer when nothing applied).
    pub request: HttpMessage,
    /// The hooks that changed it, in order.
    pub applied: Vec<String>,
    /// The hooks that applied but were not run, with why.
    pub skipped: Vec<HookSkip>,
}

/// A post-receive hook's match on one exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookFlag {
    /// The hook's id.
    pub hook: String,
    /// The flag's title.
    pub title: String,
    /// Its severity.
    pub severity: Severity,
    /// The message it matched in.
    pub side: Side,
    /// The first match, as a byte range of that message.
    pub span: Range<usize>,
}

/// Every loaded hook: the global file's, then the project's.
#[derive(Debug, Clone, Default)]
pub struct HookSet {
    /// The user's hooks (`<config>/hooks.toml`).
    pub global: HookFile,
    /// The project's hooks (`<project>/hooks.toml`).
    pub project: HookFile,
}

impl HookSet {
    /// Every hook in run order, with its file.
    pub fn iter(&self) -> impl Iterator<Item = (HookOrigin, &Hook)> {
        self.global
            .hooks
            .iter()
            .map(|h| (HookOrigin::Global, h))
            .chain(self.project.hooks.iter().map(|h| (HookOrigin::Project, h)))
    }

    /// True when no file defines a hook.
    pub fn is_empty(&self) -> bool {
        self.global.hooks.is_empty() && self.project.hooks.is_empty()
    }

    /// The hooks of `origin`'s file.
    pub fn file_mut(&mut self, origin: HookOrigin) -> &mut HookFile {
        match origin {
            HookOrigin::Global => &mut self.global,
            HookOrigin::Project => &mut self.project,
        }
    }

    /// The hook `id` of `origin`'s file.
    pub fn get(&self, origin: HookOrigin, id: &str) -> Option<&Hook> {
        self.iter()
            .find(|(o, h)| *o == origin && h.id == id)
            .map(|(_, h)| h)
    }

    /// Turns hook `id` of `origin`'s file on or off; false when there is no
    /// such hook.
    pub fn set_enabled(&mut self, origin: HookOrigin, id: &str, on: bool) -> bool {
        match self.file_mut(origin).hooks.iter_mut().find(|h| h.id == id) {
            Some(h) => {
                h.enabled = on;
                true
            }
            None => false,
        }
    }

    /// True when an enabled hook of `phase` exists (a cheap early out).
    pub fn has_enabled(&self, phase: HookPhase) -> bool {
        self.iter().any(|(_, h)| h.enabled && h.phase() == phase)
    }

    /// Runs the enabled pre-send hooks that apply to `cx`, in order, over
    /// `request`. With nothing applied the request comes back as it was.
    pub fn pre_send(&self, request: &HttpMessage, cx: &HookCx<'_>) -> PreSend {
        let mut out = PreSend {
            request: request.clone(),
            applied: Vec::new(),
            skipped: Vec::new(),
        };
        // The user's variables for this target, resolved once if a hook
        // needs them.
        let mut vars: Option<crate::send::Vars> = None;
        for (_, hook) in self.iter() {
            if hook.phase() != HookPhase::PreSend || !hook.applies(cx.tool, &cx.target.host) {
                continue;
            }
            let skip = |why: String| HookSkip {
                hook: hook.id.clone(),
                reason: why,
            };
            match &hook.action {
                HookAction::SetHeader { name, value } => {
                    let value = if hook.host.is_some() && !placeholders(value.as_bytes()).is_empty()
                    {
                        let v = vars.get_or_insert_with(|| match cx.vars {
                            Some(s) => s.get().resolve(cx.target),
                            None => crate::send::Vars::for_target(cx.target),
                        });
                        v.interpolate(value.as_bytes())
                    } else {
                        value.as_bytes().to_vec()
                    };
                    if value.iter().any(|b| matches!(b, b'\r' | b'\n')) {
                        out.skipped
                            .push(skip("a variable in the value has a line break".to_owned()));
                        continue;
                    }
                    let mut next = out.request.clone();
                    match next.set_header(name, &value) {
                        Ok(()) => {
                            out.request = next;
                            out.applied.push(hook.id.clone());
                        }
                        Err(e) => out.skipped.push(skip(e.to_string())),
                    }
                }
                HookAction::RemoveHeader { name } => {
                    let mut next = out.request.clone();
                    match next.remove_header(name) {
                        Ok(0) => {}
                        Ok(_) => {
                            out.request = next;
                            out.applied.push(hook.id.clone());
                        }
                        Err(e) => out.skipped.push(skip(e.to_string())),
                    }
                }
                HookAction::Replace {
                    pattern,
                    with,
                    fix_length,
                } => {
                    let bytes = out.request.as_bytes();
                    let Some(replaced) = replace_capped(pattern, bytes, with) else {
                        out.skipped.push(skip(format!(
                            "the replacement would grow the request by more than {} KiB",
                            MAX_REPLACE_GROWTH / 1024
                        )));
                        continue;
                    };
                    if replaced == bytes {
                        continue;
                    }
                    let mut next = HttpMessage::request(replaced);
                    let framed = matches!(
                        next.version(),
                        Some(HttpVersion::Http2 | HttpVersion::Http3)
                    );
                    if *fix_length && !framed {
                        match next.with_updated_content_length() {
                            Ok(fixed) => next = fixed,
                            Err(e) => {
                                out.skipped.push(skip(e.to_string()));
                                continue;
                            }
                        }
                    }
                    out.request = next;
                    out.applied.push(hook.id.clone());
                }
                HookAction::Flag { .. } | HookAction::Script { .. } => {}
            }
        }
        out
    }

    /// `request` (the bytes sent to host `from`) without every header a
    /// `host`-filtered `set_header` hook sets for `from` but would not set
    /// for `to` (enabled or not: it may have been turned off since). A
    /// redirect hop followed by hand is built from the bytes sent, so it
    /// would otherwise carry such a hook's value (a variable's token) to a
    /// host the hook does not name (QA-2444).
    pub fn strip_for_hop(
        &self,
        request: &HttpMessage,
        tool: &ToolSource,
        from: &str,
        to: &str,
    ) -> Result<HttpMessage, crate::http::HttpError> {
        let mut out = request.clone();
        for (_, hook) in self.iter() {
            let HookAction::SetHeader { name, .. } = &hook.action else {
                continue;
            };
            if hook.host.is_none()
                || !hook.filters_match(tool, from)
                || hook.filters_match(tool, to)
            {
                continue;
            }
            out.remove_header(name)?;
        }
        Ok(out)
    }

    /// Runs the enabled post-receive hooks that apply to an exchange of
    /// `tool` with `target` over its first [`SCAN_LIMIT`] bytes per side:
    /// one flag per matching hook, at its first match.
    pub fn post_receive(
        &self,
        tool: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) -> Vec<HookFlag> {
        let mut flags = Vec::new();
        for (_, hook) in self.iter() {
            let HookAction::Flag {
                pattern,
                side,
                title,
                severity,
            } = &hook.action
            else {
                continue;
            };
            if !hook.applies(tool, &target.host) {
                continue;
            }
            let bytes = match side {
                Side::Request => request,
                Side::Response => match response {
                    Some(r) => r,
                    None => continue,
                },
            };
            let scanned = bytes.get(..SCAN_LIMIT).unwrap_or(bytes);
            if let Some(m) = pattern.find(scanned) {
                flags.push(HookFlag {
                    hook: hook.id.clone(),
                    title: title.clone(),
                    severity: *severity,
                    side: *side,
                    span: m.range(),
                });
            }
        }
        flags
    }
}

// ---- sharing ----------------------------------------------------------------

/// What the hooks report while they run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookReport {
    /// A pre-send hook was not run on a request.
    Skipped(HookSkip),
    /// A post-receive hook flagged a recorded exchange.
    Flagged {
        /// The history row it flagged.
        row: HistoryId,
        /// The flag.
        flag: HookFlag,
    },
    /// A script hook (P0.5) errored, overran its budget or panicked on
    /// an exchange; it was skipped for it.
    ScriptFault {
        /// The hook's id.
        hook: String,
        /// The history row it ran on.
        row: HistoryId,
        /// Why.
        reason: String,
        /// This fault stopped the hook for the session.
        stopped: bool,
    },
    /// A script hook returned more findings than are kept. Reported once
    /// per hook per session (a Reload starts anew), not on every call.
    ScriptCapped {
        /// The hook's id.
        hook: String,
        /// The history row it ran on.
        row: HistoryId,
        /// How many it returned.
        returned: usize,
        /// How many were kept.
        kept: usize,
    },
    /// Exchanges not handed to the script hooks because their queue was
    /// full: the running total.
    ScriptsDropped {
        /// Dropped so far this session.
        total: u64,
    },
}

/// Where [`HookReport`]s go: must be quick and must not block (it runs on
/// a send task and on the history store's insert task).
pub type HookSink = Arc<dyn Fn(HookReport) + Send + Sync>;

/// A [`HookSet`] shared between the engine's senders, the history store's
/// observer and the UI: readers take a cheap snapshot, a writer swaps the
/// whole set. Carries the sink reports go to.
#[derive(Clone, Default)]
pub struct SharedHooks {
    set: Arc<RwLock<Arc<HookSet>>>,
    sink: Arc<RwLock<Option<HookSink>>>,
    scripts: Arc<script::ScriptRuntime>,
}

impl std::fmt::Debug for SharedHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedHooks")
            .field("hooks", &self.get().iter().count())
            .finish_non_exhaustive()
    }
}

impl SharedHooks {
    /// Wraps a set.
    pub fn new(set: HookSet) -> Self {
        let s = Self::default();
        s.set(set);
        s
    }

    /// The current set.
    pub fn get(&self) -> Arc<HookSet> {
        // A panicking writer cannot leave a half-written `Arc`: recover.
        Arc::clone(&self.set.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Replaces the set.
    pub fn set(&self, set: HookSet) {
        *self.set.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(set);
    }

    /// Changes the set in place (a toggle), under the write lock.
    pub fn update(&self, f: impl FnOnce(&mut HookSet)) {
        let mut guard = self.set.write().unwrap_or_else(PoisonError::into_inner);
        let mut next = (**guard).clone();
        f(&mut next);
        *guard = Arc::new(next);
    }

    /// Sends every later report to `sink`.
    pub fn set_sink(&self, sink: HookSink) {
        *self.sink.write().unwrap_or_else(PoisonError::into_inner) = Some(sink);
    }

    /// Hands `report` to the sink, if there is one.
    pub fn report(&self, report: HookReport) {
        let sink = self
            .sink
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(sink) = sink {
            sink(report);
        }
    }

    /// Exchanges the script hooks did not get because their queue was full,
    /// so far this session.
    pub fn scripts_dropped(&self) -> u64 {
        self.scripts.dropped()
    }

    /// Hands `ex` to the script worker for `hooks` (never waits).
    fn enqueue_scripts(
        &self,
        ex: script::ScriptExchange,
        hooks: Vec<Hook>,
        vars: Option<crate::vars::SharedVars>,
    ) {
        self.scripts.enqueue(&self.sink, ex, hooks, vars);
    }

    /// [`HookSet::pre_send`] over the current set, every skip reported and
    /// logged.
    pub fn pre_send(&self, request: &HttpMessage, cx: &HookCx<'_>) -> PreSend {
        let set = self.get();
        if !set.has_enabled(HookPhase::PreSend) {
            return PreSend {
                request: request.clone(),
                applied: Vec::new(),
                skipped: Vec::new(),
            };
        }
        let out = set.pre_send(request, cx);
        for s in &out.skipped {
            tracing::warn!(hook = %s.hook, reason = %s.reason, "pre-send hook skipped");
            self.report(HookReport::Skipped(s.clone()));
        }
        out
    }
}
