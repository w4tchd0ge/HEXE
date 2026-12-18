//! Service actions (S3): which external tools hexe offers to run against
//! an imported service, and the gate every such run passes.
//!
//! An [`ActionDef`] names a tool, a [`ServiceMatch`] (service names with
//! `ssl/` semantics, ports and ranges, protocol, TLS), a class
//! ([`ActionClass`]: passive, active, intrusive) and an argument
//! [`Template`]. The built-ins live in `assets/actions.default.toml`
//! ([`DEFAULT_ACTIONS_TOML`]); users add `[[actions]]` to `config.toml`
//! ([`ActionRegistry::load`], errors with `line:column`).
//!
//! # The API for the UI (S2) and the job runner (S4)
//!
//! - [`ActionRegistry::actions_for`]`(service, host, env)` →
//!   `Vec<`[`ActionEntry`]`>`: the "Run ▸" rows, grouped by class, each with
//!   its tool's [`Availability`] (path, version, or an install hint) and a
//!   `blocked_reason` for disabled rows.
//! - [`ActionRegistry::prepare`]`(id, host, service, env)` →
//!   [`PreparedAction`] (exact argv, display command, scope verdict) or
//!   [`Blocked`] with a [`BlockReason`]. Nothing is spawned.
//! - [`PreparedAction::approve`]`(`[`Approval`]`)` → [`ApprovedAction`]:
//!   checks the confirmations the run needs (first-run command confirm,
//!   scope override) and logs an override.
//!   [`ApprovedAction::job_request`] turns it into the S4
//!   [`JobRequest`](crate::jobs::JobRequest) (the vetted `CommandSpec`
//!   unchanged, `{output_file}` left literal for the job manager);
//!   [`ApprovedAction::spawn_with`] hands the spec to any other runner.
//!   [`ApprovedAction::recheck_scope`] runs once more against the live
//!   scope right before the job is queued (it may have changed while the
//!   confirmation was open).
//! - [`PreparedAction::unresolved_name`] / [`PreparedAction::with_resolved`]:
//!   a host without an address is checked by name in [`prepare`]; the
//!   engine resolves the name (async, bounded) and adds the addresses as
//!   scope targets before anything is shown or run.
//! - [`TrustedActions`]: "Don't ask again for this action in this project",
//!   keyed by [`PreparedAction::trust_key`] (definition fingerprint,
//!   resolved program, wordlist path) and kept machine-local in the
//!   [`TrustStore`] per project id and path, never in the project folder
//!   (PT-L3.0: a received project starts with none).
//!
//! # Safety rules
//!
//! No shell, ever: one template element is one argv entry. Every value is
//! validated with [`crate::assets::validate`] (and [`guard`]) before any
//! substitution, using the validators' returned value only; a failing
//! value blocks the action with a reason. Scope is checked on the address
//! connected to and on any hostname argument ([`crate::scope::check_tool_target`]):
//! `Denied` blocks, `NeedsConfirmation` needs a per-run [`ScopeOverride`].
//! Intrusive actions always confirm; none is built in. See
//! `docs/design/target-overhaul.md` §4 and §7 and `docs/CONFIG.md`.

//!
//! # Credentials (S6)
//!
//! An action that uses `{creds.user}`, `{creds.domain}`, `{creds.file}`,
//! `{creds.password}` (only with `secret_in_argv = true`) or sets
//! `secret_env` needs a stored credential ([`crate::creds`]). Its menu row
//! lists the project's credentials ([`ActionEntry::credentials`], those
//! hinted for the host first); [`PrepareEnv::creds`] carries the one
//! picked, and [`PreparedAction::credential`] says where its secret goes.
//! The secret stays out of the [`PreparedAction`]: the engine reads it
//! from the keychain after approval and attaches it
//! ([`ApprovedAction::job_request_with_secret`]). The trust key includes
//! the credential id, and a `secret_in_argv` run always asks and warns.
//!
//! # Scan with nmap (L9)
//!
//! [`scan`]: four built-in nmap profiles ([`SCAN_PROFILES`]) on the
//! scope's include hosts ([`scope_targets`]), typed targets or one host
//! ([`host_targets`]), built and scope-checked by [`prepare_scan`] into a
//! job whose report the job manager imports (L1).
//!
//! # One action on many services (L10)
//!
//! [`batch`]: the actions a batch may run ([`batch_choices`], never an
//! intrusive or credential one, [`BatchRefusal`]) and a [`BatchPlan`] of
//! per-service preparations split into runs and skipped services (no
//! scope override in a batch).
//!
//! # HTTP(S) actions (S5)
//!
//! [`example_request`] builds "Send example request to Recast" (a
//! `GET /` with the right scheme, `Host` and port, from validated values
//! only; nothing is sent). ffuf and sslscan run as registry actions; their
//! output is parsed strictly (`tools::parse_ffuf_json`,
//! `tools::parse_sslscan_xml`) and filed under the service by the asset
//! store. [`plan_replay`] / [`replay`] request ffuf hits again through
//! hexe's own client into history, scope-checked per URL (twice) and
//! paced; the UI offers it behind a confirmation.

pub mod batch;
mod def;
mod edit_rules;
mod edits;
mod example;
pub mod forms;
mod job;
pub mod options;
mod prepare;
mod registry;
pub mod replay;
pub mod scan;
pub mod session;
mod template;
pub mod trust;
pub mod trust_store;
pub mod wordlists;

pub use batch::{
    batch_choices, BatchChoice, BatchItem, BatchPlan, BatchRefusal, BatchSkip, SkipWhy, MAX_BATCH,
};
pub use def::{
    parse_actions, service_is_tls, ActionClass, ActionConfigError, ActionDef, ActionOrigin,
    ArgsError, OutputParser, PortRange, ServiceMatch, TlsMatch, DEFAULT_TIMEOUT, MAX_ACTIONS,
    MAX_ARGS, MAX_TIMEOUT_SECS,
};
pub use edits::{EditedArgs, MAX_EDITED};
pub use example::{example_request, example_url, service_is_http, ExampleRequest};
pub use forms::{builtin_forms, form_for, parse_forms, FormDef, FormRun, DEFAULT_FORMS_TOML};
pub use options::{
    join_words, short_count, split_words, Assembly, ItemKind, OptionDef, OptionKind, OptionSet,
    OptionValue, ReadBack, Source,
};
pub use prepare::trust_key;
pub use prepare::{
    guard, local_user, prepare, prepare_with, Approval, ApprovalError, ApprovedAction,
    Availability, BlockReason, Blocked, CredEnv, CredUse, PrepareEnv, PreparedAction, Preview,
    RunOptions, ScopeCheck, ScopeOverride, MAX_RESOLVED, MAX_RUN_PATH,
};
pub use prepare::{run_path_of_url, valid_run_path};
pub use prepare::{target_name, target_spelling};
pub use registry::{
    detect_tools, ActionEntry, ActionRegistry, CredChoice, ToolInfo, DEFAULT_ACTIONS_TOML,
    MAX_CHOICES, VERSION_PROBE_TIMEOUT,
};
pub use replay::{plan_replay, replay, ReplayOptions, ReplayPlan, ReplayReport, ReplaySkip};
pub use scan::{
    address_count, args_need_root, args_slow, host_targets, include_limits, prepare_scan,
    prepare_scan_with, running_as_root, scope_targets, size_warning, size_warning_for,
    split_targets, PreparedScan, ScanBlocked, ScanProfile, ScopeTargets, SkipReason, LARGE_SCAN,
    SCAN_PROFILES,
};
pub use session::{session_origin, session_redactions, SessionSource, SessionUse};
pub use template::{CredField, Element, Part, Placeholder, Template, TemplateError};
pub use trust::TrustedActions;
pub use trust_store::{LoadedTrust, ProjectKey, TrustStore, TrustStoreError};

#[cfg(test)]
mod tests;
