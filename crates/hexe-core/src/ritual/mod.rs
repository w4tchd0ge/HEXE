//! Ritual engine: payload sets, attack types, payload processing and the
//! attack runner (checklist F3–F5). The insertion-point model it fills is
//! shared with the Scanner and lives in [`crate::insertion`] (F1).
//!
//! - [`payload`]: lazy, restartable [`PayloadSet`]s (simple list, streamed
//!   wordlist and runtime files, numbers, character blocks, case
//!   modification, null payloads) and the [`PayloadSource`] trait for
//!   extension-provided generators.
//! - [`AttackPlan`]: Single, Mirror, Paired and Combinations as an
//!   indexable mapping from request number to payload assignments, so a
//!   paused attack resumes exactly where it stopped.
//! - [`Processor`]: ordered payload-processing rules (prefix/suffix, regex
//!   replace, Transmuter transforms, skip-if-matches, extension hooks). The
//!   context encoding (the characters to percent-encode) belongs to each
//!   insertion point.
//! - [`metrics`]: per-row word/line counts, the baseline `Δ`, payload
//!   reflection and the run's outliers (QC3), computed where the response
//!   is in hand.
//! - [`shapes`]: the kinds of answer a run got, counted.
//! - [`oracle`]: Oracle payloads (K6), one fresh OAST payload per
//!   request, minted by the runner and correlated to the result row.
//! - [`Attack`]: the runner. Scope is checked before anything is sent
//!   (`Denied` refuses, out of scope needs [`PreparedAttack::confirm`]);
//!   results stream as [`AttackEvent`]s over a bounded channel and full
//!   messages go to history as [`ToolSource::Ritual`](crate::history::ToolSource::Ritual).

mod attack;
mod grep;
pub mod metrics;
pub mod oracle;
pub mod payload;
mod process;
mod record;
mod runner;
pub mod shapes;

pub use attack::{
    Assignment, AttackPlan, AttackType, PlanError, PlannedRequest, RequestIter, MAX_COUNTED,
    MAX_REQUESTS,
};
pub use grep::{
    ExtractRule, Grep, GrepError, GrepExtract, GrepMatch, MatchKind, DEFAULT_EXTRACT_LEN,
    MAX_EXTRACT_LEN,
};
pub use oracle::{OracleData, OraclePayloads, PayloadMinter};
pub use payload::{
    ByteRange, CaseMode, NumberBase, NumberRange, PayloadCount, PayloadError, PayloadIter,
    PayloadSet, PayloadSource,
};
/// The 1-based position shown to the user for a 0-based payload set, rule
/// or step index: every Ritual message numbers from 1 through this one
/// helper, so they cannot drift (TX-T9 review).
pub fn ordinal(index: &usize) -> usize {
    index.saturating_add(1)
}

pub use process::{
    resolve_recipes, PayloadContext, PayloadProcessor, Processed, ProcessingError, ProcessingRule,
    Processor, ProcessorOutcome, RecipeRule, REGEX_SIZE_LIMIT,
};
pub use runner::{
    Attack, AttackConfig, AttackEnd, AttackError, AttackEvent, AttackHandle, AttackOptions,
    AttackProgress, AttackResult, AttackStart, HeldReason, HeldRedirect, PayloadSetConfig,
    PreparedAttack, DEFAULT_CONCURRENCY, DEFAULT_EVENT_CAPACITY, MAX_CONCURRENCY,
    MAX_EVENT_CAPACITY, MAX_HELD_TARGET, MAX_RESULT_PAYLOAD,
};
