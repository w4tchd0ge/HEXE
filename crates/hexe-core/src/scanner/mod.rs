//! The scanner **check model and runner** (spec §6, checklist M5).
//!
//! A *check* is a TOML definition (`kind = "single" | "sequence"`) that layers
//! three orthogonal pieces on the shared send primitive (F2): **payloads** (dumb
//! strings), an optional **recipe** (a transmutation chain, §7) that shapes them,
//! and a **detect** matcher expression (M4) that decides whether a probe worked.
//! "Payloads stay dumb; detection stays separate."
//!
//! **One execution path.** A `single` check is a *degenerate one-step sequence*:
//! the loader synthesises a single `insertion` step and the [`runner`] always
//! drives a sequence. `single` is terse sugar (payloads + detect at the root).
//!
//! The runner **consumes, never reimplements** the crate's existing engines:
//! - [`send`](crate::send) (F2) runs the steps — capture → rewrite, the shared
//!   cookie jar, the four send modes and the single-packet/last-byte race.
//! - [`matcher`](crate::matcher) (M4) supplies the six matchers, the
//!   `MatcherExpr`, calibration and the store-backed `HitRecord`.
//! - [`insertion`](crate::insertion) (F3) places payloads at a point and
//!   addresses `rewrite.point` by the context taxonomy.
//! - [`history`](crate::history) (F1) persists every probe exchange with
//!   `ToolSource::Scanner` and an `origin_ref` (`scan/check/step`).
//! - [`findings`](crate::findings) maps a matched [`Issue`] to a `FindingDraft`
//!   (`OriginKind::ScanIssue`) carrying the `HitRecord`.
//!
//! Scope is enforced on every probe send (the [`scope`](crate::scope) gate); a
//! required capture that produces nothing yields an **`inconclusive`** verdict
//! (distinct from "no vuln"). Nothing panics on a hostile response or check
//! file; TOML errors are reported with their position.
//!
//! **Deferred to M6** (not built here): the request-byte hover layer, the
//! checks∩context dropdown, the scanner results tab and the `ToolSource::Scanner`
//! *producer* wiring — M5 is driven in tests by a local target plus an explicit
//! insertion point or template.
//!
//! **Out-of-band (M8, [`oast`]):** a payload plants an Oracle payload with
//! `{{oast.host}}` / `{{oast.url}}` / `{{oast.payload}}` / `{{oast.id}}`; the
//! runner mints one per payload through an [`OastProbe`], waits the check's
//! `oast_wait_secs`, correlates interactions back by payload id into the
//! `callback` matcher, and carries them on the [`Issue`]. A miss is
//! `inconclusive`.

mod check;
mod dedup;
pub mod derive;
mod error;
pub mod gate;
mod issue_query;
pub mod late;
pub mod loader;
pub mod oast;
mod outcome;
mod params;
pub mod passive;
pub mod profile;
mod registry;
mod runner;
pub mod share;
mod spec;
pub mod task;
pub mod tracer;
mod view;

#[cfg(test)]
mod runner_tests;
#[cfg(test)]
mod task_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tracer_tests;

pub use check::{
    builtin_check_files, builtin_check_sources, load_builtin_checks, payload_lines, Check,
    CheckInfo, CheckKind, CheckStep, ControlKind, DirRecipeResolver, NoFileResolver,
    NoRecipeResolver, OverrideError, PayloadKind, PayloadResolver, Raise, RecipeResolver,
    RunConfig, RunOverrides, CORROBORATED_CONFIDENCE, DEFAULT_MAX_REQUESTS, DEFAULT_OAST_WAIT_SECS,
    HINT_VALUE_CAP, MAX_CONTROL_SAMPLES, MAX_OAST_WAIT_SECS, MAX_OVERRIDE_REQUESTS,
    STORED_INPUT_TRACER_CHECK,
};
pub use dedup::{
    path_template, BookEntry, IssueBook, IssueCounts, IssueKey, IssueKeyBase, Recorded, HOST_PATH,
    MAX_BOOK_ENTRIES, MAX_BOOK_FILE, PASSIVE_POINT,
};
pub use error::{CheckLoadError, ScanError};
pub use gate::{BudgetAccount, ClassPolicy, ScanGate};
pub use issue_query::{EvidenceMark, IssueQuery, IssueSource, IssueSummary};
pub use late::{LateWatch, MAX_LISTEN};
pub use loader::{
    load_check_dir, load_check_dir_with_plugins, CheckFileError, DirLoadReport, DirPayloadResolver,
};
pub use oast::{ClientProbe, OastEvidence, OastProbe};
pub use outcome::{Issue, RunReport, Verdict};
pub use params::{
    absolute_url, looks_like_url, secret_name, value_problem, CheckParams, ParamProblem, ParamSpec,
    MAX_PARAMS, MAX_PARAM_BYTES,
};
pub use passive::{
    BookListener, PairContext, PassiveExchange, PassiveRunner, PluginHitListener, Referrer,
    SweepReport, MAX_PASSIVE_BODY, MAX_THIRD_PARTY_PER_PAGE, THIRD_PARTY_TAG,
};
pub use profile::{
    load_builtin_profiles, load_intrusive_builtin_profiles, offered_builtin_profiles,
    offered_profiles, CheckSource, MemberError, NoCheckSource, Profile, ProfileLoadError,
    ProfileOffer, ProfileOptions, ProfileRunOutcome, SliceCheckSource,
};
pub use registry::CheckRegistry;
pub use task::{
    Identity, RecipeChoice, ScanId, ScanSpec, ScanTask, TaskBook, TaskBy, TaskChanges, TaskState,
};
pub use tracer::{
    PersistedPlant, StoredInputTracer, Surfacing, Traced, TracerBook, TracerPlant,
    TRACER_MATCHER_ID,
};

pub use crate::plugin::scanner::ScanClass;
pub use runner::{InsertionTarget, LoginPause, ScanRunner};
