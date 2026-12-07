//! The on-disk TOML shape of a check (spec §6), deserialised with
//! `deny_unknown_fields` at **every** level so an unknown or mistyped key is a
//! positioned error (`toml`'s span-aware report), never silently ignored.
//!
//! This is the raw, *uncompiled* form: [`check`](super::check) turns a
//! [`CheckFile`] into a runnable [`Check`](super::Check) (compiling matchers and
//! capture regexes, resolving `@file` payloads, building the recipe) and does
//! the cross-field validation a flat schema cannot express.

use serde::Deserialize;

use crate::findings::Severity;

/// The top-level document: a single `[check]` table.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckFile {
    /// The check definition.
    pub check: CheckSpec,
}

/// `kind = "single" | "sequence" | "passive"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum KindSpec {
    /// Payloads + detect at the root; one synthetic insertion step.
    Single,
    /// Ordered `[[check.step]]`s; exactly one `source = "insertion"`.
    Sequence,
    /// Zero requests (SC2): `detect` judges observed, in-scope exchanges;
    /// no payloads, steps, recipe or run knobs.
    Passive,
}

/// Payloads: an `@file` reference, or an inline list of dumb strings.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(super) enum PayloadsSpec {
    /// `payloads = "@payloads/traversal.txt"` — resolved by the caller.
    Ref(String),
    /// `payloads = ["a", "b"]` — inline.
    Inline(Vec<String>),
}

/// The `[check]` table.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckSpec {
    /// Stable id.
    pub id: String,
    /// Human-readable name (defaults to the id).
    #[serde(default)]
    pub name: Option<String>,
    /// `single` or `sequence`.
    pub kind: KindSpec,
    /// Severity of a produced issue.
    #[serde(default)]
    pub severity: Option<Severity>,
    /// Free tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The context taxonomy labels the check targets (the dropdown join key).
    #[serde(default)]
    pub contexts: Vec<String>,
    /// The payload source.
    #[serde(default)]
    pub payloads: Option<PayloadsSpec>,
    /// An optional transmutation chain, shaping each payload before insertion:
    /// either a saved recipe's name (`recipe = "double-url-upper"`, resolved from
    /// the recipe store) or an inline `[[check.recipe.steps]]` chain.
    #[serde(default)]
    pub recipe: Option<RecipeSpec>,
    /// What the check looks for, in a sentence or two (shown on the issue).
    #[serde(default)]
    pub description: Option<String>,
    /// How to fix what it reports.
    #[serde(default)]
    pub remediation: Option<String>,
    /// For a tentative check: what a person should verify before promoting
    /// the issue to a finding.
    #[serde(default)]
    pub verify: Option<String>,
    /// References (CWE ids, URLs).
    #[serde(default)]
    pub references: Vec<String>,
    /// `active` (default) or `intrusive` (changes state or can lock an
    /// account; never offered unless intrusive checks are enabled).
    #[serde(default)]
    pub class: Option<String>,
    /// Preconditions: when they do not hold the run is `not applicable`.
    #[serde(default)]
    pub when: Option<WhenSpec>,
    /// Passive checks: what makes two issues one (`host`, the default, or
    /// `path`: per host and path template).
    #[serde(default)]
    pub dedup: Option<String>,
    /// The detect matcher expression.
    pub detect: DetectSpec,
    /// Grade raises: when a raise's matcher holds on a matched payload, the
    /// issue's severity and/or confidence is raised to at least its values.
    #[serde(default)]
    pub raise: Vec<RaiseSpec>,
    /// Run knobs.
    #[serde(default)]
    pub run: RunSpec,
    /// Ordered steps (sequence only; ignored — and rejected — for single).
    #[serde(default)]
    pub step: Vec<StepSpec>,
}

/// The `[check.when]` preconditions. Every listed condition must hold.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WhenSpec {
    /// The request method is one of these (checked before anything is sent).
    #[serde(default)]
    pub method: Option<Vec<String>>,
    /// The point's current value matches this regex (checked before anything
    /// is sent).
    #[serde(default)]
    pub value: Option<String>,
    /// The baseline response status is one of these.
    #[serde(default)]
    pub status: Option<Vec<u16>>,
    /// The baseline response media type is one of these (`application/json`;
    /// a trailing `/` matches a family, `text/`).
    #[serde(default)]
    pub media_type: Option<Vec<String>>,
    /// The baseline response carries every one of these headers.
    #[serde(default)]
    pub header: Option<Vec<String>>,
    /// The exchange went over one of these schemes (`http`, `https`); for a
    /// passive check, the observed target's.
    #[serde(default)]
    pub scheme: Option<Vec<String>>,
}

/// The check's `recipe` field: a named reference or an inline chain.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum RecipeSpec {
    /// `recipe = "double-url-upper"` — a saved recipe, resolved by name from the
    /// recipe store.
    Named(String),
    /// `[[check.recipe.steps]]` — an inline chain in the recipe file's own
    /// `[[steps]]` grammar (`op = "…"` plus flattened op arguments).
    Inline(InlineRecipeSpec),
}

/// The inline `[check.recipe]` table: just a list of steps.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InlineRecipeSpec {
    /// The `[[check.recipe.steps]]` tables, each a recipe `[[steps]]` entry.
    pub steps: Vec<toml::Table>,
}

/// The `[check.detect]` matcher expression (`[check.step]` steps detect on the
/// step named by `on`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DetectSpec {
    /// Which step's response the matcher judges (defaults to the last step).
    #[serde(default)]
    pub on: Option<String>,
    /// `any` (one hit suffices) or `all` (every member must hit).
    pub mode: ModeSpec,
    /// The weighted members (`[[check.detect.of]]`).
    pub of: Vec<MatcherSpec>,
}

/// `mode = "any" | "all"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ModeSpec {
    /// Logical OR.
    Any,
    /// Logical AND.
    All,
}

/// One `[[check.detect.of]]` matcher, as a flat struct whose extra per-type
/// fields are optional. The per-`type` validation (which fields are required,
/// which are ignored) happens at compile time; `deny_unknown_fields` still
/// rejects any key outside the union with a positioned error.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MatcherSpec {
    /// `reflect` | `signature` | `diff` | `time` | `callback` | `anomaly`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Weight in the blend / ranking (`0.0..=1.0`; defaults to `1.0`).
    #[serde(default)]
    pub weight: Option<f64>,
    /// Invert the member: it holds when the matcher did not fire.
    #[serde(default)]
    pub negate: Option<bool>,
    /// At least this many responses of the test set must match (a quorum).
    #[serde(default)]
    pub min_matched: Option<usize>,
    /// The most confidence this member contributes (`0.0..=1.0`): a signal
    /// that is only ever a lead caps it below firm.
    #[serde(default)]
    pub max_confidence: Option<f64>,
    /// `signature`: ignore a pattern the baseline response already matches.
    #[serde(default)]
    pub new_only: Option<bool>,
    /// `signature` in a passive check: which message it reads, `request` or
    /// `response` (default).
    #[serde(default, rename = "in")]
    pub in_: Option<String>,
    /// `signature` in a passive check: read only this header's values (by
    /// name, case-insensitive) instead of the body.
    #[serde(default)]
    pub header: Option<String>,
    /// `signature` in a passive check: holds when no `header` line matches
    /// (any line when there are no patterns): a negated header match.
    #[serde(default)]
    pub missing: Option<bool>,
    // signature
    /// `signature` patterns (regexes over the response): a plain string, or a
    /// `{ pattern = "…", weight = 0.4 }` table for a per-pattern weight.
    #[serde(default)]
    pub patterns: Option<Vec<PatternSpec>>,
    /// Fold ASCII case (`signature`, `reflect`).
    #[serde(default)]
    pub case_insensitive: Option<bool>,
    /// `signature`: search only the body (default) vs the whole response.
    #[serde(default)]
    pub body_only: Option<bool>,
    // reflect
    /// `reflect`: `body` | `headers` | `any` (default `any`).
    #[serde(default, rename = "where")]
    pub where_: Option<String>,
    /// `reflect`: also look for the pre-recipe (decoded) payload form.
    #[serde(default)]
    pub decoded: Option<bool>,
    // diff
    /// `diff` dimensions: `status` | `length` | `body_similarity`.
    #[serde(default)]
    pub dimensions: Option<Vec<String>>,
    // time
    /// `time`: the injected delay the test RTT must exceed, in ms.
    #[serde(default)]
    pub threshold_ms: Option<u64>,
    /// `time`: test samples expected for full confidence.
    #[serde(default)]
    pub samples: Option<usize>,
    // callback
    /// `callback` channels: `dns` | `http` | `smtp`.
    #[serde(default)]
    pub channels: Option<Vec<String>>,
}

/// One `[[check.raise]]`: a grade raise. Its `if` matcher is evaluated on a
/// payload that already matched; when it holds, `severity` and `confidence`
/// are floors for the issue.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RaiseSpec {
    /// Raise the issue's severity to at least this.
    #[serde(default)]
    pub severity: Option<Severity>,
    /// Raise the issue's confidence to at least this (`0.0..=1.0`).
    #[serde(default)]
    pub confidence: Option<f64>,
    /// Only for these payloads (as written in `payloads`): a raise that
    /// grades one payload's own class (default: every payload).
    #[serde(default)]
    pub payloads: Option<Vec<String>>,
    /// The condition: one matcher, with the `[[check.detect.of]]` keys.
    #[serde(rename = "if")]
    pub if_: MatcherSpec,
}

/// One `signature` pattern: bare (it takes the member's `weight`) or weighted.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum PatternSpec {
    /// `"ORA-[0-9]{5}"` — weighted like its member.
    Plain(String),
    /// `{ pattern = "…", weight = 0.4 }` — its own weight (spec §5).
    Weighted(WeightedPatternSpec),
}

/// The table form of a `signature` pattern.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WeightedPatternSpec {
    /// The regex.
    pub pattern: String,
    /// Its weight (`0.0..=1.0`; defaults to the member's weight).
    #[serde(default)]
    pub weight: Option<f64>,
}

/// The `[check.run]` table.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RunSpec {
    /// Send the original value plus benign controls first (default `true`).
    #[serde(default)]
    pub calibrate: Option<bool>,
    /// How many benign canary controls to send (default `2`, capped).
    #[serde(default)]
    pub control_samples: Option<usize>,
    /// How calibration controls are produced: `canary` (default; a benign
    /// token at the point), `repeat` (re-send the original request) or
    /// `typed` (a benign value shaped like the point's own).
    #[serde(default)]
    pub control: Option<String>,
    /// Stop at the first payload that matches (default `true`); `false`
    /// reports every matching payload as its own issue.
    #[serde(default)]
    pub stop_on_first: Option<bool>,
    /// After the first match keep going (within the budget) for a second
    /// payload that matches too; when one does, the issue is raised to
    /// certain (default `false`; `stop_on_first` checks only).
    #[serde(default)]
    pub corroborate: Option<bool>,
    /// Re-check an in-band match before it counts: send one more control,
    /// then the same payload again; the match stands only if the payload
    /// matches again (default `false`). Separates a value-independent
    /// failure that happened to land on a probe from one the payload causes.
    #[serde(default)]
    pub recheck: Option<bool>,
    /// A hard cap on the number of probe requests one run may send.
    #[serde(default)]
    pub max_requests: Option<usize>,
    /// Steps share one cookie jar for session continuity (default `true`).
    #[serde(default)]
    pub shared_cookies: Option<bool>,
    /// Seconds to wait for out-of-band interactions after the last payload
    /// of a check that plants `{{oast.*}}` (default 10, 1..=120).
    #[serde(default)]
    pub oast_wait_secs: Option<u64>,
}

/// One `[[check.step]]` (sequence only).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StepSpec {
    /// Step id (referenced by `detect.on`).
    pub id: String,
    /// `insertion` (the request under test) or `template` (a request you
    /// define, with `{{var}}` interpolation).
    pub source: String,
    /// The request bytes for a `template` step. Ignored for `insertion`
    /// (that request is the one under test / the runner's template).
    #[serde(default)]
    pub request: Option<String>,
    /// Values to lift from this step's response.
    #[serde(default)]
    pub capture: Vec<CaptureSpec>,
    /// Captured values to patch into this step's request.
    #[serde(default)]
    pub rewrite: Vec<RewriteSpec>,
    /// Opt this step out of the shared cookie jar.
    #[serde(default)]
    pub no_cookie_jar: Option<bool>,
    // per-step send plan (the two orthogonal axes, §6/§8)
    /// Fire this many synchronised copies (race; single-step checks only in M5).
    #[serde(default)]
    pub parallel: Option<usize>,
    /// Race synchronisation: `single_packet` | `last_byte` | `none`.
    #[serde(default)]
    pub sync: Option<String>,
    /// Repeat this step this many times.
    #[serde(default)]
    pub repeat: Option<usize>,
    /// Cap request starts per second.
    #[serde(default)]
    pub rate: Option<f64>,
}

/// One `[[check.step.capture]]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CaptureSpec {
    /// The variable name later steps reference as `{{name}}`.
    pub name: String,
    /// `body` | `all` (ignored for a header capture).
    #[serde(default)]
    pub from: Option<String>,
    /// `regex` | `json` | `header`.
    pub via: String,
    /// The regex (for `via = "regex"`) or JSON dotted path (for `json`).
    #[serde(default)]
    pub pattern: Option<String>,
    /// The header name (for `via = "header"`).
    #[serde(default)]
    pub header: Option<String>,
    /// A missing required capture → an `inconclusive` verdict.
    #[serde(default)]
    pub required: Option<bool>,
}

/// One `[[check.step.rewrite]]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RewriteSpec {
    /// The context-taxonomy address to patch (`body.form.csrf`, `header.value:X`).
    pub point: String,
    /// The replacement text (`{{var}}` interpolated).
    pub value: String,
}
