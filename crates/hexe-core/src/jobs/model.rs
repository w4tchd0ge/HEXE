//! The job model: what is submitted ([`JobRequest`]), what the UI lists
//! ([`JobSummary`]), what is stored ([`JobRecord`]) and what streams
//! ([`JobEvent`]).

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::assets::{HostId, ServiceId};
use crate::tools::{CommandSpec, Decision, Discovery, OutputSource, Tool};

/// Row id of a job in `assets.sqlite` (`jobs.id`), unique per project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JobId(pub i64);

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobState {
    /// Waiting for a free slot (global or per host).
    Queued,
    /// The process runs.
    Running,
    /// The process exited with status 0.
    Done,
    /// It could not start, exited non-zero, was killed by a signal or ran
    /// past its timeout.
    Failed,
    /// The user cancelled it.
    Cancelled,
    /// hexe stopped (quit or crash) while it was queued or running; found
    /// on the next start.
    Interrupted,
}

impl JobState {
    /// Every state, in lifecycle order.
    pub const ALL: [JobState; 6] = [
        Self::Queued,
        Self::Running,
        Self::Done,
        Self::Failed,
        Self::Cancelled,
        Self::Interrupted,
    ];

    /// Stable name for storage.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    /// Inverse of [`Self::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|st| st.as_str() == s)
    }

    /// Whether the job is over (nothing will change any more).
    pub fn is_finished(self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }
}

/// A scope check the user overrode for one run (`NeedsConfirmation`
/// confirmed in a dialog). Stored with the job (threat model, §7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeOverride {
    /// Who confirmed (the local user name, or `user` when unknown).
    pub by: String,
    /// When, as microseconds since the Unix epoch.
    pub at_us: i64,
    /// Why (`confirmed in the run dialog`).
    pub reason: String,
}

impl ScopeOverride {
    /// An override by the local user, now.
    pub fn now(reason: impl Into<String>) -> Self {
        let by = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .ok()
            .filter(|u| !u.is_empty() && u.chars().all(|c| !c.is_control()))
            .unwrap_or_else(|| "user".to_owned());
        Self {
            by,
            at_us: to_micros(SystemTime::now()),
            reason: reason.into(),
        }
    }
}

/// The scope verdict a job runs under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobScope {
    /// The combined decision over every target host.
    pub decision: Decision,
    /// Set when `decision` is `NeedsConfirmation` and the user confirmed.
    pub overridden: Option<ScopeOverride>,
}

impl JobScope {
    /// In scope: runs without asking.
    pub fn allowed() -> Self {
        Self {
            decision: Decision::Allowed,
            overridden: None,
        }
    }

    /// Whether this verdict lets a job run: `Allowed`, or
    /// `NeedsConfirmation` with an override. `Denied` never runs.
    pub fn permits(&self) -> bool {
        match self.decision {
            Decision::Allowed => true,
            Decision::NeedsConfirmation => self.overridden.is_some(),
            Decision::Denied => false,
        }
    }
}

/// Stable storage name of a [`Decision`].
pub fn decision_str(d: Decision) -> &'static str {
    match d {
        Decision::Allowed => "allowed",
        Decision::NeedsConfirmation => "needs_confirmation",
        Decision::Denied => "denied",
    }
}

/// Inverse of [`decision_str`].
pub fn parse_decision(s: &str) -> Option<Decision> {
    Some(match s {
        "allowed" => Decision::Allowed,
        "needs_confirmation" => Decision::NeedsConfirmation,
        "denied" => Decision::Denied,
        _ => return None,
    })
}

/// A secret that must never be stored or shown: every occurrence in the
/// argv, the display command and the output is replaced by
/// `«cred:<label>»` before anything leaves the job (S6 fills these in).
#[derive(Clone, PartialEq, Eq)]
pub struct Redaction {
    /// The secret value (never logged; `Debug` hides it).
    pub secret: String,
    /// What to call it instead.
    pub label: String,
}

impl fmt::Debug for Redaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Redaction")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

impl Drop for Redaction {
    fn drop(&mut self) {
        // S6: the scrub list holds the secret and its encodings.
        zeroize::Zeroize::zeroize(&mut self.secret);
    }
}

impl Redaction {
    /// A secret recognised inline in the command ([`inline_redactions`]):
    /// it has no stored label and is replaced by [`REDACTED`].
    pub fn inline(secret: impl Into<String>) -> Self {
        Self {
            secret: secret.into(),
            label: String::new(),
        }
    }

    /// The text that replaces the secret: `«cred:<label>»`, or
    /// [`REDACTED`] for an inline one (empty label).
    pub fn replacement(&self) -> String {
        if self.label.is_empty() {
            REDACTED.to_owned()
        } else {
            format!("«cred:{}»", self.label)
        }
    }
}

/// A credential's secret handed to one job (S6). The secret never enters
/// the [`CommandSpec`]: the manager resolves it into a private copy of
/// the spec right before spawning. `Debug` shows the label only.
#[derive(Clone)]
pub struct JobSecret {
    /// The secret.
    pub secret: crate::creds::Secret,
    /// The credential's label (`«cred:<label>»`).
    pub label: String,
    /// Arguments (by index) whose [`crate::creds::FILE_MARKER`] becomes
    /// the path of a 0600 file holding the secret.
    pub file_args: Vec<usize>,
    /// Arguments (by index) whose [`crate::creds::SECRET_MARKER`] becomes
    /// the secret itself (`secret_in_argv` actions only).
    pub argv_args: Vec<usize>,
    /// The environment variable set to the secret, if any.
    pub env: Option<String>,
}

impl fmt::Debug for JobSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobSecret")
            .field("label", &self.label)
            .field("file_args", &self.file_args)
            .field("argv_args", &self.argv_args)
            .field("env", &self.env)
            .finish_non_exhaustive()
    }
}

/// A session request file handed to one job (L11, ffuf `-request`): the
/// raw HTTP request (a session template from history, with its `Cookie`
/// and `Authorization`) written as a 0600 file in the job's private
/// directory right before the spawn, its path put at [`Self::file_arg`]
/// (which holds [`REQUEST_FILE`]). Never in the [`CommandSpec`], the
/// stored command (`«session template #N»`) or `Debug`.
#[derive(Clone)]
pub struct JobSession {
    /// The request bytes (wiped when dropped).
    pub request: zeroize::Zeroizing<Vec<u8>>,
    /// The argument holding [`REQUEST_FILE`].
    pub file_arg: usize,
    /// Arguments hexe added for the session (`-request`, the file,
    /// `-request-proto`, the scheme): not the user's retargeting
    /// ([`vet`] skips them).
    pub generated: Vec<usize>,
    /// What the stored and shown command says instead of the path
    /// (`«session template #1234»`).
    pub shown: String,
}

impl fmt::Debug for JobSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobSession")
            .field("file_arg", &self.file_arg)
            .field("generated", &self.generated)
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// Live recording of an ffuf run's hits (L11b): the job manager starts a
/// private recorder on an ephemeral `127.0.0.1` port and replaces the
/// [`RECORDER`] marker (at [`Self::arg`]) with its
/// `http://127.0.0.1:<port>` URL right before the spawn, so ffuf's
/// `-replay-proxy` points at it. The recorder is scope-checked to
/// [`Self::scheme`]`://`[`Self::host`]`:`[`Self::port`] and torn down when
/// the job ends. The `-replay-proxy` pair is hexe's, not the user's
/// retargeting ([`vet`] and [`JobRequest::user_args`] skip it).
#[derive(Debug, Clone)]
pub struct JobRecorder {
    /// The argument holding [`RECORDER`].
    pub arg: usize,
    /// The arguments hexe added (`-replay-proxy`, the marker): not the
    /// user's retargeting.
    pub generated: Vec<usize>,
    /// The origin the recorder accepts (and the run was vetted for).
    pub scheme: crate::net::Scheme,
    /// The origin host (lower-cased).
    pub host: String,
    /// The origin port.
    pub port: u16,
}

impl JobRecorder {
    /// Whether [`Self::generated`] in `args` are exactly `-replay-proxy`
    /// and [`RECORDER`] (at [`Self::arg`]), and the marker is nowhere else.
    pub fn well_formed(&self, args: &[String]) -> bool {
        let at = |i: usize| args.get(i).map(String::as_str);
        let [a, b] = self.generated.as_slice() else {
            return false;
        };
        *b == self.arg
            && *b == a.saturating_add(1)
            && at(*a) == Some("-replay-proxy")
            && at(*b) == Some(RECORDER)
            && args
                .iter()
                .enumerate()
                .all(|(i, x)| i == self.arg || !x.contains(RECORDER))
    }
}

/// A boxed, sendable future (object-safe async trait methods, L11b).
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// A started live recorder the job manager drives (L11b): the manager
/// points ffuf's `-replay-proxy` at its [`Self::proxy_url`] and calls
/// [`Self::stop`] when the job ends (and on cancel, quit and panic).
pub trait LiveRecorder: Send + Sync {
    /// The `http://127.0.0.1:<port>` URL to pass ffuf as `-replay-proxy`.
    fn proxy_url(&self) -> &str;
    /// Stop the recorder and wait for it to drain what it already relayed.
    fn stop(self: Box<Self>) -> BoxFuture<'static, ()>;
}

/// Starts a [`LiveRecorder`] for a job's live ffuf run (L11b). The engine
/// installs one holding the CA, history and the live scope
/// ([`JobManager::set_recorder_factory`]); without one a job that asked
/// for live recording fails cleanly before it spawns.
pub trait RecorderFactory: Send + Sync + 'static {
    /// Start a recorder for `recorder`'s origin, labelled with `job`.
    fn start(
        &self,
        recorder: &JobRecorder,
        job: JobId,
    ) -> BoxFuture<'static, Result<Box<dyn LiveRecorder>, String>>;
}

/// Everything about a job besides the command itself.
///
/// This is the bridge for the action registry (S3): a `PreparedAction`
/// (a [`CommandSpec`] built from an action template, plus the action id,
/// its version, the target and the scope verdict it was vetted under)
/// converts into a [`JobRequest`] field by field.
#[derive(Debug, Clone)]
pub struct JobMeta {
    /// The action (`http.ffuf.common`) or built-in tool (`nmap`) id.
    pub action_id: String,
    /// The action definition's version (0 for built-in tools).
    pub action_version: u32,
    /// What the table calls it (`nmap: top 1000 ports`).
    pub label: String,
    /// The target as the user would name it (`10.0.0.5`, `https://a.test/FUZZ`).
    pub target: String,
    /// Hosts the command connects to (lower-cased, as
    /// [`crate::tools::ToolTarget::hosts`]); the per-host limiter keys on
    /// these and re-runs re-check scope on them.
    pub hosts: Vec<String>,
    /// The asset host the job is about, if any.
    pub host_id: Option<HostId>,
    /// The asset service the job is about, if any.
    pub service_id: Option<ServiceId>,
    /// The scope verdict, checked again at submit ([`JobScope::permits`]).
    pub scope: JobScope,
    /// The adapter that parses the raw output into results; `None` keeps
    /// only the raw output.
    pub parser: Option<Arc<dyn Tool>>,
    /// Secrets to scrub from argv, display command and output.
    pub redactions: Vec<Redaction>,
    /// Credential secrets to hand to the process (S6): files, env, argv.
    pub secrets: Vec<JobSecret>,
    /// A session request file to hand to the process (L11).
    pub session: Option<JobSession>,
    /// Live recording of this ffuf run's hits (L11b): the manager starts a
    /// private recorder and points `-replay-proxy` at it.
    pub recorder: Option<JobRecorder>,
    /// Kill the job after this long; `None` uses `[jobs] timeout_secs`.
    pub timeout: Option<Duration>,
    /// Keep `HTTP(S)_PROXY` and friends in the inherited environment
    /// (dropped by default).
    pub inherit_proxy_env: bool,
    /// Run with `HOME` (and `NXC_PATH`) in the job's private directory, so
    /// the tool's own state (nxc's `~/.nxc` workspace, logs and database)
    /// never lands in the user's home (user decision, S7). Always on for
    /// nxc ([`isolates_home`]); this asks for it for any other tool.
    pub private_home: bool,
    /// A file the tool writes into the job directory that is kept as
    /// evidence when the run succeeds (`MAP-SRC`: one downloaded file).
    pub collect: Option<JobCollect>,
    /// Run in this fresh sub-directory of the job directory instead of
    /// the job directory itself (one plain name; `MAP-SRC2`): for a tool
    /// that writes a file under a name the target chose.
    pub workdir: Option<String>,
    /// The run is one step of the Map's file browser: its parser compares
    /// the output with the names HEXE asked for, so it reads the output
    /// before secrets are masked (the results are masked after, all but
    /// those names), and its command alone is not worth keeping for a
    /// re-run (RT8, RT9).
    pub browse: bool,
}

/// A file a job leaves in its private directory for hexe to keep: moved
/// to the project's evidence folder and hashed once the run is done
/// ([`crate::rtree::evidence::collect`]), reported as a
/// [`Discovery::Download`](crate::tools::Discovery::Download).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCollect {
    /// The file's path inside the job directory (hexe chose it, or it is
    /// in the run's own empty [`JobMeta::workdir`]).
    pub file: String,
    /// The project's evidence folder.
    pub evidence_root: std::path::PathBuf,
    /// Where it goes under that folder (sanitised components).
    pub rel: std::path::PathBuf,
    /// The largest file kept.
    pub max_bytes: u64,
    /// Its exact size as the listing said, if it did: a shorter file is
    /// incomplete (RT3).
    pub expect: Option<u64>,
    /// The nxc subcommand whose output says how the transfer ended.
    pub proto: &'static str,
    /// What it is; hash, length and final path are filled in.
    pub what: crate::rtree::Downloaded,
}

/// Program names that always get a private home (nxc and its aliases):
/// nxc writes its config, logs and a credential database under
/// `$NXC_PATH` (default `~/.nxc`) on every run.
const PRIVATE_HOME_PROGRAMS: [&str; 3] = ["nxc", "netexec", "nxcdb"];

/// Whether a job running `program` with `meta` gets a private home:
/// [`JobMeta::private_home`], or the program (its file name) is nxc. The
/// name check also covers re-runs, which rebuild their metadata.
pub fn isolates_home(meta: &JobMeta, program: &std::path::Path) -> bool {
    meta.private_home
        || program
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| PRIVATE_HOME_PROGRAMS.contains(&n))
}

impl JobMeta {
    /// Metadata for `action_id` against `target`, with no asset links, no
    /// parser, no secrets and the default timeout.
    pub fn new(
        action_id: impl Into<String>,
        label: impl Into<String>,
        target: impl Into<String>,
        hosts: Vec<String>,
        scope: JobScope,
    ) -> Self {
        Self {
            action_id: action_id.into(),
            action_version: 0,
            label: label.into(),
            target: target.into(),
            hosts,
            host_id: None,
            service_id: None,
            scope,
            parser: None,
            redactions: Vec::new(),
            secrets: Vec::new(),
            session: None,
            recorder: None,
            timeout: None,
            inherit_proxy_env: false,
            private_home: false,
            collect: None,
            workdir: None,
            browse: false,
        }
    }
}

/// A command to run as a job.
///
/// # `{output_file}`
///
/// Each job gets a private 0700 directory (its working directory, deleted
/// once the result is stored). The literal [`OUTPUT_FILE`] in an argument
/// is replaced with the path of `output` inside it, and an
/// [`OutputSource::File`] that is relative (including `{output_file}`
/// itself) is resolved inside it, so templates never name a shared path.
#[derive(Debug, Clone)]
pub struct JobRequest {
    /// The command, exactly as shown to the user (before `{output_file}`
    /// is resolved).
    pub spec: CommandSpec,
    /// What it is for.
    pub meta: JobMeta,
}

/// Placeholder for the job's output file (see [`JobRequest`]).
pub const OUTPUT_FILE: &str = "{output_file}";

/// The literal an argument holds where the job manager puts the path of
/// the session request file ([`JobSession`], L11).
pub const REQUEST_FILE: &str = "{request_file}";

/// The literal an argument holds where the job manager puts the live
/// recorder's `http://127.0.0.1:<port>` URL ([`JobRecorder`], L11b). Only
/// hexe writes it (a definition's own `{recorder}` literal is refused).
pub const RECORDER: &str = "{recorder}";

/// What the stored and shown command says instead of the recorder's
/// ephemeral URL (L11b).
pub const RECORDER_SHOWN: &str = "«live recorder»";

impl JobRequest {
    /// A request to run `spec` with `meta`.
    pub fn new(spec: CommandSpec, meta: JobMeta) -> Self {
        Self { spec, meta }
    }

    /// The command line to store, log and show after the run: the spec's
    /// POSIX-quoted rendering with inline secrets masked ([`redact_spec`])
    /// and every declared secret replaced.
    pub fn display_command(&self) -> String {
        redact_str(
            &self.shown_redacted_spec().to_string(),
            &self.meta.redactions,
        )
    }

    /// [`Self::display_command`] with the program as its file name
    /// (`nmap -Pn -sV …`, not `/usr/local/bin/nmap …`): what an import
    /// records as the scan's arguments, so the Imports list shows the
    /// arguments the way a Tools-form job does (QA-204). The full path
    /// stays in the job's own command.
    pub fn import_command(&self) -> String {
        let mut spec = self.shown_redacted_spec();
        if let Some(name) = spec.program.file_name() {
            spec.program = std::path::PathBuf::from(name);
        }
        redact_str(&spec.to_string(), &self.meta.redactions)
    }

    /// [`Self::shown_spec`] with inline secrets masked ([`redact_spec`]),
    /// except where a credential marker sits: those arguments and the
    /// `secret_env` variable keep their `«cred:<label>»` form, so the
    /// stored command names the credential the way the run dialog does
    /// (QA-178; the generic mask would turn `NXC_SECRET=«cred:…»` or
    /// `--password «cred:…»` into `«redacted»`).
    fn shown_redacted_spec(&self) -> CommandSpec {
        let shown = self.shown_spec();
        let mut out = redact_spec(&shown);
        for s in &self.meta.secrets {
            for &i in s.argv_args.iter().chain(&s.file_args) {
                if let (Some(o), Some(v)) = (out.args.get_mut(i), shown.args.get(i)) {
                    o.clone_from(v);
                }
            }
            if let Some(var) = &s.env {
                let marker = format!("«cred:{}»", s.label);
                for (k, v) in &mut out.env {
                    if k == var {
                        v.clone_from(&marker);
                    }
                }
            }
        }
        // L11: hexe's own `«session template #N»` stays as written.
        if let Some(s) = &self.meta.session {
            if let (Some(o), Some(v)) = (out.args.get_mut(s.file_arg), shown.args.get(s.file_arg)) {
                o.clone_from(v);
            }
        }
        out
    }

    /// The spec as shown and stored: each credential marker
    /// ([`JobMeta::secrets`]) replaced by `«cred:<label>»` (the secret) or
    /// `«cred-file:<label>»` (its file).
    fn shown_spec(&self) -> CommandSpec {
        let mut spec = self.spec.clone();
        for s in &self.meta.secrets {
            for &i in &s.argv_args {
                if let Some(a) = spec.args.get_mut(i) {
                    *a = a.replace(crate::creds::SECRET_MARKER, &format!("«cred:{}»", s.label));
                }
            }
            for &i in &s.file_args {
                if let Some(a) = spec.args.get_mut(i) {
                    *a = a.replace(
                        crate::creds::FILE_MARKER,
                        &format!("«cred-file:{}»", s.label),
                    );
                }
            }
            if let Some(var) = &s.env {
                spec.env.push((var.clone(), format!("«cred:{}»", s.label)));
            }
        }
        // L11: the request file reads `«session template #N»`.
        if let Some(s) = &self.meta.session {
            if let Some(a) = spec.args.get_mut(s.file_arg) {
                *a = a.replace(REQUEST_FILE, &s.shown);
            }
        }
        // L11b: the recorder marker reads `«live recorder»`.
        if let Some(r) = &self.meta.recorder {
            if let Some(a) = spec.args.get_mut(r.arg) {
                *a = a.replace(RECORDER, RECORDER_SHOWN);
            }
        }
        spec
    }

    /// The command line the run confirmation shows: inline secrets stay
    /// visible (the user must see what runs), declared credentials are
    /// replaced. Never stored or logged.
    pub fn confirm_command(&self) -> String {
        // Inline ones ([`Redaction::inline`], no label) stay visible.
        let declared: Vec<Redaction> = self
            .meta
            .redactions
            .iter()
            .filter(|r| !r.label.is_empty())
            .cloned()
            .collect();
        redact_str(&self.shown_spec().to_string(), &declared)
    }

    /// `argv[0..]` (program first) with every secret replaced.
    pub fn argv_redacted(&self) -> Vec<String> {
        let spec = self.shown_redacted_spec();
        std::iter::once(spec.program.to_string_lossy().into_owned())
            .chain(spec.args)
            .map(|a| redact_str(&a, &self.meta.redactions))
            .collect()
    }

    /// Adds the inline secrets of the command ([`inline_redactions`]) to
    /// [`JobMeta::redactions`], so output, results and errors are
    /// scrubbed of them too. Idempotent.
    pub fn redact_inline_secrets(&mut self) {
        for r in inline_redactions(&self.spec) {
            if !self.meta.redactions.iter().any(|x| x.secret == r.secret) {
                self.meta.redactions.push(r);
            }
        }
    }
}

impl JobRequest {
    /// The tool the job runs as: the parser's id, else the program name.
    pub fn tool_id(&self) -> String {
        match &self.meta.parser {
            Some(p) => p.id().to_owned(),
            None => self
                .spec
                .program
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    /// Whether the command may carry a secret: declared
    /// [`JobMeta::redactions`], or one recognised inline
    /// ([`looks_secret`]). Such commands are not kept for re-runs.
    pub fn carries_secrets(&self) -> bool {
        !self.meta.redactions.is_empty()
            || !self.meta.secrets.is_empty()
            || self.meta.session.is_some()
            // A live recorder run carries hexe's `{recorder}` marker, which
            // only has meaning for this run; never keep it for a re-run.
            || self.meta.recorder.is_some()
            || looks_secret(&self.spec)
    }

    /// The arguments as the user's: without the ones hexe added for a
    /// session request file (L11, [`JobSession::generated`]:
    /// `-request {request_file}`, `-request-proto http|https`) or for live
    /// recording (L11b, [`JobRecorder::generated`]: `-replay-proxy
    /// {recorder}`), when each is exactly what hexe adds; otherwise all of
    /// them. [`vet`] reads these, so hexe's own `-request`/`-replay-proxy`
    /// never count as the user's retargeting, while a user-typed one does.
    pub fn user_args(&self) -> Vec<String> {
        let mut skip: Vec<usize> = Vec::new();
        if let Some(s) = &self.meta.session {
            if s.well_formed(&self.spec.args) {
                skip.extend(&s.generated);
            }
        }
        if let Some(r) = &self.meta.recorder {
            if r.well_formed(&self.spec.args) {
                skip.extend(&r.generated);
            }
        }
        if skip.is_empty() {
            return self.spec.args.clone();
        }
        self.spec
            .args
            .iter()
            .enumerate()
            .filter(|(i, _)| !skip.contains(i))
            .map(|(_, a)| a.clone())
            .collect()
    }
}

impl JobSession {
    /// Whether [`Self::generated`] in `args` are exactly `-request`,
    /// [`REQUEST_FILE`] (at [`Self::file_arg`]), `-request-proto` and
    /// `http`/`https`, and the marker is nowhere else.
    pub fn well_formed(&self, args: &[String]) -> bool {
        let at = |i: usize| args.get(i).map(String::as_str);
        let [a, b, c, d] = self.generated.as_slice() else {
            return false;
        };
        at(*a) == Some("-request")
            && *b == self.file_arg
            && *b == a.saturating_add(1)
            && at(*b) == Some(REQUEST_FILE)
            && at(*c) == Some("-request-proto")
            && *d == c.saturating_add(1)
            && matches!(at(*d), Some("http" | "https"))
            && args
                .iter()
                .enumerate()
                .all(|(i, x)| i == self.file_arg || !x.contains(REQUEST_FILE))
    }
}

/// The scope verdict for `request` under `policy` **now**: every host it
/// connects to, ffuf's `FUZZ` in the target's authority (`Denied`), and
/// retargeting arguments ([`crate::tools::retargeting_args`], at least
/// `NeedsConfirmation`; not hexe's own session `-request`, L11). A
/// request without hosts keeps its own verdict.
pub fn vet(request: &JobRequest, policy: &dyn crate::tools::TargetPolicy) -> Decision {
    let hosts = vet_hosts(request, policy);
    if crate::tools::retargeting_args(&request.tool_id(), &request.user_args()).is_empty() {
        hosts
    } else {
        hosts.combine(Decision::NeedsConfirmation)
    }
}

/// The verdict for `request`'s own target **now**: every host it connects
/// to and ffuf's `FUZZ` in the target's authority (`Denied`), but not its
/// retargeting arguments. [`vet`] is this combined with those; the run
/// dialog uses both to say truthfully whether the target is in scope.
pub fn vet_hosts(request: &JobRequest, policy: &dyn crate::tools::TargetPolicy) -> Decision {
    if crate::scope::fuzz_in_authority(&request.meta.target) {
        return Decision::Denied;
    }
    request
        .meta
        .hosts
        .iter()
        .map(|h| policy.check(h))
        .reduce(Decision::combine)
        .unwrap_or(request.meta.scope.decision)
}

/// What replaces a secret recognised inline ([`inline_secret_spans`]);
/// the shared [`crate::redact::REDACTED`].
pub use crate::redact::REDACTED;

/// Shortest inline secret also scrubbed from free text (output lines,
/// results, errors). Shorter ones are masked in the argv and the display
/// command only: replacing every `x` of a tool's output would destroy it.
pub const MIN_SCRUB: usize = 4;

// Headers whose value is a credential (shared with the findings export).
/// Words that mark the text after them as a credential.
const SECRET_WORDS: [&str; 8] = [
    "password", "passwd", "secret", "token=", "apikey", "api_key", "api-key", "bearer ",
];
/// Parts of environment variable names that hold credentials.
const SECRET_ENV: [&str; 8] = [
    "TOKEN",
    "SECRET",
    "PASS",
    "KEY",
    "AUTH",
    "COOKIE",
    "CREDENTIAL",
    "SESSION",
];

/// Whether `spec` looks like it holds a credential inline: an
/// `Authorization`/`Cookie`/API-key header, a URL with a password, a
/// `password=`-style argument, or an env var named like a secret. A
/// heuristic: such commands are not kept for re-runs, and every stored or
/// logged form of them is masked ([`redact_spec`]). Declared secrets come
/// from [`JobMeta::redactions`].
pub fn looks_secret(spec: &CommandSpec) -> bool {
    let header = |a: &str| {
        a.split_once(':')
            .is_some_and(|(n, _)| crate::redact::secret_header_name(n))
    };
    spec.args.iter().any(|a| {
        let lower = a.to_ascii_lowercase();
        header(a)
            || userinfo_password(a).is_some()
            || SECRET_WORDS.iter().any(|w| lower.contains(w))
    }) || spec.env.iter().any(|(k, _)| secret_env_name(k))
        || spec.args.iter().enumerate().any(|(i, a)| {
            let list = match a.strip_prefix("--script-args=") {
                Some(v) => v,
                None if i > 0 && spec.args.get(i - 1).is_some_and(|p| p == "--script-args") => a,
                None => return false,
            };
            !nse_secret_ranges(list).is_empty()
        })
}

fn secret_env_name(name: &str) -> bool {
    let k = name.to_ascii_uppercase();
    SECRET_ENV.iter().any(|w| k.contains(w))
}

/// The byte range of the password in a URL's userinfo
/// (`https://admin:hunter2@a.test` → `hunter2`).
fn userinfo_password(a: &str) -> Option<std::ops::Range<usize>> {
    let (scheme, rest) = a.split_once("://")?;
    let start = scheme.len() + 3;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (user, _) = authority.rsplit_once('@')?;
    let colon = user.find(':')?;
    Some(start + colon + 1..start + user.len())
}

/// Where the secret values sit in `spec`'s arguments: per argument, the
/// byte ranges to mask (sorted, merged). A flag without a value of its
/// own (`--password`, `-secret`) marks the whole next argument. The header
/// name, the URL and the flag stay readable; only values are masked.
pub fn inline_secret_spans(spec: &CommandSpec) -> Vec<Vec<std::ops::Range<usize>>> {
    merge_ranges(secret_ranges(spec))
}

/// Per argument, `ranges` (sorted) merged where they touch or overlap.
fn merge_ranges(spans: Vec<Vec<std::ops::Range<usize>>>) -> Vec<Vec<std::ops::Range<usize>>> {
    spans
        .into_iter()
        .map(|ranges| {
            let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
            for r in ranges {
                match merged.last_mut() {
                    Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                    _ => merged.push(r),
                }
            }
            merged
        })
        .collect()
}

/// Per argument, every secret range found (sorted, may overlap: the
/// header value `Bearer x` and the token `x` inside it).
fn secret_ranges(spec: &CommandSpec) -> Vec<Vec<std::ops::Range<usize>>> {
    secret_ranges_with(spec, false)
}

/// [`secret_ranges`]; with `split_words`, `spec` was split from a joined
/// command line (an XML report's `args`, where nmap does not quote), so a
/// `--script-args` list may run over several words (`'user=a, pwd=b'`,
/// even `a=, -pass=b`): every word after it is also read as a list, which
/// can only over-mask (`--min-rate=1` has no secret-like key).
fn secret_ranges_with(spec: &CommandSpec, split_words: bool) -> Vec<Vec<std::ops::Range<usize>>> {
    let mut spans = arg_ranges_with(spec, split_words);
    for (slot, extra) in spans.iter_mut().zip(flag_secret_ranges(spec)) {
        if !extra.is_empty() {
            slot.extend(extra);
            slot.sort_by_key(|r| (r.start, r.end));
        }
    }
    spans
}

type Ranges = Vec<std::ops::Range<usize>>;

/// The argument masking every stored or shown form of a command shares
/// (QA-400; jobs and the ffuf import alike), on top of the per-word rules
/// of [`arg_ranges_with`]:
///
/// - every tool: a flag with its value joined (`-H=Name: v`, `--x=v`,
///   Go/GNU style) has its value read as the argument it stands for;
/// - ffuf (the program's file name is `ffuf`): a flag's value is masked
///   by what the flag takes ([`ffuf_value_ranges`]): `-b`/`-cookie`
///   whole, `-d`/`-data*` bodies by key, credential query keys of a URL;
///   `-H` headers by name as for any tool.
///
/// Per argument; sorted, may overlap the per-word ranges.
fn flag_secret_ranges(spec: &CommandSpec) -> Vec<Ranges> {
    let ffuf = spec
        .program
        .file_stem()
        .is_some_and(|n| n.eq_ignore_ascii_case("ffuf"));
    let shift = |rs: Ranges, by: usize| -> Ranges {
        rs.into_iter().map(|r| r.start + by..r.end + by).collect()
    };
    let mut out: Vec<Ranges> = vec![Vec::new(); spec.args.len()];
    let mut pending: Option<&str> = None;
    for (slot, a) in out.iter_mut().zip(&spec.args) {
        let prev = pending.take();
        if ffuf {
            if let Some((name, inline)) = crate::tools::ffuf_flag(a) {
                match inline {
                    None => pending = Some(name),
                    Some(v) => {
                        let at = a.len() - v.len();
                        slot.extend(shift(ffuf_value_ranges(name, v), at));
                        slot.extend(shift(value_ranges(v), at));
                    }
                }
                continue;
            }
            if let Some(name) = prev {
                slot.extend(ffuf_value_ranges(name, a));
                continue;
            }
        }
        if let Some((flag, v)) = joined_flag(a) {
            slot.extend(shift(value_ranges(v), flag.len() + 1));
        }
    }
    out
}

/// `-X=value` / `--flag=value`: the flag and its (non-empty) value.
fn joined_flag(a: &str) -> Option<(&str, &str)> {
    let (flag, value) = a.split_once('=')?;
    let name = flag.strip_prefix("--").or_else(|| flag.strip_prefix('-'))?;
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (ok && !value.is_empty()).then_some((flag, value))
}

/// The per-word ranges of `v` read as an argument of its own.
fn value_ranges(v: &str) -> Ranges {
    let spec = CommandSpec::new("x").args([v]);
    arg_ranges_with(&spec, false)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// What an ffuf flag's value hides (QA-350, QA-400): a cookie string
/// (`-b`, `-cookie`) whole; a body (`-d`, `-data*`) by key (`pass=…`),
/// or whole when it is JSON/XML or a bare word holding a credential-like
/// word; any other value's URL query by key (`?api_key=…`). Headers
/// (`-H`) are read by name with the per-word rules.
fn ffuf_value_ranges(name: &str, v: &str) -> Ranges {
    match name {
        "b" | "cookie" if !v.is_empty() => std::iter::once(0..v.len()).collect(),
        "d" | "data" | "data-ascii" | "data-binary" => {
            let t = v.trim_start().trim_start_matches(['\'', '"']);
            if t.starts_with(['{', '[', '<']) || !t.contains('=') {
                if nse_secret_key(v) {
                    std::iter::once(0..v.len()).collect()
                } else {
                    Vec::new()
                }
            } else {
                pair_ranges(v, 0)
            }
        }
        "H" => Vec::new(),
        _ => match v.find('?') {
            Some(q) => {
                let rest = v.get(q + 1..).unwrap_or_default();
                let end = rest.find('#').unwrap_or(rest.len());
                pair_ranges(rest.get(..end).unwrap_or_default(), q + 1)
            }
            None => Vec::new(),
        },
    }
}

/// In `k=v&…` (at `base` in its argument), the values of
/// credential-named keys ([`nse_secret_key`]).
fn pair_ranges(s: &str, base: usize) -> Ranges {
    let mut out = Vec::new();
    let mut at = base;
    for piece in s.split('&') {
        if let Some((k, v)) = piece.split_once('=') {
            if !v.is_empty() && nse_secret_key(k) {
                let start = at + k.len() + 1;
                out.push(start..at + piece.len());
            }
        }
        at += piece.len() + 1;
    }
    out
}

/// The per-word rules of [`secret_ranges_with`] (headers by name, URL
/// passwords, `password=`-style words, NSE lists).
fn arg_ranges_with(spec: &CommandSpec, split_words: bool) -> Vec<Ranges> {
    let mut spans: Vec<Vec<std::ops::Range<usize>>> = vec![Vec::new(); spec.args.len()];
    let mut whole_next = false;
    let mut in_list = false;
    for (i, a) in spec.args.iter().enumerate() {
        let mut ranges = Vec::new();
        if std::mem::take(&mut whole_next) && !a.is_empty() {
            ranges.push(0..a.len());
        }
        // `Name: value` with a credential header name.
        if let Some((n, v)) = a.split_once(':') {
            if crate::redact::secret_header_name(n) {
                let lead = v.len() - v.trim_start().len();
                let from = n.len() + 1 + lead;
                if from < a.len() {
                    ranges.push(from..a.len());
                }
            }
        }
        if let Some(r) = userinfo_password(a) {
            if !r.is_empty() {
                ranges.push(r);
            }
        }
        // `password=x`, `token=abc&…`, `--client-secret=x`, `Bearer x`.
        // ASCII lower-casing keeps byte offsets.
        let lower = a.to_ascii_lowercase();
        for w in SECRET_WORDS {
            let mut from = 0;
            while let Some(at) = lower.get(from..).and_then(|s| s.find(w)) {
                let end = from + at + w.len();
                from = end;
                let rest = lower.get(end..).unwrap_or("");
                // The value starts after the word's own `=`/space, or
                // after the next `=`/`:` that directly follows the name.
                let value_at = if w.ends_with('=') || w.ends_with(' ') {
                    Some(end)
                } else {
                    let name_len = rest
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                        .unwrap_or(rest.len());
                    match rest.as_bytes().get(name_len) {
                        Some(b'=' | b':') => Some(end + name_len + 1),
                        _ => None,
                    }
                };
                match value_at {
                    Some(v) => {
                        let tail = lower.get(v..).unwrap_or("");
                        let len = tail.find([',', '&', ';', ' ', '\t']).unwrap_or(tail.len());
                        if len > 0 {
                            ranges.push(v..v + len);
                        }
                    }
                    // `--password <value>`: the next argument is the value.
                    None if a.starts_with('-') && !a.contains('=') => whole_next = true,
                    // A bare word holding a secret (`mysecret123`): all of it.
                    None => ranges.push(0..a.len()),
                }
            }
        }
        // nmap `--script-args k=v,…` (QA, L1): the values of credential
        // keys (`smbpass`, `pass`, `creds.global`, `snmpcommunity`, …)
        // that the words above miss.
        if let Some(v) = a.strip_prefix("--script-args=") {
            let at = a.len() - v.len();
            ranges.extend(
                nse_secret_ranges(v)
                    .into_iter()
                    .map(|r| r.start + at..r.end + at),
            );
            in_list = split_words;
        } else if a == "--script-args" {
            in_list = split_words;
        } else if in_list || (i > 0 && spec.args.get(i - 1).is_some_and(|p| p == "--script-args")) {
            ranges.extend(nse_secret_ranges(a));
        }
        ranges.sort_by_key(|r| (r.start, r.end));
        if let Some(slot) = spans.get_mut(i) {
            *slot = ranges;
        }
    }
    spans
}

/// Parts of an nmap script-argument name whose value is a credential,
/// matched anywhere in the lower-cased key (`authpass`, `http-form-brute.
/// passvar`, `smbhash`, `snmpcommunity`, `creds.global`, `mysql.pwd`, …).
///
/// A deny-list of *fragments*, not of names (QA-200), was chosen over
/// keeping only allow-listed keys in clear: nmap ships ~600 scripts with
/// well over a thousand argument names (and users write their own), so an
/// allow-list would mask most of what makes a stored command readable
/// (`http-enum.basepath`, `dns-brute.domain`, `smbdomain`, `userdb`,
/// `vulns.showall`, …) in every job, Imports row and report. The
/// fragments cover every credential-bearing argument in nmap's NSE
/// documentation (`*pass*`, `*password*`, `*pwd*`, `*hash*`, `creds.*`,
/// `*community*`, `*key*`, `*token*`, `*secret*`, `*auth*`, `*cookie*`,
/// `*session*`) with room to spare; over-masking a harmless value
/// (`passdb`, `keyword`) costs little, a miss leaks a password.
const NSE_SECRET_FRAGMENTS: [&str; 13] = [
    "pass",
    "pwd",
    "pw",
    "secret",
    "token",
    "key",
    "hash",
    "cred",
    "auth",
    "community",
    "cookie",
    "session",
    "bearer",
];

/// Whole `.`/`-`/`_`-separated parts of a script-argument name that mark a
/// credential but are too short to match anywhere (`ike.psk`, `x.pin`).
const NSE_SECRET_PARTS: [&str; 4] = ["pin", "psk", "otp", "ntlm"];

/// Whether the value of the nmap script argument `key` is a credential
/// ([`NSE_SECRET_FRAGMENTS`], [`NSE_SECRET_PARTS`]). Case-insensitive;
/// quotes around the key (`'pwd=…`, shell quoting) are ignored.
pub(crate) fn nse_secret_key(key: &str) -> bool {
    let key = key
        .trim()
        .trim_matches(['\'', '"'])
        .trim()
        .to_ascii_lowercase();
    NSE_SECRET_FRAGMENTS.iter().any(|w| key.contains(w))
        || key
            .split(['.', '-', '_'])
            .any(|p| NSE_SECRET_PARTS.contains(&p))
}

/// The byte ranges of credential values in an nmap `--script-args` list
/// (`user=a,smbpass=b,creds.global={c:d}` → `b`, `{c:d}`): top-level
/// `,`-separated `key=value` pairs, with quotes and `{…}` tables kept
/// whole inside a value. A table under a harmless key is searched too
/// (`smb={user=a,pass=b}` → `b`), and a list wrapped in shell quotes
/// (`'user=a,pwd=b'`, as in an XML report's `args`) is read inside them.
fn nse_secret_ranges(list: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    nse_ranges_in(list, 0..list.len(), 0, &mut out);
    out.sort_by_key(|r| (r.start, r.end));
    out
}

/// How deep `{…}` tables are searched ([`nse_ranges_in`]); a deeper value
/// is masked whole when its key is secret, left alone otherwise.
const NSE_MAX_DEPTH: usize = 8;

/// [`nse_secret_ranges`] over `list[span]`, pushing into `out`.
fn nse_ranges_in(
    list: &str,
    span: std::ops::Range<usize>,
    level: usize,
    out: &mut Vec<std::ops::Range<usize>>,
) {
    let bytes = list.as_bytes();
    let (mut lo, mut hi) = (span.start, span.end.min(bytes.len()));
    // Shell quotes around the whole list.
    if hi >= lo + 2 {
        if let (Some(&a), Some(&b)) = (bytes.get(lo), bytes.get(hi - 1)) {
            if a == b && (a == b'\'' || a == b'"') {
                lo += 1;
                hi -= 1;
            }
        }
    }
    let mut start = lo;
    let mut depth = 0usize;
    let mut quote: Option<(u8, usize)> = None;
    // Whether this pair's `=` has been seen: a quote before it is shell
    // quoting around the pair, not part of a value.
    let mut in_value = false;
    for i in lo..=hi {
        let b = if i < hi { bytes.get(i).copied() } else { None };
        match (quote, b) {
            (Some((q, _)), Some(c)) => {
                if c == q {
                    quote = None;
                }
                continue;
            }
            (None, Some(b'=')) if depth == 0 => {
                in_value = true;
                continue;
            }
            (None, Some(c @ (b'"' | b'\''))) => {
                if in_value {
                    quote = Some((c, i));
                }
                continue;
            }
            (None, Some(b'{')) => {
                depth += 1;
                continue;
            }
            (None, Some(b'}')) => {
                depth = depth.saturating_sub(1);
                continue;
            }
            (None, Some(b',')) if depth == 0 => {}
            (_, None) => {}
            _ => continue,
        }
        // `list[start..end]` is one pair; an unclosed quote that is its
        // last byte is the shell's closing quote, not the value's.
        let end = match quote {
            Some((_, at)) if b.is_none() && at + 1 == i => at,
            _ => i,
        };
        if let Some(pair) = list.get(start..end) {
            if let Some((key, value)) = pair.split_once('=') {
                let lead = value.len() - value.trim_start().len();
                let from = start + key.len() + 1 + lead;
                if from < end {
                    if nse_secret_key(key) {
                        out.push(from..end);
                    } else if level < NSE_MAX_DEPTH {
                        let v = value.trim();
                        if v.starts_with('{') && v.ends_with('}') && v.len() >= 2 {
                            let v_at = from;
                            nse_ranges_in(list, v_at + 1..v_at + v.len() - 1, level + 1, out);
                        }
                    }
                }
            }
        }
        start = i + 1;
        in_value = false;
        quote = None;
    }
}

/// `text` with `ranges` (sorted, disjoint, on char boundaries or not)
/// replaced by [`REDACTED`]. A range that does not fall on character
/// boundaries masks the whole text.
fn mask(text: &str, ranges: &[std::ops::Range<usize>]) -> String {
    if ranges.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in ranges {
        let (Some(keep), true) = (text.get(at..r.start), text.is_char_boundary(r.end)) else {
            return REDACTED.to_owned();
        };
        out.push_str(keep);
        out.push_str(REDACTED);
        at = r.end;
    }
    out.push_str(text.get(at..).unwrap_or(""));
    out
}

/// `spec` with every inline secret masked ([`inline_secret_spans`]) and
/// the value of every secret-named environment variable replaced: the form
/// of a command that may be stored, logged or shown after the run.
pub fn redact_spec(spec: &CommandSpec) -> CommandSpec {
    let spans = inline_secret_spans(spec);
    let mut out = spec.clone();
    for (arg, ranges) in out.args.iter_mut().zip(&spans) {
        if !ranges.is_empty() {
            *arg = mask(arg, ranges);
        }
    }
    for (k, v) in &mut out.env {
        if secret_env_name(k) && !v.is_empty() {
            REDACTED.clone_into(v);
        }
    }
    out
}

/// The command line of `spec` safe to log or store ([`redact_spec`]).
pub fn redacted_command(spec: &CommandSpec) -> String {
    redact_spec(spec).to_string()
}

/// A command line already joined by spaces (nmap's `args="…"` in an XML
/// report) with its inline secrets masked like [`redact_spec`]: split on
/// white space, masked per word, rejoined with the original spacing.
pub fn redact_command_line(line: &str) -> String {
    let words: Vec<&str> = line.split_ascii_whitespace().collect();
    let Some((program, args)) = words.split_first() else {
        return line.to_owned();
    };
    let spec = CommandSpec::new(*program).args(args.iter().copied());
    let spans = merge_ranges(secret_ranges_with(&spec, true));
    if spans.iter().all(Vec::is_empty) {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    for (i, word) in words.iter().enumerate() {
        let Some(at) = rest.find(word) else {
            return REDACTED.to_owned();
        };
        out.push_str(rest.get(..at).unwrap_or_default());
        match i.checked_sub(1).and_then(|a| spans.get(a)) {
            Some(r) if !r.is_empty() => out.push_str(&mask(word, r)),
            _ => out.push_str(word),
        }
        rest = rest.get(at + word.len()..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

/// The inline secret values of `spec` long enough to scrub from free
/// text ([`MIN_SCRUB`]), longest first, as [`Redaction`]s replaced by
/// [`REDACTED`].
pub fn inline_redactions(spec: &CommandSpec) -> Vec<Redaction> {
    let mut out: Vec<Redaction> = Vec::new();
    let mut add = |s: &str| {
        if s.chars().count() >= MIN_SCRUB && !out.iter().any(|r| r.secret == s) {
            out.push(Redaction::inline(s));
        }
    };
    for (arg, ranges) in spec.args.iter().zip(secret_ranges(spec)) {
        for r in ranges {
            if let Some(s) = arg.get(r) {
                add(s);
            }
        }
    }
    for (k, v) in &spec.env {
        if secret_env_name(k) {
            add(v);
        }
    }
    // Longest first: `Bearer x` goes whole before `x` alone.
    out.sort_by_key(|r| std::cmp::Reverse(r.secret.len()));
    out
}

/// Replaces every secret in `text`, written in one piece or split by any
/// escape sequence, control or format character (QA-198; see
/// [`super::redact`]).
pub fn redact_str(text: &str, redactions: &[Redaction]) -> String {
    match String::from_utf8(super::redact::redact(text.as_bytes(), redactions)) {
        Ok(s) => s,
        // Spans start and end on a secret's own characters, so this stays
        // UTF-8; lossy only as a guard.
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// Replaces every secret in `bytes`, written in one piece or split by any
/// escape sequence, control or format character (`Canary-\x1b[0mP4ss`,
/// `CaN\x1b]0;x\x07aRy`, `Ca\u{200b}Na`): the whole span goes, whatever
/// is inside it ([`super::redact`]).
pub fn redact_bytes(bytes: &[u8], redactions: &[Redaction]) -> Vec<u8> {
    super::redact::redact(bytes, redactions)
}

/// Shortest start of a secret masked at the end of cut output
/// ([`redact_cut_tail`]).
pub const MIN_CUT_TAIL: usize = 3;

/// `bytes` (already [`redact_bytes`]ed) that were **cut** at a size cap:
/// when they end in the first [`MIN_CUT_TAIL`] or more bytes of a secret
/// (or of one of its encodings), as written or with escapes, controls and
/// format characters left out, that start is replaced too (from its first
/// byte on), so the cap never stores half a password.
pub fn redact_cut_tail(bytes: Vec<u8>, redactions: &[Redaction]) -> Vec<u8> {
    super::redact::redact_cut_tail(bytes, redactions, MIN_CUT_TAIL)
}

/// What a stored command can be re-run from: the spec as submitted (with
/// `{output_file}` unresolved). Only kept for jobs without secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSpec {
    /// Program.
    pub program: String,
    /// Arguments.
    pub args: Vec<String>,
    /// Extra environment.
    pub env: Vec<(String, String)>,
    /// `stdout`, `none` or `file:<path>`.
    pub output: String,
}

impl StoredSpec {
    /// The stored form of `spec`.
    pub fn of(spec: &CommandSpec) -> Self {
        Self {
            program: spec.program.to_string_lossy().into_owned(),
            args: spec.args.clone(),
            env: spec.env.clone(),
            output: match &spec.output {
                OutputSource::Stdout => "stdout".to_owned(),
                OutputSource::None => "none".to_owned(),
                OutputSource::File(p) => format!("file:{}", p.to_string_lossy()),
            },
        }
    }

    /// Back to a [`CommandSpec`].
    pub fn to_spec(&self) -> CommandSpec {
        let mut spec = CommandSpec::new(&self.program).args(self.args.iter().cloned());
        spec.env.clone_from(&self.env);
        spec.output = match self.output.as_str() {
            "stdout" => OutputSource::Stdout,
            "none" => OutputSource::None,
            other => match other.strip_prefix("file:") {
                Some(p) => OutputSource::File(p.into()),
                None => OutputSource::Stdout,
            },
        };
        spec
    }
}

/// One row of the Jobs table: a live job or a stored one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobSummary {
    /// Its id.
    pub id: JobId,
    /// The action or tool id.
    pub action_id: String,
    /// The action definition's version.
    pub action_version: u32,
    /// What the table calls it.
    pub label: String,
    /// The parser's tool id (`nmap`), or the program name.
    pub tool: String,
    /// The target as named by the user.
    pub target: String,
    /// The hosts it connects to.
    pub hosts: Vec<String>,
    /// Where it is.
    pub state: JobState,
    /// When it was submitted.
    pub queued: SystemTime,
    /// When the process started.
    pub started: Option<SystemTime>,
    /// When it ended.
    pub ended: Option<SystemTime>,
    /// Exit code, if it exited normally.
    pub exit_code: Option<i32>,
    /// Terminating signal, if killed by one.
    pub signal: Option<i32>,
    /// Whether it was killed for running past its timeout.
    pub timed_out: bool,
    /// The exact command, secrets replaced.
    pub display_command: String,
    /// The scope verdict it ran under.
    pub scope_decision: Decision,
    /// The override, if the user confirmed an out-of-scope run.
    pub scope_override: Option<ScopeOverride>,
    /// Number of parsed results.
    pub results: usize,
    /// Whether output was cut at a cap.
    pub truncated: bool,
    /// Why it failed: to start or to parse (local text), else the last line
    /// the tool wrote on stderr. Untrusted: render it escaped.
    pub error: Option<String>,
    /// Output lines so far.
    pub lines: u64,
    /// The asset host, if any.
    pub host_id: Option<HostId>,
    /// The asset service, if any.
    pub service_id: Option<ServiceId>,
    /// Whether it can be re-run (the command is kept; jobs with secrets
    /// are not re-runnable from storage).
    pub rerunnable: bool,
    /// What became of its output in the assets (L1: finished nmap jobs).
    pub import: Option<JobImport>,
    /// What became of its ffuf hits under its service (QA-203: the end
    /// toast counts what was kept), when it reported any.
    pub urls: Option<crate::assets::UrlTally>,
}

/// Longest refusal reason kept with a job (chars).
const MAX_IMPORT_REASON: usize = 1000;

/// What became of a finished nmap job's output in the project's assets
/// (L1), kept with the job (stored as JSON) so Jobs › Results can say it
/// after a restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobImport {
    /// Merged in as a new import.
    Imported {
        /// The import's row id.
        import_id: i64,
        /// Its name (`job #N nmap`).
        name: String,
        /// New hosts.
        hosts_new: u32,
        /// Hosts up in the scan.
        hosts_up: u32,
        /// Services the scan listed.
        services_seen: u32,
        /// Hosts and ports it could not represent.
        skipped: u32,
    },
    /// The same output was imported before.
    Duplicate {
        /// The earlier import's row id.
        import_id: i64,
        /// Its name.
        name: String,
    },
    /// Nothing was imported, and why (engine text; untrusted parts are
    /// escaped where shown).
    Refused {
        /// The reason, in full (capped).
        reason: String,
    },
    /// A non-nmap job's parsed results filed into the Map (playtest F4):
    /// ffuf URLs, subfinder names, sslscan and nxc results.
    Filed(MapFiled),
}

/// Most skipped origins a [`MapFiled`] names.
pub const MAX_FILED_ORIGINS: usize = crate::assets::MAX_NAMED_ORIGINS;

/// What a finished job's results became in the Map (playtest F4), kept
/// with the job ([`JobImport::Filed`]). Counts are of this filing: filing
/// the same job again finds what is already there (`hosts_new` 0).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapFiled {
    /// Distinct URLs filed under a service (new or updated).
    #[serde(default)]
    pub urls: u32,
    /// Services that got URLs or results.
    #[serde(default)]
    pub services: u32,
    /// Services added (a Jobs-form ffuf run's own target origin).
    #[serde(default)]
    pub services_new: u32,
    /// Host names filed (subfinder), new or already known.
    #[serde(default)]
    pub names: u32,
    /// Hosts added.
    #[serde(default)]
    pub hosts_new: u32,
    /// TLS results filed (sslscan).
    #[serde(default)]
    pub tls: u32,
    /// SMB results filed (nxc).
    #[serde(default)]
    pub smb: u32,
    /// Results not filed: invalid, over a cap, on an origin or host the
    /// job was not pointed at, or for a host:port the Map has no service
    /// for. They stay in the job's own results.
    #[serde(default)]
    pub skipped: u32,
    /// The origins or names behind [`Self::skipped`], the biggest first
    /// (at most [`MAX_FILED_ORIGINS`]).
    #[serde(default)]
    pub skipped_origins: Vec<crate::assets::OriginCount>,
    /// Where Show in Map goes: the first service or host filed.
    #[serde(default)]
    pub entry: Option<MapEntry>,
}

impl MapFiled {
    /// Whether anything went into the Map.
    pub fn filed_any(&self) -> bool {
        self.urls + self.names + self.tls + self.smb + self.services_new + self.hosts_new > 0
    }
}

/// A Map row a job's results went under (playtest F4): a host, or a
/// service on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapEntry {
    /// The host as the Map names it (a validated name or an address).
    pub host: String,
    /// The service's port, for a service.
    #[serde(default)]
    pub port: Option<u16>,
}

impl JobImport {
    /// From the import's result.
    pub fn of(result: &Result<crate::assets::ImportOutcome, String>) -> Self {
        use crate::assets::ImportOutcome;
        match result {
            Ok(ImportOutcome::Imported(r)) => {
                let c = &r.counts;
                Self::Imported {
                    import_id: r.id.0,
                    name: r.file_name.clone(),
                    hosts_new: c.hosts_new,
                    hosts_up: c.hosts_up(),
                    services_seen: c.services_seen,
                    skipped: c
                        .hosts_unaddressed
                        .saturating_add(c.hosts_zoned)
                        .saturating_add(c.ports_skipped),
                }
            }
            Ok(ImportOutcome::Duplicate(r)) => Self::Duplicate {
                import_id: r.id.0,
                name: r.file_name.clone(),
            },
            Err(e) => Self::Refused {
                reason: e.chars().take(MAX_IMPORT_REASON).collect(),
            },
        }
    }

    /// Whether nothing was imported because the output was refused.
    pub fn is_refused(&self) -> bool {
        matches!(self, Self::Refused { .. })
    }

    /// The import whose hosts Target › Services can show.
    pub fn import_id(&self) -> Option<i64> {
        match self {
            Self::Imported { import_id, .. } | Self::Duplicate { import_id, .. } => {
                Some(*import_id)
            }
            Self::Refused { .. } | Self::Filed(_) => None,
        }
    }

    /// What the job filed into the Map (playtest F4), if that is what
    /// this records.
    pub fn filed(&self) -> Option<&MapFiled> {
        match self {
            Self::Filed(f) => Some(f),
            _ => None,
        }
    }
}

impl JobSummary {
    /// Run time so far (`now` while running) or in total.
    pub fn duration(&self, now: SystemTime) -> Option<Duration> {
        let start = self.started?;
        let end = self.ended.unwrap_or(now);
        Some(end.duration_since(start).unwrap_or_default())
    }
}

/// A finished job as stored, with its output and results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    /// The table row.
    pub summary: JobSummary,
    /// `argv[0..]`, secrets replaced.
    pub argv_redacted: Vec<String>,
    /// The raw output the parser read (stdout or the output file), capped.
    pub output: Vec<u8>,
    /// The parsed results.
    pub parsed: Vec<Discovery>,
    /// For each result (same index): `Some(true)` when this job was the
    /// first to find it, `Some(false)` when the project had it before,
    /// `None` when that cannot be told. Empty means none can.
    pub fresh: Vec<Option<bool>>,
    /// The output lines, oldest first, capped.
    pub transcript: Vec<OutputLine>,
    /// The command to re-run, if kept.
    pub spec: Option<StoredSpec>,
}

/// Which stream a line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
    /// A note from hexe itself (`Exited with code 1`, `Timed out`).
    Info,
}

impl Stream {
    /// One-letter tag used in the stored transcript.
    pub fn tag(self) -> u8 {
        match self {
            Self::Stdout => b'o',
            Self::Stderr => b'e',
            Self::Info => b'i',
        }
    }

    /// Inverse of [`Self::tag`].
    pub fn from_tag(tag: u8) -> Self {
        match tag {
            b'e' => Self::Stderr,
            b'i' => Self::Info,
            _ => Self::Stdout,
        }
    }
}

/// One line of a job's output. The text is the tool's (untrusted):
/// render it escaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    /// Position in the job's output, from 0, without gaps.
    pub seq: u64,
    /// Which stream.
    pub stream: Stream,
    /// The line, without its terminator, secrets replaced.
    pub text: String,
}

/// The tail of a job's output ([`super::JobManager::output`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputPage {
    /// The lines kept, oldest first.
    pub lines: Vec<OutputLine>,
    /// Lines produced so far (the next line's `seq`).
    pub total: u64,
}

/// What the manager reports while jobs run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    /// A job was queued, started or finished (the full row).
    Changed(Box<JobSummary>),
    /// New output lines of a running job.
    Output {
        /// The job.
        id: JobId,
        /// The lines, in order.
        lines: Vec<OutputLine>,
    },
    /// A finished nmap job's output went into the project's assets (L1):
    /// sent after the job is stored and before its final
    /// [`Self::Changed`].
    Imported {
        /// The job.
        id: JobId,
        /// What the import did, or why nothing was imported (toast text).
        result: Result<crate::assets::ImportOutcome, String>,
    },
    /// A running job's line in progress changed (throttled; see
    /// [`super::progress`]).
    Live {
        /// The job.
        id: JobId,
        /// Its line and progress.
        live: super::progress::JobLive,
    },
}

/// Microseconds since the Unix epoch (saturating).
pub(crate) fn to_micros(t: SystemTime) -> i64 {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_micros()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_micros()).map_or(i64::MIN, |m| -m),
    }
}

/// Inverse of [`to_micros`].
pub(crate) fn from_micros(us: i64) -> SystemTime {
    let d = Duration::from_micros(us.unsigned_abs());
    if us >= 0 {
        SystemTime::UNIX_EPOCH
            .checked_add(d)
            .unwrap_or(SystemTime::UNIX_EPOCH)
    } else {
        SystemTime::UNIX_EPOCH
            .checked_sub(d)
            .unwrap_or(SystemTime::UNIX_EPOCH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> Vec<Redaction> {
        vec![Redaction {
            secret: "hunter2".into(),
            label: "admin".into(),
        }]
    }

    /// QA S6: output cut at the cap in the middle of a secret keeps no
    /// part of it; uncut tails and short accidental matches are left.
    #[test]
    fn a_secret_cut_at_the_cap_is_masked() {
        let r = secret();
        let cut = |s: &str| String::from_utf8(redact_cut_tail(s.as_bytes().to_vec(), &r));
        assert_eq!(cut("pw=hunt").ok().as_deref(), Some("pw=«cred:admin»"));
        assert_eq!(cut("pw=hunter").ok().as_deref(), Some("pw=«cred:admin»"));
        // Fewer than MIN_CUT_TAIL bytes: too likely to be anything.
        assert_eq!(cut("pw=hu").ok().as_deref(), Some("pw=hu"));
        assert_eq!(cut("no secret").ok().as_deref(), Some("no secret"));
        assert_eq!(cut("").ok().as_deref(), Some(""));
        assert_eq!(cut("hun").ok().as_deref(), Some("«cred:admin»"));
    }

    #[test]
    fn secrets_are_replaced_everywhere() {
        let spec = CommandSpec::new("nxc").args(["smb", "10.0.0.1", "-p", "hunter2"]);
        let mut meta = JobMeta::new(
            "smb.info",
            "nxc",
            "10.0.0.1",
            vec!["10.0.0.1".into()],
            JobScope::allowed(),
        );
        meta.redactions = secret();
        let req = JobRequest::new(spec, meta);
        assert_eq!(req.display_command(), "nxc smb 10.0.0.1 -p «cred:admin»");
        assert_eq!(req.argv_redacted()[4], "«cred:admin»");
        assert_eq!(
            redact_bytes(b"u:hunter2 hunter2x", &secret()),
            "u:«cred:admin» «cred:admin»x".as_bytes()
        );
        assert!(!format!("{:?}", secret()).contains("hunter2"));
        // An empty secret replaces nothing.
        let empty = [Redaction {
            secret: String::new(),
            label: "x".into(),
        }];
        assert_eq!(redact_str("abc", &empty), "abc");
        assert_eq!(redact_bytes(b"abc", &empty), b"abc");
    }

    /// L2 QA: a secret split by colour codes is masked in raw bytes too,
    /// the escapes inside it with it; escapes around it stay.
    #[test]
    fn secrets_split_by_terminal_escapes_are_replaced() {
        let out = redact_bytes(b"\x1b[1mu:hun\x1b[0mter\x1b[31m2\x1b[0m!", &secret());
        assert_eq!(out, "\x1b[1mu:«cred:admin»\x1b[0m!".as_bytes());
        let out = redact_bytes(b"a hunter2 b hu\x1b[2Knter2", &secret());
        assert_eq!(out, "a «cred:admin» b «cred:admin»".as_bytes());
        // A lone ESC splits it too (QA-206).
        let out = redact_bytes(b"hun\x1bter2", &secret());
        assert_eq!(out, "«cred:admin»".as_bytes());
    }

    #[test]
    fn scope_permits_only_allowed_or_overridden() {
        assert!(JobScope::allowed().permits());
        let mut s = JobScope {
            decision: Decision::NeedsConfirmation,
            overridden: None,
        };
        assert!(!s.permits());
        s.overridden = Some(ScopeOverride::now("confirmed"));
        assert!(s.permits());
        s.decision = Decision::Denied;
        assert!(!s.permits(), "an override never lifts a denial");
        for d in [
            Decision::Allowed,
            Decision::NeedsConfirmation,
            Decision::Denied,
        ] {
            assert_eq!(parse_decision(decision_str(d)), Some(d));
        }
        for st in JobState::ALL {
            assert_eq!(JobState::parse(st.as_str()), Some(st));
        }
    }

    #[test]
    fn inline_secrets_are_recognised() {
        let s = |args: &[&str]| CommandSpec::new("ffuf").args(args.iter().copied());
        for secret in [
            s(&["-H", "Authorization: Bearer abc"]),
            s(&["-H", "cookie: sid=1"]),
            s(&["-H", "X-Api-Key: k"]),
            s(&["-u", "https://admin:hunter2@a.test/FUZZ"]),
            s(&["--script-args", "http.password=x"]),
            s(&["-d", "token=abc"]),
        ] {
            assert!(looks_secret(&secret), "{secret}");
        }
        let mut env = s(&[]);
        env.env.push(("PDCP_API_KEY".into(), "k".into()));
        assert!(looks_secret(&env));
        for plain in [
            s(&["-u", "https://a.test/FUZZ", "-w", "/w/common.txt"]),
            s(&["-H", "X-Forwarded-For: 1.2.3.4"]),
            s(&["-u", "https://user@a.test/"]),
            CommandSpec::new("nmap").args(["-sV", "-oX", "-", "10.0.0.1"]),
            CommandSpec::new("nmap").args(["--script-args", "http.useragent=x,user=y"]),
        ] {
            assert!(!looks_secret(&plain), "{plain}");
        }
    }

    /// QA-152: what is stored or logged masks the secret value and keeps
    /// the header name, the flag and the URL readable.
    /// QA (L1): an XML report's own `args` (a file import) is masked the
    /// same way, keeping its spacing; a plain one is left alone.
    #[test]
    fn joined_command_lines_are_masked() {
        assert_eq!(
            redact_command_line("nmap  -sV --script-args user=a,pass=hunter2 -oX x.xml 10.0.0.1"),
            "nmap  -sV --script-args user=a,pass=«redacted» -oX x.xml 10.0.0.1"
        );
        assert_eq!(
            redact_command_line("nmap --script-args=smbpass=Hunter2 -p 445 h"),
            "nmap --script-args=smbpass=«redacted» -p 445 h"
        );
        let plain = "nmap -sV -oX - 10.0.0.1";
        assert_eq!(redact_command_line(plain), plain);
        assert_eq!(redact_command_line(""), "");
        assert_eq!(redact_command_line("   "), "   ");
        // Odd input never panics.
        let _ = redact_command_line("nmap --script-args pass=\u{e9}\u{301},x=\"");
    }

    #[test]
    fn inline_secrets_are_masked_in_every_stored_form() {
        let s = |args: &[&str]| CommandSpec::new("ffuf").args(args.iter().copied());
        let cases: &[(&[&str], &[&str])] = &[
            (
                &["-H", "Authorization: Bearer X", "http://a.test/"],
                &["-H", "Authorization: «redacted»", "http://a.test/"],
            ),
            (&["-H", "cookie:sid=1"], &["-H", "cookie:«redacted»"]),
            (
                &["-u", "https://admin:hunter2@a.test/FUZZ"],
                &["-u", "https://admin:«redacted»@a.test/FUZZ"],
            ),
            (
                &["--script-args", "http.password=x,user=y"],
                &["--script-args", "http.password=«redacted»,user=y"],
            ),
            (
                &["-u", "https://a.test/?token=abc&q=1"],
                &["-u", "https://a.test/?token=«redacted»&q=1"],
            ),
            (
                &["--password", "hunter2", "-v"],
                &["--password", "«redacted»", "-v"],
            ),
            (&["--client-secret=s3cr3t"], &["--client-secret=«redacted»"]),
            // QA (L1): nmap script-args credentials the generic words miss;
            // the import record keeps this command line.
            (
                &["--script-args", "user=admin,pass=hunter2"],
                &["--script-args", "user=admin,pass=«redacted»"],
            ),
            (
                &["--script-args=smbuser=a,smbpass=Hunter2,smbhash=aad3b4"],
                &["--script-args=smbuser=a,smbpass=«redacted»,smbhash=«redacted»"],
            ),
            (
                &[
                    "--script-args",
                    "creds.global='root:t,oor',snmpcommunity=private,ssh.privatekey={a=b,c}",
                ],
                &[
                    "--script-args",
                    "creds.global=«redacted»,snmpcommunity=«redacted»,ssh.privatekey=«redacted»",
                ],
            ),
        ];
        for (args, want) in cases {
            let spec = s(args);
            assert!(looks_secret(&spec), "{spec}");
            assert_eq!(redact_spec(&spec).args, *want, "{spec}");
        }
        let mut env = s(&["-u", "https://a.test/FUZZ"]);
        env.env.push(("PDCP_API_KEY".into(), "k-123".into()));
        env.env.push(("LANG".into(), "C".into()));
        let shown = redacted_command(&env);
        assert!(!shown.contains("k-123"), "{shown}");
        assert!(shown.contains("LANG=C"), "{shown}");
        // A plain command is unchanged.
        let plain = s(&[
            "-u",
            "https://a.test/FUZZ",
            "-H",
            "X-Forwarded-For: 1.2.3.4",
        ]);
        assert_eq!(redact_spec(&plain), plain);

        let mut req = JobRequest::new(
            s(&["-H", "Authorization: Bearer CANARY-9f3", "http://a.test/"]),
            JobMeta::new(
                "t",
                "t",
                "a.test",
                vec!["a.test".into()],
                JobScope::allowed(),
            ),
        );
        req.redact_inline_secrets();
        req.redact_inline_secrets();
        assert_eq!(req.meta.redactions.len(), 2, "{:?}", req.meta.redactions);
        for stored in [req.display_command(), req.argv_redacted().join(" ")] {
            assert!(!stored.contains("CANARY"), "{stored}");
            assert!(stored.contains("Authorization: «redacted»"), "{stored}");
        }
        assert!(req.confirm_command().contains("Bearer CANARY-9f3"));
        assert_eq!(
            redact_str("echo Bearer CANARY-9f3 / CANARY-9f3", &req.meta.redactions),
            "echo «redacted» / «redacted»"
        );
        // Values shorter than MIN_SCRUB are masked in the argv only.
        assert!(inline_redactions(&s(&["-H", "Cookie: a"])).is_empty());
    }

    #[test]
    fn vet_rechecks_hosts_fuzz_and_retargeting() {
        use crate::tools::{AlwaysAllow, AlwaysConfirm};
        let mut req = JobRequest::new(
            CommandSpec::new("ffuf").args(["-u", "https://a.test/FUZZ"]),
            JobMeta::new(
                "ffuf",
                "ffuf",
                "https://a.test/FUZZ",
                vec!["a.test".into()],
                JobScope::allowed(),
            ),
        );
        assert_eq!(vet(&req, &AlwaysAllow), Decision::Allowed);
        assert_eq!(vet(&req, &AlwaysConfirm), Decision::NeedsConfirmation);
        req.spec.args.extend(["-x".into(), "http://p:1".into()]);
        assert_eq!(vet(&req, &AlwaysAllow), Decision::NeedsConfirmation);
        req.meta.target = "https://FUZZ.a.test/".into();
        assert_eq!(vet(&req, &AlwaysAllow), Decision::Denied);
    }

    /// L11b: hexe's own `-replay-proxy {recorder}` is skipped by `vet`
    /// (`user_args` drops a well-formed recorder), while a user-typed
    /// `-replay-proxy` still retargets the run.
    #[test]
    fn vet_skips_the_recorder_but_not_a_user_replay_proxy() {
        use crate::tools::AlwaysAllow;
        // The recorder is hexe's: `-replay-proxy {recorder}` at the end.
        let mut spec =
            CommandSpec::new("ffuf").args(["-u", "https://a.test/FUZZ", "-replay-proxy", RECORDER]);
        let flag = 2;
        let mut req = JobRequest::new(
            spec.clone(),
            JobMeta::new(
                "ffuf",
                "ffuf",
                "https://a.test/FUZZ",
                vec!["a.test".into()],
                JobScope::allowed(),
            ),
        );
        req.meta.recorder = Some(JobRecorder {
            arg: flag + 1,
            generated: vec![flag, flag + 1],
            scheme: crate::net::Scheme::Https,
            host: "a.test".into(),
            port: 443,
        });
        assert!(req
            .meta
            .recorder
            .as_ref()
            .unwrap()
            .well_formed(&req.spec.args));
        // user_args hides hexe's `-replay-proxy {recorder}`, so it is not
        // counted as retargeting: the run stays plainly in scope.
        assert!(!req.user_args().iter().any(|a| a == RECORDER));
        assert_eq!(vet(&req, &AlwaysAllow), Decision::Allowed);

        // A user-typed `-replay-proxy` (not hexe's exact shape) is NOT
        // skipped: it retargets, so the verdict needs confirmation.
        spec.args
            .extend(["-replay-proxy".into(), "http://evil:9".into()]);
        req.spec = spec;
        // The recorder's indices no longer match hexe's shape → not skipped.
        assert!(req
            .user_args()
            .windows(2)
            .any(|w| w[0] == "-replay-proxy" && w[1] == "http://evil:9"));
        assert_eq!(vet(&req, &AlwaysAllow), Decision::NeedsConfirmation);
    }

    /// L11b: the recorder marker is masked in everything stored and shown
    /// (`«live recorder»`), never the raw `{recorder}` nor a URL.
    #[test]
    fn recorder_marker_is_shown_not_leaked() {
        let mut req = JobRequest::new(
            CommandSpec::new("ffuf").args(["-u", "https://a.test/FUZZ", "-replay-proxy", RECORDER]),
            JobMeta::new(
                "ffuf",
                "ffuf",
                "https://a.test/FUZZ",
                vec!["a.test".into()],
                JobScope::allowed(),
            ),
        );
        req.meta.recorder = Some(JobRecorder {
            arg: 3,
            generated: vec![2, 3],
            scheme: crate::net::Scheme::Https,
            host: "a.test".into(),
            port: 443,
        });
        for stored in [req.display_command(), req.argv_redacted().join(" ")] {
            assert!(stored.contains(RECORDER_SHOWN), "{stored}");
            assert!(!stored.contains(RECORDER), "{stored}");
        }
        // A live run carries hexe's marker and is never kept for re-runs.
        assert!(req.carries_secrets());
    }

    #[test]
    fn stored_spec_round_trips() {
        let mut spec = CommandSpec::new("ffuf").args(["-o", OUTPUT_FILE]);
        spec.output = OutputSource::File(OUTPUT_FILE.into());
        spec.env.push(("LANG".into(), "C".into()));
        assert_eq!(StoredSpec::of(&spec).to_spec(), spec);
        let spec = CommandSpec::new("nmap");
        assert_eq!(StoredSpec::of(&spec).to_spec(), spec);
    }

    /// QA-204: an import records the program by its file name; the job's
    /// own command keeps the path. Secrets are masked in both.
    #[test]
    fn import_command_names_the_program() {
        let spec = CommandSpec::new("/opt/tools/bin/nmap").args([
            "-Pn",
            "-sV",
            "--script-args",
            "user=admin,pass=Hunter2Zq",
            "10.0.0.1",
        ]);
        let req = JobRequest::new(
            spec,
            JobMeta::new("a", "nmap", "10.0.0.1", Vec::new(), JobScope::allowed()),
        );
        assert_eq!(
            req.import_command(),
            "nmap -Pn -sV --script-args 'user=admin,pass=«redacted»' 10.0.0.1"
        );
        assert!(req.display_command().starts_with("/opt/tools/bin/nmap -Pn"));
        let bare = JobRequest::new(
            CommandSpec::new("nmap").arg("-sV"),
            JobMeta::new("a", "nmap", "h", Vec::new(), JobScope::allowed()),
        );
        assert_eq!(bare.import_command(), "nmap -sV");
    }

    /// QA-200: any script argument whose name holds a credential word is
    /// masked, whatever its prefix, also inside shell quotes (an XML
    /// report's `args`), split over several words, and in `{…}` tables.
    #[test]
    fn nse_script_args_mask_every_credential_like_key() {
        for (line, want) in [
            (
                "nmap --script-args 'user=root,pwd=QAKn' 127.0.0.1",
                "nmap --script-args 'user=root,pwd=«redacted»' 127.0.0.1",
            ),
            (
                "nmap --script-args 'http-aspnet-debug.path=/x,authpass=QAKr' h",
                "nmap --script-args 'http-aspnet-debug.path=/x,authpass=«redacted»' h",
            ),
            (
                "nmap --script-args=\"http-form-brute.passvar=pw,user=a\" h",
                "nmap --script-args=\"http-form-brute.passvar=«redacted»,user=a\" h",
            ),
            (
                "nmap --script-args 'user=a, SMBPWD=Zz9q' h",
                "nmap --script-args 'user=a, SMBPWD=«redacted»' h",
            ),
            (
                "nmap --script-args smb={user=a,pass=Zq1x},ike.psk=K3y9 h",
                "nmap --script-args smb={user=a,pass=«redacted»},ike.psk=«redacted» h",
            ),
            (
                "nmap --script-args http.cookie=sid=1,x.session=s,y.bearer=b h",
                "nmap --script-args http.cookie=«redacted»,x.session=«redacted»,y.bearer=«redacted» h",
            ),
        ] {
            assert_eq!(redact_command_line(line), want, "{line}");
        }
        // The argv form (a job's command and display command).
        let spec = CommandSpec::new("nmap").args([
            "--script-args",
            "user=root,pwd=QAKn,authpass=QAKr,http-form-brute.passvar=QApv",
            "h",
        ]);
        let shown = redacted_command(&spec);
        for s in ["QAKn", "QAKr", "QApv"] {
            assert!(!shown.contains(s), "{shown}");
        }
        assert!(looks_secret(&spec));
        let scrub: Vec<String> = inline_redactions(&spec)
            .into_iter()
            .map(|r| r.secret.clone())
            .collect();
        for s in ["QAKn", "QAKr", "QApv"] {
            assert!(scrub.iter().any(|x| x == s), "{scrub:?}");
        }
        // Harmless keys stay readable.
        let plain = "nmap --script-args http.useragent=x,user=y,http-enum.basepath=/a h";
        assert_eq!(redact_command_line(plain), plain);
        for k in [
            "pwd",
            "AuthPass",
            "http-form-brute.passvar",
            "smbhash",
            "x.pin",
            "creds.global",
            "'pwd",
        ] {
            assert!(nse_secret_key(k), "{k}");
        }
        for k in [
            "user",
            "http.useragent",
            "ping",
            "smbdomain",
            "vulns.showall",
        ] {
            assert!(!nse_secret_key(k), "{k}");
        }
    }

    proptest::proptest! {
        /// QA-200: a value under a secret-like key never survives, in the
        /// argv form or a joined (optionally shell-quoted) command line.
        #[test]
        fn nse_secret_values_never_survive(
            pre in "[a-z]{0,6}[.\\-]?",
            word in proptest::sample::select(NSE_SECRET_FRAGMENTS.to_vec()),
            post in "[a-z]{0,4}",
            upper in proptest::bool::ANY,
            value in "QZ[A-Za-z0-9!@#%^*()/:;+]{3,12}",
            before in proptest::collection::vec("[a-y]{1,6}=[a-y0-9/.]{0,6}", 0..3),
            after in proptest::collection::vec("[a-y]{1,6}=[a-y0-9/.]{0,6}", 0..3),
            quote in proptest::sample::select(vec!["", "'", "\""]),
            spaced in proptest::bool::ANY,
            eq_form in proptest::bool::ANY,
        ) {
            let mut key = format!("{pre}{word}{post}");
            if upper {
                key = key.to_ascii_uppercase();
            }
            let mut pairs = before.clone();
            pairs.push(format!("{key}={value}"));
            pairs.extend(after.iter().cloned());
            let list = pairs.join(if spaced { ", " } else { "," });
            let spec_list = pairs.join(",");
            let spec = if eq_form {
                CommandSpec::new("nmap").args([format!("--script-args={spec_list}"), "h".into()])
            } else {
                CommandSpec::new("nmap").args(["--script-args".into(), spec_list, "h".to_owned()])
            };
            proptest::prop_assert!(!redacted_command(&spec).contains(&value));
            let line = if eq_form {
                format!("nmap --script-args={quote}{list}{quote} -p 1 h")
            } else {
                format!("nmap --script-args {quote}{list}{quote} -p 1 h")
            };
            let out = redact_command_line(&line);
            proptest::prop_assert!(!out.contains(&value), "{} -> {}", line, out);
        }
    }
}
