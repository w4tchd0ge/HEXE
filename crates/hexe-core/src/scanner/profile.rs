//! The **scan-profile manifest** (`profile.toml`): a first-class *bundle* of
//! checks with run options, not just a directory convention (spec §12, "a
//! payload library is a shareable collection of checks"; "Services › Run scan
//! profile").
//!
//! A profile names its member checks — by `id` (a check already in the
//! [`CheckRegistry`](super::CheckRegistry)), by `ref` (a check TOML in the same
//! dir/repo, resolved through a [`CheckSource`]), or `inline` — plus the options
//! that shape one "Run scan profile" pass: a `severity_threshold`, a per-member
//! `max_requests` cap, a whole-run `request_budget` ceiling, and an on/off
//! `disabled` list.
//!
//! **Loading** ([`Profile::load`]) parses the manifest with `deny_unknown_fields`
//! at every level (an unknown or mistyped key is a positioned `toml` error),
//! compiles each `ref`/`inline` member through the ordinary
//! [`Check::from_toml`](super::Check::from_toml) loader, and **collects** — never
//! silently drops — any member that fails to load ([`Profile::member_errors`]).
//! [`Profile::register_into`] pushes the loaded member checks into a registry.
//!
//! **Running** ([`Profile::run`]) reuses the existing scope-attached
//! [`ScanRunner`](super::ScanRunner) and the insertion-point flow verbatim: it
//! loops the selected member checks through the runner the caller already gated
//! on scope. There is no second runner and no un-scoped path — a profile cannot
//! bypass scope or the budget caps.
//!
//! **Sharing** ([`share`]) frames the manifest bytes as a `hexe:profile:v1:…`
//! string (gzip → base64 → typed prefix), the same scheme as `hexe:check:v1:`
//! and `hexe:transmutation:v1:`, with an inflated-size cap (zip-bomb safe).

use std::collections::HashSet;

use serde::Deserialize;

use crate::findings::Severity;

use super::check::{Check, PayloadResolver};
use super::error::ScanError;
use super::gate::BudgetAccount;
use super::outcome::{RunReport, Verdict};
use super::registry::CheckRegistry;
use super::runner::{InsertionTarget, ScanRunner};

/// Largest profile manifest accepted, in bytes (before parsing). Member check
/// *bytes* are bounded separately by the check loader's own cap.
const MAX_PROFILE_BYTES: usize = 256 * 1024;

/// Largest number of member checks one profile may bundle (a hostile manifest
/// cannot make the loader compile an unbounded list of checks).
const MAX_MEMBERS: usize = 512;

/// Resolves a profile member `ref = "…"` to the referenced check's TOML bytes.
/// `id` members never reach a resolver (they name a registry check), and
/// `inline` members carry their own bytes.
pub trait CheckSource {
    /// Returns the check TOML bytes for `reference`, or a human-readable reason
    /// it could not be resolved.
    fn resolve(&self, reference: &str) -> Result<Vec<u8>, String>;
}

/// A [`CheckSource`] that refuses every `ref` — for loading profiles whose
/// members are all `id`/`inline` (and most tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCheckSource;

impl CheckSource for NoCheckSource {
    fn resolve(&self, reference: &str) -> Result<Vec<u8>, String> {
        Err(format!(
            "check reference `{reference}` cannot be resolved here (id/inline members only)"
        ))
    }
}

/// A [`CheckSource`] over a fixed `(name, bytes)` table. The built-in profiles
/// resolve their `ref`s against the in-crate check files this way.
#[derive(Debug, Clone, Copy)]
pub struct SliceCheckSource<'a> {
    files: &'a [(&'a str, &'a str)],
}

impl<'a> SliceCheckSource<'a> {
    /// A source over `files` (`(name, toml-source)` pairs).
    pub fn new(files: &'a [(&'a str, &'a str)]) -> Self {
        Self { files }
    }
}

impl CheckSource for SliceCheckSource<'_> {
    fn resolve(&self, reference: &str) -> Result<Vec<u8>, String> {
        self.files
            .iter()
            .find(|(name, _)| *name == reference)
            .map(|(_, src)| src.as_bytes().to_vec())
            .ok_or_else(|| format!("no bundled check named `{reference}`"))
    }
}

/// The on-disk TOML shape: a single `[profile]` table.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileFile {
    profile: ProfileSpec,
}

/// The `[profile]` table.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileSpec {
    /// Stable id.
    id: String,
    /// Human-readable name (defaults to the id).
    #[serde(default)]
    name: Option<String>,
    /// One-line description.
    #[serde(default)]
    description: Option<String>,
    /// Only run member checks at or above this severity.
    #[serde(default)]
    severity_threshold: Option<Severity>,
    /// Cap each member check's own request budget to at most this.
    #[serde(default)]
    max_requests: Option<usize>,
    /// Stop launching further member checks once the run has sent this many.
    #[serde(default)]
    request_budget: Option<usize>,
    /// Member check ids disabled for this profile.
    #[serde(default)]
    disabled: Vec<String>,
    /// The member checks (`[[profile.check]]`).
    #[serde(default, rename = "check")]
    checks: Vec<MemberSpec>,
}

/// One `[[profile.check]]`: exactly one of `id`, `ref`, `inline`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberSpec {
    /// A check already in the registry (a built-in or one loaded earlier).
    #[serde(default)]
    id: Option<String>,
    /// A path/name of a check TOML, resolved through the [`CheckSource`].
    #[serde(default, rename = "ref")]
    ref_: Option<String>,
    /// The check TOML embedded directly.
    #[serde(default)]
    inline: Option<String>,
    /// Disable this member without removing it from the bundle.
    #[serde(default)]
    disabled: Option<bool>,
}

/// Per-profile run options, with the manifest's caps carried as-is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileOptions {
    /// Only run member checks at or above this severity.
    pub severity_threshold: Option<Severity>,
    /// Cap each member check's request budget to at most this.
    pub max_requests: Option<usize>,
    /// Whole-run request ceiling (across all member checks in one run).
    pub request_budget: Option<usize>,
    /// Member ids disabled for this profile.
    pub disabled: Vec<String>,
}

/// A compiled member of a profile.
#[derive(Debug, Clone)]
struct Member {
    /// The effective check id (declared for an `id` member, or the compiled
    /// check's own id for a `ref`/`inline` member).
    id: String,
    /// The compiled check for a `ref`/`inline` member; `None` for an `id`
    /// member (resolved from the registry at run time).
    check: Option<Check>,
    /// Member-level disable flag.
    disabled: bool,
}

/// A member check that could not be loaded. Reported, never silently dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberError {
    /// The member source as written (`ref:<name>` / `inline`).
    pub reference: String,
    /// Why the member check could not be loaded.
    pub message: String,
}

/// The outcome of one member check in a profile run.
#[derive(Debug)]
pub struct ProfileRunOutcome {
    /// The check that ran.
    pub check_id: String,
    /// Its report, or a pre-send refusal / transport error the caller must see.
    pub result: Result<RunReport, ScanError>,
}

/// A compiled, runnable scan profile.
#[derive(Debug, Clone)]
pub struct Profile {
    id: String,
    name: String,
    description: String,
    options: ProfileOptions,
    members: Vec<Member>,
    errors: Vec<MemberError>,
}

impl Profile {
    /// Parses and compiles a `profile.toml`, resolving `ref` members through
    /// `checks` and compiling every `ref`/`inline` member's payloads through
    /// `payloads`. TOML syntax and unknown-key errors are returned with their
    /// position. A member check that fails to load is **collected**
    /// ([`Self::member_errors`]), not dropped; only manifest-level problems
    /// (bad TOML, no members, an ambiguous member, an oversized file) are a
    /// hard `Err`.
    pub fn load(
        bytes: &[u8],
        checks: &dyn CheckSource,
        payloads: &dyn PayloadResolver,
    ) -> Result<Self, ProfileLoadError> {
        if bytes.len() > MAX_PROFILE_BYTES {
            return Err(ProfileLoadError::TooLarge {
                len: bytes.len(),
                max: MAX_PROFILE_BYTES,
            });
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|e| ProfileLoadError::Toml(format!("profile file is not valid UTF-8: {e}")))?;
        let file: ProfileFile =
            toml::from_str(text).map_err(|e| ProfileLoadError::Toml(e.to_string()))?;
        Self::compile(file.profile, checks, payloads)
    }

    fn compile(
        spec: ProfileSpec,
        checks: &dyn CheckSource,
        payloads: &dyn PayloadResolver,
    ) -> Result<Self, ProfileLoadError> {
        let id = spec.id.clone();
        let invalid = |reason: String| ProfileLoadError::Invalid {
            id: id.clone(),
            reason,
        };
        if id.trim().is_empty() {
            return Err(invalid("`id` must not be empty".into()));
        }
        if spec.checks.is_empty() {
            return Err(invalid(
                "a profile needs at least one `[[profile.check]]`".into(),
            ));
        }
        if spec.checks.len() > MAX_MEMBERS {
            return Err(ProfileLoadError::TooManyMembers {
                id,
                count: spec.checks.len(),
                max: MAX_MEMBERS,
            });
        }

        let mut members = Vec::with_capacity(spec.checks.len());
        let mut errors = Vec::new();
        for (i, m) in spec.checks.into_iter().enumerate() {
            let disabled = m.disabled.unwrap_or(false);
            match member_source(i, &m).map_err(invalid)? {
                MemberSource::Id(cid) => members.push(Member {
                    id: cid,
                    check: None,
                    disabled,
                }),
                MemberSource::Ref(reference) => {
                    match checks
                        .resolve(&reference)
                        .and_then(|raw| Check::from_toml(&raw, payloads).map_err(|e| e.to_string()))
                    {
                        Ok(check) => members.push(Member {
                            id: check.id().to_owned(),
                            check: Some(check),
                            disabled,
                        }),
                        Err(message) => errors.push(MemberError {
                            reference: format!("ref:{reference}"),
                            message,
                        }),
                    }
                }
                MemberSource::Inline(toml) => match Check::from_toml(toml.as_bytes(), payloads) {
                    Ok(check) => members.push(Member {
                        id: check.id().to_owned(),
                        check: Some(check),
                        disabled,
                    }),
                    Err(e) => errors.push(MemberError {
                        reference: "inline".to_owned(),
                        message: e.to_string(),
                    }),
                },
            }
        }

        Ok(Self {
            name: spec.name.unwrap_or_else(|| id.clone()),
            description: spec.description.unwrap_or_default(),
            id,
            options: ProfileOptions {
                severity_threshold: spec.severity_threshold,
                max_requests: spec.max_requests,
                request_budget: spec.request_budget,
                disabled: spec.disabled,
            },
            members,
            errors,
        })
    }

    /// The profile id.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// The human-readable name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// The one-line description (empty when absent).
    pub fn description(&self) -> &str {
        &self.description
    }
    /// The per-profile run options.
    pub fn options(&self) -> &ProfileOptions {
        &self.options
    }
    /// The member checks that failed to load (reported, never dropped).
    pub fn member_errors(&self) -> &[MemberError] {
        &self.errors
    }
    /// Number of member checks that compiled (excludes failed and `id`-only
    /// members).
    pub fn loaded_count(&self) -> usize {
        self.members.iter().filter(|m| m.check.is_some()).count()
    }
    /// The ids of every member (loaded, `id`-referenced or disabled).
    pub fn member_ids(&self) -> Vec<&str> {
        self.members.iter().map(|m| m.id.as_str()).collect()
    }

    /// Pushes every loaded member check into `registry` (replacing an earlier
    /// check of the same id, like [`CheckRegistry::push`]). `id`-only members
    /// are left to the registry's existing checks.
    pub fn register_into(&self, registry: &mut CheckRegistry) {
        for m in &self.members {
            if let Some(check) = &m.check {
                registry.push(check.clone());
            }
        }
    }

    /// The member checks to run, resolved against `registry`, in manifest order:
    /// enabled, not in the `disabled` list, not `[check] disabled` itself,
    /// de-duplicated by id, and at or above the `severity_threshold`. A member whose id is not in the registry is
    /// skipped here and surfaced by [`Self::missing_members`].
    pub fn selected_checks<'a>(&self, registry: &'a CheckRegistry) -> Vec<&'a Check> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for m in &self.members {
            if m.disabled || self.options.disabled.iter().any(|d| d == &m.id) {
                continue;
            }
            if !seen.insert(m.id.as_str()) {
                continue;
            }
            let Some(check) = registry.get(&m.id) else {
                continue;
            };
            // QA-2637: a check whose own `[check] disabled` is set is never
            // run, whatever the way in; surfaced by `disabled_members`.
            if check.is_disabled() {
                continue;
            }
            if let Some(threshold) = self.options.severity_threshold {
                if check.severity() < threshold {
                    continue;
                }
            }
            out.push(check);
        }
        out
    }

    /// Member ids the profile enables but whose check in `registry` is itself
    /// `[check] disabled` (QA-2637): skipped by [`Self::selected_checks`],
    /// reported here like a missing member, never run.
    pub fn disabled_members(&self, registry: &CheckRegistry) -> Vec<&str> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for m in &self.members {
            if m.disabled || self.options.disabled.iter().any(|d| d == &m.id) {
                continue;
            }
            if !seen.insert(m.id.as_str()) {
                continue;
            }
            if registry.get(&m.id).is_some_and(Check::is_disabled) {
                out.push(m.id.as_str());
            }
        }
        out
    }

    /// Enabled member ids that resolve to no check in `registry` (a reference to
    /// a check that was never loaded). Reported, never silently ignored.
    pub fn missing_members(&self, registry: &CheckRegistry) -> Vec<&str> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for m in &self.members {
            if m.disabled || self.options.disabled.iter().any(|d| d == &m.id) {
                continue;
            }
            if !seen.insert(m.id.as_str()) {
                continue;
            }
            if registry.get(&m.id).is_none() {
                out.push(m.id.as_str());
            }
        }
        out
    }

    /// Clamps `check`'s request budget by the profile's per-member cap and the
    /// run's remaining whole-run budget (QA ceiling; a profile can only make a
    /// bundled check send *fewer* requests, never more).
    fn capped(&self, check: &Check, remaining: Option<usize>) -> Check {
        let mut cap = check.run_config().max_requests;
        if let Some(per) = self.options.max_requests {
            cap = cap.min(per);
        }
        if let Some(rem) = remaining {
            cap = cap.min(rem);
        }
        check.clone().with_max_requests(cap)
    }

    /// Runs the profile's selected member checks against `insertion` through the
    /// **already scope-attached** `runner` (reused verbatim — no new runner, no
    /// un-scoped path), honouring the severity threshold and the per-member /
    /// whole-run budget caps. Returns one [`ProfileRunOutcome`] per check run.
    ///
    /// The caller must have attached the project scope to `runner`; every probe
    /// send is then gated exactly as a single quick scan is. Cancellation stops
    /// launching further checks promptly.
    ///
    /// **One shared budget (roadmap §2 G2).** Every member spends from one
    /// scan-level [`BudgetAccount`]: the one already on `runner` (from a
    /// [`ScanGate`](super::gate::ScanGate)) if present, else one built from the
    /// profile's `request_budget` ceiling. The account is debited at each actual
    /// send, so N checks over M points can never multiply past the ceiling and
    /// the count holds even when a check ends on an error path. A member reached
    /// after the budget is exhausted is **not silently dropped**: it is reported
    /// [`Verdict::Inconclusive`] (it was never run), distinct from "no vuln".
    ///
    /// An intrusive member is never run here: its outcome is
    /// [`ScanError::Intrusive`] and nothing is sent for it (SC6 defence in
    /// depth; intrusive checks run one at a time, with their parameters).
    pub async fn run(
        &self,
        runner: &ScanRunner,
        insertion: &InsertionTarget,
        registry: &CheckRegistry,
        scan_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Vec<ProfileRunOutcome> {
        // The scan-level account every member spends from: the gate's if the
        // caller attached one (roadmap §2 G1), else one built from this
        // profile's own ceiling. Both ceilings are honoured — a gate attached
        // only to share scope (an unlimited budget) never silently drops the
        // profile's `request_budget`: the profile's cap is enforced on top, as
        // the requests this run adds to the shared account.
        let account = runner
            .budget()
            .cloned()
            .unwrap_or_else(|| BudgetAccount::from_limit(self.options.request_budget));
        // The runner the loop drives carries the account, so every probe send
        // debits it (including a send on a step that a scope change then
        // refuses): spend stays true to the wire.
        let runner = runner.clone().with_budget(account.clone());
        // What the shared account had spent before this run: the profile's own
        // `request_budget` caps only the requests this run adds.
        let spent_before = account.spent();

        let mut out: Vec<ProfileRunOutcome> = Vec::new();
        for check in self.selected_checks(registry) {
            if cancel.is_cancelled() {
                break;
            }
            // The upstream proxy refused the login: every later member would
            // only repeat it.
            if let Some(Err(ScanError::ProxyLogin(why))) = out.last().map(|o| &o.result) {
                let why = why.clone();
                out.push(ProfileRunOutcome {
                    check_id: check.id().to_owned(),
                    result: Err(ScanError::ProxyLogin(why)),
                });
                continue;
            }
            // Defence in depth (SC6): a profile run never runs an intrusive
            // member, whichever profile bundles it and whatever offered it.
            if check.is_intrusive() {
                out.push(ProfileRunOutcome {
                    check_id: check.id().to_owned(),
                    result: Err(ScanError::Intrusive {
                        check: check.id().to_owned(),
                    }),
                });
                continue;
            }
            // Requests still allowed: the smaller of the shared account's
            // headroom and this profile's own `request_budget` headroom.
            let here = account.spent().saturating_sub(spent_before);
            let profile_rem = self.options.request_budget.map(|b| b.saturating_sub(here));
            let remaining = min_budget(account.remaining(), profile_rem);
            // Budget exhausted (G2): this member and every later one are
            // reported Inconclusive — they were never tested — not dropped.
            if remaining == Some(0) {
                out.push(ProfileRunOutcome {
                    check_id: check.id().to_owned(),
                    result: Ok(unrun_inconclusive(check.id())),
                });
                continue;
            }
            let effective = self.capped(check, remaining);
            let at = member_target(check, insertion);
            let result = runner
                .run(
                    &effective,
                    at.as_ref().unwrap_or(insertion),
                    scan_id,
                    cancel,
                )
                .await;
            out.push(ProfileRunOutcome {
                check_id: check.id().to_owned(),
                result,
            });
        }
        out
    }
}

/// Where a member runs when the profile's point is not one it takes (SR2,
/// roadmap G3): the first structural point of the same request its
/// `contexts` accept (`path.full`, `path.suffix`, `method`, …), so a
/// URL-level member of a profile probes the URL of the row it was started
/// on. `None` keeps the profile's point: it fits, there is no point
/// (template mode), the check names no context, or no structural point
/// fits (the run then behaves as before).
fn member_target(check: &Check, insertion: &InsertionTarget) -> Option<InsertionTarget> {
    let point = insertion.point.as_ref()?;
    if check.contexts().is_empty() || check.fits_point(point) {
        return None;
    }
    let found = crate::insertion::discover_with(
        &insertion.template,
        crate::insertion::DiscoverOptions {
            headers: false,
            host: false,
            structural: true,
        },
    );
    let fit = found.structural.into_iter().find(|p| check.fits_point(p))?;
    Some(InsertionTarget::at_point(
        insertion.target.clone(),
        insertion.template.clone(),
        fit,
    ))
}

/// The smaller of two optional request ceilings, where `None` is "no limit".
fn min_budget(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// The report of a member that the scan-level budget left no room to run
/// (roadmap §2 G2): `Inconclusive`, nothing sent, no evidence. The caller sees
/// it exactly as a quick scan's "budget exhausted" verdict.
fn unrun_inconclusive(check_id: &str) -> RunReport {
    RunReport {
        check_id: check_id.to_owned(),
        verdict: Verdict::Inconclusive {
            reason: "budget exhausted · not run within the scan's request budget".to_owned(),
        },
        requests_sent: 0,
        transactions: Vec::new(),
        calibrated: false,
        more_issues: Vec::new(),
    }
}

/// Which source a `[[profile.check]]` names — exactly one of the three.
enum MemberSource {
    Id(String),
    Ref(String),
    Inline(String),
}

/// Validates that a member names exactly one source and returns it.
fn member_source(index: usize, m: &MemberSpec) -> Result<MemberSource, String> {
    let set = [m.id.is_some(), m.ref_.is_some(), m.inline.is_some()]
        .into_iter()
        .filter(|&b| b)
        .count();
    match set {
        1 => {
            if let Some(id) = &m.id {
                if id.trim().is_empty() {
                    return Err(format!("check #{index}: `id` must not be empty"));
                }
                Ok(MemberSource::Id(id.clone()))
            } else if let Some(reference) = &m.ref_ {
                if reference.trim().is_empty() {
                    return Err(format!("check #{index}: `ref` must not be empty"));
                }
                Ok(MemberSource::Ref(reference.clone()))
            } else {
                // `inline.is_some()` by elimination.
                Ok(MemberSource::Inline(m.inline.clone().unwrap_or_default()))
            }
        }
        0 => Err(format!(
            "check #{index} names no check (set exactly one of `id`, `ref`, `inline`)"
        )),
        _ => Err(format!(
            "check #{index} sets more than one of `id`, `ref`, `inline`"
        )),
    }
}

/// Why a profile manifest could not be loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProfileLoadError {
    /// The manifest was larger than the accepted cap.
    #[error("profile file is too large ({len} bytes, at most {max})")]
    TooLarge {
        /// The offending size.
        len: usize,
        /// The cap.
        max: usize,
    },
    /// The TOML did not parse, or had an unknown/mistyped key. The message
    /// includes the line and column (`toml`'s span-aware report).
    #[error("TOML parse error: {0}")]
    Toml(String),
    /// A field held a value the schema rejects.
    #[error("invalid profile `{id}`: {reason}")]
    Invalid {
        /// The profile id.
        id: String,
        /// What was wrong.
        reason: String,
    },
    /// The profile bundled more member checks than [`MAX_MEMBERS`].
    #[error("profile `{id}` bundles too many checks ({count}, at most {max})")]
    TooManyMembers {
        /// The profile id.
        id: String,
        /// How many it declared.
        count: usize,
        /// The cap.
        max: usize,
    },
}

/// The built-in profiles, with their `ref`s resolved against the in-crate
/// built-in check files. `Err` is a build-time invariant (a shipped manifest is
/// malformed) the tests exercise.
pub fn load_builtin_profiles() -> Result<Vec<Profile>, ProfileLoadError> {
    use super::check::{builtin_check_files, NoFileResolver};
    let files = builtin_check_files();
    let source = SliceCheckSource::new(files);
    builtin_profile_sources()
        .iter()
        .map(|src| Profile::load(src.as_bytes(), &source, &NoFileResolver))
        .collect()
}

/// The built-in profiles offered to the user: the `oast` profile (SC3,
/// out-of-band checks) only when an Oracle backend is configured
/// (`oast_backend`), every other profile always.
///
/// A profile is held back without a backend when any member it bundles
/// plants an Oracle payload: it could only end inconclusive.
pub fn offered_builtin_profiles(oast_backend: bool) -> Result<Vec<Profile>, ProfileLoadError> {
    let mut profiles = load_builtin_profiles()?;
    if !oast_backend {
        let builtin = CheckRegistry::builtin().unwrap_or_default();
        profiles.retain(|p| {
            let mut registry = builtin.clone();
            p.register_into(&mut registry);
            !p.selected_checks(&registry).iter().any(|c| c.uses_oast())
        });
    }
    Ok(profiles)
}

/// What the user has switched on, for [`offered_profiles`] (SC6).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProfileOffer {
    /// An Oracle backend is configured (the `oast` profile is offered).
    pub oast_backend: bool,
    /// `[scanner] intrusive_checks` is on (the `state-changing` profile is
    /// offered).
    pub intrusive_checks: bool,
}

/// The built-in profiles offered for `offer`: [`offered_builtin_profiles`]
/// plus, only with intrusive checks enabled, the intrusive built-in profiles
/// ([`load_intrusive_builtin_profiles`], SC6 `state-changing`).
pub fn offered_profiles(offer: ProfileOffer) -> Result<Vec<Profile>, ProfileLoadError> {
    let mut profiles = offered_builtin_profiles(offer.oast_backend)?;
    if offer.intrusive_checks {
        profiles.extend(load_intrusive_builtin_profiles()?);
    }
    Ok(profiles)
}

/// The built-in profiles that bundle intrusive checks (SC6: `state-changing`).
/// Never part of [`load_builtin_profiles`] (which the Apprentice's `scan`
/// resolves from), and never a member of another profile.
pub fn load_intrusive_builtin_profiles() -> Result<Vec<Profile>, ProfileLoadError> {
    use super::check::{builtin_check_files, NoFileResolver};
    let source = SliceCheckSource::new(builtin_check_files());
    intrusive_builtin_profile_sources()
        .iter()
        .map(|src| Profile::load(src.as_bytes(), &source, &NoFileResolver))
        .collect()
}

/// The TOML sources of the shipped intrusive built-in profiles (SC6), kept
/// apart from [`builtin_profile_sources`].
pub fn intrusive_builtin_profile_sources() -> [&'static str; 1] {
    [include_str!("checks/state-changing.profile.toml")]
}

/// The TOML sources of the shipped built-in profiles.
pub fn builtin_profile_sources() -> [&'static str; 8] {
    [
        include_str!("checks/quick-web.profile.toml"),
        include_str!("checks/reflection.profile.toml"),
        include_str!("checks/injection-signals.profile.toml"),
        include_str!("checks/api-json.profile.toml"),
        include_str!("checks/access-control.profile.toml"),
        include_str!("checks/passive-baseline.profile.toml"),
        include_str!("checks/oast.profile.toml"),
        include_str!("checks/surface.profile.toml"),
    ]
}

/// The `hexe:profile:v1:` share string (spec §12 payload library / §7 sharing
/// scheme): a profile manifest's TOML bytes, gzip-compressed then base64-encoded
/// behind a typed prefix — the same `gzip → base64 → typed-prefix` shape as
/// `hexe:check:v1:` and `hexe:transmutation:v1:`, so a whole bundle of checks is
/// one copy-pasteable token.
///
/// Decoding caps the inflated size (zip-bomb safe); the decoded bytes are then
/// handed to [`Profile::load`], which applies its own parse limits.
pub mod share {
    use std::io::{Read, Write};

    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use flate2::read::GzDecoder;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    /// The typed prefix of a shared profile.
    pub const PREFIX: &str = "hexe:profile:v1:";

    /// Largest decoded (inflated) profile a share string may expand to.
    const MAX_DECODED: usize = 1 << 20;

    /// Why a share string could not be decoded.
    #[derive(Debug, thiserror::Error, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum ShareError {
        /// The string did not start with [`PREFIX`].
        #[error("not a `{PREFIX}…` profile share string")]
        BadPrefix,
        /// The base64 payload did not decode.
        #[error("invalid base64 in share string")]
        Base64,
        /// The gzip stream was malformed or truncated.
        #[error("invalid gzip stream in share string")]
        Gzip,
        /// The inflated profile exceeded [`MAX_DECODED`].
        #[error("shared profile is too large once decoded (over {MAX_DECODED} bytes)")]
        TooLarge,
    }

    /// Encodes a profile manifest's TOML bytes into a `hexe:profile:v1:` string.
    pub fn encode(toml_bytes: &[u8]) -> String {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
        // Writing to an in-memory buffer cannot fail; fall back to raw on the
        // impossible error rather than panicking.
        let compressed = if encoder.write_all(toml_bytes).is_ok() {
            encoder.finish().unwrap_or_default()
        } else {
            Vec::new()
        };
        format!("{PREFIX}{}", STANDARD.encode(compressed))
    }

    /// Decodes a `hexe:profile:v1:` share string back to the manifest's TOML
    /// bytes, enforcing the inflated-size cap. Never panics.
    pub fn decode(share: &str) -> Result<Vec<u8>, ShareError> {
        let b64 = share.strip_prefix(PREFIX).ok_or(ShareError::BadPrefix)?;
        let compressed = STANDARD
            .decode(b64.trim())
            .map_err(|_| ShareError::Base64)?;
        let mut decoder = GzDecoder::new(compressed.as_slice());
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match decoder.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if out.len() + n > MAX_DECODED {
                        return Err(ShareError::TooLarge);
                    }
                    out.extend_from_slice(&buf[..n]);
                }
                Err(_) => return Err(ShareError::Gzip),
            }
        }
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn round_trips() {
            let toml = b"[profile]\nid = \"x\"\n[[profile.check]]\nid = \"c\"\n";
            let share = encode(toml);
            assert!(share.starts_with(PREFIX));
            assert_eq!(decode(&share).unwrap(), toml);
        }

        #[test]
        fn rejects_bad_prefix_and_base64() {
            assert_eq!(decode("hexe:check:v1:AAAA"), Err(ShareError::BadPrefix));
            assert_eq!(
                decode(&format!("{PREFIX}not*base64*")),
                Err(ShareError::Base64)
            );
        }

        #[test]
        fn rejects_non_gzip_payload() {
            let share = format!("{PREFIX}{}", STANDARD.encode(b"plain, not gzip"));
            assert_eq!(decode(&share), Err(ShareError::Gzip));
        }

        #[test]
        fn caps_the_inflated_size() {
            let big = vec![b'a'; 4 * (1 << 20)];
            let share = encode(&big);
            assert_eq!(decode(&share), Err(ShareError::TooLarge));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::check::NoFileResolver;

    const PROFILE: &str = r#"
        [profile]
        id = "quick-web"
        name = "Quick web scan"
        description = "a bundle"
        severity_threshold = "info"
        max_requests = 40
        request_budget = 200
        [[profile.check]]
        inline = """
        [check]
        id = "reflected"
        kind = "single"
        severity = "info"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        """
        [[profile.check]]
        id = "time-blind"
    "#;

    fn load(toml: &str) -> Result<Profile, ProfileLoadError> {
        Profile::load(toml.as_bytes(), &NoCheckSource, &NoFileResolver)
    }

    #[test]
    fn loads_members_into_the_registry() {
        let profile = load(PROFILE).expect("profile loads");
        assert_eq!(profile.id(), "quick-web");
        assert_eq!(profile.name(), "Quick web scan");
        assert_eq!(profile.options().max_requests, Some(40));
        assert_eq!(profile.options().request_budget, Some(200));
        assert_eq!(profile.options().severity_threshold, Some(Severity::Info));
        assert!(profile.member_errors().is_empty());
        // The inline member compiled; the `id` member is a reference.
        assert_eq!(profile.loaded_count(), 1);

        let mut registry = CheckRegistry::new();
        profile.register_into(&mut registry);
        assert!(
            registry.get("reflected").is_some(),
            "inline member registers"
        );

        // `time-blind` is an `id` member with nothing to resolve yet → missing.
        assert_eq!(profile.missing_members(&registry), ["time-blind"]);
    }

    #[test]
    fn builtin_profile_bundles_builtin_checks() {
        let profiles = load_builtin_profiles().expect("built-in profiles load");
        // Every built-in profile loads and every member resolves: an active
        // profile's members against the built-in active registry plus its
        // own compiled members, `passive-baseline`'s against the built-in
        // passive checks — and it lists only passive checks (no count trivia:
        // adding a profile must not break this test).
        let active = CheckRegistry::builtin().expect("built-in checks load");
        let passive = crate::scanner::PassiveRunner::builtin()
            .expect("built-in passive checks load")
            .check_ids();
        assert!(profiles.iter().any(|p| p.id() == "quick-web"));
        assert!(profiles.iter().any(|p| p.id() == "passive-baseline"));
        for p in &profiles {
            assert!(
                p.member_errors().is_empty(),
                "{}: {:?}",
                p.id(),
                p.member_errors()
            );
            assert!(!p.member_ids().is_empty(), "{}: no members", p.id());
            if p.id() == "passive-baseline" {
                for id in p.member_ids() {
                    assert!(
                        passive.iter().any(|x| x == id),
                        "passive-baseline: `{id}` is not a built-in passive check"
                    );
                }
            } else {
                let mut registry = CheckRegistry::builtin().expect("built-in checks load");
                p.register_into(&mut registry);
                assert!(
                    p.missing_members(&registry).is_empty(),
                    "{}: unresolved members {:?}",
                    p.id(),
                    p.missing_members(&registry)
                );
                for id in p.member_ids() {
                    assert!(
                        !passive.iter().any(|x| x == id) || active.get(id).is_some(),
                        "{}: `{id}` is a passive check in an active profile",
                        p.id()
                    );
                }
            }
        }
        let quick = profiles
            .iter()
            .find(|p| p.id() == "quick-web")
            .expect("quick-web is built in");
        assert!(
            quick.member_errors().is_empty(),
            "{:?}",
            quick.member_errors()
        );
        assert_eq!(quick.loaded_count(), 4, "four ref members compile");

        let mut registry = CheckRegistry::new();
        quick.register_into(&mut registry);
        assert!(registry.get("reflected-input").is_some());
        assert!(registry.get("host-injection").is_some());
        assert!(quick.missing_members(&registry).is_empty());
        // Both selected (info threshold admits every severity).
        let selected: Vec<&str> = quick
            .selected_checks(&registry)
            .iter()
            .map(|c| c.id())
            .collect();
        assert!(selected.contains(&"reflected-input"), "{selected:?}");
        assert!(selected.contains(&"host-injection"), "{selected:?}");
    }

    /// T2 Lane B defence in depth: no shipped built-in profile bundles an
    /// intrusive member. The agent `scan` tool resolves profiles from
    /// [`load_builtin_profiles`] only and runs their selected members; its
    /// runtime guard refuses an intrusive member, but a built-in profile should
    /// never contain one in the first place — this catches a regression at build
    /// time, where it is loudest.
    #[test]
    fn builtin_profiles_bundle_no_intrusive_member() {
        let profiles = load_builtin_profiles().expect("built-in profiles load");
        for p in &profiles {
            let mut registry = CheckRegistry::builtin().expect("built-in checks load");
            p.register_into(&mut registry);
            for check in p.selected_checks(&registry) {
                assert!(
                    !check.is_intrusive(),
                    "built-in profile `{}` bundles intrusive check `{}`",
                    p.id(),
                    check.id()
                );
            }
        }
    }

    /// SC1 review R4: a time-based check costs seconds per payload and
    /// loads the target; no shipped profile runs one by default (the user
    /// adds `time-blind`/`time-delay` on purpose). Checked on what the
    /// profile would actually run (its selected members), by the presence of
    /// a `time` matcher — not by check id, so a new time check is covered.
    #[test]
    fn builtin_profiles_run_no_time_based_check() {
        use crate::matcher::MatcherKind;
        let profiles = load_builtin_profiles().expect("built-in profiles load");
        for p in &profiles {
            let mut registry = CheckRegistry::builtin().expect("built-in checks load");
            p.register_into(&mut registry);
            for check in p.selected_checks(&registry) {
                let timed = check
                    .detect()
                    .of
                    .iter()
                    .any(|m| m.matcher.meta().kind == MatcherKind::Time);
                assert!(
                    !timed,
                    "built-in profile `{}` runs time-based check `{}` by default",
                    p.id(),
                    check.id()
                );
            }
        }
        // The decision's named case: `time-blind` left `injection-signals`.
        let injection = profiles
            .iter()
            .find(|p| p.id() == "injection-signals")
            .expect("injection-signals ships");
        let mut registry = CheckRegistry::builtin().expect("built-in checks load");
        injection.register_into(&mut registry);
        let ids: Vec<&str> = injection
            .selected_checks(&registry)
            .iter()
            .map(|c| c.id())
            .collect();
        assert!(!ids.contains(&"time-blind"), "{ids:?}");
    }

    #[test]
    fn unknown_profile_key_is_a_positioned_error() {
        let err = load(
            r#"
            [profile]
            id = "x"
            bogus = 1
            [[profile.check]]
            id = "c"
            "#,
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("TOML parse error"), "got: {msg}");
        assert!(msg.contains("line"), "carries a position: {msg}");
        assert!(msg.contains("bogus"), "names the key: {msg}");
    }

    #[test]
    fn unknown_member_key_is_a_positioned_error() {
        let err = load(
            r#"
            [profile]
            id = "x"
            [[profile.check]]
            id = "c"
            nonsense = true
            "#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("nonsense"));
    }

    #[test]
    fn an_ambiguous_member_is_rejected() {
        let err = load(
            r#"
            [profile]
            id = "x"
            [[profile.check]]
            id = "c"
            ref = "other.toml"
            "#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("more than one"), "{err}");
    }

    #[test]
    fn a_member_with_no_source_is_rejected() {
        let err = load(
            r#"
            [profile]
            id = "x"
            [[profile.check]]
            disabled = true
            "#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("names no check"), "{err}");
    }

    #[test]
    fn no_members_is_rejected() {
        let err = load(
            r#"
            [profile]
            id = "x"
            "#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("at least one"), "{err}");
    }

    #[test]
    fn a_failing_member_check_is_reported_not_dropped() {
        // The inline member is malformed (no payloads); it is collected as an
        // error, and the profile still loads with its other member.
        let profile = load(
            r#"
            [profile]
            id = "x"
            [[profile.check]]
            inline = """
            [check]
            id = "broken"
            kind = "single"
            [check.detect]
            mode = "any"
              [[check.detect.of]]
              type = "signature"
              patterns = ["x"]
            """
            [[profile.check]]
            id = "ok-ref"
            "#,
        )
        .expect("profile still loads");
        assert_eq!(profile.loaded_count(), 0);
        assert_eq!(profile.member_errors().len(), 1);
        assert_eq!(profile.member_errors()[0].reference, "inline");
        assert!(
            profile.member_errors()[0].message.contains("payloads"),
            "{:?}",
            profile.member_errors()
        );
    }

    #[test]
    fn severity_threshold_filters_selection() {
        // A high threshold keeps only the high-severity built-in (time-blind).
        let profile = Profile::load(
            br#"
            [profile]
            id = "strict"
            severity_threshold = "high"
            [[profile.check]]
            ref = "reflected-probe.toml"
            [[profile.check]]
            ref = "time-blind-probe.toml"
            "#,
            &SliceCheckSource::new(super::super::check::builtin_check_files()),
            &NoFileResolver,
        )
        .expect("loads");
        let mut registry = CheckRegistry::new();
        profile.register_into(&mut registry);
        let selected: Vec<&str> = profile
            .selected_checks(&registry)
            .iter()
            .map(|c| c.id())
            .collect();
        assert_eq!(
            selected,
            ["time-blind"],
            "info-severity reflected is filtered out"
        );
    }

    #[test]
    fn disabled_member_is_not_selected() {
        let profile = Profile::load(
            br#"
            [profile]
            id = "d"
            disabled = ["host-injection"]
            [[profile.check]]
            ref = "reflected-probe.toml"
            [[profile.check]]
            ref = "host-injection-probe.toml"
            [[profile.check]]
            ref = "time-blind-probe.toml"
            disabled = true
            "#,
            &SliceCheckSource::new(super::super::check::builtin_check_files()),
            &NoFileResolver,
        )
        .expect("loads");
        let mut registry = CheckRegistry::new();
        profile.register_into(&mut registry);
        let selected: Vec<&str> = profile
            .selected_checks(&registry)
            .iter()
            .map(|c| c.id())
            .collect();
        // host-injection is in the disabled list; time-blind is member-disabled.
        assert_eq!(selected, ["reflected-input"], "{selected:?}");
    }

    #[test]
    fn oversized_profile_is_bounded() {
        let huge = vec![b'#'; MAX_PROFILE_BYTES + 1];
        let err = Profile::load(&huge, &NoCheckSource, &NoFileResolver).unwrap_err();
        assert!(matches!(err, ProfileLoadError::TooLarge { .. }));
    }

    #[test]
    fn too_many_members_is_bounded() {
        let mut toml = String::from("[profile]\nid = \"big\"\n");
        for _ in 0..(MAX_MEMBERS + 1) {
            toml.push_str("[[profile.check]]\nid = \"c\"\n");
        }
        let err = load(&toml).unwrap_err();
        assert!(matches!(err, ProfileLoadError::TooManyMembers { .. }));
    }

    #[test]
    fn capped_clamps_member_budget_down_only() {
        let profile = load(PROFILE).unwrap();
        let mut registry = CheckRegistry::new();
        profile.register_into(&mut registry);
        let check = registry.get("reflected").unwrap();
        // The inline check declares max_requests default (200); the profile caps
        // to 40, and the remaining-budget argument can only lower it further.
        let capped = profile.capped(check, Some(10));
        assert_eq!(capped.run_config().max_requests, 10);
        let capped = profile.capped(check, None);
        assert_eq!(capped.run_config().max_requests, 40);
    }

    /// QA-2637: a disabled check named by a profile is reported, not run.
    /// QA-2641: SC5 re-enabled `forbidden-bypass-path`, so the disabled
    /// member is a test check pushed into the registry.
    #[test]
    fn a_disabled_member_is_reported_not_selected() {
        let mut registry = CheckRegistry::builtin().expect("built-ins load");
        let off = r#"
            [check]
            id = "qa-off"
            kind = "single"
            contexts = ["param.value"]
            payloads = ["hexe1"]
            disabled = true
            [check.detect]
            mode = "any"
              [[check.detect.of]]
              type = "reflect"
        "#;
        registry.push(
            crate::scanner::Check::from_toml(off.as_bytes(), &NoFileResolver)
                .expect("a disabled check loads"),
        );
        let toml = r#"
            [profile]
            id = "p"
            name = "P"
            [[profile.check]]
            id = "qa-off"
            [[profile.check]]
            id = "forbidden-bypass-header"
        "#;
        let profile =
            Profile::load(toml.as_bytes(), &NoCheckSource, &NoFileResolver).expect("loads");
        let ids: Vec<&str> = profile
            .selected_checks(&registry)
            .iter()
            .map(|c| c.id())
            .collect();
        assert_eq!(ids, ["forbidden-bypass-header"]);
        assert_eq!(profile.disabled_members(&registry), ["qa-off"]);
        assert!(profile.missing_members(&registry).is_empty());
    }
}
