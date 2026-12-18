//! [`ActionDef`] and its TOML form (`[[actions]]`), validated with
//! `line:column` errors.

use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use toml::Spanned;

use super::template::{CredField, Element, Placeholder, Template};
use crate::assets::{Proto, Service, Tunnel};
use crate::creds::CredKind;

/// Default run time limit of an action.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Longest run time limit an action may ask for (one day).
pub const MAX_TIMEOUT_SECS: u64 = 24 * 60 * 60;
/// Most template elements per action.
pub const MAX_ARGS: usize = 64;
/// Most `[[actions]]` entries in one file.
pub const MAX_ACTIONS: usize = 512;
/// Longest action id.
pub const MAX_ID: usize = 64;
/// Longest label.
pub const MAX_LABEL: usize = 80;
/// Most characters of an action's `note`.
const MAX_NOTE: usize = 120;

/// How much an action does to its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ActionClass {
    /// Reads what the service volunteers (banners, certificates).
    Passive,
    /// Probes and enumerates, without writing or guessing credentials.
    Active,
    /// Brute force, password spraying, anything that writes or can lock
    /// accounts. Never built in; always asks before every run.
    Intrusive,
}

impl ActionClass {
    /// Name as written in TOML.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passive => "passive",
            Self::Active => "active",
            Self::Intrusive => "intrusive",
        }
    }

    /// Inverse of [`Self::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "passive" => Self::Passive,
            "active" => Self::Active,
            "intrusive" => Self::Intrusive,
            _ => return None,
        })
    }
}

impl fmt::Display for ActionClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which parser reads an action's output (S4/S5 implement them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputParser {
    /// ffuf `-of json`.
    FfufJson,
    /// sslscan `--xml`.
    SslscanXml,
    /// nmap `-oX`.
    NmapXml,
    /// NetExec's human-readable output (best effort).
    NxcText,
    /// One entry per line.
    Lines,
    /// Kept raw only.
    None,
}

impl OutputParser {
    /// Id as written in TOML.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FfufJson => "ffuf-json",
            Self::SslscanXml => "sslscan-xml",
            Self::NmapXml => "nmap-xml",
            Self::NxcText => "nxc-text",
            Self::Lines => "lines",
            Self::None => "none",
        }
    }

    /// Inverse of [`Self::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ffuf-json" => Self::FfufJson,
            "sslscan-xml" => Self::SslscanXml,
            "nmap-xml" => Self::NmapXml,
            "nxc-text" => Self::NxcText,
            "lines" => Self::Lines,
            "none" => Self::None,
            _ => return None,
        })
    }

    /// File extension of `{output_file}` for this parser.
    pub fn extension(self) -> &'static str {
        match self {
            Self::FfufJson => "json",
            Self::SslscanXml | Self::NmapXml => "xml",
            Self::NxcText | Self::Lines | Self::None => "txt",
        }
    }
}

/// An inclusive port range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PortRange {
    /// First port.
    pub start: u16,
    /// Last port (≥ `start`).
    pub end: u16,
}

impl PortRange {
    /// Whether `port` is in the range.
    pub fn contains(self, port: u16) -> bool {
        (self.start..=self.end).contains(&port)
    }
}

/// Whether a service must be TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TlsMatch {
    /// Either.
    #[default]
    Any,
    /// Only TLS services (`tunnel=ssl`, `https`, `ssl/…`).
    Yes,
    /// Only plain services.
    No,
}

/// Which services an action applies to.
///
/// A service matches when its state is `open` (or `open|filtered`), its
/// protocol and TLS fit, and its name is listed **or** its port is (or
/// `any` is set). Names are compared case-insensitively; a service with
/// `tunnel=ssl` also answers to `ssl/<name>`; a trailing `*` matches any
/// suffix (`http*` covers `http-proxy`, `https`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ServiceMatch {
    /// Every service (subject to proto and TLS).
    pub any: bool,
    /// Service name patterns (lower case).
    pub services: Vec<String>,
    /// Ports and ranges.
    pub ports: Vec<PortRange>,
    /// Transport; `None` is any.
    pub proto: Option<Proto>,
    /// TLS requirement.
    pub tls: TlsMatch,
}

/// Service names that mean TLS even without nmap's `tunnel="ssl"`.
const TLS_NAMES: [&str; 8] = [
    "https", "ssl", "tls", "imaps", "pop3s", "smtps", "ldaps", "ftps",
];

/// Whether `service` speaks TLS from the first byte.
pub fn service_is_tls(service: &Service) -> bool {
    if service.tunnel == Some(Tunnel::Ssl) {
        return true;
    }
    service.name.as_deref().is_some_and(|n| {
        let n = n.to_ascii_lowercase();
        n.starts_with("ssl/") || TLS_NAMES.contains(&n.as_str())
    })
}

/// The names a service answers to: its own, plus `ssl/<name>` with
/// `tunnel=ssl`, plus `<name>` for an `ssl/<name>` (grepable output).
fn service_names(service: &Service) -> Vec<String> {
    let Some(name) = service.name.as_deref() else {
        return Vec::new();
    };
    let name = name.to_ascii_lowercase();
    let mut out = vec![name.clone()];
    if service.tunnel == Some(Tunnel::Ssl) && !name.starts_with("ssl/") {
        out.push(format!("ssl/{name}"));
    }
    if let Some(bare) = name.strip_prefix("ssl/") {
        out.push(bare.to_owned());
    }
    out
}

fn name_matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == pattern,
    }
}

impl ServiceMatch {
    /// Whether `service` matches (see the type docs).
    pub fn matches(&self, service: &Service) -> bool {
        let state = service.state.to_ascii_lowercase();
        if state != "open" && !state.starts_with("open|") {
            return false;
        }
        if self.proto.is_some_and(|p| p != service.proto) {
            return false;
        }
        let tls = service_is_tls(service);
        match self.tls {
            TlsMatch::Yes if !tls => return false,
            TlsMatch::No if tls => return false,
            _ => {}
        }
        if self.any {
            return true;
        }
        let names = service_names(service);
        let by_name = self
            .services
            .iter()
            .any(|p| names.iter().any(|n| name_matches(p, n)));
        by_name || self.ports.iter().any(|r| r.contains(service.port))
    }
}

/// Where an action was defined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionOrigin {
    /// `actions.default.toml`, compiled in.
    Builtin,
    /// The user's `config.toml`.
    User,
}

/// One service action: a tool, the services it applies to and its argv
/// template.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ActionDef {
    /// Stable id (`http.ffuf.common`): `[a-z0-9._-]`, at most 64 bytes.
    pub id: String,
    /// Menu label.
    pub label: String,
    /// Tool id: a built-in tool, a `[tools.<id>]` entry, or a binary name.
    pub tool: String,
    /// What it does to the target.
    pub class: ActionClass,
    /// Which services it applies to.
    pub matcher: ServiceMatch,
    /// Argument template (one element, one argv entry).
    pub args: Template,
    /// Output parser.
    pub output: OutputParser,
    /// Named wordlist (`[wordlists]`) behind `{wordlist}`.
    pub wordlist: Option<String>,
    /// Run time limit.
    pub timeout: Duration,
    /// Environment variable the credential's secret is passed in (S6).
    pub secret_env: Option<String>,
    /// Whether `{creds.password}` may put the secret in argv (S6): only
    /// for tools with no other way; every run warns.
    pub secret_in_argv: bool,
    /// The credential kinds it takes (S7: nxc's `-p` for passwords, `-H`
    /// for NTLM hashes); empty: any kind.
    pub cred_kinds: Vec<CredKind>,
    /// Where it was defined.
    pub origin: ActionOrigin,
    /// A short line the run confirm shows under the command (what the
    /// flags do; L3/L5 review should-fix 4). Display only: not part of
    /// the fingerprint.
    pub note: Option<String>,
    /// Typed options of the "Edit command" dialog (playtest G2,
    /// `[[actions.options]]`). Display only: not part of the fingerprint
    /// (they never change the action's own command).
    pub options: super::options::OptionSet,
    /// Hash of everything that decides the command, so "don't ask again"
    /// lapses when the definition changes.
    pub fingerprint: String,
}

impl ActionDef {
    /// Whether a run needs a stored credential (S6): a `{creds.*}`
    /// placeholder or a `secret_env`.
    pub fn needs_credential(&self) -> bool {
        self.secret_env.is_some()
            || self
                .args
                .placeholders()
                .iter()
                .any(|p| matches!(p, Placeholder::Creds(_)))
    }

    /// Whether a credential of `kind` can be used (see
    /// [`Self::cred_kinds`]).
    pub fn accepts_kind(&self, kind: CredKind) -> bool {
        self.cred_kinds.is_empty() || self.cred_kinds.contains(&kind)
    }

    /// This action with its argument template replaced by `args` (one
    /// element per entry, as a user edited them before a run, L5), checked
    /// with the rules `[[actions]]` `args` follow: 1-[`MAX_ARGS`] elements,
    /// each a valid template element (known placeholders, no control
    /// characters), `{creds.password}` only with `secret_in_argv`, at most
    /// one secret per element, the target named (`{host}`, `{ip}` or
    /// `{origin}`), `{wordlist}` exactly when the action has a wordlist,
    /// and `{output_file}` kept when the definition reads its output from
    /// it. The fingerprint is computed anew, so "don't ask again" given
    /// for the definition does not cover an edited command.
    pub fn with_args(&self, args: &[String]) -> Result<ActionDef, ArgsError> {
        self.with_args_as(args, None)
    }

    /// [`Self::with_args`], applying the edit rules of the binary `program`
    /// runs as well as those of the tool id (a `[tools.x]` pointing at
    /// ffuf gets ffuf's rules).
    pub fn with_args_as(
        &self,
        args: &[String],
        program: Option<&std::path::Path>,
    ) -> Result<ActionDef, ArgsError> {
        self.with_args_ruled(args, &super::edit_rules::rule_names(&self.tool, program))
    }

    /// [`Self::with_args`] under the edit rules of the tools `rules` names
    /// (as [`super::edit_rules::rule_names`] found them; no file system
    /// access, so the UI thread may call it).
    pub fn with_args_ruled(
        &self,
        args: &[String],
        rules: &[String],
    ) -> Result<ActionDef, ArgsError> {
        let err = |index: Option<usize>, message: &str| ArgsError {
            index,
            message: message.to_owned(),
        };
        if args.is_empty() || args.len() > MAX_ARGS {
            return Err(err(None, &format!("a command has 1-{MAX_ARGS} arguments")));
        }
        let mut elements = Vec::with_capacity(args.len());
        for (i, a) in args.iter().enumerate() {
            let e = Element::parse(a).map_err(|e| err(Some(i), &e.message))?;
            let secrets = e
                .placeholders()
                .filter(|p| {
                    matches!(
                        p,
                        Placeholder::Creds(CredField::Password)
                            | Placeholder::Creds(CredField::File)
                    )
                })
                .count();
            if e.placeholders()
                .any(|p| p == Placeholder::Creds(CredField::Password))
                && !self.secret_in_argv
            {
                return Err(err(
                    Some(i),
                    "{creds.password} needs secret_in_argv = true in the action",
                ));
            }
            if secrets > 1 {
                return Err(err(
                    Some(i),
                    "one argument may hold at most one {creds.password} or {creds.file}",
                ));
            }
            elements.push(e);
        }
        let template = Template::new(elements);
        if !names_target(&template) {
            return Err(err(None, "name the target: use {host}, {ip} or {origin}"));
        }
        match (
            self.wordlist.is_some(),
            template.uses(Placeholder::Wordlist),
        ) {
            (true, false) => {
                return Err(err(
                    None,
                    "keep {wordlist}: this action runs with a [wordlists] list",
                ))
            }
            (false, true) => {
                return Err(err(None, "this action has no wordlist for {wordlist}"));
            }
            _ => {}
        }
        if self.args.uses(Placeholder::OutputFile) && !template.uses(Placeholder::OutputFile) {
            return Err(err(
                None,
                "keep {output_file}: hexe reads the results from it",
            ));
        }
        if self.secret_in_argv && !template.uses(Placeholder::Creds(CredField::Password)) {
            return Err(err(
                None,
                "keep {creds.password}: this action passes its secret on the command line",
            ));
        }
        // QA (L5 review): an edit may not add what runs commands, reads or
        // writes local files, or turns the action intrusive (an edit also
        // travels in a shared project.toml).
        for tool in rules {
            let tool = tool.as_str();
            if let Some((index, message)) =
                super::edit_rules::refused(tool, args, &self.args_text())
            {
                return Err(ArgsError { index, message });
            }
            if let Some((index, message)) = super::edit_rules::unreadable_host(
                tool,
                template.elements(),
                args,
                &self.args_text(),
            ) {
                return Err(ArgsError { index, message });
            }
            if tool == "ffuf" {
                if let Some((index, message)) = super::edit_rules::ffuf_template_keyword_in_host(
                    template.elements(),
                    args,
                    &self.args_text(),
                ) {
                    return Err(ArgsError { index, message });
                }
            }
        }
        let mut def = self.clone();
        def.args = template;
        def.compute_fingerprint();
        Ok(def)
    }

    /// The argument template as written, one string per element.
    pub fn args_text(&self) -> Vec<String> {
        self.args
            .elements()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    fn compute_fingerprint(&mut self) {
        let mut h = Sha256::new();
        for part in [
            self.tool.as_str(),
            self.class.as_str(),
            self.output.as_str(),
            self.wordlist.as_deref().unwrap_or(""),
            self.secret_env.as_deref().unwrap_or(""),
            if self.secret_in_argv { "argv" } else { "" },
        ] {
            h.update(part.as_bytes());
            h.update([0]);
        }
        for e in self.args.elements() {
            h.update(e.to_string().as_bytes());
            h.update([0x1f]);
        }
        // S7: which kinds it takes decides which flag carries the secret.
        if !self.cred_kinds.is_empty() {
            h.update([0x1e]);
            for k in &self.cred_kinds {
                h.update(k.as_str().as_bytes());
                h.update([0]);
            }
        }
        let digest = h.finalize();
        self.fingerprint = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
    }
}

/// Whether `args` name the target (`{host}`, `{ip}` or `{origin}`).
fn names_target(args: &Template) -> bool {
    [Placeholder::Host, Placeholder::Ip, Placeholder::Origin]
        .into_iter()
        .any(|p| args.uses(p))
}

/// Why an edited argument list was refused ([`ActionDef::with_args`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}{message}", index.map(|i| format!("argument {}: ", i + 1)).unwrap_or_default())]
pub struct ArgsError {
    /// The argument at fault (from 0), if one is.
    pub index: Option<usize>,
    /// What is wrong.
    pub message: String,
}

/// An invalid `[[actions]]` entry: where and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{line}:{column}: {message}")]
pub struct ActionConfigError {
    /// Line, from 1.
    pub line: usize,
    /// Column in characters, from 1.
    pub column: usize,
    /// What is wrong.
    pub message: String,
}

impl ActionConfigError {
    pub(super) fn at(text: &str, offset: usize, message: impl Into<String>) -> Self {
        let (line, column) = line_col(text, offset);
        Self {
            line,
            column,
            message: message.into(),
        }
    }
}

/// 1-based line and column (in characters) of byte `offset` in `text`.
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset = offset.saturating_sub(1);
    }
    let before = text.get(..offset).unwrap_or_default();
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before.get(start..).unwrap_or_default().chars().count() + 1;
    (line, column)
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    actions: Option<Spanned<Vec<Spanned<RawAction>>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAction {
    id: Spanned<String>,
    label: Spanned<String>,
    tool: Spanned<String>,
    class: Spanned<String>,
    #[serde(rename = "match")]
    matcher: Spanned<RawMatch>,
    args: Spanned<Vec<Spanned<String>>>,
    #[serde(default)]
    output: Option<Spanned<String>>,
    #[serde(default)]
    wordlist: Option<Spanned<String>>,
    #[serde(default)]
    timeout_secs: Option<Spanned<i64>>,
    #[serde(default)]
    secret_env: Option<Spanned<String>>,
    #[serde(default)]
    secret_in_argv: Option<Spanned<bool>>,
    #[serde(default)]
    cred_kinds: Option<Spanned<Vec<Spanned<String>>>>,
    #[serde(default)]
    note: Option<Spanned<String>>,
    #[serde(default)]
    options: Option<Spanned<Vec<super::options::RawOption>>>,
    #[serde(default)]
    options_before: Option<Spanned<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMatch {
    #[serde(default)]
    any: bool,
    #[serde(default)]
    service: Vec<Spanned<String>>,
    #[serde(default)]
    port: Vec<Spanned<RawPort>>,
    #[serde(default)]
    proto: Option<Spanned<String>>,
    #[serde(default)]
    tls: Option<Spanned<String>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawPort {
    Number(i64),
    Text(String),
}

pub(super) fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
        && !s.starts_with(['.', '-'])
}

/// Tool ids name a binary or a `[tools.<id>]` entry, never a path.
fn valid_tool(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && !s.starts_with(['.', '-'])
}

fn valid_service_pattern(s: &str) -> bool {
    let body = s.strip_suffix('*').unwrap_or(s);
    !s.is_empty()
        && s.len() <= MAX_ID
        && body.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.' | b'/')
        })
}

fn port_number(n: i64) -> Option<u16> {
    u16::try_from(n).ok().filter(|p| *p != 0)
}

fn parse_port(raw: &RawPort) -> Result<PortRange, String> {
    let bad = || "a port is 1-65535, or a range \"a-b\" with a ≤ b".to_owned();
    match raw {
        RawPort::Number(n) => {
            let p = port_number(*n).ok_or_else(bad)?;
            Ok(PortRange { start: p, end: p })
        }
        RawPort::Text(t) => {
            let num = |s: &str| crate::assets::validate::port_str(s.trim()).map_err(|_| bad());
            let (start, end) = match t.split_once('-') {
                Some((a, b)) => (num(a)?, num(b)?),
                None => {
                    let p = num(t)?;
                    (p, p)
                }
            };
            if start > end {
                return Err(bad());
            }
            Ok(PortRange { start, end })
        }
    }
}

/// Parses the `[[actions]]` entries of a whole TOML document (other keys
/// are ignored). Errors carry the line and column of the offending value.
pub fn parse_actions(
    text: &str,
    origin: ActionOrigin,
) -> Result<Vec<ActionDef>, ActionConfigError> {
    Ok(parse_actions_at(text, origin)?
        .into_iter()
        .map(|(d, _)| d)
        .collect())
}

/// [`parse_actions`], with the byte offset of each entry's `id` value.
pub(super) fn parse_actions_at(
    text: &str,
    origin: ActionOrigin,
) -> Result<Vec<(ActionDef, usize)>, ActionConfigError> {
    let file: RawFile = toml::from_str(text).map_err(|e| {
        let offset = e.span().map_or(0, |s| s.start);
        let message = e
            .message()
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("invalid TOML")
            .to_owned();
        ActionConfigError::at(text, offset, message)
    })?;
    let Some(list) = file.actions else {
        return Ok(Vec::new());
    };
    if list.get_ref().len() > MAX_ACTIONS {
        return Err(ActionConfigError::at(
            text,
            list.span().start,
            format!("more than {MAX_ACTIONS} [[actions]] entries"),
        ));
    }
    let mut out: Vec<(ActionDef, usize)> = Vec::new();
    for raw in list.into_inner() {
        let start = raw.get_ref().id.span().start;
        let def = convert(text, raw.into_inner(), origin)?;
        if out.iter().any(|(d, _)| d.id == def.id) {
            return Err(ActionConfigError::at(
                text,
                start,
                format!("duplicate action id `{}`", def.id),
            ));
        }
        out.push((def, start));
    }
    Ok(out)
}

fn convert(
    text: &str,
    raw: RawAction,
    origin: ActionOrigin,
) -> Result<ActionDef, ActionConfigError> {
    let at =
        |span: std::ops::Range<usize>, msg: String| ActionConfigError::at(text, span.start, msg);

    let id = raw.id.get_ref();
    if !valid_id(id) {
        return Err(at(
            raw.id.span(),
            format!("action id must be 1-{MAX_ID} of a-z 0-9 . _ - (not starting with . or -)"),
        ));
    }
    let label = raw.label.get_ref();
    if label.trim().is_empty()
        || label.chars().count() > MAX_LABEL
        || label.chars().any(char::is_control)
    {
        return Err(at(
            raw.label.span(),
            format!("label must be 1-{MAX_LABEL} characters without control characters"),
        ));
    }
    let note = match &raw.note {
        Some(n) => {
            let text = n.get_ref();
            if text.chars().count() > MAX_NOTE || text.chars().any(char::is_control) {
                return Err(at(
                    n.span(),
                    format!(
                        "note must be at most {MAX_NOTE} characters without control characters"
                    ),
                ));
            }
            (!text.trim().is_empty()).then(|| text.clone())
        }
        None => None,
    };
    let tool = raw.tool.get_ref();
    if !valid_tool(tool) {
        return Err(at(
            raw.tool.span(),
            "tool must be a tool id or binary name (A-Z a-z 0-9 _ - .), not a path; set a path in [tools.<id>] binary".into(),
        ));
    }
    let class = ActionClass::parse(raw.class.get_ref()).ok_or_else(|| {
        at(
            raw.class.span(),
            "class must be \"passive\", \"active\" or \"intrusive\"".into(),
        )
    })?;

    let m = raw.matcher.get_ref();
    let mut matcher = ServiceMatch {
        any: m.any,
        ..ServiceMatch::default()
    };
    for s in &m.service {
        let p = s.get_ref().to_ascii_lowercase();
        if !valid_service_pattern(&p) {
            return Err(at(
                s.span(),
                "service pattern must be a service name (a-z 0-9 - _ . /), optionally ending in *"
                    .into(),
            ));
        }
        matcher.services.push(p);
    }
    for p in &m.port {
        matcher
            .ports
            .push(parse_port(p.get_ref()).map_err(|e| at(p.span(), e))?);
    }
    matcher.proto = match &m.proto {
        None => Some(Proto::Tcp),
        Some(p) if p.get_ref() == "any" => None,
        Some(p) => Some(Proto::parse(p.get_ref()).ok_or_else(|| {
            at(
                p.span(),
                "proto must be \"tcp\", \"udp\", \"sctp\" or \"any\"".into(),
            )
        })?),
    };
    matcher.tls = match m.tls.as_ref().map(|t| (t.get_ref().as_str(), t.span())) {
        None | Some(("any", _)) => TlsMatch::Any,
        Some(("yes", _)) => TlsMatch::Yes,
        Some(("no", _)) => TlsMatch::No,
        Some((_, span)) => return Err(at(span, "tls must be \"yes\", \"no\" or \"any\"".into())),
    };
    if !matcher.any && matcher.services.is_empty() && matcher.ports.is_empty() {
        return Err(at(
            raw.matcher.span(),
            "match names no service or port; set any = true to offer it on every service".into(),
        ));
    }

    let secret_in_argv = raw.secret_in_argv.as_ref().is_some_and(|b| *b.get_ref());
    let secret_env = match &raw.secret_env {
        None => None,
        Some(v) => {
            check_secret_env(v.get_ref()).map_err(|why| at(v.span(), why))?;
            Some(v.get_ref().clone())
        }
    };
    let args_span = raw.args.span();
    let raw_args = raw.args.into_inner();
    if raw_args.is_empty() || raw_args.len() > MAX_ARGS {
        return Err(at(
            args_span,
            format!("args must have 1-{MAX_ARGS} elements"),
        ));
    }
    let mut elements = Vec::with_capacity(raw_args.len());
    for a in &raw_args {
        let e = Element::parse(a.get_ref()).map_err(|e| {
            at(
                a.span(),
                format!("args element {:?}: {}", a.get_ref(), e.message),
            )
        })?;
        if e.placeholders()
            .any(|p| p == Placeholder::Creds(CredField::Password))
            && !secret_in_argv
        {
            return Err(at(
                a.span(),
                "{creds.password} puts the secret in argv, where other local users can read it; \
                 use {creds.file} or secret_env, or set secret_in_argv = true if the tool has no other way"
                    .into(),
            ));
        }
        if e.placeholders()
            .filter(|p| {
                matches!(
                    p,
                    Placeholder::Creds(CredField::Password) | Placeholder::Creds(CredField::File)
                )
            })
            .count()
            > 1
        {
            return Err(at(
                a.span(),
                "one argument may hold at most one {creds.password} or {creds.file}".into(),
            ));
        }
        elements.push(e);
    }
    let args = Template::new(elements);
    if !names_target(&args) {
        return Err(at(
            args_span,
            "args must name the target: use {host}, {ip} or {origin}".into(),
        ));
    }

    let output = match &raw.output {
        None => OutputParser::None,
        Some(o) => OutputParser::parse(o.get_ref()).ok_or_else(|| {
            at(
                o.span(),
                "output must be one of ffuf-json, sslscan-xml, nmap-xml, nxc-text, lines, none"
                    .into(),
            )
        })?,
    };

    let wordlist = match &raw.wordlist {
        None => None,
        Some(w) => {
            if !valid_id(w.get_ref()) {
                return Err(at(
                    w.span(),
                    "wordlist must name a [wordlists] entry (a-z 0-9 . _ -)".into(),
                ));
            }
            Some(w.get_ref().clone())
        }
    };
    match (&wordlist, args.uses(Placeholder::Wordlist)) {
        (None, true) => {
            return Err(at(
                args_span,
                "args use {wordlist} but the action names no wordlist".into(),
            ))
        }
        (Some(_), false) => {
            let span = raw.wordlist.as_ref().map_or(args_span, Spanned::span);
            return Err(at(
                span,
                "wordlist is set but args never use {wordlist}".into(),
            ));
        }
        _ => {}
    }

    let timeout = match &raw.timeout_secs {
        None => DEFAULT_TIMEOUT,
        Some(t) => {
            let secs = u64::try_from(*t.get_ref())
                .ok()
                .filter(|s| (1..=MAX_TIMEOUT_SECS).contains(s))
                .ok_or_else(|| {
                    at(
                        t.span(),
                        format!("timeout_secs must be 1-{MAX_TIMEOUT_SECS}"),
                    )
                })?;
            Duration::from_secs(secs)
        }
    };

    if let Some(flag) = &raw.secret_in_argv {
        if *flag.get_ref() && !args.uses(Placeholder::Creds(CredField::Password)) {
            return Err(at(
                flag.span(),
                "secret_in_argv is set but args never use {creds.password}".into(),
            ));
        }
    }
    let mut cred_kinds: Vec<CredKind> = Vec::new();
    if let Some(list) = &raw.cred_kinds {
        if list.get_ref().is_empty() {
            return Err(at(
                list.span(),
                "cred_kinds is empty; leave it out to take any kind".into(),
            ));
        }
        for k in list.get_ref() {
            let kind = CredKind::ALL
                .into_iter()
                .find(|c| c.as_str() == k.get_ref())
                .ok_or_else(|| {
                    at(
                        k.span(),
                        "cred_kinds entries are \"password\", \"ntlm-hash\", \"token\" or \"key-file\""
                            .into(),
                    )
                })?;
            if !cred_kinds.contains(&kind) {
                cred_kinds.push(kind);
            }
        }
    }
    let mut def = ActionDef {
        id: id.clone(),
        label: label.clone(),
        tool: tool.clone(),
        class,
        matcher,
        args,
        output,
        wordlist,
        timeout,
        secret_env,
        secret_in_argv,
        cred_kinds,
        origin,
        note,
        options: super::options::OptionSet::default(),
        fingerprint: String::new(),
    };
    if !def.cred_kinds.is_empty() && !def.needs_credential() {
        let span = raw.cred_kinds.as_ref().map_or(args_span, Spanned::span);
        return Err(at(
            span,
            "cred_kinds is set but the action uses no credential ({creds.*} or secret_env)".into(),
        ));
    }
    match (raw.options, &raw.options_before) {
        (Some(raw_options), before) => {
            let span = raw_options.span();
            let args_text = def.args_text();
            def.options = super::options::convert_options(
                raw_options.into_inner(),
                span,
                &def.tool,
                &args_text,
                def.wordlist.as_deref(),
                before.as_ref().map(|b| (b.get_ref().as_str(), b.span())),
            )
            .map_err(|(span, why)| at(span, why))?;
        }
        (None, Some(before)) => {
            return Err(at(
                before.span(),
                "options_before needs [[actions.options]]".into(),
            ));
        }
        (None, None) => {}
    }
    def.compute_fingerprint();
    Ok(def)
}

/// Environment names a secret may never be passed in: they change what
/// runs or how (loader, interpreter, shell start-up) or are hexe's own.
const ENV_DENIED: [&str; 34] = [
    "PATH",
    "HOME",
    "IFS",
    "ENV",
    "BASH_ENV",
    "SHELL",
    "SHELLOPTS",
    "BASHOPTS",
    "CDPATH",
    "PS4",
    "PROMPT_COMMAND",
    "ZDOTDIR",
    "TMPDIR",
    "TMP",
    "TEMP",
    "PWD",
    "OLDPWD",
    "USER",
    "LOGNAME",
    "LANG",
    "LANGUAGE",
    "TERM",
    "TZ",
    "DISPLAY",
    "LOCPATH",
    "NLSPATH",
    "HOSTALIASES",
    "RESOLV_HOST_CONF",
    "OPENSSL_CONF",
    "OPENSSL_MODULES",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "NODE_PATH",
];

/// Name prefixes a secret may never be passed in: the dynamic loader,
/// interpreters (Python, Perl, Ruby, Node, Java, …), the C library,
/// locale and XDG directories, exported shell functions, hexe's own.
const ENV_DENIED_PREFIXES: [&str; 19] = [
    "LD_",
    "DYLD_",
    "GCONV",
    "GLIBC_",
    "MALLOC_",
    "LC_",
    "XDG_",
    "BASH_FUNC_",
    "PYTHON",
    "PERL",
    "RUBY",
    "GEM_",
    "BUNDLE_",
    "NODE_",
    "NPM_CONFIG_",
    "JAVA_",
    "_JAVA_",
    "JDK_",
    "HEXE_",
];

/// Checks a `secret_env` name: `[A-Z_][A-Z0-9_]*`, at most 64 bytes, not
/// a loader/interpreter/proxy variable or hexe's own.
fn check_secret_env(name: &str) -> Result<(), String> {
    let mut b = name.bytes();
    let ok = name.len() <= 64
        && b.next()
            .is_some_and(|c| c.is_ascii_uppercase() || c == b'_')
        && b.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_');
    if !ok {
        return Err("secret_env must be an upper-case variable name (A-Z 0-9 _)".into());
    }
    let upper = name.to_ascii_uppercase();
    if ENV_DENIED.contains(&upper.as_str())
        || ENV_DENIED_PREFIXES.iter().any(|p| upper.starts_with(p))
        || crate::tools::PROXY_ENV_VARS
            .iter()
            .any(|p| p.eq_ignore_ascii_case(name))
    {
        return Err(format!(
            "secret_env {name} would change how the tool runs; pick another name"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn secret_env_names() {
        for ok in ["SMBPASS", "_X", "NXC_PASSWORD2"] {
            assert!(check_secret_env(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "smbpass",
            "1X",
            "A-B",
            "PATH",
            "LD_PRELOAD",
            "DYLD_X",
            "HTTP_PROXY",
            "HEXE_X",
            "BASH_ENV",
            // QA S6: every interpreter/loader/libc/locale family.
            "PYTHONWARNINGS",
            "PYTHONINSPECT",
            "PERL5DB",
            "RUBYLIB",
            "NODE_OPTIONS",
            "NODE_EXTRA_CA_CERTS",
            "JAVA_TOOL_OPTIONS",
            "_JAVA_OPTIONS",
            "JDK_JAVA_OPTIONS",
            "GCONV_PATH",
            "GLIBC_TUNABLES",
            "MALLOC_CONF",
            "LC_ALL",
            "XDG_CONFIG_HOME",
            "BASH_FUNC_X",
            "OPENSSL_CONF",
            "SSL_CERT_FILE",
            "HOSTALIASES",
            "USER",
            "PWD",
            "TERM",
            "LANG",
            "TMP",
        ] {
            assert!(check_secret_env(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn line_col_counts_chars() {
        assert_eq!(line_col("ab\ncü d", 6), (2, 3));
        assert_eq!(line_col("x", 99), (1, 2));
        assert_eq!(line_col("ü", 1), (1, 1));
    }

    #[test]
    fn port_specs() {
        assert_eq!(
            parse_port(&RawPort::Number(80)).unwrap(),
            PortRange { start: 80, end: 80 }
        );
        assert_eq!(
            parse_port(&RawPort::Text("8000-8100".into())).unwrap(),
            PortRange {
                start: 8000,
                end: 8100
            }
        );
        for bad in [
            RawPort::Number(0),
            RawPort::Number(65_536),
            RawPort::Number(-1),
        ] {
            assert!(parse_port(&bad).is_err());
        }
        for bad in ["", "9-1", "0-5", "a-b", "080", "1-2-3", "+1"] {
            assert!(parse_port(&RawPort::Text(bad.into())).is_err(), "{bad:?}");
        }
    }
}
