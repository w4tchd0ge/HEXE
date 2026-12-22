//! The on-disk TOML shape of a check (spec §6), deserialised with
//! `deny_unknown_fields` at **every** level so an unknown or mistyped key is a
//! positioned error (`toml`'s span-aware report), never silently ignored.
//!
//! This is the raw, *uncompiled* form: [`check`](super::check) turns a
//! [`CheckFile`] into a runnable [`Check`](super::Check) (compiling matchers and
//! capture regexes, resolving `@file` payloads, building the recipe) and does
//! the cross-field validation a flat schema cannot express.

use std::collections::BTreeMap;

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
    /// The payload source: a list, an `@file` reference, or `"@base"` (the
    /// point's own value, decoded, derived and re-encoded; SC5.a).
    #[serde(default)]
    pub payloads: Option<PayloadsSpec>,
    /// With `payloads = "@base"`: how each payload is derived from the
    /// point's value (`neighbour`, `swap-case`, `trailing-space`, …), one
    /// payload per entry. Without it the base itself (through the recipe) is
    /// the one payload.
    #[serde(default)]
    pub derive: Option<Vec<String>>,
    /// Paired payloads (SC5.c): `a` should behave like the baseline and `b`
    /// diverge from it. Replaces `payloads`.
    #[serde(default)]
    pub pair: Vec<PairSpec>,
    /// Scan-time parameters (SC5.a), read as `{{params.<name>}}`.
    #[serde(default)]
    pub params: BTreeMap<String, ParamDeclSpec>,
    /// A second, scaled shape for a `time` check (E9): when the first
    /// payload's delay matches, this shape asks for `factor` times the delay
    /// and the issue is raised to certain only when the delay follows.
    #[serde(default)]
    pub scale: Option<ScaleSpec>,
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
    /// A disabled check still loads (its ground truth keeps scoring it) but
    /// is never offered in the insertion dropdown or Quick-cast list
    /// (QA-2634: `forbidden-bypass-path` waits for SC5).
    #[serde(default)]
    pub disabled: bool,
    /// Preconditions: when they do not hold the run is `not applicable`.
    #[serde(default)]
    pub when: Option<WhenSpec>,
    /// Scan hints (SC8.a): the name and value shapes the check suits. A
    /// point they hold at lists the check first; they never hide it.
    #[serde(default)]
    pub hints: Option<HintsSpec>,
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

/// One `[[check.pair]]`: two shapes judged against each other.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PairSpec {
    /// The shape that should behave like the original value.
    pub a: String,
    /// The shape that should diverge from it.
    pub b: String,
}

/// One `[check.params.<name>]` declaration.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ParamDeclSpec {
    /// The form label (defaults to the name).
    #[serde(default)]
    pub label: Option<String>,
    /// A run without a value is refused before any send.
    #[serde(default)]
    pub required: Option<bool>,
    /// The value used when none is given.
    #[serde(default)]
    pub default: Option<String>,
    /// The value is a secret: masked, never remembered.
    #[serde(default)]
    pub secret: Option<bool>,
    /// The fewest characters the value may have once trimmed (SC6: a success
    /// marker shorter than this matches too much); shorter is refused before
    /// any send.
    #[serde(default)]
    pub min_length: Option<usize>,
    /// The only values accepted (trimmed, ASCII case folded; SC6
    /// `account_safe = true`); any other is refused before any send.
    #[serde(default)]
    pub one_of: Option<Vec<String>>,
}

/// The `[check.scale]` table (E9 delay scaling).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ScaleSpec {
    /// The shape that asks for `factor` times the delay.
    pub payload: String,
    /// How many times the first shape's delay it asks for (`1.5..=8`).
    pub factor: f64,
}

/// The `[check.hints]` scan hints (SC8.a). Every listed hint must hold for
/// the check to be suggested at a point. The values keep their place in the
/// file, so a bad regex is reported with its line.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HintsSpec {
    /// The point's name matches this regex.
    #[serde(default)]
    pub name: Option<toml::Spanned<String>>,
    /// The point's current value (its first
    /// [`HINT_VALUE_CAP`](super::HINT_VALUE_CAP) bytes) matches this regex.
    #[serde(default)]
    pub value: Option<toml::Spanned<String>>,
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
    /// The point names an existing parameter, field or member (an append
    /// point that repeats a name, SC4 review item 11), not an empty name.
    #[serde(default)]
    pub named: Option<bool>,
    /// The point's name matches this regex (a login-like field, SC5).
    #[serde(default)]
    pub name: Option<String>,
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
    /// The request path (without the query) matches this regex (SR2: a
    /// backup name is only derived from a path that names a file).
    #[serde(default)]
    pub path: Option<String>,
    /// The request path does not match this regex (SR2: an API route is
    /// expected to take write methods).
    #[serde(default)]
    pub path_not: Option<String>,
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
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MatcherSpec {
    /// `reflect` | `signature` | `diff` | `time` | `callback` | `anomaly`,
    /// or `plugin:<id>` (SC7.b, resolved into [`plugin`](Self::plugin)).
    #[serde(rename = "type")]
    pub kind: String,
    /// The resolved plugin matcher of a `plugin:<id>` member (SC7.b); set
    /// by [`Check::from_toml_with_plugins`](super::Check::from_toml_with_plugins),
    /// never read from the file.
    #[serde(skip)]
    pub plugin: Option<crate::matcher::PluginMatcher>,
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
    /// `signature` over a response set (SC6): a pattern that matches every
    /// response while the responses go on differently right after it is too
    /// generic to tell success from refusal; the member misses and the run
    /// ends inconclusive.
    #[serde(default)]
    pub refuse_generic: Option<bool>,
    /// `anomaly` (SC6): judge each test response against the **other**
    /// responses of the set (leave one out), not against calibration
    /// controls, so a marker every copy carries never reads as a change.
    #[serde(default)]
    pub within_set: Option<bool>,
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
    /// `reflect`: `value` looks for the value part of a shaped payload (the
    /// value of a `Name: value` header line, a `"key":value` member or a
    /// `name=value` pair) instead of the whole payload (SC5).
    #[serde(default)]
    pub part: Option<String>,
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
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(super) enum PatternSpec {
    /// `"ORA-[0-9]{5}"` — weighted like its member.
    Plain(String),
    /// `{ pattern = "…", weight = 0.4 }` — its own weight (spec §5).
    Weighted(WeightedPatternSpec),
}

/// The table form of a `signature` pattern.
#[derive(Debug, Clone, Deserialize)]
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
    /// Every probe re-sends the request under test as it is (SC6 race
    /// checks): `payloads = "@base"` with no derivation and no recipe; the
    /// point only names where the check is offered.
    #[serde(default)]
    pub unmodified: Option<bool>,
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
    /// The check must plant a per-probe `{{nonce}}` (a cache-buster): a file
    /// without one is refused at load (SC5).
    #[serde(default)]
    pub require_nonce: Option<bool>,
    /// Before the payloads, one benign canary at the point must change the
    /// response (the value is read at all); otherwise the run is not
    /// applicable (SC5, a negated `diff` needs it).
    #[serde(default)]
    pub contrast: Option<bool>,
}

/// One `[[check.step]]` (sequence only).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StepSpec {
    /// Step id (referenced by `detect.on`).
    pub id: String,
    /// `insertion` (the request under test), `template` (a request you
    /// define, with `{{var}}` interpolation) or `original` (the request under
    /// test re-sent unmodified, SC5.b).
    pub source: String,
    /// A template step reading an optional `{{params.*}}` that has no value
    /// is sent as this instead (`original`).
    #[serde(default)]
    pub fallback: Option<String>,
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
