//! The compiled, runnable [`Check`]: a [`CheckFile`](super::spec::CheckFile)
//! with its matchers, capture regexes and recipe built, its `@file` payloads
//! resolved, and its cross-field invariants checked (exactly one insertion step,
//! a resolvable `detect.on`, at least one payload).
//!
//! A `single` check compiles to a **one-step sequence** — one synthetic
//! `insertion` step — so the [`runner`](super::runner) has a single code path.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use regex::bytes::{Regex, RegexBuilder};

use crate::findings::Severity;
use crate::http::HttpMessage;
use crate::insertion::InsertionPoint;
use crate::matcher::builtins::{
    AnomalyMatcher, CallbackMatcher, DiffDimension, DiffMatcher, ReflectMatcher, ReflectWhere,
    SignatureMatcher, TimeMatcher,
};
use crate::matcher::{Matcher, MatcherExpr, Mode, OobChannel, WeightedMatcher};
use crate::ops::OpRegistry;
use crate::plugin::scanner::ScanClass;
use crate::recipe::{self, BuiltRecipe, Profile, Recipe, RunLimits};
use crate::send::{Capture, CaptureSource, CaptureVia, PointLabel, Rewrite, StepSource, Sync};

use super::error::CheckLoadError;
use super::oast;
use super::spec::{
    CaptureSpec, CheckFile, CheckSpec, KindSpec, MatcherSpec, ModeSpec, PatternSpec, PayloadsSpec,
    RaiseSpec, RecipeSpec, StepSpec, WhenSpec,
};

/// The confidence a corroborated issue is raised to (`[check.run]
/// corroborate`: a second payload matched too) — certain.
pub const CORROBORATED_CONFIDENCE: f64 = 0.95;

/// The most `[[check.raise]]` tables one check may have.
const MAX_RAISES: usize = 8;

/// Largest check file accepted, in bytes.
const MAX_CHECK_BYTES: usize = 256 * 1024;
/// Compiled-regex memory cap for capture patterns (as for signature matchers).
const CAPTURE_REGEX_LIMIT: usize = 10 * (1 << 20);
/// Output cap for a payload's recipe transform.
const RECIPE_OUTPUT_CAP: usize = 1 << 20;
/// Default benign control samples when calibrating.
const DEFAULT_CONTROL_SAMPLES: usize = 2;
/// Upper bound on control samples (a hostile file cannot inflate the cost, and
/// a per-run override may not pass it either).
pub const MAX_CONTROL_SAMPLES: usize = 8;
/// Default request budget for one run.
pub const DEFAULT_MAX_REQUESTS: usize = 200;
/// Ceiling of a per-run `max_requests` override ([`RunOverrides`], Q5).
/// **Proposal** (`docs/design/scan-tasks.md` §3: five times
/// [`DEFAULT_MAX_REQUESTS`]); the user approved raising above a check's own
/// value but kept this number a proposal.
pub const MAX_OVERRIDE_REQUESTS: usize = 1000;
/// Upper bound on the samples a `time` member can make the loader send per
/// payload (a hostile file cannot inflate the cost).
const MAX_TIME_SAMPLES: usize = 8;
/// Default seconds a run waits for out-of-band interactions (M8).
pub const DEFAULT_OAST_WAIT_SECS: u64 = 10;
/// Longest out-of-band wait a check may ask for.
pub const MAX_OAST_WAIT_SECS: u64 = 120;

/// Resolves a payload `@file` reference (the text after `@`) to a list of dumb
/// payload strings. Inline payloads never reach a resolver.
pub trait PayloadResolver {
    /// Returns the payloads for `reference`, or a human-readable reason it
    /// could not be resolved.
    fn resolve(&self, reference: &str) -> Result<Vec<Vec<u8>>, String>;
}

/// A resolver that refuses every `@file` reference — for loading checks whose
/// payloads are all inline (the built-ins, and most tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoFileResolver;

impl PayloadResolver for NoFileResolver {
    fn resolve(&self, reference: &str) -> Result<Vec<Vec<u8>>, String> {
        Err(format!(
            "payload file `@{reference}` cannot be resolved here (inline payloads only)"
        ))
    }
}

/// Resolves a check's named recipe reference (`recipe = "double-url-upper"`) to
/// a validated [`Recipe`]. Inline `[[check.recipe.steps]]` chains never reach a
/// resolver.
pub trait RecipeResolver {
    /// Returns the recipe named `name`, or a human-readable reason it could not
    /// be resolved.
    fn resolve(&self, name: &str) -> Result<Recipe, String>;
}

/// A resolver that refuses every named reference — for loading checks whose
/// recipes are inline or absent (the built-ins, and most tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoRecipeResolver;

impl RecipeResolver for NoRecipeResolver {
    fn resolve(&self, name: &str) -> Result<Recipe, String> {
        Err(format!(
            "named recipe `{name}` cannot be resolved here (inline recipes only)"
        ))
    }
}

/// Resolves `recipe = "<name>"` to `<dir>/<name>.toml` in the recipe library
/// folder. The reference is a plain file stem: no path separators or `..`.
#[derive(Debug, Clone)]
pub struct DirRecipeResolver {
    dir: PathBuf,
}

impl DirRecipeResolver {
    /// A resolver rooted at the recipe library folder `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

impl RecipeResolver for DirRecipeResolver {
    fn resolve(&self, name: &str) -> Result<Recipe, String> {
        if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
            return Err(format!("`{name}` is not a valid recipe name"));
        }
        let path: &Path = &self.dir.join(format!("{name}.toml"));
        match recipe::load(path) {
            Ok((r, _)) => Ok(r),
            // Renamed or deleted since the reference was written (TX-T9):
            // said plainly, never a silent no-op.
            Err(recipe::LibraryError::NotFound(_)) => Err(recipe::missing_reference(name)),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The payloads and recipe a stored scan task kept, served to the compiler
/// in place of the folders they came from ([`Check::from_stored`]).
struct FrozenParts {
    payloads: Option<Vec<Vec<u8>>>,
    recipe: Option<Recipe>,
}

impl PayloadResolver for FrozenParts {
    fn resolve(&self, reference: &str) -> Result<Vec<Vec<u8>>, String> {
        self.payloads
            .clone()
            .ok_or_else(|| format!("payload file `@{reference}` was not kept with the task"))
    }
}

impl RecipeResolver for FrozenParts {
    fn resolve(&self, name: &str) -> Result<Recipe, String> {
        self.recipe
            .clone()
            .ok_or_else(|| format!("recipe `{name}` was not kept with the task"))
    }
}

/// Per-run options that override a check's `[check.run]` for **one run**
/// (Q5, `docs/design/scan-tasks.md` §3). `None` keeps the check's value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunOverrides {
    /// Send the baseline and benign controls first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibrate: Option<bool>,
    /// How many benign controls (`0..=MAX_CONTROL_SAMPLES`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_samples: Option<usize>,
    /// The run's request budget (`1..=MAX_OVERRIDE_REQUESTS`; may exceed the
    /// check's own value).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_requests: Option<usize>,
    /// Steps share one cookie jar (a step's `no_cookie_jar` still wins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_cookies: Option<bool>,
}

impl RunOverrides {
    /// True when nothing is overridden.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Refuses an out-of-range value (never clamped silently).
    pub fn validate(&self) -> Result<(), OverrideError> {
        if let Some(n) = self.control_samples {
            if n > MAX_CONTROL_SAMPLES {
                return Err(OverrideError::ControlSamples {
                    value: n,
                    max: MAX_CONTROL_SAMPLES,
                });
            }
        }
        if let Some(n) = self.max_requests {
            if !(1..=MAX_OVERRIDE_REQUESTS).contains(&n) {
                return Err(OverrideError::MaxRequests {
                    value: n,
                    max: MAX_OVERRIDE_REQUESTS,
                });
            }
        }
        Ok(())
    }
}

/// Why a per-run override was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OverrideError {
    /// `max_requests` outside `1..=max`.
    #[error("max requests must be 1 to {max} (got {value})")]
    MaxRequests {
        /// The refused value.
        value: usize,
        /// The ceiling.
        max: usize,
    },
    /// `control_samples` above `max`.
    #[error("control samples must be 0 to {max} (got {value})")]
    ControlSamples {
        /// The refused value.
        value: usize,
        /// The ceiling.
        max: usize,
    },
}

/// Splits a payload file's bytes into one payload per non-blank, non-`#` line,
/// trimming a trailing `\r`. A helper for [`PayloadResolver`] implementations.
pub fn payload_lines(bytes: &[u8]) -> Vec<Vec<u8>> {
    bytes
        .split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
        .map(<[u8]>::to_vec)
        .collect()
}

/// Which execution shape a check declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// Payloads + detect at the root; one synthetic insertion step.
    Single,
    /// Ordered steps; exactly one `insertion`.
    Sequence,
    /// Zero requests (SC2): judges observed traffic through the
    /// [`PassiveRunner`](super::PassiveRunner); never run by the
    /// [`ScanRunner`](super::ScanRunner).
    Passive,
}

/// How calibration controls are produced (`[check.run] control`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlKind {
    /// A benign alphanumeric token at the point (the default noise model).
    #[default]
    Canary,
    /// The original request, re-sent. For checks where replacing the value
    /// *is* the test (a tampered token), so a canary would be a test, not a
    /// control.
    Repeat,
    /// A benign value shaped like the point's own (a number stays a number,
    /// an id keeps its format), so "valid input" is the control distribution.
    Typed,
}

/// A check's descriptive text (`[check]` `description` / `remediation` /
/// `verify` / `references`), carried onto the issues it raises.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckInfo {
    /// What the check looks for.
    pub description: Option<String>,
    /// How to fix what it reports.
    pub remediation: Option<String>,
    /// What a person should verify before promoting the issue to a finding.
    pub verify: Option<String>,
    /// References (CWE ids, URLs).
    pub references: Vec<String>,
}

/// Compiled `[check.when]` preconditions. Every listed condition must hold;
/// otherwise the run ends `not applicable`.
#[derive(Debug, Clone, Default)]
pub(super) struct When {
    schemes: Vec<crate::net::Scheme>,
    methods: Vec<String>,
    value: Option<Regex>,
    status: Vec<u16>,
    media_types: Vec<String>,
    headers: Vec<String>,
}

impl When {
    /// Why the exchange's scheme rules the check out, if it does.
    pub(super) fn scheme_mismatch(&self, scheme: crate::net::Scheme) -> Option<String> {
        if self.schemes.is_empty() || self.schemes.contains(&scheme) {
            return None;
        }
        let list: Vec<&str> = self.schemes.iter().map(|s| s.as_str()).collect();
        Some(format!("the exchange is not over {}", list.join(" / ")))
    }

    /// Why the request (and the point's current value) rules the check out,
    /// if it does. Evaluated before anything is sent.
    pub(super) fn request_mismatch(
        &self,
        template: &HttpMessage,
        point: Option<&InsertionPoint>,
    ) -> Option<String> {
        if !self.methods.is_empty() {
            let method = template.method().unwrap_or_default();
            if !self
                .methods
                .iter()
                .any(|m| m.as_bytes().eq_ignore_ascii_case(method))
            {
                return Some(format!(
                    "the request method is not {}",
                    self.methods.join(" / ")
                ));
            }
        }
        if let Some(re) = &self.value {
            let holds = point.is_some_and(|p| re.is_match(&p.base_value));
            if !holds {
                return Some("the value at the point does not have the expected shape".into());
            }
        }
        None
    }

    /// True when a condition reads the baseline response (so one must be sent).
    pub(super) fn needs_response(&self) -> bool {
        !(self.status.is_empty() && self.media_types.is_empty() && self.headers.is_empty())
    }

    /// Why the baseline response rules the check out, if it does.
    pub(super) fn response_mismatch(&self, response: &HttpMessage) -> Option<String> {
        if !self.status.is_empty() {
            let status = response.status_code();
            if !status.is_some_and(|s| self.status.contains(&s)) {
                let list: Vec<String> = self.status.iter().map(u16::to_string).collect();
                return Some(format!(
                    "the baseline response is {}, not {}",
                    status.map_or_else(|| "unreadable".to_owned(), |s| s.to_string()),
                    list.join(" / ")
                ));
            }
        }
        if !self.media_types.is_empty() {
            let media = response.header("content-type").map(|h| {
                let raw =
                    String::from_utf8_lossy(response.span_bytes(h.value)).to_ascii_lowercase();
                raw.split(';').next().unwrap_or_default().trim().to_owned()
            });
            let holds = media.as_deref().is_some_and(|m| {
                self.media_types.iter().any(|want| {
                    if want.ends_with('/') {
                        m.starts_with(want.as_str())
                    } else {
                        m == want
                    }
                })
            });
            if !holds {
                return Some(format!(
                    "the baseline response is not {}",
                    self.media_types.join(" / ")
                ));
            }
        }
        for name in &self.headers {
            if response.header(name).is_none() {
                return Some(format!("the baseline response has no `{name}` header"));
            }
        }
        None
    }
}

/// Run knobs (`[check.run]`), with defaults applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunConfig {
    /// Send the original value plus benign controls before payloads.
    pub calibrate: bool,
    /// How many benign canary controls to send (capped).
    pub control_samples: usize,
    /// Hard cap on probe requests per run.
    pub max_requests: usize,
    /// Steps share one cookie jar.
    pub shared_cookies: bool,
    /// How calibration controls are produced.
    pub control: ControlKind,
    /// Stop at the first matching payload (`false`: report every one).
    pub stop_on_first: bool,
    /// After the first match look for a second matching payload and raise
    /// the issue to certain when one is found (`stop_on_first` checks only).
    pub corroborate: bool,
    /// Re-check an in-band match (one more control, then the payload again)
    /// before it counts.
    pub recheck: bool,
    /// How long to wait for out-of-band interactions after the payloads of
    /// a check that plants `{{oast.*}}` (M8).
    pub oast_wait: Duration,
}

/// One effective step of a check. For a `single` check there is exactly one,
/// synthesised as an `insertion` step.
#[derive(Debug, Clone)]
pub struct CheckStep {
    /// Step id (referenced by `detect.on`).
    pub id: String,
    pub(super) source: StepSource,
    /// The request bytes for a `template` step; `None` for the `insertion`
    /// step, whose request is the one under test (the runner's template).
    pub(super) request: Option<HttpMessage>,
    pub(super) captures: Vec<Capture>,
    pub(super) rewrites: Vec<Rewrite>,
    pub(super) use_cookie_jar: bool,
    /// The step's own `no_cookie_jar` opt-out, kept so a per-run
    /// `shared_cookies` override never turns an opted-out step back on.
    pub(super) jar_opt_out: bool,
    pub(super) parallel: usize,
    pub(super) sync: Sync,
    pub(super) repeat: usize,
    pub(super) rate: Option<f64>,
}

impl CheckStep {
    /// Whether this is the request-under-test (`source = "insertion"`) step.
    pub fn is_insertion(&self) -> bool {
        matches!(self.source, StepSource::Insertion)
    }
}

/// One compiled `[[check.raise]]`: when `when` holds on a matched payload,
/// the issue's severity and confidence are raised to at least these.
#[derive(Debug, Clone)]
pub struct Raise {
    /// The condition (one matcher with its negate/quorum/cap).
    pub when: WeightedMatcher,
    /// The severity floor.
    pub severity: Option<Severity>,
    /// The confidence floor.
    pub confidence: Option<f64>,
    /// The payloads (raw) the raise applies to; `None`: every payload.
    pub payloads: Option<Vec<Vec<u8>>>,
}

impl Raise {
    /// True when the raise may apply to a probe of payload `raw`.
    pub fn applies_to(&self, raw: &[u8]) -> bool {
        self.payloads
            .as_ref()
            .is_none_or(|ps| ps.iter().any(|p| p.as_slice() == raw))
    }
}

/// A compiled, runnable check.
#[derive(Clone)]
pub struct Check {
    id: String,
    name: String,
    kind: CheckKind,
    severity: Severity,
    tags: Vec<String>,
    contexts: Vec<String>,
    payloads: Vec<Vec<u8>>,
    recipe: Option<Arc<BuiltRecipe>>,
    /// The recipe the check runs, as written (kept for a scan task's record
    /// and the rerun form; `recipe` is its built form).
    recipe_src: Option<Arc<Recipe>>,
    /// The TOML the check was compiled from (a scan task keeps it, Q5).
    source: Arc<str>,
    /// SHA-256 of `source` (tells a rerun the check file changed since).
    digest: [u8; 32],
    /// The payloads came from an `@file` reference (a stored task keeps the
    /// resolved list so it can recompile the check as run).
    payloads_from_file: bool,
    /// A `diff` or `anomaly` member reads the calibration controls.
    uses_calibration: bool,
    detect: MatcherExpr,
    /// Grade raises applied to a matched payload (`[[check.raise]]`).
    raises: Vec<Raise>,
    detect_on: usize,
    insertion_index: usize,
    steps: Vec<CheckStep>,
    run: RunConfig,
    info: Arc<CheckInfo>,
    class: ScanClass,
    when: Option<Arc<When>>,
    /// A `signature` member is `new_only`, so a real baseline must be sent
    /// even when the check does not calibrate.
    baseline_for_detect: bool,
    /// A payload plants `{{oast.*}}`: the run mints Oracle payloads (M8).
    uses_oast: bool,
    /// The detect expression has a `callback` member.
    has_callback: bool,
    /// The detect rules of a `passive` check (SC2).
    passive: Option<Arc<super::passive::rules::PassiveRules>>,
}

impl std::fmt::Debug for Check {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Check")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("severity", &self.severity)
            .field("payloads", &self.payloads.len())
            .field("steps", &self.steps.len())
            .field("detect_on", &self.detect_on)
            .finish()
    }
}

impl Check {
    /// Parses and compiles a TOML check, resolving `@file` payloads through
    /// `resolver`. A named `recipe = "…"` reference cannot be resolved here
    /// (inline `[[check.recipe.steps]]` chains still work); use
    /// [`from_toml_with`](Self::from_toml_with) to pass a recipe resolver. TOML
    /// syntax and unknown-key errors are returned with their position (`toml`'s
    /// report).
    pub fn from_toml(bytes: &[u8], resolver: &dyn PayloadResolver) -> Result<Self, CheckLoadError> {
        Self::from_toml_with(bytes, resolver, &NoRecipeResolver)
    }

    /// Parses and compiles a TOML check, resolving `@file` payloads through
    /// `payloads` and any named `recipe = "…"` reference through `recipes`.
    pub fn from_toml_with(
        bytes: &[u8],
        payloads: &dyn PayloadResolver,
        recipes: &dyn RecipeResolver,
    ) -> Result<Self, CheckLoadError> {
        if bytes.len() > MAX_CHECK_BYTES {
            return Err(CheckLoadError::TooLarge {
                len: bytes.len(),
                max: MAX_CHECK_BYTES,
            });
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|e| CheckLoadError::Toml(format!("check file is not valid UTF-8: {e}")))?;
        let file: CheckFile =
            // Position and kind only (QA-2417): never a line of the file.
            toml::from_str(text).map_err(|e| {
                CheckLoadError::Toml(crate::project::fsutil::toml_error_position(text, &e))
            })?;
        Self::compile(file.check, text, payloads, recipes)
    }

    fn compile(
        spec: CheckSpec,
        text: &str,
        resolver: &dyn PayloadResolver,
        recipes: &dyn RecipeResolver,
    ) -> Result<Self, CheckLoadError> {
        let id = spec.id.clone();
        let invalid = |reason: String| CheckLoadError::Invalid {
            id: id.clone(),
            reason,
        };
        if id.trim().is_empty() {
            return Err(invalid("`id` must not be empty".into()));
        }

        let kind = match spec.kind {
            KindSpec::Single => CheckKind::Single,
            KindSpec::Sequence => CheckKind::Sequence,
            KindSpec::Passive => return Self::compile_passive(spec, text),
        };
        if spec.dedup.is_some() {
            return Err(invalid(
                "`dedup` applies to a `passive` check (an active issue is keyed by its point)"
                    .into(),
            ));
        }
        if let Some(m) = spec
            .detect
            .of
            .iter()
            .chain(spec.raise.iter().map(|r| &r.if_))
            .find(|m| super::passive::rules::uses_passive_keys(m))
        {
            let _ = m.kind.as_str();
            return Err(invalid(
                "`in`, `header` and `missing` apply to a `passive` check".into(),
            ));
        }

        // Payloads.
        let payloads_from_file = matches!(spec.payloads, Some(PayloadsSpec::Ref(_)));
        let payloads = resolve_payloads(&id, spec.payloads, resolver)?;
        if payloads.is_empty() {
            return Err(invalid("a check needs at least one payload".into()));
        }

        // Recipe (optional transmutation chain): a named reference or inline.
        let recipe = build_recipe(&id, &spec.recipe, recipes)?;

        // Steps — one path: single compiles to one synthetic insertion step.
        let mut steps = match kind {
            CheckKind::Single => {
                if !spec.step.is_empty() {
                    return Err(invalid(
                        "a `single` check takes no [[check.step]]; use `kind = \"sequence\"`"
                            .into(),
                    ));
                }
                vec![synthetic_insertion_step(
                    spec.run.shared_cookies.unwrap_or(true),
                )]
            }
            CheckKind::Sequence => {
                if spec.step.is_empty() {
                    return Err(invalid(
                        "a `sequence` check needs at least one [[check.step]]".into(),
                    ));
                }
                compile_steps(&id, &spec.step, spec.run.shared_cookies.unwrap_or(true))?
            }
            // Compiled by `compile_passive` before this point.
            CheckKind::Passive => {
                return Err(invalid("a passive check has no steps".into()));
            }
        };

        // Exactly one insertion step.
        let insertion_indices: Vec<usize> = steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_insertion())
            .map(|(i, _)| i)
            .collect();
        let insertion_index = match insertion_indices.as_slice() {
            [i] => *i,
            [] => return Err(invalid("a check needs exactly one `insertion` step".into())),
            _ => {
                return Err(invalid(
                    "a check must have exactly one `insertion` step".into(),
                ))
            }
        };

        // A `time` member judges the *fastest* test sample, so one sample lets a
        // single stalled response match ("one slow response never confirms",
        // design §4.3). Send at least `samples` copies of each payload.
        let time_samples = spec
            .detect
            .of
            .iter()
            .filter(|m| m.kind == "time")
            .map(|m| m.samples.unwrap_or(2).max(1))
            .max()
            .unwrap_or(1)
            .min(MAX_TIME_SAMPLES);
        let insertion_step = &mut steps[insertion_index];
        insertion_step.repeat = insertion_step.repeat.max(time_samples);

        // detect.on → step index (default: the last step).
        let detect_on = match &spec.detect.on {
            Some(name) => steps
                .iter()
                .position(|s| s.id == *name)
                .ok_or_else(|| invalid(format!("`detect.on = \"{name}\"` names no step")))?,
            None => steps.len() - 1,
        };

        // Out-of-band (M8): a `callback` member only ever sees interactions
        // with payloads the run minted, so some payload must plant one.
        let uses_oast = payloads.iter().any(|p| oast::references_oast(p));
        let has_callback = spec.detect.of.iter().any(|m| m.kind == "callback");
        if has_callback && !uses_oast {
            return Err(invalid(
                "a `callback` member needs a payload that plants an Oracle payload \
                 (`{{oast.host}}`, `{{oast.url}}`, `{{oast.payload}}` or `{{oast.id}}`)"
                    .into(),
            ));
        }

        // Detect expression.
        let detect = build_expr(&id, spec.detect.mode, &spec.detect.of)?;
        let raises = build_raises(&id, &spec.raise, &payloads)?;
        let all_members = || {
            spec.detect
                .of
                .iter()
                .chain(spec.raise.iter().map(|r| &r.if_))
        };
        let baseline_for_detect = all_members().any(|m| m.new_only == Some(true));
        let uses_calibration = all_members().any(|m| matches!(m.kind.as_str(), "diff" | "anomaly"));
        let corroborate = spec.run.corroborate.unwrap_or(false);
        if corroborate && spec.run.stop_on_first == Some(false) {
            return Err(invalid(
                "`corroborate` needs `stop_on_first` (every match is already its own issue)".into(),
            ));
        }

        let class = match spec.class.as_deref() {
            None | Some("active") => ScanClass::Active,
            Some("intrusive") => ScanClass::Intrusive,
            Some(other) => {
                return Err(invalid(format!(
                    "unknown class `{other}` (use `active` or `intrusive`)"
                )))
            }
        };
        let when = spec
            .when
            .map(|w| compile_when(&id, w))
            .transpose()?
            .map(Arc::new);
        let control = match spec.run.control.as_deref() {
            None | Some("canary") => ControlKind::Canary,
            Some("repeat") => ControlKind::Repeat,
            Some("typed") => ControlKind::Typed,
            Some(other) => {
                return Err(invalid(format!(
                    "unknown control `{other}` (use `canary`, `repeat` or `typed`)"
                )))
            }
        };
        let info = CheckInfo {
            description: spec.description.filter(|t| !t.trim().is_empty()),
            remediation: spec.remediation.filter(|t| !t.trim().is_empty()),
            verify: spec.verify.filter(|t| !t.trim().is_empty()),
            references: spec.references,
        };

        let run = RunConfig {
            calibrate: spec.run.calibrate.unwrap_or(true),
            control_samples: spec
                .run
                .control_samples
                .unwrap_or(DEFAULT_CONTROL_SAMPLES)
                .min(MAX_CONTROL_SAMPLES),
            max_requests: spec.run.max_requests.unwrap_or(DEFAULT_MAX_REQUESTS).max(1),
            shared_cookies: spec.run.shared_cookies.unwrap_or(true),
            control,
            stop_on_first: spec.run.stop_on_first.unwrap_or(true),
            corroborate,
            recheck: spec.run.recheck.unwrap_or(false),
            oast_wait: Duration::from_secs(
                spec.run
                    .oast_wait_secs
                    .unwrap_or(DEFAULT_OAST_WAIT_SECS)
                    .clamp(1, MAX_OAST_WAIT_SECS),
            ),
        };

        Ok(Self {
            name: spec.name.unwrap_or_else(|| id.clone()),
            id,
            kind,
            severity: spec.severity.unwrap_or(Severity::Info),
            tags: spec.tags,
            contexts: spec.contexts,
            payloads,
            recipe: recipe.as_ref().map(|(_, built)| built.clone()),
            recipe_src: recipe.map(|(src, _)| Arc::new(src)),
            source: Arc::from(text),
            digest: sha256(text.as_bytes()),
            payloads_from_file,
            uses_calibration,
            detect,
            raises,
            detect_on,
            insertion_index,
            steps,
            run,
            info: Arc::new(info),
            class,
            when,
            baseline_for_detect,
            uses_oast,
            has_callback,
            passive: None,
        })
    }

    /// Compiles a `kind = "passive"` check (SC2.a): no payloads, steps,
    /// recipe or run knobs; `detect` holds `signature` members over one side
    /// of an observed exchange.
    fn compile_passive(spec: CheckSpec, text: &str) -> Result<Self, CheckLoadError> {
        let id = spec.id.clone();
        let invalid = |reason: &str| CheckLoadError::Invalid {
            id: id.clone(),
            reason: reason.to_owned(),
        };
        if spec.payloads.is_some() {
            return Err(invalid(
                "a passive check sends nothing: it takes no `payloads`",
            ));
        }
        if spec.recipe.is_some() {
            return Err(invalid("a passive check takes no `recipe`"));
        }
        if !spec.step.is_empty() {
            return Err(invalid("a passive check takes no [[check.step]]"));
        }
        if !spec.contexts.is_empty() {
            return Err(invalid(
                "a passive check has no insertion point: it takes no `contexts`",
            ));
        }
        if spec.detect.on.is_some() {
            return Err(invalid("a passive check has no steps for `detect.on`"));
        }
        let r = &spec.run;
        if r.calibrate.is_some()
            || r.control_samples.is_some()
            || r.control.is_some()
            || r.stop_on_first.is_some()
            || r.corroborate.is_some()
            || r.recheck.is_some()
            || r.max_requests.is_some()
            || r.shared_cookies.is_some()
            || r.oast_wait_secs.is_some()
        {
            return Err(invalid(
                "a passive check sends nothing: it takes no [check.run]",
            ));
        }
        match spec.class.as_deref() {
            None | Some("active") => {}
            Some(_) => return Err(invalid("a passive check has no `class`")),
        }
        if spec.when.as_ref().is_some_and(|w| w.value.is_some()) {
            return Err(invalid(
                "a passive check has no point: `when.value` does not apply",
            ));
        }
        let rules = super::passive::rules::compile(
            &id,
            spec.detect.mode,
            &spec.detect.of,
            &spec.raise,
            spec.dedup.as_deref(),
        )?;
        let when = spec
            .when
            .map(|w| compile_when(&id, w))
            .transpose()?
            .map(Arc::new);
        let info = CheckInfo {
            description: spec.description.filter(|t| !t.trim().is_empty()),
            remediation: spec.remediation.filter(|t| !t.trim().is_empty()),
            verify: spec.verify.filter(|t| !t.trim().is_empty()),
            references: spec.references,
        };
        Ok(Self {
            name: spec.name.unwrap_or_else(|| id.clone()),
            id,
            kind: CheckKind::Passive,
            severity: spec.severity.unwrap_or(Severity::Info),
            tags: spec.tags,
            contexts: Vec::new(),
            payloads: Vec::new(),
            recipe: None,
            recipe_src: None,
            source: Arc::from(text),
            digest: sha256(text.as_bytes()),
            payloads_from_file: false,
            uses_calibration: false,
            detect: MatcherExpr::new(Mode::Any, Vec::new()),
            raises: Vec::new(),
            detect_on: 0,
            insertion_index: 0,
            steps: Vec::new(),
            run: RunConfig {
                calibrate: false,
                control_samples: 0,
                max_requests: 1,
                shared_cookies: false,
                control: ControlKind::Canary,
                stop_on_first: true,
                corroborate: false,
                recheck: false,
                oast_wait: Duration::from_secs(DEFAULT_OAST_WAIT_SECS),
            },
            info: Arc::new(info),
            class: ScanClass::Active,
            when,
            baseline_for_detect: false,
            uses_oast: false,
            has_callback: false,
            passive: Some(Arc::new(rules)),
        })
    }

    /// The detect rules of a `passive` check.
    pub(super) fn passive_rules(&self) -> Option<&super::passive::rules::PassiveRules> {
        self.passive.as_deref()
    }

    /// True for a `kind = "passive"` check.
    pub fn is_passive(&self) -> bool {
        self.kind == CheckKind::Passive
    }

    /// The check's descriptive text.
    pub fn info(&self) -> &CheckInfo {
        &self.info
    }
    /// The descriptive text, shared (an issue carries it).
    pub(super) fn info_arc(&self) -> Arc<CheckInfo> {
        self.info.clone()
    }
    /// How intrusive the check is (`active` unless it declares `intrusive`).
    pub fn class(&self) -> ScanClass {
        self.class
    }
    /// True for a check that changes state or can lock an account; never
    /// offered unless intrusive checks are enabled.
    pub fn is_intrusive(&self) -> bool {
        self.class == ScanClass::Intrusive
    }
    /// The compiled preconditions, if the check declares any.
    pub(super) fn when(&self) -> Option<&When> {
        self.when.as_deref()
    }
    /// True when the run must send the unmodified request first: to
    /// calibrate, to test a response precondition, or because a `signature`
    /// member is `new_only`.
    pub fn needs_baseline(&self) -> bool {
        self.run.calibrate
            || self.baseline_for_detect
            || self.when.as_ref().is_some_and(|w| w.needs_response())
    }

    /// The check id.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// The human-readable name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Single or sequence.
    pub fn kind(&self) -> CheckKind {
        self.kind
    }
    /// The severity of a produced issue.
    pub fn severity(&self) -> Severity {
        self.severity
    }
    /// The free tags.
    pub fn tags(&self) -> &[String] {
        &self.tags
    }
    /// The context-taxonomy labels this check targets (the dropdown join key).
    pub fn contexts(&self) -> &[String] {
        &self.contexts
    }
    /// The dumb payload strings, in order.
    pub fn payloads(&self) -> &[Vec<u8>] {
        &self.payloads
    }
    /// The run knobs.
    pub fn run_config(&self) -> &RunConfig {
        &self.run
    }

    /// Returns a clone whose `max_requests` budget is clamped **down** to at
    /// most `cap` (never below 1). A [`profile`](super::profile) applies its own
    /// per-run cap this way so a bundled check can only ever send *fewer*
    /// requests than it declares, never more.
    #[must_use]
    pub fn with_max_requests(mut self, cap: usize) -> Self {
        self.run.max_requests = self.run.max_requests.min(cap).max(1);
        self
    }

    /// Returns a clone with `overrides` applied to its `[check.run]` knobs —
    /// **for one run only** (Q5): the registry's check and the file on disk
    /// are never touched. Invalid values are refused, never clamped
    /// silently. `max_requests` may be raised above the check's own value,
    /// up to [`MAX_OVERRIDE_REQUESTS`]; a profile's cap
    /// ([`with_max_requests`](Self::with_max_requests)) applied afterwards
    /// still wins. A `shared_cookies` override recomputes each step's jar
    /// use and keeps a step's own `no_cookie_jar` opt-out.
    pub fn with_overrides(&self, overrides: &RunOverrides) -> Result<Check, OverrideError> {
        overrides.validate()?;
        let mut check = self.clone();
        if let Some(v) = overrides.calibrate {
            check.run.calibrate = v;
        }
        if let Some(v) = overrides.control_samples {
            check.run.control_samples = v;
        }
        if let Some(v) = overrides.max_requests {
            check.run.max_requests = v;
        }
        if let Some(shared) = overrides.shared_cookies {
            check.run.shared_cookies = shared;
            for step in &mut check.steps {
                step.use_cookie_jar = shared && !step.jar_opt_out;
            }
        }
        Ok(check)
    }

    /// Returns a clone that runs `recipe` instead of its own (`None`: no
    /// recipe). The check's file is not touched.
    pub fn with_recipe(&self, recipe: Option<Recipe>) -> Result<Check, CheckLoadError> {
        let mut check = self.clone();
        match recipe {
            None => {
                check.recipe = None;
                check.recipe_src = None;
            }
            Some(recipe) => {
                let built = recipe
                    .build(&OpRegistry::installed(), Profile::Payload)
                    .map_err(|e| CheckLoadError::Recipe {
                        id: self.id.clone(),
                        message: e.first().to_string(),
                    })?;
                check.recipe = Some(Arc::new(built));
                check.recipe_src = Some(Arc::new(recipe));
            }
        }
        Ok(check)
    }

    /// Recompiles a check from a scan task's stored record (Q5): its TOML
    /// `source`, the `@file` payload list it resolved then (if it used one)
    /// and the recipe it ran (if any). The ordinary compiler checks the
    /// source, so a hostile record can do no more than a hostile check file.
    pub fn from_stored(
        source: &str,
        payloads: Option<Vec<Vec<u8>>>,
        recipe: Option<Recipe>,
    ) -> Result<Check, CheckLoadError> {
        // A named `recipe = "…"` and an `@file` payload list come back from
        // the record, never from today's folders.
        let frozen = FrozenParts { payloads, recipe };
        Self::from_toml_with(source.as_bytes(), &frozen, &frozen)
    }

    /// The TOML this check was compiled from.
    pub fn source_text(&self) -> &str {
        &self.source
    }

    /// SHA-256 of [`source_text`](Self::source_text): a rerun compares it
    /// with the registry's check of the same id to say "changed since".
    pub fn source_digest(&self) -> [u8; 32] {
        self.digest
    }

    /// The recipe the check runs, as written (`None`: no recipe).
    pub fn recipe(&self) -> Option<&Recipe> {
        self.recipe_src.as_deref()
    }

    /// True when the payloads came from an `@file` list.
    pub fn payloads_from_file(&self) -> bool {
        self.payloads_from_file
    }

    /// True when a `diff` or `anomaly` member needs calibration controls
    /// (turning calibration off makes them unable to fire).
    pub fn uses_calibration(&self) -> bool {
        self.uses_calibration
    }
    /// The effective steps (one for a single check).
    pub fn steps(&self) -> &[CheckStep] {
        &self.steps
    }
    /// The index of the single `insertion` step.
    pub fn insertion_index(&self) -> usize {
        self.insertion_index
    }
    /// The index of the step whose response the matcher judges.
    pub fn detect_on_index(&self) -> usize {
        self.detect_on
    }
    /// The detect matcher expression.
    pub fn detect(&self) -> &MatcherExpr {
        &self.detect
    }

    /// The grade raises (`[[check.raise]]`), in file order.
    pub fn raises(&self) -> &[Raise] {
        &self.raises
    }

    /// True when a payload plants an Oracle payload (`{{oast.*}}`), so a run
    /// mints one per payload and waits for interactions (M8).
    pub fn uses_oast(&self) -> bool {
        self.uses_oast
    }

    /// True when the detect expression has a `callback` member: a run that
    /// sees no interaction is `inconclusive`, never "not matched".
    pub fn has_callback(&self) -> bool {
        self.has_callback
    }

    /// Applies the recipe (if any) to a dumb payload, producing the transformed
    /// (as-sent, pre-point-encoding) form. Bounded, never panics. A recipe
    /// that fails on this payload yields the reason and **no bytes**: the
    /// caller skips the payload rather than send a half-transformed one.
    pub fn transform(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        match &self.recipe {
            Some(built) => run_payload_recipe(built, raw),
            None => Ok(raw.to_vec()),
        }
    }

    /// [`Check::transform`] on a blocking thread, as Ritual's producer
    /// runs its recipes: a payload recipe may spend its whole profile
    /// budget, which must not stall an async worker (CLAUDE.md rule 5).
    /// Without a recipe the payload is copied in place.
    pub async fn transform_blocking(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        let Some(built) = self.recipe.clone() else {
            return Ok(raw.to_vec());
        };
        let raw = raw.to_vec();
        tokio::task::spawn_blocking(move || run_payload_recipe(&built, &raw))
            .await
            .unwrap_or_else(|e| Err(format!("the recipe stopped: {e}")))
    }

    /// Returns this check running `built` (test operations a library
    /// recipe cannot name).
    #[cfg(test)]
    pub(crate) fn with_built_recipe(mut self, built: BuiltRecipe) -> Self {
        self.recipe = Some(Arc::new(built));
        self
    }
}

/// Runs a payload's recipe: its bytes, or why it failed (no bytes).
fn run_payload_recipe(built: &BuiltRecipe, raw: &[u8]) -> Result<Vec<u8>, String> {
    let out = built.run(raw, &RunLimits::with_max_output(RECIPE_OUTPUT_CAP));
    if out.status.is_complete() {
        Ok(out.output)
    } else {
        Err(recipe::RunFailure(out.status).to_string())
    }
}

/// Resolves the payload source to a concrete, non-empty list of byte payloads.
fn resolve_payloads(
    id: &str,
    spec: Option<PayloadsSpec>,
    resolver: &dyn PayloadResolver,
) -> Result<Vec<Vec<u8>>, CheckLoadError> {
    match spec {
        Some(PayloadsSpec::Inline(list)) => Ok(list.into_iter().map(String::into_bytes).collect()),
        Some(PayloadsSpec::Ref(s)) => {
            let reference = s.strip_prefix('@').ok_or_else(|| CheckLoadError::Invalid {
                id: id.to_owned(),
                reason: format!(
                    "`payloads` string must be an `@file` reference or a list, got `{s}`"
                ),
            })?;
            resolver
                .resolve(reference)
                .map_err(|message| CheckLoadError::Payloads {
                    id: id.to_owned(),
                    message,
                })
        }
        None => Err(CheckLoadError::Invalid {
            id: id.to_owned(),
            reason: "a check needs `payloads`".into(),
        }),
    }
}

/// Builds the optional recipe: a named reference resolved through `recipes`, or
/// an inline `[[check.recipe.steps]]` chain compiled in place.
fn build_recipe(
    id: &str,
    spec: &Option<RecipeSpec>,
    recipes: &dyn RecipeResolver,
) -> Result<Option<(Recipe, Arc<BuiltRecipe>)>, CheckLoadError> {
    let recipe = match spec {
        None => return Ok(None),
        Some(RecipeSpec::Named(name)) => {
            recipes
                .resolve(name)
                .map_err(|message| CheckLoadError::RecipeResolve {
                    id: id.to_owned(),
                    name: name.clone(),
                    message,
                })?
        }
        Some(RecipeSpec::Inline(inline)) => {
            let mut recipe = Recipe::new("check-recipe");
            for (i, table) in inline.steps.iter().enumerate() {
                let op = recipe::op_from_toml_table(table, i + 1).map_err(|e| {
                    CheckLoadError::Recipe {
                        id: id.to_owned(),
                        message: e.to_string(),
                    }
                })?;
                recipe.operations.push(op);
            }
            recipe
        }
    };
    let built = recipe
        .build(&OpRegistry::installed(), Profile::Payload)
        .map_err(|e| CheckLoadError::Recipe {
            id: id.to_owned(),
            message: e.first().to_string(),
        })?;
    Ok(Some((recipe, Arc::new(built))))
}

/// SHA-256 of `bytes`.
fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(bytes);
    // SHA-256 output is always 32 bytes.
    d.as_slice().try_into().unwrap_or([0; 32])
}

/// Compiles the `[check.when]` preconditions.
fn compile_when(id: &str, spec: WhenSpec) -> Result<When, CheckLoadError> {
    let invalid = |reason: String| CheckLoadError::Invalid {
        id: id.to_owned(),
        reason,
    };
    let value = spec
        .value
        .map(|pattern| {
            RegexBuilder::new(&pattern)
                .size_limit(CAPTURE_REGEX_LIMIT)
                .dfa_size_limit(CAPTURE_REGEX_LIMIT)
                .build()
                .map_err(|e| invalid(format!("`when.value` is not a valid regex: {e}")))
        })
        .transpose()?;
    let methods: Vec<String> = spec
        .method
        .unwrap_or_default()
        .into_iter()
        .map(|m| m.trim().to_ascii_uppercase())
        .collect();
    if methods.iter().any(String::is_empty) {
        return Err(invalid("`when.method` holds an empty method".into()));
    }
    let mut schemes = Vec::new();
    for name in spec.scheme.unwrap_or_default() {
        let scheme = match name.trim().to_ascii_lowercase().as_str() {
            "http" => crate::net::Scheme::Http,
            "https" => crate::net::Scheme::Https,
            _ => {
                return Err(invalid(format!(
                    "unknown `when.scheme` `{name}` (use http or https)"
                )))
            }
        };
        schemes.push(scheme);
    }
    let status = spec.status.unwrap_or_default();
    if status.iter().any(|s| !(100..=599).contains(s)) {
        return Err(invalid(
            "`when.status` holds a value outside 100–599".into(),
        ));
    }
    Ok(When {
        schemes,
        methods,
        value,
        status,
        media_types: spec
            .media_type
            .unwrap_or_default()
            .into_iter()
            .map(|m| m.trim().to_ascii_lowercase())
            .collect(),
        headers: spec.header.unwrap_or_default(),
    })
}

/// The lone synthetic step a `single` check runs as.
fn synthetic_insertion_step(use_cookie_jar: bool) -> CheckStep {
    CheckStep {
        id: "probe".to_owned(),
        source: StepSource::Insertion,
        request: None,
        captures: Vec::new(),
        rewrites: Vec::new(),
        use_cookie_jar,
        jar_opt_out: false,
        parallel: 1,
        sync: Sync::default(),
        repeat: 1,
        rate: None,
    }
}

/// Compiles the sequence's steps.
fn compile_steps(
    id: &str,
    specs: &[StepSpec],
    shared_cookies: bool,
) -> Result<Vec<CheckStep>, CheckLoadError> {
    let invalid = |reason: String| CheckLoadError::Invalid {
        id: id.to_owned(),
        reason,
    };
    let mut steps = Vec::with_capacity(specs.len());
    for spec in specs {
        if spec.id.trim().is_empty() {
            return Err(invalid("every step needs a non-empty `id`".into()));
        }
        if steps.iter().any(|s: &CheckStep| s.id == spec.id) {
            return Err(invalid(format!("duplicate step id `{}`", spec.id)));
        }
        let source = match spec.source.as_str() {
            "insertion" => StepSource::Insertion,
            "template" => StepSource::Template,
            other => {
                return Err(invalid(format!(
                    "step `{}`: unknown source `{other}`",
                    spec.id
                )))
            }
        };
        let request = match (source, &spec.request) {
            (StepSource::Template, Some(text)) => {
                Some(HttpMessage::request(normalise_request(text)))
            }
            (StepSource::Template, None) => {
                return Err(invalid(format!(
                    "template step `{}` needs a `request`",
                    spec.id
                )))
            }
            (StepSource::Insertion, _) => None,
        };
        let captures = spec
            .capture
            .iter()
            .map(|c| build_capture(id, c))
            .collect::<Result<Vec<_>, _>>()?;
        let rewrites = spec
            .rewrite
            .iter()
            .map(|r| Rewrite {
                point: PointLabel::new(r.point.clone()),
                value: r.value.clone(),
            })
            .collect();
        let parallel = spec.parallel.unwrap_or(1).max(1);
        let sync = match spec.sync.as_deref() {
            None => Sync::default(),
            Some("single_packet") => Sync::SinglePacket,
            Some("last_byte") => Sync::LastByte,
            Some("none") => Sync::None,
            Some(other) => {
                return Err(invalid(format!(
                    "step `{}`: unknown sync `{other}`",
                    spec.id
                )))
            }
        };
        steps.push(CheckStep {
            id: spec.id.clone(),
            source,
            request,
            captures,
            rewrites,
            use_cookie_jar: shared_cookies && !spec.no_cookie_jar.unwrap_or(false),
            jar_opt_out: spec.no_cookie_jar.unwrap_or(false),
            parallel,
            sync,
            repeat: spec.repeat.unwrap_or(1).max(1),
            rate: spec.rate,
        });
    }
    Ok(steps)
}

/// Normalises a template request: bare `\n` line endings become CRLF (TOML
/// multi-line strings keep `\n`), and a trailing blank line is ensured so the
/// head terminator is present.
fn normalise_request(text: &str) -> Vec<u8> {
    let mut out = String::with_capacity(text.len() + 4);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("\r\n");
        }
        out.push_str(line.strip_suffix('\r').unwrap_or(line));
    }
    // Ensure the head is terminated by a blank line if the author didn't.
    if !out.ends_with("\r\n\r\n") {
        if out.ends_with("\r\n") {
            out.push_str("\r\n");
        } else {
            out.push_str("\r\n\r\n");
        }
    }
    out.into_bytes()
}

/// Compiles one capture spec into a send-engine [`Capture`].
fn build_capture(id: &str, c: &CaptureSpec) -> Result<Capture, CheckLoadError> {
    let invalid = |reason: String| CheckLoadError::Invalid {
        id: id.to_owned(),
        reason,
    };
    if c.name.trim().is_empty() {
        return Err(invalid("a capture needs a non-empty `name`".into()));
    }
    let source = match c.from.as_deref() {
        None | Some("body") => CaptureSource::Body,
        Some("all") => CaptureSource::All,
        Some(other) => {
            return Err(invalid(format!(
                "capture `{}`: unknown `from` `{other}`",
                c.name
            )))
        }
    };
    let via = match c.via.as_str() {
        "regex" => {
            let pattern = c
                .pattern
                .as_ref()
                .ok_or_else(|| invalid(format!("capture `{}`: regex needs a `pattern`", c.name)))?;
            let re = RegexBuilder::new(pattern)
                .size_limit(CAPTURE_REGEX_LIMIT)
                .dfa_size_limit(CAPTURE_REGEX_LIMIT)
                .build()
                .map_err(|e| CheckLoadError::CaptureRegex {
                    id: id.to_owned(),
                    name: c.name.clone(),
                    message: e.to_string(),
                })?;
            CaptureVia::Regex(Box::new(re))
        }
        "json" => {
            let path = c.pattern.as_ref().ok_or_else(|| {
                invalid(format!("capture `{}`: json needs a `pattern` path", c.name))
            })?;
            CaptureVia::Json(path.clone())
        }
        "header" => {
            let header = c.header.as_ref().ok_or_else(|| {
                invalid(format!(
                    "capture `{}`: header needs a `header` name",
                    c.name
                ))
            })?;
            CaptureVia::Header(header.clone())
        }
        other => {
            return Err(invalid(format!(
                "capture `{}`: unknown `via` `{other}`",
                c.name
            )))
        }
    };
    Ok(Capture {
        name: c.name.clone(),
        source,
        via,
        required: c.required.unwrap_or(false),
    })
}

/// Builds the detect matcher expression from its `[[detect.of]]` members.
fn build_expr(id: &str, mode: ModeSpec, of: &[MatcherSpec]) -> Result<MatcherExpr, CheckLoadError> {
    if of.is_empty() {
        return Err(CheckLoadError::Invalid {
            id: id.to_owned(),
            reason: "`detect` needs at least one `[[detect.of]]` matcher".into(),
        });
    }
    let mode = match mode {
        ModeSpec::Any => Mode::Any,
        ModeSpec::All => Mode::All,
    };
    let members = of
        .iter()
        .map(|m| build_member(id, m))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MatcherExpr::new(mode, members))
}

/// One `[[detect.of]]` member with its negate / quorum / cap.
fn build_member(id: &str, m: &MatcherSpec) -> Result<WeightedMatcher, CheckLoadError> {
    if let Some(cap) = m.max_confidence {
        if !(0.0..=1.0).contains(&cap) {
            return Err(CheckLoadError::Invalid {
                id: id.to_owned(),
                reason: format!("`max_confidence = {cap}` must be within 0.0..=1.0"),
            });
        }
    }
    build_matcher(id, m).map(|(matcher, weight)| {
        WeightedMatcher::new(matcher, weight)
            .with_min_matched(m.min_matched)
            .negated(m.negate.unwrap_or(false))
            .with_max_confidence(m.max_confidence)
    })
}

/// Compiles the `[[check.raise]]` tables.
fn build_raises(
    id: &str,
    specs: &[RaiseSpec],
    payloads: &[Vec<u8>],
) -> Result<Vec<Raise>, CheckLoadError> {
    let invalid = |reason: String| CheckLoadError::Invalid {
        id: id.to_owned(),
        reason,
    };
    if specs.len() > MAX_RAISES {
        return Err(invalid(format!(
            "at most {MAX_RAISES} `[[check.raise]]` tables"
        )));
    }
    specs
        .iter()
        .map(|r| {
            if r.severity.is_none() && r.confidence.is_none() {
                return Err(invalid(
                    "a `[[check.raise]]` needs `severity` or `confidence`".into(),
                ));
            }
            if let Some(c) = r.confidence {
                if !(0.0..=1.0).contains(&c) {
                    return Err(invalid(format!(
                        "raise `confidence = {c}` must be within 0.0..=1.0"
                    )));
                }
            }
            if r.if_.kind == "time" {
                // A raise judges the samples the detect step already took;
                // a longer delay shape is a payload of its own (SC5).
                return Err(invalid("a `[[check.raise]]` cannot use `time`".into()));
            }
            let only = match &r.payloads {
                None => None,
                Some(list) => {
                    let mut out = Vec::with_capacity(list.len());
                    for p in list {
                        let raw = p.as_bytes().to_vec();
                        if !payloads.contains(&raw) {
                            return Err(invalid(format!(
                                "raise `payloads` names {p:?}, which is not one of the check's payloads"
                            )));
                        }
                        out.push(raw);
                    }
                    Some(out)
                }
            };
            Ok(Raise {
                when: build_member(id, &r.if_)?,
                severity: r.severity,
                confidence: r.confidence,
                payloads: only,
            })
        })
        .collect()
}

/// Builds one configured matcher and its weight.
fn build_matcher(id: &str, m: &MatcherSpec) -> Result<(Arc<dyn Matcher>, f64), CheckLoadError> {
    let invalid = |reason: String| CheckLoadError::Invalid {
        id: id.to_owned(),
        reason,
    };
    let weight = m.weight.unwrap_or(1.0);
    if m.new_only.is_some() && m.kind != "signature" {
        return Err(invalid("`new_only` applies to `signature` only".into()));
    }
    if let Some(min) = m.min_matched {
        if min == 0 {
            return Err(invalid("`min_matched` must be at least 1".into()));
        }
        if matches!(m.kind.as_str(), "time" | "callback") {
            return Err(invalid(format!(
                "`min_matched` does not apply to `{}` (it judges the set as a whole)",
                m.kind
            )));
        }
    }
    let matcher: Arc<dyn Matcher> = match m.kind.as_str() {
        "signature" => {
            let patterns = m
                .patterns
                .as_ref()
                .ok_or_else(|| invalid("`signature` needs `patterns`".into()))?;
            if patterns.is_empty() {
                return Err(invalid("`signature` needs at least one pattern".into()));
            }
            let pairs: Vec<(&str, f64)> = patterns
                .iter()
                .map(|p| match p {
                    PatternSpec::Plain(pattern) => (pattern.as_str(), weight),
                    PatternSpec::Weighted(w) => (w.pattern.as_str(), w.weight.unwrap_or(weight)),
                })
                .collect();
            let ci = m.case_insensitive.unwrap_or(false);
            let body_only = m.body_only.unwrap_or(true);
            let built =
                SignatureMatcher::from_patterns(&pairs, ci, body_only).map_err(|source| {
                    CheckLoadError::Matcher {
                        id: id.to_owned(),
                        source,
                    }
                })?;
            Arc::new(built.new_only(m.new_only.unwrap_or(false)))
        }
        "diff" => {
            let dims = match &m.dimensions {
                None => vec![
                    DiffDimension::Status,
                    DiffDimension::Length,
                    DiffDimension::BodySimilarity,
                ],
                Some(list) => list
                    .iter()
                    .map(|d| parse_dimension(d))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|bad| invalid(format!("`diff`: unknown dimension `{bad}`")))?,
            };
            if dims.is_empty() {
                return Err(invalid("`diff` needs at least one dimension".into()));
            }
            Arc::new(DiffMatcher::new(dims))
        }
        "time" => {
            let ms = m
                .threshold_ms
                .ok_or_else(|| invalid("`time` needs `threshold_ms`".into()))?;
            let samples = m.samples.unwrap_or(2).max(1);
            Arc::new(TimeMatcher::new(Duration::from_millis(ms), samples))
        }
        "reflect" => {
            let where_ = match m.where_.as_deref() {
                None | Some("any") => ReflectWhere::Any,
                Some("body") => ReflectWhere::Body,
                Some("headers") => ReflectWhere::Headers,
                Some(other) => {
                    return Err(invalid(format!("`reflect`: unknown `where` `{other}`")))
                }
            };
            Arc::new(ReflectMatcher::new(
                where_,
                m.decoded.unwrap_or(false),
                m.case_insensitive.unwrap_or(false),
            ))
        }
        "callback" => {
            let channels = match &m.channels {
                None => vec![OobChannel::Dns, OobChannel::Http],
                Some(list) => list
                    .iter()
                    .map(|c| parse_channel(c))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|bad| invalid(format!("`callback`: unknown channel `{bad}`")))?,
            };
            Arc::new(CallbackMatcher::new(channels))
        }
        "anomaly" => Arc::new(AnomalyMatcher::new()),
        other => return Err(invalid(format!("unknown matcher type `{other}`"))),
    };
    Ok((matcher, weight))
}

fn parse_dimension(name: &str) -> Result<DiffDimension, String> {
    match name {
        "status" => Ok(DiffDimension::Status),
        "length" => Ok(DiffDimension::Length),
        "body_similarity" => Ok(DiffDimension::BodySimilarity),
        other => Err(other.to_owned()),
    }
}

fn parse_channel(name: &str) -> Result<OobChannel, String> {
    match name {
        "dns" => Ok(OobChannel::Dns),
        "smtp" => Ok(OobChannel::Smtp),
        "http" => Ok(OobChannel::Http),
        other => Err(other.to_owned()),
    }
}

/// The built-in checks: `(file name, TOML source)`. All carry inline payloads
/// (benign markers and shapes, never working attack strings), so they load
/// with [`NoFileResolver`].
const BUILTIN_CHECKS: &[(&str, &str)] = &[
    (
        "reflected-probe.toml",
        include_str!("checks/reflected-probe.toml"),
    ),
    (
        "time-blind-probe.toml",
        include_str!("checks/time-blind-probe.toml"),
    ),
    ("time-delay.toml", include_str!("checks/time-delay.toml")),
    (
        "host-injection-probe.toml",
        include_str!("checks/host-injection-probe.toml"),
    ),
    (
        "oob-interaction-probe.toml",
        include_str!("checks/oob-interaction-probe.toml"),
    ),
    (
        "reflection-context.toml",
        include_str!("checks/reflection-context.toml"),
    ),
    (
        "header-reflection.toml",
        include_str!("checks/header-reflection.toml"),
    ),
    (
        "open-redirect.toml",
        include_str!("checks/open-redirect.toml"),
    ),
    (
        "error-dialect-sql.toml",
        include_str!("checks/error-dialect-sql.toml"),
    ),
    (
        "error-dialect-template.toml",
        include_str!("checks/error-dialect-template.toml"),
    ),
    (
        "error-dialect-xml.toml",
        include_str!("checks/error-dialect-xml.toml"),
    ),
    (
        "error-dialect-stacktrace.toml",
        include_str!("checks/error-dialect-stacktrace.toml"),
    ),
    (
        "path-traversal.toml",
        include_str!("checks/path-traversal.toml"),
    ),
    (
        "json-type-confusion.toml",
        include_str!("checks/json-type-confusion.toml"),
    ),
    (
        "cache-key-candidate.toml",
        include_str!("checks/cache-key-candidate.toml"),
    ),
    (
        "boundary-input.toml",
        include_str!("checks/boundary-input.toml"),
    ),
    (
        "session-not-enforced.toml",
        include_str!("checks/session-not-enforced.toml"),
    ),
    (
        "auth-header-not-enforced.toml",
        include_str!("checks/auth-header-not-enforced.toml"),
    ),
    (
        "csrf-token-not-validated.toml",
        include_str!("checks/csrf-token-not-validated.toml"),
    ),
    (
        "origin-not-validated.toml",
        include_str!("checks/origin-not-validated.toml"),
    ),
    (
        "identifier-enumeration.toml",
        include_str!("checks/identifier-enumeration.toml"),
    ),
];

/// The TOML sources of the built-in checks.
pub fn builtin_check_sources() -> Vec<&'static str> {
    BUILTIN_CHECKS.iter().map(|(_, src)| *src).collect()
}

/// The built-in checks paired with their on-disk file names, so a profile can
/// reference them by `ref = "<name>"` ([`profile`](super::profile)).
pub fn builtin_check_files() -> &'static [(&'static str, &'static str)] {
    BUILTIN_CHECKS
}

/// Loads the built-in checks. Returns an error only if a shipped file is
/// malformed (a build-time invariant exercised by the tests).
pub fn load_builtin_checks() -> Result<Vec<Check>, CheckLoadError> {
    BUILTIN_CHECKS
        .iter()
        .map(|(_, src)| Check::from_toml(src.as_bytes(), &NoFileResolver))
        .collect()
}
