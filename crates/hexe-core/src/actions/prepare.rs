//! From an [`ActionDef`] plus a host and service to a vetted command:
//! [`prepare`] → [`PreparedAction`] → [`PreparedAction::approve`] →
//! [`ApprovedAction`], the only thing that hands out a command to spawn.
//!
//! # Order of checks
//!
//! 1. The service belongs to the host and the action matches it.
//! 2. The tool is installed ([`Availability::Present`]); its resolved path
//!    is the program, so `PATH` cannot change between check and run.
//! 3. **Every value is validated before any substitution**, from the
//!    validators' returned (canonical) value only: IPs with
//!    [`validate::ip`], hostnames with [`validate::hostname`], ports with
//!    [`validate::port`], then once more through [`guard`] (no leading
//!    `-`, whitespace, control characters or shell metacharacters). A
//!    failure blocks the action with a reason; nothing is rendered.
//! 4. Scope: [`check_tool_target`] on the IP connected to and, when
//!    `{host}` is a name, on that name; the most restrictive verdict
//!    wins. An address the argv does not carry, of a host whose name is
//!    in scope, only blocks when excluded (QA-2352: the tool resolves the
//!    name itself). `Denied` blocks; `NeedsConfirmation` requires a
//!    [`ScopeOverride`] in [`Approval`].
//! 5. The argv is rendered element by element (one template element, one
//!    argv entry) and checked with [`CommandSpec::validate`].
//! 6. Arguments that send the run somewhere else
//!    ([`crate::tools::retargeting_args`]: ffuf `-x`, `-H Host:`, nmap
//!    `-iL`, …) make the run never plainly in scope: hexe cannot check
//!    where they go, so it needs the same explicit per-run
//!    [`ScopeOverride`] as an out-of-scope target, and "don't ask again"
//!    never applies ([`PreparedAction::retargets`], QA-153).
//!
//! # `{host}`
//!
//! The host's best-ranked name (user-given, then scan, certificate, PTR,
//! in stored order) or, without any name, its IP. If that name fails
//! validation the action is blocked: hexe never quietly falls back to
//! another name or the IP, which would point the tool somewhere other
//! than what the user sees. Actions that only use `{ip}` are unaffected.
//!
//! An IPv6 address that shares its element with other text
//! (`{host}:{port}`, `{scheme}://{ip}/`) is bracketed (`[2001:db8::1]`);
//! alone in its element it is not.

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::def::{service_is_tls, ActionClass, ActionDef, ArgsError, OutputParser};
use super::session::{SessionSource, SessionUse};
use super::template::{CredField, Element, Placeholder};
use super::trust::TrustedActions;
use crate::assets::validate::{self, ValueError};
use crate::assets::{Host, HostId, HostnameSource, Service, ServiceId};
use crate::creds::{CredKind, CredentialId, CredentialRef, FILE_MARKER, SECRET_MARKER};
use crate::scope::check_tool_target;
use crate::tools::{CommandSpec, Decision, OutputSource, TargetPolicy, ToolTarget};

/// Longest untrusted value quoted in a block reason.
const PREVIEW: usize = 48;
/// Most resolved addresses checked for a host without one.
pub const MAX_RESOLVED: usize = 16;

/// Most restrictive verdict over `targets` (none: ask).
fn combined(targets: &[(String, Decision)]) -> Decision {
    targets
        .iter()
        .map(|(_, d)| *d)
        .reduce(Decision::combine)
        .unwrap_or(Decision::NeedsConfirmation)
}

/// The scope verdict on one target text (unparseable: denied).
/// Whether a template with `placeholders` puts the host's address in the
/// argv: `{ip}`, or `{host}`/`{origin}` on a host without a name (they
/// render the address then).
fn ip_in_argv(placeholders: &[Placeholder], has_name: bool) -> bool {
    placeholders.iter().any(|p| {
        *p == Placeholder::Ip || (!has_name && matches!(p, Placeholder::Host | Placeholder::Origin))
    })
}

fn verdict(policy: &dyn TargetPolicy, target: &str) -> Decision {
    match ToolTarget::parse(target) {
        Ok(tt) => check_tool_target(policy, &tt),
        Err(_) => Decision::Denied,
    }
}

/// Whether an action's tool is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    /// Found at `path`; `version` is its version line, if it printed one.
    Present {
        /// Resolved executable.
        path: PathBuf,
        /// Version line.
        version: Option<String>,
    },
    /// Not installed; `hint` says how to get it.
    Missing {
        /// Install hint for this OS.
        hint: String,
    },
    /// Not checked yet.
    Unknown,
}

impl From<crate::tools::Presence> for Availability {
    fn from(p: crate::tools::Presence) -> Self {
        match p {
            crate::tools::Presence::Present { path, version } => Self::Present { path, version },
            crate::tools::Presence::Missing { hint } => Self::Missing { hint },
        }
    }
}

/// Why an action cannot run. Its `Display` is the menu's disabled reason.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockReason {
    /// No action with that id.
    UnknownAction(String),
    /// The service is not one of the host's.
    ServiceNotOnHost,
    /// The action does not apply to this service.
    NotApplicable,
    /// The tool is not installed.
    ToolMissing {
        /// Tool id.
        tool: String,
        /// Install hint.
        hint: String,
    },
    /// The tool was not looked for yet.
    ToolUnchecked {
        /// Tool id.
        tool: String,
    },
    /// The host has no address to connect to.
    NoAddress,
    /// A value from the scan is not safe as an argument.
    UnsafeValue {
        /// The placeholder it was for.
        placeholder: Placeholder,
        /// The value, cut and escaped ([`validate::preview`]).
        value: String,
        /// Why.
        why: ValueError,
    },
    /// The action's wordlist is not configured.
    WordlistMissing {
        /// Its name.
        name: String,
    },
    /// The configured wordlist path is unusable.
    WordlistInvalid {
        /// Its name.
        name: String,
        /// Why.
        why: &'static str,
    },
    /// The action needs a stored credential and the keychain cannot be
    /// used (S6); the reason says why.
    CredentialsUnavailable(String),
    /// The action needs a stored credential and the project has none.
    NoCredentials,
    /// The action takes only some kinds of credential and the project has
    /// none of them (S7).
    NoCredentialsOfKind(Vec<CredKind>),
    /// The action needs a credential and none was picked for the run.
    CredentialRequired,
    /// The picked credential is not in the project (any more).
    CredentialNotFound,
    /// The picked credential lacks what the action uses.
    CredentialUnusable {
        /// Its label.
        label: String,
        /// What is missing.
        why: &'static str,
    },
    /// Scope excludes a target.
    ScopeDenied {
        /// The excluded target.
        target: String,
    },
    /// The command cannot be run as rendered.
    InvalidCommand(String),
    /// `Use session from history` was asked for and history has no
    /// session template for the service's origin (any more), L11.
    NoSessionTemplate,
    /// `Use session from history` was asked for and the command has no
    /// single `-u {origin}/…` to replace (L11).
    SessionNotApplicable,
    /// `Record hits: live` was asked for but the run is not an ffuf one
    /// (only ffuf takes `-replay-proxy`), L11b.
    RecorderNotApplicable,
}

impl fmt::Display for BlockReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownAction(id) => write!(f, "no action `{}`", validate::preview(id, PREVIEW)),
            Self::ServiceNotOnHost => f.write_str("the service is not on this host"),
            Self::NotApplicable => f.write_str("does not apply to this service"),
            Self::ToolMissing { tool, hint } => write!(f, "{tool} is not installed · {hint}"),
            Self::ToolUnchecked { tool } => write!(f, "checking for {tool}…"),
            Self::NoAddress => f.write_str("the host has no IP address"),
            Self::UnsafeValue {
                placeholder,
                value,
                why,
            } => write!(f, "unsafe {placeholder} value \"{value}\": {why}"),
            Self::WordlistMissing { name } => write!(
                f,
                "wordlist `{name}` is not configured · add it under [wordlists] in config.toml"
            ),
            Self::WordlistInvalid { name, why } => write!(f, "wordlist `{name}`: {why}"),
            Self::CredentialsUnavailable(why) => {
                write!(
                    f,
                    "needs a stored credential, but the keychain is unavailable: {why}"
                )
            }
            Self::NoCredentials => {
                f.write_str("needs a stored credential · add one in Target › Credentials")
            }
            Self::NoCredentialsOfKind(kinds) => write!(
                f,
                "needs a stored {} credential · add one in Target › Credentials",
                kinds_text(kinds)
            ),
            Self::CredentialRequired => f.write_str("pick a credential for this run"),
            Self::CredentialNotFound => f.write_str("the picked credential no longer exists"),
            Self::CredentialUnusable { label, why } => {
                write!(f, "credential {}: {why}", validate::preview(label, PREVIEW))
            }
            Self::ScopeDenied { target } => write!(f, "{target} is excluded from scope"),
            Self::InvalidCommand(why) => write!(f, "invalid command: {why}"),
            Self::NoSessionTemplate => f.write_str(
                "no in-scope request with a Cookie or Authorization for this origin in history",
            ),
            Self::SessionNotApplicable => {
                f.write_str("a session needs one -u {origin}/… in the command and no -request")
            }
            Self::RecorderNotApplicable => {
                f.write_str("live recording is only available for ffuf runs")
            }
        }
    }
}

/// `password or NTLM hash`: the kinds' titles, lower case.
fn kinds_text(kinds: &[CredKind]) -> String {
    let names: Vec<String> = kinds
        .iter()
        .map(|k| match k {
            CredKind::NtlmHash => "NTLM hash".to_owned(),
            k => k.title().to_ascii_lowercase(),
        })
        .collect();
    match names.split_last() {
        None => "any".to_owned(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
    }
}

/// An action that cannot run, and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("action {action_id} blocked: {reason}")]
pub struct Blocked {
    /// The action.
    pub action_id: String,
    /// Why.
    pub reason: BlockReason,
}

/// What [`prepare`] needs besides the action, host and service.
#[derive(Debug, Clone, Copy)]
pub struct PrepareEnv<'a> {
    /// The scope (empty scope: nothing is in scope, so every target asks).
    pub policy: &'a dyn TargetPolicy,
    /// Availability per tool id.
    pub tools: &'a BTreeMap<String, Availability>,
    /// Named wordlists (`[wordlists]`, `~` already expanded).
    pub wordlists: &'a BTreeMap<String, PathBuf>,
    /// Why some of [`Self::wordlists`] cannot be used, by name (L3: no
    /// file there, a directory; [`super::wordlists::check`], run by the
    /// engine off the UI thread). Absent: usable as far as anyone looked.
    pub wordlist_problems: &'a BTreeMap<String, &'static str>,
    /// Actions the user said not to ask about again in this project.
    pub trusted: &'a TrustedActions,
    /// The project's credentials and the one picked for this run (S6).
    pub creds: CredEnv<'a>,
    /// The session template history has for the service's `{origin}`
    /// (L11; looked up by the engine with
    /// [`super::session::session_origin`]), if any: offered to ffuf
    /// actions, used when [`RunOptions::session`] is set.
    pub session: Option<&'a SessionSource>,
}

/// What the user chose for one run, on top of the definition (L3/L5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RunOptions {
    /// Run with this `[wordlists]` entry instead of the action's own (only
    /// for actions that use `{wordlist}`).
    pub wordlist: Option<String>,
    /// The argument template as the user edited it ("Edit command…", L5):
    /// one entry per argv element, placeholders allowed. Checked with
    /// [`ActionDef::with_args`]; every other check runs on the result.
    pub args: Option<Vec<String>>,
    /// `Use session from history` (L11): run ffuf with the session
    /// template as a `-request` file instead of `-u`. A per-run choice,
    /// never remembered; carries a secret (batch runs refuse it).
    pub session: bool,
    /// `Record hits: live` (L11b): run ffuf with `-replay-proxy` pointing
    /// at a private, per-job recorder instead of replaying hits after the
    /// run. A per-run choice, never remembered.
    pub record_live: bool,
    /// `{path}`: the folder the run starts in (playtest F3, `Run again
    /// from here…`; `None`: `/`). Checked with [`valid_run_path`]; a
    /// per-run choice, never remembered.
    pub path: Option<String>,
}

/// The folder `Run again from here…` starts in for found URL `url`
/// (playtest F3): the URL's path without its query or fragment, as a
/// folder. A last segment with a `.` names a file, so its folder is the
/// one above (`/admin/login.php` → `/admin/`); without one it names a
/// folder, as ffuf's hits mostly do (`/admin` → `/admin/`). `None` when
/// `url` has no `scheme://authority` or its folder is not a valid
/// [`valid_run_path`].
pub fn run_path_of_url(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let path_at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if path_at == 0 {
        return None;
    }
    let after = rest.get(path_at..).unwrap_or_default();
    let path = after.split(['?', '#']).next().unwrap_or_default();
    let folder = if path.is_empty() || path.ends_with('/') {
        if path.is_empty() {
            "/".to_owned()
        } else {
            path.to_owned()
        }
    } else {
        let cut = path.rfind('/').unwrap_or(0);
        let last = path.get(cut + 1..).unwrap_or_default();
        if last.contains('.') {
            path.get(..=cut).unwrap_or("/").to_owned()
        } else {
            format!("{path}/")
        }
    };
    valid_run_path(&folder).ok().map(|()| folder)
}

/// Longest `{path}` value (bytes).
pub const MAX_RUN_PATH: usize = 512;

/// Why `p` is not a `{path}` value (playtest F3): a folder of a URL on
/// the target's origin, `/` or `/a/b/`: it starts and ends with `/`, its
/// segments are not empty, `.` or `..`, and it holds only URL path
/// characters (RFC 3986 `pchar`; `%` only before two hex digits), at
/// most [`MAX_RUN_PATH`] bytes. So `{origin}{path}` never names another
/// host, a query or a fragment.
pub fn valid_run_path(p: &str) -> Result<(), &'static str> {
    if p.len() > MAX_RUN_PATH {
        return Err("a path is at most 512 characters");
    }
    if !p.starts_with('/') || !p.ends_with('/') {
        return Err("a path starts and ends with / (e.g. /admin/)");
    }
    let bytes = p.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        let ok = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'/' | b'-'
                    | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
            )
            || (*b == b'%'
                && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit));
        if !ok {
            return Err("a path holds only URL path characters (no space, ?, # or {})");
        }
    }
    if p == "/" {
        return Ok(());
    }
    let inner = p.get(1..p.len() - 1).unwrap_or_default();
    if inner
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err("a path has no empty, . or .. folders");
    }
    Ok(())
}

/// What [`prepare`] knows about stored credentials.
#[derive(Debug, Clone, Copy)]
pub struct CredEnv<'a> {
    /// Why the keychain cannot be used (`None`: it can).
    pub unavailable: Option<&'a str>,
    /// The project's credential references.
    pub refs: &'a [CredentialRef],
    /// The credential picked for this run (`None` for the menu rows).
    pub picked: Option<CredentialId>,
}

impl CredEnv<'_> {
    /// No credentials at all (callers without a store, tests).
    pub const NONE: CredEnv<'static> = CredEnv {
        unavailable: None,
        refs: &[],
        picked: None,
    };
}

/// How a prepared run uses its credential: which one, and where the
/// secret goes. The engine reads the secret from the keychain and
/// attaches it ([`ApprovedAction::job_request_with_secret`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredUse {
    /// The credential.
    pub id: CredentialId,
    /// Its label (`«cred:<label>»`).
    pub label: String,
    /// Its user name and domain (scrubbing `user:secret` encodings).
    pub username: String,
    /// Its domain.
    pub domain: String,
    /// Arguments holding [`FILE_MARKER`].
    pub file_args: Vec<usize>,
    /// Arguments holding [`SECRET_MARKER`] (`secret_in_argv`).
    pub argv_args: Vec<usize>,
    /// The `secret_env` variable.
    pub env: Option<String>,
}

/// The scope verdict of a prepared action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeCheck {
    /// Most restrictive over [`Self::targets`].
    pub decision: Decision,
    /// Each target checked (the IP, the hostname argument) and its verdict.
    pub targets: Vec<(String, Decision)>,
}

/// The user's explicit, per-run override of a `NeedsConfirmation` scope
/// verdict. Logged when used, and kept in the approved action (S4 stores it
/// in `JobRecord.scope_override`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeOverride {
    /// Who confirmed (the local user name).
    pub by: String,
    /// When.
    pub at: SystemTime,
    /// The out-of-scope targets it covers.
    pub targets: Vec<String>,
}

impl ScopeOverride {
    /// An override by the current local user, now, for `prepared`'s
    /// out-of-scope targets.
    pub fn now(prepared: &PreparedAction) -> Self {
        Self {
            by: local_user(),
            at: SystemTime::now(),
            targets: prepared
                .scope
                .targets
                .iter()
                .filter(|(_, d)| *d != Decision::Allowed)
                .map(|(t, _)| t.clone())
                .collect(),
        }
    }
}

/// The local user name (`USER`, `USERNAME`, `LOGNAME`), else `unknown`;
/// cut and stripped of control characters, since it is logged.
pub fn local_user() -> String {
    ["USER", "USERNAME", "LOGNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
        .map(|v| {
            v.chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect::<String>()
        })
        .unwrap_or_else(|| "unknown".to_owned())
}

/// A vetted command for one action on one service: the exact argv, the
/// command line to show, the scope verdict and what must be confirmed.
/// Plain data (S4's job queue consumes it); fields are read-only so what
/// was checked and shown is what runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedAction {
    action_id: String,
    label: String,
    /// The definition's `note`.
    note: Option<String>,
    class: ActionClass,
    fingerprint: String,
    host_id: HostId,
    service_id: ServiceId,
    target_label: String,
    spec: CommandSpec,
    display: String,
    output: OutputParser,
    output_file: Option<PathBuf>,
    timeout: Duration,
    scope: ScopeCheck,
    trust_key: String,
    trusted: bool,
    /// Arguments that point the run elsewhere, each with its value.
    retargets: Vec<String>,
    /// The hostname argument of a host without an address: the engine
    /// resolves it and checks the addresses too ([`Self::with_resolved`]).
    unresolved_name: Option<String>,
    /// The credential the run uses (S6).
    credential: Option<CredUse>,
    /// The `[wordlists]` entry it runs with (name, path), if it uses one.
    wordlist: Option<(String, String)>,
    /// What the user chose for this run (L3/L5).
    options: RunOptions,
    /// The argument template it was rendered from, one string per element
    /// (the edited one for an edited run).
    args_text: Vec<String>,
    /// The definition's own template (what `Reset` in the editor restores).
    default_args: Vec<String>,
    /// The session template the confirm may offer (L11): an ffuf command
    /// with one `-u {origin}/…` and a template in history.
    session_offer: Option<SessionSource>,
    /// The session this run uses (L11).
    session: Option<SessionUse>,
    /// Whether the confirm may offer live recording (L11b): an ffuf run.
    live_offered: bool,
    /// The live recorder this run uses (L11b), when `record_live` is set.
    recorder: Option<RecorderUse>,
    /// HEXE uses an upstream proxy now; the tool will not.
    bypasses_upstream: bool,
    /// The checked values it was rendered with (the "Edit command"
    /// preview renders an edit with them).
    values: Values,
    /// The edit rules it was prepared under (tool id and binary names).
    rule_names: Vec<String>,
}

/// What [`PreparedAction::preview`] shows: the command line as shell
/// words (joined with spaces it is what the run confirm shows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// One word per environment assignment, the program, then one per
    /// argument.
    pub words: Vec<String>,
    /// The index of the program's word (argument `n` is `program + 1 + n`).
    pub program: usize,
}

/// How a prepared run records its ffuf hits live (L11b): the argument
/// holding [`crate::jobs::RECORDER`], the generated argument indices and
/// the origin the recorder is confined to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderUse {
    /// The argument holding [`crate::jobs::RECORDER`].
    pub arg: usize,
    /// The arguments hexe added (`-replay-proxy`, the marker).
    pub generated: Vec<usize>,
    /// The origin scheme the recorder accepts.
    pub scheme: crate::net::Scheme,
    /// The origin host (lower-cased).
    pub host: String,
    /// The origin port.
    pub port: u16,
}

impl PreparedAction {
    /// The session template `Use session from history` would use (L11):
    /// offered only for an ffuf command with one `-u {origin}/…` when
    /// history has a same-origin, in-scope request with a `Cookie` or
    /// `Authorization`. The confirm hides the option without one.
    pub fn session_offer(&self) -> Option<&SessionSource> {
        self.session_offer.as_ref()
    }

    /// The session this run uses (L11), if `Use session from history` is
    /// ticked: the engine builds the request file from it at submit
    /// ([`ApprovedAction::job_request_with`]).
    pub fn session(&self) -> Option<&SessionUse> {
        self.session.as_ref()
    }

    /// Whether the run sends the user's session (L11). Such a run carries
    /// a secret: it always confirms, never offers "don't ask again", is
    /// never kept for re-runs, and batch runs (L10) refuse it.
    pub fn uses_session(&self) -> bool {
        self.session.is_some()
    }

    /// Whether the confirm may offer `Record hits: live` (L11b): an ffuf
    /// run. The default is replay after the run (current behaviour).
    pub fn live_offered(&self) -> bool {
        self.live_offered
    }

    /// The live recorder this run uses (L11b), if `Record hits: live` is
    /// ticked: the job manager starts it and points `-replay-proxy` at it.
    pub fn recorder(&self) -> Option<&RecorderUse> {
        self.recorder.as_ref()
    }

    /// Whether this run records its ffuf hits live (L11b).
    pub fn records_live(&self) -> bool {
        self.recorder.is_some()
    }

    /// The argument template this run was rendered from (L5: what "Edit
    /// command…" starts with).
    pub fn args_text(&self) -> &[String] {
        &self.args_text
    }

    /// The definition's own argument template.
    pub fn default_args(&self) -> &[String] {
        &self.default_args
    }

    /// Whether the user edited the arguments of this run (L5): such a run
    /// always shows its command first and never offers "don't ask again".
    pub fn edited(&self) -> bool {
        self.options.args.is_some()
    }

    /// The command line the confirmation shows, with `{output_file}`
    /// written as `path` (QA-192: where the job's private directory goes,
    /// not the placeholder). Exact otherwise, as [`Self::display_command`].
    pub fn display_command_with_output(&self, path: &str) -> String {
        self.shown_words(&self.spec, path).join(" ")
    }

    /// [`Self::display_command_with_output`] of `spec` (this run's or a
    /// preview's), one shell word per element: the environment, the
    /// program, then one per argument.
    fn shown_words(&self, spec: &CommandSpec, path: &str) -> Vec<String> {
        // `$TMPDIR` (no `[jobs] temp_dir` known) reads as the variable,
        // unquoted (review should-fix 10): it goes through the quoting as
        // a plain word and comes back after.
        const TMPDIR: &str = "$TMPDIR";
        const WORD: &str = "HEXETMPDIRWORD";
        // Never when the command holds the word itself: what is drawn
        // must be what runs.
        let swap = !spec.args.iter().any(|a| a.contains(WORD));
        let path = if swap {
            path.replace(TMPDIR, WORD)
        } else {
            path.to_owned()
        };
        // QA-201: inline secrets (NSE `--script-args` passwords, …) are
        // masked as the job shows them, by the jobs' own rules.
        let mut shown = crate::jobs::redact_spec(spec);
        // A stored credential's markers stay for `redacted_spec` to
        // name (`«cred:admin»`).
        if let Some(c) = &self.credential {
            for &i in c.argv_args.iter().chain(&c.file_args) {
                if let (Some(s), Some(orig)) = (shown.args.get_mut(i), spec.args.get(i)) {
                    s.clone_from(orig);
                }
            }
        }
        // L11: likewise the session file's marker.
        if let Some(s) = &self.session {
            if let (Some(a), Some(orig)) =
                (shown.args.get_mut(s.file_arg), spec.args.get(s.file_arg))
            {
                a.clone_from(orig);
            }
        }
        for a in &mut shown.args {
            if a.contains(crate::jobs::OUTPUT_FILE) {
                *a = a.replace(crate::jobs::OUTPUT_FILE, &path);
            }
        }
        let words = redacted_spec(
            &shown,
            self.credential.as_ref(),
            self.session.as_ref(),
            self.recorder.as_ref(),
        )
        .words();
        if swap {
            words.into_iter().map(|w| w.replace(WORD, TMPDIR)).collect()
        } else {
            words
        }
    }

    /// The "Edit command" preview (playtest G2): the command `args` (an
    /// edited template of `def`, this run's definition) would run as, with
    /// wordlist `wordlist` (a `[wordlists]` name and path) instead of
    /// this run's, shown as [`Self::display_command_with_output`] shows
    /// it: one shell word per element, the program at index
    /// [`Preview::program`]. Rendered by the function every prepared run
    /// uses, with this run's checked values; checked with the edit rules
    /// this run was prepared under. The engine prepares the edit again
    /// (scope included) before anything runs.
    pub fn preview(
        &self,
        def: &ActionDef,
        args: &[String],
        wordlist: Option<(&str, &str)>,
        path: &str,
    ) -> Result<Preview, ArgsError> {
        self.preview_from(def, args, wordlist, None, path)
    }

    /// [`Self::preview`] starting from folder `from` (`{path}`, playtest
    /// F3; `None`: this run's).
    pub fn preview_from(
        &self,
        def: &ActionDef,
        args: &[String],
        wordlist: Option<(&str, &str)>,
        from: Option<&str>,
        path: &str,
    ) -> Result<Preview, ArgsError> {
        let edited = def.with_args_ruled(args, &self.rule_names)?;
        let mut values = self.values.clone();
        if let Some(p) = from {
            valid_run_path(p).map_err(|why| ArgsError {
                index: None,
                message: format!("path: {why}"),
            })?;
            if !edited.args.uses(Placeholder::Path) {
                return Err(ArgsError {
                    index: None,
                    message: "this command has no {path}: it cannot start from a folder".into(),
                });
            }
            values.path = p.to_owned();
        }
        if let Some((_, p)) = wordlist {
            if values.wordlist.is_some() {
                let bad = |why: &str| ArgsError {
                    index: None,
                    message: format!("wordlist: {why}"),
                };
                if p.chars().any(char::is_control) {
                    return Err(bad("the path contains control characters"));
                }
                if !Path::new(p).is_absolute() {
                    return Err(bad("the path must be absolute"));
                }
                values.wordlist = Some(p.to_owned());
            }
        }
        let name = wordlist.map(|(n, _)| n).or(edited.wordlist.as_deref());
        let mut argv = Vec::with_capacity(edited.args.elements().len());
        for (i, e) in edited.args.elements().iter().enumerate() {
            argv.push(render_arg(e, &values, name).map_err(|r| ArgsError {
                index: Some(i),
                message: r.to_string(),
            })?);
        }
        let mut spec = CommandSpec {
            program: self.spec.program.clone(),
            args: argv,
            env: Vec::new(),
            output: self.spec.output.clone(),
        };
        // The same hexe-made changes as this run: the session file
        // (L11) and the live recorder (L11b).
        if let Some(s) = &self.session {
            let slot =
                super::session::slot_at(&edited.args_text(), &values.path).ok_or_else(|| {
                    ArgsError {
                        index: None,
                        message: "this run uses your session: keep one -u {origin}/…".into(),
                    }
                })?;
            let (file_arg, _) = super::session::rewrite(&mut spec.args, slot.0, values.scheme);
            if file_arg != s.file_arg {
                return Err(ArgsError {
                    index: None,
                    message: "this run uses your session: keep -u {origin}/… where it was".into(),
                });
            }
        }
        if let Some(r) = &self.recorder {
            if spec.args.len() + 1 != r.arg {
                return Err(ArgsError {
                    index: None,
                    message: "this run records live: its arguments must keep their number".into(),
                });
            }
            spec.args.push("-replay-proxy".to_owned());
            spec.args.push(crate::jobs::RECORDER.to_owned());
        }
        let words = self.shown_words(&spec, path);
        let program = words.len().saturating_sub(spec.args.len() + 1);
        Ok(Preview { words, program })
    }

    /// The folder the run starts in (`{path}`, playtest F3; `/` unless
    /// `Run again from here…` set one).
    pub fn run_path(&self) -> &str {
        &self.values.path
    }

    /// Whether its command has `{path}` (it can start from a folder).
    pub fn uses_path(&self) -> bool {
        self.args_text.iter().any(|a| {
            Element::parse(a).is_ok_and(|e| e.placeholders().any(|p| p == Placeholder::Path))
        })
    }

    /// The `[wordlists]` entry the run uses: its name and path.
    pub fn wordlist(&self) -> Option<(&str, &str)> {
        self.wordlist
            .as_ref()
            .map(|(n, p)| (n.as_str(), p.as_str()))
    }

    /// What the user chose for this run (prepare again with these to keep
    /// them).
    pub fn options(&self) -> &RunOptions {
        &self.options
    }

    /// The action's id.
    pub fn action_id(&self) -> &str {
        &self.action_id
    }

    /// The action's label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Notes that HEXE uses an upstream proxy the tool does not know, for
    /// the confirm.
    #[must_use]
    pub fn with_upstream_bypass(mut self, bypasses: bool) -> Self {
        self.bypasses_upstream = bypasses;
        self
    }

    /// The tool connects directly while HEXE's own requests go through an
    /// upstream proxy.
    pub fn bypasses_upstream(&self) -> bool {
        self.bypasses_upstream
    }

    /// The definition's `note` (what its flags do), if it has one.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Its class.
    pub fn class(&self) -> ActionClass {
        self.class
    }

    /// Fingerprint of the definition it was built from (`JobRecord`'s
    /// `action_version`; the key of "don't ask again").
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The key "don't ask again" is recorded under: the definition's
    /// fingerprint plus what the environment adds to the command (the
    /// resolved program, the wordlist path), so pointing `[tools.<id>]`,
    /// `PATH` or `[wordlists]` elsewhere asks again.
    pub fn trust_key(&self) -> &str {
        &self.trust_key
    }

    /// The hostname to resolve before running, when the host has no
    /// address of its own (so far the scope was checked on the name only).
    pub fn unresolved_name(&self) -> Option<&str> {
        self.unresolved_name.as_deref()
    }

    /// Adds the addresses [`Self::unresolved_name`] resolved to as scope
    /// targets, so a name in scope that points at an excluded or
    /// out-of-scope address is blocked or asks, as a host with that
    /// address would. An empty `addrs` (resolution failed or timed out)
    /// keeps the name-only verdict: the tool cannot connect either. At
    /// most [`MAX_RESOLVED`] distinct addresses are checked.
    pub fn with_resolved(
        mut self,
        addrs: &[IpAddr],
        policy: &dyn TargetPolicy,
    ) -> Result<Self, Blocked> {
        if self.unresolved_name.is_none() {
            return Ok(self);
        }
        let mut seen: Vec<IpAddr> = Vec::new();
        for ip in addrs.iter().map(|a| a.to_canonical()) {
            if seen.contains(&ip) {
                continue;
            }
            if seen.len() >= MAX_RESOLVED {
                break;
            }
            seen.push(ip);
            let t = ip.to_string();
            let decision = verdict(policy, &t);
            if decision == Decision::Denied {
                return Err(Blocked {
                    action_id: self.action_id.clone(),
                    reason: BlockReason::ScopeDenied { target: t },
                });
            }
            self.scope.targets.push((t, decision));
        }
        self.scope.decision = combined(&self.scope.targets);
        self.unresolved_name = None;
        Ok(self)
    }

    /// The host.
    pub fn host_id(&self) -> HostId {
        self.host_id
    }

    /// The service.
    pub fn service_id(&self) -> ServiceId {
        self.service_id
    }

    /// `ip:port/proto`-style label of what it targets, for titles.
    pub fn target_label(&self) -> &str {
        &self.target_label
    }

    /// The exact command (resolved program, argv, no shell).
    pub fn spec(&self) -> &CommandSpec {
        &self.spec
    }

    /// The command line the confirmation shows: the [`CommandSpec`]
    /// `Display`, exactly (an inline secret from the user's own config is
    /// visible here, and only here).
    pub fn display_command(&self) -> &str {
        &self.display
    }

    /// Whether the command holds inline secrets the confirm masks (QA-201:
    /// they still go to the tool).
    pub fn masks_secrets(&self) -> bool {
        let marked: Vec<usize> = self
            .credential
            .as_ref()
            .map(|c| c.argv_args.iter().chain(&c.file_args).copied().collect())
            .unwrap_or_default();
        crate::jobs::redact_spec(&self.spec)
            .args
            .iter()
            .zip(&self.spec.args)
            .enumerate()
            .any(|(i, (a, b))| a != b && !marked.contains(&i))
    }

    /// The command line to log or store: secrets masked
    /// ([`crate::jobs::redacted_command`]).
    pub fn redacted_command(&self) -> String {
        crate::jobs::redacted_command(&self.spec)
    }

    /// The argv as stored (`JobRecord.argv_redacted`), secrets masked.
    pub fn argv_redacted(&self) -> Vec<String> {
        let spec = crate::jobs::redact_spec(&self.spec);
        let mut v = vec![spec.program.to_string_lossy().into_owned()];
        v.extend(spec.args);
        v
    }

    /// Arguments of the action that point the run somewhere else
    /// ([`crate::tools::retargeting_args`], each with its value, exactly
    /// as in the argv). Non-empty: the run needs a scope override.
    pub fn retargets(&self) -> &[String] {
        &self.retargets
    }

    /// The credential the run uses, and where its secret goes (S6).
    pub fn credential(&self) -> Option<&CredUse> {
        self.credential.as_ref()
    }

    /// Whether the secret goes into argv (`secret_in_argv`): visible to
    /// other local users in the process list. The run dialog warns.
    pub fn secret_in_argv(&self) -> bool {
        self.credential
            .as_ref()
            .is_some_and(|c| !c.argv_args.is_empty())
    }

    /// Output parser.
    pub fn output(&self) -> OutputParser {
        self.output
    }

    /// `{output_file}` when the template uses it: left as the literal
    /// [`crate::jobs::OUTPUT_FILE`], which the job manager (S4) replaces
    /// with a path inside the job's private 0700 directory.
    pub fn output_file(&self) -> Option<&Path> {
        self.output_file.as_deref()
    }

    /// Run time limit.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// The scope verdict.
    pub fn scope(&self) -> &ScopeCheck {
        &self.scope
    }

    /// Whether running needs a [`ScopeOverride`]: a target out of scope,
    /// or arguments that point the run elsewhere ([`Self::retargets`]).
    pub fn needs_scope_override(&self) -> bool {
        self.scope.decision == Decision::NeedsConfirmation || !self.retargets.is_empty()
    }

    /// The verdict the job runs under: the targets' verdict, at least
    /// `NeedsConfirmation` when [`Self::retargets`] is non-empty.
    pub fn run_decision(&self) -> Decision {
        if self.retargets.is_empty() {
            self.scope.decision
        } else {
            self.scope.decision.combine(Decision::NeedsConfirmation)
        }
    }

    /// Whether the user must see and confirm the command first: always for
    /// intrusive actions, otherwise until "don't ask again" was chosen for
    /// this definition in this project.
    pub fn needs_command_confirmation(&self) -> bool {
        self.class == ActionClass::Intrusive
            || !self.trusted
            || self.secret_in_argv()
            || self.edited()
            || self.uses_session()
            // F3: a run from a folder always shows its command first.
            || self.options.path.is_some()
    }

    /// Whether the confirmation may offer "Don't ask again for this action
    /// in this project": never for intrusive actions or scope overrides.
    pub fn may_offer_dont_ask(&self) -> bool {
        self.class != ActionClass::Intrusive
            && !self.needs_scope_override()
            && !self.secret_in_argv()
            && !self.edited()
            && !self.uses_session()
            && self.options.path.is_none()
    }

    /// Checks `approval` against what this run needs and returns the
    /// runnable action. A scope override is logged here (who, when, what).
    pub fn approve(self, approval: Approval) -> Result<ApprovedAction, ApprovalError> {
        if self.scope.decision == Decision::Denied {
            return Err(ApprovalError::Denied);
        }
        if self.needs_scope_override() && approval.scope_override.is_none() {
            return Err(ApprovalError::NeedsScopeOverride);
        }
        if self.needs_command_confirmation() && !approval.command_confirmed {
            return Err(ApprovalError::NeedsConfirmation);
        }
        let scope_override = if self.needs_scope_override() {
            approval.scope_override
        } else {
            None
        };
        if let Some(o) = &scope_override {
            let at =
                o.at.duration_since(SystemTime::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
            tracing::warn!(
                action = %self.action_id,
                targets = ?o.targets,
                by = %o.by,
                at_unix = at,
                retargets = !self.retargets.is_empty(),
                command = %self.redacted_command(),
                "scope override: running an action against out-of-scope targets"
            );
        }
        if self.secret_in_argv() {
            // Design §6: the argv risk is accepted per run, and logged.
            tracing::warn!(
                action = %self.action_id,
                command = %self.redacted_command(),
                "secret_in_argv: the credential's secret is passed on the command line"
            );
        }
        Ok(ApprovedAction {
            prepared: self,
            scope_override,
        })
    }
}

/// What the user confirmed for one run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Approval {
    /// The user saw the exact command and chose to run it.
    pub command_confirmed: bool,
    /// The explicit scope override, when the scope asked for one.
    pub scope_override: Option<ScopeOverride>,
}

/// Why an approval was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ApprovalError {
    /// Scope excludes a target (cannot be overridden).
    #[error("a target is excluded from scope")]
    Denied,
    /// A target is out of scope and no override was given.
    #[error("a target is out of scope: an explicit override is required")]
    NeedsScopeOverride,
    /// The command was not confirmed.
    #[error("the command must be confirmed first")]
    NeedsConfirmation,
    /// The scope changed after the run was confirmed and no longer covers
    /// a target.
    #[error("the scope changed since you confirmed · run it again")]
    ScopeChanged,
}

/// An approved action: the only way to the command to spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedAction {
    prepared: PreparedAction,
    scope_override: Option<ScopeOverride>,
}

impl ApprovedAction {
    /// What was prepared.
    pub fn prepared(&self) -> &PreparedAction {
        &self.prepared
    }

    /// The scope override this run uses, if any.
    pub fn scope_override(&self) -> Option<&ScopeOverride> {
        self.scope_override.as_ref()
    }

    /// Checks the recorded scope targets against `policy` again, right
    /// before the run is queued: the scope may have changed while the
    /// confirmation was open. A target now excluded refuses
    /// ([`ApprovalError::Denied`]); one that left the scope and is not
    /// covered by this run's override refuses with
    /// [`ApprovalError::ScopeChanged`] (prepare and confirm again).
    pub fn recheck_scope(&self, policy: &dyn TargetPolicy) -> Result<(), ApprovalError> {
        for (t, _) in &self.prepared.scope.targets {
            match verdict(policy, t) {
                Decision::Allowed => {}
                Decision::Denied => return Err(ApprovalError::Denied),
                Decision::NeedsConfirmation => {
                    let covered = self
                        .scope_override
                        .as_ref()
                        .is_some_and(|o| o.targets.iter().any(|x| x == t));
                    if !covered {
                        return Err(ApprovalError::ScopeChanged);
                    }
                }
            }
        }
        Ok(())
    }

    /// Hands the command to `spawn` (S4's job runner).
    pub fn spawn_with<R>(&self, spawn: impl FnOnce(&CommandSpec) -> R) -> R {
        spawn(&self.prepared.spec)
    }
}

/// Characters no scan-derived value may contain, whatever the validator
/// said (defence in depth: the validators already refuse them).
const META: &[char] = &[
    ';', '&', '|', '$', '`', '<', '>', '(', ')', '{', '}', '[', ']', '\'', '"', '\\', '*', '?',
    '!', '#', '~', '=', ',', '/', '%', '@', '^',
];

/// Second check on a validated value: no leading `-`, whitespace, control
/// characters or metacharacters. `allow_colon` for IPv6 addresses.
pub fn guard(value: &str, allow_colon: bool) -> Result<(), ValueError> {
    if value.is_empty() {
        return Err(ValueError::Empty);
    }
    if value.starts_with('-') {
        return Err(ValueError::LeadingDash);
    }
    for c in value.chars() {
        if c.is_control() {
            return Err(ValueError::Control);
        }
        if c.is_whitespace() {
            return Err(ValueError::Whitespace);
        }
        if !c.is_ascii() {
            return Err(ValueError::NonAscii);
        }
        if META.contains(&c) || (c == ':' && !allow_colon) {
            return Err(ValueError::BadChar(c));
        }
    }
    Ok(())
}

/// The name tools are pointed at for `host` (L5, one spelling everywhere):
/// its best-ranked name (user-given, then scan, certificate, PTR, in
/// stored order) when that name validates; `None` when it has none or the
/// best one does not validate (then `{host}` actions are blocked and every
/// other surface uses the address). This is the name `{host}` and
/// `{origin}` substitute, the Jobs Target column and the example request's
/// target use, and the one the scope must cover.
pub fn target_name(host: &Host) -> Option<String> {
    let mut names: Vec<_> = host.hostnames.iter().collect();
    names.sort_by_key(|h| source_rank(h.source));
    let best = names.first()?;
    let v = validate::hostname(&best.name).ok()?;
    guard(&v, false).ok()?;
    Some(v)
}

/// How every surface spells `host`'s target (L5): [`target_name`], else its
/// first address (IPv6 without brackets). `None` without either.
pub fn target_spelling(host: &Host) -> Option<String> {
    target_name(host).or_else(|| host.addresses.first().map(ToString::to_string))
}

/// `{origin}`: `scheme://host` plus `:port` unless it is the scheme's
/// default (80 for `http`, 443 for `https`); an IPv6 address bracketed.
fn origin_text(scheme: &str, host: &str, port: u16) -> String {
    let default = matches!((scheme, port), ("http", 80) | ("https", 443));
    if default {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

pub(super) fn source_rank(s: HostnameSource) -> u8 {
    match s {
        HostnameSource::User => 0,
        HostnameSource::Scan | HostnameSource::Import | HostnameSource::Job => 1,
        HostnameSource::Cert => 2,
        HostnameSource::Ptr => 3,
    }
}

/// The validated values one action may use.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Values {
    ip: Option<IpAddr>,
    /// `{host}`: a validated name, or `None` to use the IP.
    name: Option<String>,
    port: u16,
    scheme: &'static str,
    /// `{path}` (F3): `/` unless the run starts from a folder.
    path: String,
    wordlist: Option<String>,
    output_file: Option<String>,
    credential: Option<CredentialRef>,
}

/// The credential `def` needs, from `env`: checked for what the template
/// uses (a user name for `{creds.user}`, …). `None` when it needs none.
fn credential(def: &ActionDef, env: &PrepareEnv) -> Result<Option<CredentialRef>, BlockReason> {
    if !def.needs_credential() {
        return Ok(None);
    }
    if let Some(why) = env.creds.unavailable {
        return Err(BlockReason::CredentialsUnavailable(why.to_owned()));
    }
    // UX §15.17 #2: an action that takes only some kinds names them even
    // when the project has no credential at all.
    if env.creds.refs.is_empty() && def.cred_kinds.is_empty() {
        return Err(BlockReason::NoCredentials);
    }
    if !env.creds.refs.iter().any(|r| def.accepts_kind(r.kind)) {
        return Err(BlockReason::NoCredentialsOfKind(def.cred_kinds.clone()));
    }
    let Some(id) = env.creds.picked else {
        return Err(BlockReason::CredentialRequired);
    };
    let r = env
        .creds
        .refs
        .iter()
        .find(|r| r.id == id)
        .ok_or(BlockReason::CredentialNotFound)?;
    let unusable = |why| BlockReason::CredentialUnusable {
        label: r.label.clone(),
        why,
    };
    // S7: the kind decides the flag (nxc `-p` or `-H`): a hash handed
    // over as a password would be tried as one.
    if !def.accepts_kind(r.kind) {
        return Err(unusable(match r.kind {
            CredKind::Password => "this action takes no password",
            CredKind::NtlmHash => "this action takes no NTLM hash",
            CredKind::Token => "this action takes no token",
            CredKind::KeyFile => "this action takes no key file",
        }));
    }
    // The form already refuses these; a hand-edited file must not slip
    // an option or a marker into argv.
    for v in [&r.username, &r.domain] {
        if v.starts_with('-') || v.contains(['{', '}']) || v.chars().any(char::is_control) {
            return Err(unusable(
                "its user name or domain is not safe as an argument",
            ));
        }
    }
    if def.args.uses(Placeholder::Creds(CredField::User)) && r.username.is_empty() {
        return Err(unusable("it has no user name"));
    }
    if def.args.uses(Placeholder::Creds(CredField::Domain)) && r.domain.is_empty() {
        return Err(unusable("it has no domain"));
    }
    let uses_secret = def.secret_env.is_some()
        || def.args.uses(Placeholder::Creds(CredField::File))
        || def.args.uses(Placeholder::Creds(CredField::Password));
    if uses_secret && !r.has_secret {
        return Err(unusable("it has no secret stored"));
    }
    Ok(Some(r.clone()))
}

fn unsafe_value(p: Placeholder, raw: &str, why: ValueError) -> BlockReason {
    BlockReason::UnsafeValue {
        placeholder: p,
        value: validate::preview(raw, PREVIEW).to_string(),
        why,
    }
}

/// Validates every value the template uses, before any substitution.
fn values(
    def: &ActionDef,
    host: &Host,
    service: &Service,
    env: &PrepareEnv,
) -> Result<Values, BlockReason> {
    let uses = |p| def.args.uses(p);
    let credential = credential(def, env)?;
    // The address connected to: needed for {ip}, for {host} without a
    // name, and for the scope check in any case.
    let ip = match host.addresses.first() {
        Some(a) => {
            let raw = a.to_string();
            let ip = validate::ip(&raw).map_err(|e| unsafe_value(Placeholder::Ip, &raw, e))?;
            guard(&ip.to_string(), true).map_err(|e| unsafe_value(Placeholder::Ip, &raw, e))?;
            Some(ip)
        }
        None => None,
    };
    let mut names: Vec<_> = host.hostnames.iter().collect();
    names.sort_by_key(|h| source_rank(h.source));
    let name = if uses(Placeholder::Host) || uses(Placeholder::Origin) {
        match names.first() {
            Some(h) => {
                let v = validate::hostname(&h.name)
                    .map_err(|e| unsafe_value(Placeholder::Host, &h.name, e))?;
                guard(&v, false).map_err(|e| unsafe_value(Placeholder::Host, &h.name, e))?;
                Some(v)
            }
            None => None,
        }
    } else {
        None
    };
    let by_name = uses(Placeholder::Host) || uses(Placeholder::Origin);
    if ip.is_none() && (uses(Placeholder::Ip) || (by_name && name.is_none())) {
        return Err(BlockReason::NoAddress);
    }
    if ip.is_none() && name.is_none() {
        return Err(BlockReason::NoAddress);
    }
    let port = validate::port(u32::from(service.port))
        .map_err(|e| unsafe_value(Placeholder::Port, &service.port.to_string(), e))?;
    let wordlist = match (&def.wordlist, uses(Placeholder::Wordlist)) {
        (Some(wl), true) => {
            let path = env
                .wordlists
                .get(wl)
                .ok_or_else(|| BlockReason::WordlistMissing { name: wl.clone() })?;
            let invalid = |why| BlockReason::WordlistInvalid {
                name: wl.clone(),
                why,
            };
            let s = path
                .to_str()
                .ok_or_else(|| invalid("the path is not UTF-8"))?;
            if !path.is_absolute() {
                return Err(invalid("the path must be absolute"));
            }
            if s.chars().any(char::is_control) {
                return Err(invalid("the path contains control characters"));
            }
            // L3 (QA-144): a missing file or a directory, as the engine
            // found it off the UI thread.
            if let Some(why) = env.wordlist_problems.get(wl) {
                return Err(invalid(*why));
            }
            Some(s.to_owned())
        }
        _ => None,
    };
    let output_file = uses(Placeholder::OutputFile).then(|| crate::jobs::OUTPUT_FILE.to_owned());
    Ok(Values {
        ip,
        name,
        port,
        scheme: if service_is_tls(service) {
            "https"
        } else {
            "http"
        },
        path: "/".to_owned(),
        wordlist,
        output_file,
        credential,
    })
}

fn ip_text(ip: IpAddr, bare: bool) -> String {
    match ip {
        IpAddr::V6(v6) if !bare => format!("[{v6}]"),
        _ => ip.to_string(),
    }
}

/// One template element rendered with the checked values (the one
/// rendering every prepared run and every "Edit command" preview uses).
fn render_arg(e: &Element, v: &Values, wordlist: Option<&str>) -> Result<String, BlockReason> {
    let cred = v.credential.as_ref();
    let no_cred = || BlockReason::CredentialRequired;
    e.render(|p, bare| -> Result<String, BlockReason> {
        Ok(match p {
            Placeholder::Ip => ip_text(v.ip.ok_or(BlockReason::NoAddress)?, bare),
            Placeholder::Host => match (&v.name, v.ip) {
                (Some(n), _) => n.clone(),
                (None, Some(ip)) => ip_text(ip, bare),
                (None, None) => return Err(BlockReason::NoAddress),
            },
            Placeholder::Port => v.port.to_string(),
            Placeholder::Scheme => v.scheme.to_owned(),
            Placeholder::Origin => {
                let host = match (&v.name, v.ip) {
                    (Some(n), _) => n.clone(),
                    (None, Some(ip)) => ip_text(ip, false),
                    (None, None) => return Err(BlockReason::NoAddress),
                };
                origin_text(v.scheme, &host, v.port)
            }
            Placeholder::Path => v.path.clone(),
            Placeholder::Wordlist => {
                v.wordlist
                    .clone()
                    .ok_or_else(|| BlockReason::WordlistMissing {
                        name: wordlist.unwrap_or_default().to_owned(),
                    })?
            }
            Placeholder::OutputFile => v
                .output_file
                .clone()
                .ok_or_else(|| BlockReason::InvalidCommand("no output file".into()))?,
            Placeholder::Creds(CredField::User) => cred.ok_or_else(no_cred)?.username.clone(),
            Placeholder::Creds(CredField::Domain) => cred.ok_or_else(no_cred)?.domain.clone(),
            // Left as markers: the job manager puts the file's path
            // or the secret there, in its private copy of the spec.
            Placeholder::Creds(CredField::File) => {
                cred.ok_or_else(no_cred)?;
                FILE_MARKER.to_owned()
            }
            Placeholder::Creds(CredField::Password) => {
                cred.ok_or_else(no_cred)?;
                SECRET_MARKER.to_owned()
            }
        })
    })
}

/// Builds the vetted command for `def` on `service` of `host`.
pub fn prepare(
    def: &ActionDef,
    host: &Host,
    service: &Service,
    env: &PrepareEnv,
) -> Result<PreparedAction, Blocked> {
    prepare_with(def, host, service, env, &RunOptions::default())
}

/// [`prepare`] with the user's choices for this run (L3: another
/// `[wordlists]` entry). Every check runs on the result exactly as on the
/// definition's own command.
pub fn prepare_with(
    def: &ActionDef,
    host: &Host,
    service: &Service,
    env: &PrepareEnv,
    options: &RunOptions,
) -> Result<PreparedAction, Blocked> {
    let blocked = |reason| Blocked {
        action_id: def.id.clone(),
        reason,
    };
    let default_args = def.args_text();
    // The binary's file name picks edit rules too (`[tools.x]` → ffuf).
    let binary = match env.tools.get(&def.tool) {
        Some(Availability::Present { path, .. }) => Some(path.clone()),
        _ => None,
    };
    let rule_names = super::edit_rules::rule_names(&def.tool, binary.as_deref());
    let edited;
    let def = match &options.args {
        Some(args) => {
            edited = def.with_args_as(args, binary.as_deref()).map_err(|e| {
                blocked(BlockReason::InvalidCommand(format!("edited command: {e}")))
            })?;
            &edited
        }
        None => def,
    };
    let chosen;
    let def = match &options.wordlist {
        Some(name) if def.wordlist.is_some() && def.wordlist.as_ref() != Some(name) => {
            let mut d = def.clone();
            d.wordlist = Some(name.clone());
            chosen = d;
            &chosen
        }
        _ => def,
    };
    if service.host_id != host.id {
        return Err(blocked(BlockReason::ServiceNotOnHost));
    }
    if !def.matcher.matches(service) {
        return Err(blocked(BlockReason::NotApplicable));
    }
    let program = match env.tools.get(&def.tool).unwrap_or(&Availability::Unknown) {
        Availability::Present { path, .. } => path.clone(),
        Availability::Missing { hint } => {
            return Err(blocked(BlockReason::ToolMissing {
                tool: def.tool.clone(),
                hint: hint.clone(),
            }))
        }
        Availability::Unknown => {
            return Err(blocked(BlockReason::ToolUnchecked {
                tool: def.tool.clone(),
            }))
        }
    };
    let mut v = values(def, host, service, env).map_err(blocked)?;
    // F3: the folder `Run again from here…` starts in.
    if let Some(p) = &options.path {
        valid_run_path(p)
            .map_err(|why| blocked(BlockReason::InvalidCommand(format!("path: {why}"))))?;
        if !def.args.uses(Placeholder::Path) {
            return Err(blocked(BlockReason::InvalidCommand(
                "this command has no {path}: it cannot start from a folder".into(),
            )));
        }
        v.path.clone_from(p);
    }

    // Scope: the IP connected to, and the name passed as an argument.
    let name_allowed = v
        .name
        .as_ref()
        .is_some_and(|n| verdict(env.policy, n) == Decision::Allowed);
    let ip_in_argv = ip_in_argv(&def.args.placeholders(), v.name.is_some());
    let mut targets: Vec<(String, Decision)> = Vec::new();
    for (t, is_ip) in
        v.ip.map(|ip| (ip.to_string(), true))
            .into_iter()
            .chain(v.name.clone().map(|n| (n, false)))
    {
        let decision = verdict(env.policy, &t);
        if decision == Decision::Denied {
            return Err(blocked(BlockReason::ScopeDenied { target: t }));
        }
        // QA-2352: the command names only the host's name and that name is
        // in scope: the tool resolves it itself, so its recorded address
        // being merely *not included* does not make the run out of scope
        // (an *excluded* address still blocks, above). An argv that passes
        // the address keeps it as a target of its own.
        if is_ip && !ip_in_argv && name_allowed && decision == Decision::NeedsConfirmation {
            continue;
        }
        targets.push((t, decision));
    }
    let mut args = Vec::with_capacity(def.args.elements().len());
    let mut file_args = Vec::new();
    let mut argv_args = Vec::new();
    for (index, e) in def.args.elements().iter().enumerate() {
        let arg = render_arg(e, &v, def.wordlist.as_deref());
        if e.placeholders()
            .any(|p| p == Placeholder::Creds(CredField::File))
        {
            file_args.push(index);
        }
        if e.placeholders()
            .any(|p| p == Placeholder::Creds(CredField::Password))
        {
            argv_args.push(index);
        }
        args.push(arg.map_err(blocked)?);
    }
    // L5: text the user typed into an edited command may name another
    // host (`-u https://other/FUZZ`, `{origin}@other`, `{host}.other`,
    // `{ip}/8`, a bare address): read from the rendered arguments, each
    // one is a scope target too, so an edit can never point a run out of
    // scope unasked; a host that cannot be read unambiguously
    // (`%65vil.test`, `127.1`) blocks the run.
    if options.args.is_some() {
        let pairs: Vec<(String, String)> = def.args_text().into_iter().zip(args.clone()).collect();
        let mut typed: Vec<String> = Vec::new();
        // L5 re-review: a wordlist keyword in the rendered URL's host
        // (`-w {wordlist}:app` on `https://app.example/FUZZ`).
        if rule_names.iter().any(|t| t == "ffuf") {
            if let Some((_, why)) = super::edit_rules::ffuf_keyword_in_host(&pairs, &default_args) {
                return Err(blocked(BlockReason::InvalidCommand(format!(
                    "edited command: {why}"
                ))));
            }
        }
        for tool in &rule_names {
            for t in super::edit_rules::typed_hosts(tool, &pairs, &default_args)
                .map_err(|e| blocked(BlockReason::InvalidCommand(format!("edited command: {e}"))))?
            {
                if !typed.contains(&t) {
                    typed.push(t);
                }
            }
        }
        for t in typed {
            if targets.iter().any(|(x, _)| *x == t) {
                continue;
            }
            let decision = verdict(env.policy, &t);
            if decision == Decision::Denied {
                return Err(blocked(BlockReason::ScopeDenied { target: t }));
            }
            targets.push((t, decision));
        }
    }
    let decision = combined(&targets);

    let output_file = v.output_file.as_ref().map(PathBuf::from);
    let spec = CommandSpec {
        program,
        args,
        env: Vec::new(),
        output: match (&output_file, def.output) {
            (Some(f), _) => OutputSource::File(f.clone()),
            (None, OutputParser::None) => OutputSource::None,
            (None, _) => OutputSource::Stdout,
        },
    };
    spec.validate()
        .map_err(|e| blocked(BlockReason::InvalidCommand(e.to_string())))?;
    // L5 (QA-192): one spelling everywhere: the name the command targets
    // when it targets one, else the address.
    let target_label = match (&v.name, v.ip) {
        (Some(n), _) => format!("{n}:{}/{}", v.port, service.proto),
        (None, Some(IpAddr::V6(ip))) => format!("[{ip}]:{}/{}", v.port, service.proto),
        (None, Some(ip)) => format!("{ip}:{}/{}", v.port, service.proto),
        (None, None) => format!(":{}/{}", v.port, service.proto),
    };
    let credential = v.credential.as_ref().map(|r| CredUse {
        id: r.id,
        label: r.label.clone(),
        username: r.username.clone(),
        domain: r.domain.clone(),
        file_args,
        argv_args,
        env: def.secret_env.clone(),
    });
    let trust_key = trust_key_of(
        &def.fingerprint,
        &spec.program,
        v.wordlist.as_deref(),
        credential.as_ref().map(|c| c.id),
    );
    let mut retargets: Vec<String> = Vec::new();
    // Shown in the confirm and logged with a scope override: read from the
    // masked argv (L5 re-review, like QA-201), so `-x http://u:pw@p`
    // shows `«redacted»` as the command above it does.
    let masked = crate::jobs::redact_spec(&spec);
    for tool in &rule_names {
        for r in crate::tools::retargeting_args(tool, &masked.args) {
            if !retargets.contains(&r) {
                retargets.push(r);
            }
        }
    }
    // L11/L11b: the session request file and the recorder markers are
    // hexe's alone: a definition's own `{request_file}`/`{recorder}`
    // literal never reaches a job.
    for marker in [crate::jobs::REQUEST_FILE, crate::jobs::RECORDER] {
        if spec.args.iter().any(|a| a.contains(marker)) {
            return Err(blocked(BlockReason::InvalidCommand(format!(
                "{marker} is reserved"
            ))));
        }
    }
    let is_ffuf = rule_names.iter().any(|t| t == "ffuf");
    let args_text = def.args_text();
    let slot = is_ffuf
        .then(|| super::session::slot_at(&args_text, &v.path))
        .flatten();
    let session_offer = slot.as_ref().and(env.session).cloned();
    let mut spec = spec;
    let session = match (options.session, &slot, env.session) {
        (false, _, _) => None,
        (true, None, _) => return Err(blocked(BlockReason::SessionNotApplicable)),
        (true, Some(_), None) => return Err(blocked(BlockReason::NoSessionTemplate)),
        (true, Some((at, path)), Some(source)) => {
            // The rendered `-u` value is `{origin}` then `path`.
            let url = spec.args.get(at + 1).cloned().unwrap_or_default();
            let origin = url
                .strip_suffix(path.as_str())
                .map(|o| format!("{o}/"))
                .ok_or_else(|| blocked(BlockReason::SessionNotApplicable))?;
            let (file_arg, generated) = super::session::rewrite(&mut spec.args, *at, v.scheme);
            spec.validate()
                .map_err(|e| blocked(BlockReason::InvalidCommand(e.to_string())))?;
            Some(SessionUse {
                source: source.clone(),
                origin,
                pin: v.name.as_ref().and(v.ip),
                path: path.clone(),
                file_arg,
                generated,
            })
        }
    };
    // L11b: live recording. `-replay-proxy {recorder}` is appended (hexe's
    // own, so it is never the user's retargeting); the job manager swaps
    // the marker for the recorder's loopback URL at spawn. It combines
    // with a session: the `-request` file plus the `-replay-proxy`.
    let recorder = if options.record_live {
        if !is_ffuf {
            return Err(blocked(BlockReason::RecorderNotApplicable));
        }
        let scheme = if v.scheme == "https" {
            crate::net::Scheme::Https
        } else {
            crate::net::Scheme::Http
        };
        let host = match (&v.name, v.ip) {
            (Some(n), _) => n.clone(),
            (None, Some(ip)) => ip.to_string(),
            (None, None) => return Err(blocked(BlockReason::NoAddress)),
        };
        let flag = spec.args.len();
        spec.args.push("-replay-proxy".to_owned());
        spec.args.push(crate::jobs::RECORDER.to_owned());
        let arg = flag + 1;
        spec.validate()
            .map_err(|e| blocked(BlockReason::InvalidCommand(e.to_string())))?;
        Some(RecorderUse {
            arg,
            generated: vec![flag, arg],
            scheme,
            host: host.to_ascii_lowercase(),
            port: v.port,
        })
    } else {
        None
    };
    let unresolved_name = if v.ip.is_none() { v.name.clone() } else { None };
    Ok(PreparedAction {
        action_id: def.id.clone(),
        label: def.label.clone(),
        note: def.note.clone(),
        class: def.class,
        fingerprint: def.fingerprint.clone(),
        host_id: host.id,
        service_id: service.id,
        target_label,
        display: redacted_display(
            &spec,
            credential.as_ref(),
            session.as_ref(),
            recorder.as_ref(),
        ),
        spec,
        output: def.output,
        output_file,
        timeout: def.timeout,
        scope: ScopeCheck { decision, targets },
        trusted: env.trusted.is_trusted(&def.id, &trust_key),
        trust_key,
        retargets,
        unresolved_name,
        credential,
        wordlist: def.wordlist.clone().zip(v.wordlist.clone()),
        options: options.clone(),
        args_text,
        default_args,
        live_offered: is_ffuf,
        recorder,
        bypasses_upstream: false,
        session_offer,
        session,
        values: v,
        rule_names,
    })
}

/// The "don't ask again" key of `def` when it runs `program` with the
/// wordlist at `wordlist`: its fingerprint plus both paths (hex, 96 bits).
pub fn trust_key(
    def: &ActionDef,
    program: &Path,
    wordlist: Option<&Path>,
    credential: Option<CredentialId>,
) -> String {
    trust_key_of(
        &def.fingerprint,
        program,
        wordlist.and_then(Path::to_str),
        credential,
    )
}

fn trust_key_of(
    fingerprint: &str,
    program: &Path,
    wordlist: Option<&str>,
    credential: Option<CredentialId>,
) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(fingerprint.as_bytes());
    h.update([0]);
    h.update(program.as_os_str().as_encoded_bytes());
    h.update([0]);
    h.update(wordlist.unwrap_or("").as_bytes());
    // S6: another credential is another command; "don't ask again" lapses.
    if let Some(id) = credential {
        h.update([0]);
        h.update(id.to_string().as_bytes());
    }
    h.finalize()
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The command line the confirmation shows (exact; see
/// [`PreparedAction::display_command`]): a credential's markers read
/// `«cred:<label>»` (the secret in argv) and `«cred-file:<label>»` (its
/// file), and its `secret_env` `NAME=«cred:<label>»`; a session request
/// file (L11) `«session template #N»`.
fn redacted_spec(
    spec: &CommandSpec,
    cred: Option<&CredUse>,
    session: Option<&SessionUse>,
    recorder: Option<&RecorderUse>,
) -> CommandSpec {
    let mut shown = spec.clone();
    if let Some(s) = session {
        if let Some(a) = shown.args.get_mut(s.file_arg) {
            *a = a.replace(crate::jobs::REQUEST_FILE, &s.source.shown());
        }
    }
    // L11b: the recorder marker reads `«live recorder»`.
    if let Some(r) = recorder {
        if let Some(a) = shown.args.get_mut(r.arg) {
            *a = a.replace(crate::jobs::RECORDER, crate::jobs::RECORDER_SHOWN);
        }
    }
    let Some(c) = cred else {
        return shown;
    };
    for &i in &c.argv_args {
        if let Some(a) = shown.args.get_mut(i) {
            *a = a.replace(SECRET_MARKER, &format!("«cred:{}»", c.label));
        }
    }
    for &i in &c.file_args {
        if let Some(a) = shown.args.get_mut(i) {
            *a = a.replace(FILE_MARKER, &format!("«cred-file:{}»", c.label));
        }
    }
    if let Some(var) = &c.env {
        shown.env.push((var.clone(), format!("«cred:{}»", c.label)));
    }
    shown
}

fn redacted_display(
    spec: &CommandSpec,
    cred: Option<&CredUse>,
    session: Option<&SessionUse>,
    recorder: Option<&RecorderUse>,
) -> String {
    redacted_spec(spec, cred, session, recorder).to_string()
}
