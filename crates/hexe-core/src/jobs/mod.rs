//! Jobs (S4): external tools run in the background, limited, persisted.
//!
//! A [`JobRequest`] is a [`CommandSpec`](crate::tools::CommandSpec) plus
//! [`JobMeta`] (what action it is, the target, the hosts it connects to,
//! the scope verdict it was vetted under, the asset it is about, the
//! parser for its output and any secrets to scrub). [`JobManager::submit`]
//! queues it; the manager runs it when the limits allow and stores the
//! result in the project's `assets.sqlite` (`jobs` table).
//!
//! # Scheduling
//!
//! Queued jobs start first-in first-out while fewer than
//! [`JobsConfig::max_concurrent`] run in total, fewer than
//! [`JobsConfig::per_host_concurrent`] run against each of the job's
//! hosts, and at least [`JobsConfig::per_host_min_interval`] has passed
//! since the last start against each of them. A job whose host is busy is
//! skipped, not waited for, so other hosts keep moving. States:
//! [`JobState::Queued`] → `Running` → `Done` / `Failed` / `Cancelled`
//! (`Interrupted`: found queued or running from an earlier session).
//!
//! # Processes (G4+)
//!
//! Every job runs in its **own process group** with stdin closed; cancel
//! sends `SIGTERM` to the group and `SIGKILL` after
//! [`JobsConfig::kill_grace`]; a timeout ([`JobMeta::timeout`], else
//! [`JobsConfig::timeout`]) does the same and marks the job failed. Its
//! working directory is a **private 0700 temp dir** holding
//! `{output_file}` ([`OUTPUT_FILE`]), deleted once the result is stored.
//! The inherited environment loses `HTTP(S)_PROXY`, `ALL_PROXY`,
//! `NO_PROXY` (both spellings, [`crate::tools::PROXY_ENV_VARS`]) unless
//! [`JobMeta::inherit_proxy_env`] is set. No shell is ever involved.
//! nxc (and any job with [`JobMeta::private_home`]) runs with `HOME` and
//! `NXC_PATH` inside that directory ([`isolates_home`]), so its state
//! never lands in the user's `~/.nxc`; `PYTHONUSERBASE` keeps pointing at
//! the real `~/.local` so a `pip --user` install still imports.
//!
//! A process that leaves the group (`setsid`, a daemonising tool) is not
//! reached by the group signal; on Linux the runner sweeps `/proc` for
//! the job's token when the job ends (cancel, timeout, exit, quit) and
//! kills what it finds — except processes that `exec` with a cleared
//! environment or run as another user (see `tools::runner`, "Escaping the
//! group"). [`JobManager::shutdown`] gives `SIGTERM` two thirds of its
//! bound, then sends `SIGKILL` whatever the grace, so quitting is bounded.
//! The directory is created 0700 by its `mkdir` and removed without
//! following symlinks the tool may have planted.
//!
//! # Scope and secrets
//!
//! [`JobManager::submit_vetted`] re-checks a request against the scope as
//! it is at submit ([`vet`]: hosts, `FUZZ` in the authority, retargeting
//! arguments such as ffuf `-x`/`-H Host:`/a second `-u`); the engine
//! submits only through it, also for re-runs. Overrides are logged
//! (`warn`) and stored. A command is kept for re-runs only if it declares
//! no [`JobMeta::redactions`] and [`looks_secret`] finds no inline
//! credential (auth/cookie headers, `user:pass@`, `password=`, secret-
//! named env vars). Redaction is per line, so a secret split by the
//! runner's 64 KiB line cap is not caught across the split.
//!
//! # Output
//!
//! Output lines are read as they come by the job's own task (the tool is
//! never stalled by a slow UI), scrubbed of secrets, kept in a bounded
//! [`scrollback`](JobsConfig::scrollback_lines) and announced as
//! [`JobEvent::Output`] on a bounded broadcast
//! ([`JobManager::subscribe`]); a subscriber that lags re-lists. Text is
//! the tool's and untrusted: render it escaped.
//!
//! Lines are cleaned for display (L2): a `\r` starts the line over (the
//! runner keeps what a terminal would show) and CSI sequences (colours,
//! clear-line) are removed ([`crate::tools::term`]); other control bytes
//! stay for the escape model. A line redrawn in place without `\n` (ffuf's
//! progress) is announced as [`JobEvent::Live`] at most every
//! [`LIVE_INTERVAL`], with its progress parsed when it reads like ffuf's
//! ([`parse_progress`]). The raw output a parser reads is stored as the
//! tool wrote it.
//!
//! # Storage
//!
//! The row is inserted when the job is queued and completed in one
//! statement when it ends: redacted argv and display command, times, exit
//! code or signal, the cancelled and timed-out flags, the scope decision
//! and any override (who, when, why), the **raw output** the parser read
//! (stdout or the output file, capped at [`JobsConfig::output_cap`]), the
//! output lines ([`JobsConfig::transcript_cap`]), both **zstd-compressed**
//! with the pure-Rust `ruzstd` encoder (stored raw if that fails), the
//! parsed results as JSON ([`crate::tools::Discovery`]), a truncated flag
//! and the links to the host and service. The command is kept for re-runs
//! only when it carries no secrets.
//!
//! # Secrets
//!
//! A command with declared secrets ([`JobMeta::redactions`], S6) or one
//! that [`looks_secret`] (an `Authorization:`/`Cookie:` header, a URL
//! password, `password=…`, a secret-named env var) is never stored in
//! clear: the argv and display command mask the values
//! ([`redact_spec`]: `Authorization: «redacted»`, the header name kept),
//! and inline values of at least [`MIN_SCRUB`] characters are also
//! scrubbed from output lines, the raw output, results and errors
//! ([`JobRequest::redact_inline_secrets`]). Logs use
//! [`redacted_command`]. Only the run confirmation shows the command
//! unmasked ([`JobRequest::confirm_command`]). The heuristic can miss a
//! secret it does not recognise (`-p hunter2`): declare those.
//!
//! # From the action registry (S3)
//!
//! A `PreparedAction` (the action's `CommandSpec` from its template with
//! `{output_file}` left literal, plus action id/version, target label,
//! connected hosts, `host_id`/`service_id`, the scope verdict with any
//! per-run override, the output parser, secrets and `timeout_secs`) maps
//! onto [`JobRequest::new`]`(spec, JobMeta { .. })` field by field.

pub(crate) mod blob;
mod manager;
mod model;
mod plugin_tool;
mod progress;
pub(crate) mod redact;
mod scrollback;

pub use manager::{JobError, JobManager, JobsConfig, EVENT_CAPACITY};
pub use model::{
    decision_str, inline_redactions, inline_secret_spans, isolates_home, looks_secret,
    parse_decision, redact_bytes, redact_command_line, redact_cut_tail, redact_spec, redact_str,
    redacted_command, vet, vet_hosts, BoxFuture, JobCollect, JobEvent, JobId, JobImport, JobMeta,
    JobRecord, JobRecorder, JobRequest, JobScope, JobSecret, JobSession, JobState, JobSummary,
    LiveRecorder, MapEntry, MapFiled, OutputLine, OutputPage, RecorderFactory, Redaction,
    ScopeOverride, StoredSpec, Stream, MAX_FILED_ORIGINS, MIN_SCRUB, OUTPUT_FILE, RECORDER,
    RECORDER_SHOWN, REDACTED, REQUEST_FILE,
};
pub(crate) use model::{from_micros, nse_secret_key, to_micros};
pub use plugin_tool::{PluginToolError, PluginToolJob, PluginToolOutcome, PluginToolRequest};
pub use progress::{parse_progress, JobLive, JobPhase, JobProgress, LIVE_INTERVAL, LIVE_MAX_CHARS};
pub use scrollback::{Scrollback, MAX_SCROLLBACK_BYTES};
