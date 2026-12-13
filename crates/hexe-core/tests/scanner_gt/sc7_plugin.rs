//! SC7.b tests first (plan §8 "SC7.b — plugin matcher in a check"): a check
//! may name a registered plugin matcher with `type = "plugin:<id>"`.
//!
//! - It loads only when `<id>` is registered (and its plugin enabled);
//!   otherwise a **positioned** load error naming the id.
//! - At run time the plugin matcher decides like a built-in one.
//! - A panicking plugin matcher is contained: the run ends inconclusive,
//!   the plugin is disabled, nothing crashes.
//! - Unloading the plugin after the check loaded leaves the check unable
//!   to judge: inconclusive, never a claim.
//!
//! Runs go through the same scope-attached runner as the ground truth
//! (`fixture::run`), with the custom check passed in.

use std::sync::Arc;

use hexe_core::matcher::{
    HitRecord, MatchCtx, Matcher, MatcherKind, MatcherMeta, Verdict as MVerdict,
};
use hexe_core::plugin::{PluginRegistry, Registration};
use hexe_core::scanner::{Check, CheckLoadError, NoFileResolver, NoRecipeResolver, Verdict};

use crate::assert::describe;
use crate::fixture::{app, get, Case, Expect, Fixture, Run, RunOpts};
use crate::req::Src;
use crate::server::Reply;

const PLUGIN: &str = "vendor.sc7";
const MATCHER: &str = "vendor.hexe-body";
const MARK: &str = "hexePlugH1t";

/// Fires when any test response body contains [`MARK`].
struct BodyMatcher {
    meta: MatcherMeta,
}

impl Matcher for BodyMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }
    fn evaluate(&self, ctx: &MatchCtx<'_>) -> MVerdict {
        let id = self.meta.id.clone();
        for t in &ctx.test {
            let raw = t.response.as_bytes();
            if raw.windows(MARK.len()).any(|w| w == MARK.as_bytes()) {
                let mut hit = HitRecord::empty(id.clone(), 0.7);
                hit.touch_txn(t.txn);
                return MVerdict::new(id, true, 0.7, hit);
            }
        }
        MVerdict::miss(id)
    }
}

/// Panics on every evaluation.
struct PanicMatcher {
    meta: MatcherMeta,
}

impl Matcher for PanicMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }
    fn evaluate(&self, _ctx: &MatchCtx<'_>) -> MVerdict {
        panic!("hexe test matcher panics on purpose");
    }
}

fn registry_with(m: Arc<dyn Matcher>) -> (PluginRegistry, Registration) {
    let reg = PluginRegistry::new();
    let h = reg
        .register_matcher(PLUGIN, m)
        .expect("register the matcher");
    (reg, h)
}

fn body_matcher() -> Arc<dyn Matcher> {
    Arc::new(BodyMatcher {
        meta: MatcherMeta::new(MATCHER, "Body says hexe", MatcherKind::Signature),
    })
}

fn panic_matcher() -> Arc<dyn Matcher> {
    Arc::new(PanicMatcher {
        meta: MatcherMeta::new(MATCHER, "Panics", MatcherKind::Signature),
    })
}

/// The check text; `type = "plugin:<id>"` is on [`TYPE_LINE`].
fn check_text(id: &str) -> String {
    format!(
        r#"[check]
id = "sc7-plugin-probe"
name = "SC7 plugin matcher probe"
kind = "single"
severity = "low"
contexts = ["param.value"]
payloads = ["{MARK}"]

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "plugin:{id}"

[check.run]
max_requests = 4
"#
    )
}

/// The 1-based line of `type = "plugin:…"` in [`check_text`].
const TYPE_LINE: usize = 12;

fn load(id: &str, plugins: &PluginRegistry) -> Result<Check, CheckLoadError> {
    Check::from_toml_with_plugins(
        check_text(id).as_bytes(),
        &NoFileResolver,
        &NoRecipeResolver,
        plugins,
    )
}

fn shell(slug: &'static str, echo: bool) -> Fixture {
    let a = if echo {
        app(|req, _| {
            Reply::ok(format!(
                "<p>Results for {}</p>",
                Src::Query("q").get(req).unwrap_or_default()
            ))
        })
    } else {
        app(|_, _| Reply::ok("<p>No results</p>"))
    };
    Fixture::new(
        "sc7-plugin-probe",
        slug,
        Case::Tp,
        Expect::NoIssue,
        get("/app/1/search?q=hello", &[]),
        "q",
        a,
    )
}

async fn run_check(check: Check, echo: bool) -> Run {
    let f = shell("plugin", echo);
    crate::fixture::run(
        &f,
        RunOpts {
            check: Some(check),
            skip_offer_check: true,
            ..RunOpts::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("{}: {e}", f.id))
}

#[test]
fn the_check_text_names_the_type_on_the_stated_line() {
    // Harness self-check: the positioned-error test below depends on it.
    let text = check_text("x");
    assert_eq!(
        text.lines().nth(TYPE_LINE - 1).map(str::trim),
        Some("type = \"plugin:x\"")
    );
}

#[test]
fn a_registered_plugin_matcher_loads() {
    let (reg, _h) = registry_with(body_matcher());
    let c = load(MATCHER, &reg).unwrap_or_else(|e| panic!("does not load: {e}"));
    assert_eq!(c.id(), "sc7-plugin-probe");
}

#[test]
fn an_unknown_plugin_matcher_is_a_positioned_load_error() {
    let (reg, _h) = registry_with(body_matcher());
    let err = load("vendor.nope", &reg).expect_err("an unknown plugin matcher must not load");
    let msg = err.to_string();
    assert!(msg.contains("plugin:vendor.nope"), "names the id: {msg}");
    assert!(
        msg.contains(&format!("line {TYPE_LINE}")),
        "positioned at the `type` line {TYPE_LINE}: {msg}"
    );
}

#[test]
fn a_plugin_matcher_needs_a_registry_entry_not_just_any_registry() {
    // No registry entry at all, and the plain loader: both refuse.
    let empty = PluginRegistry::new();
    assert!(load(MATCHER, &empty).is_err());
    assert!(Check::from_toml(check_text(MATCHER).as_bytes(), &NoFileResolver).is_err());
}

#[test]
fn an_empty_plugin_id_is_a_load_error() {
    let (reg, _h) = registry_with(body_matcher());
    let err = load("", &reg).expect_err("`plugin:` alone must not load");
    assert!(
        err.to_string().contains(&format!("line {TYPE_LINE}")),
        "{err}"
    );
}

#[test]
fn an_unloaded_plugin_matcher_no_longer_loads() {
    let (reg, h) = registry_with(body_matcher());
    load(MATCHER, &reg).unwrap_or_else(|e| panic!("does not load while registered: {e}"));
    drop(h);
    let err = load(MATCHER, &reg).expect_err("unloaded: the check must not load");
    assert!(
        err.to_string().contains(&format!("line {TYPE_LINE}")),
        "{err}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugin_matcher_decides_the_run() {
    let (reg, _h) = registry_with(body_matcher());
    let check = load(MATCHER, &reg).unwrap_or_else(|e| panic!("does not load: {e}"));
    let run = run_check(check.clone(), true).await;
    let report = run
        .report
        .as_ref()
        .unwrap_or_else(|e| panic!("run error {e}"));
    let issue = report
        .issue()
        .unwrap_or_else(|| panic!("no issue: {}", describe(&report.verdict)));
    assert_eq!(issue.check_id, "sc7-plugin-probe");

    let run = run_check(check, false).await;
    let report = run
        .report
        .as_ref()
        .unwrap_or_else(|e| panic!("run error {e}"));
    assert!(
        matches!(report.verdict, Verdict::NotMatched),
        "a quiet page: {}",
        describe(&report.verdict)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panicking_plugin_matcher_is_contained() {
    let (reg, _h) = registry_with(panic_matcher());
    let check = load(MATCHER, &reg).unwrap_or_else(|e| panic!("does not load: {e}"));
    let run = run_check(check, true).await;
    let report = run
        .report
        .as_ref()
        .unwrap_or_else(|e| panic!("a contained panic is a verdict, not a run error: {e}"));
    assert!(
        matches!(report.verdict, Verdict::Inconclusive { .. }),
        "inconclusive, never a claim: {}",
        describe(&report.verdict)
    );
    assert!(reg.is_disabled(PLUGIN), "the panicking plugin is disabled");
    assert!(reg.take_faults().iter().any(|f| f.plugin_id == PLUGIN));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_check_whose_plugin_unloaded_is_inconclusive() {
    let (reg, h) = registry_with(body_matcher());
    let check = load(MATCHER, &reg).unwrap_or_else(|e| panic!("does not load: {e}"));
    drop(h);
    let run = run_check(check, true).await;
    let report = run
        .report
        .as_ref()
        .unwrap_or_else(|e| panic!("run error {e}"));
    assert!(
        matches!(report.verdict, Verdict::Inconclusive { .. }),
        "the matcher is gone: {}",
        describe(&report.verdict)
    );
}

#[test]
fn a_plugin_member_mixes_with_builtin_members() {
    let (reg, _h) = registry_with(body_matcher());
    let text = check_text(MATCHER).replace(
        "[check.run]",
        "  [[check.detect.of]]\n  type = \"reflect\"\n  weight = 0.5\n\n[check.run]",
    );
    Check::from_toml_with_plugins(text.as_bytes(), &NoFileResolver, &NoRecipeResolver, &reg)
        .unwrap_or_else(|e| panic!("a mixed detect does not load: {e}"));
}

// --- phase 4: a plugin matcher that lies about its confidence ---------------------

/// Builds its verdict by hand (the fields are public), past `Verdict::new`'s
/// clamp: matched, with `confidence` as given.
struct RawConfidence {
    meta: MatcherMeta,
    confidence: f64,
}

impl Matcher for RawConfidence {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }
    fn evaluate(&self, ctx: &MatchCtx<'_>) -> MVerdict {
        let id = self.meta.id.clone();
        let mut hit = HitRecord::empty(id.clone(), self.confidence);
        if let Some(t) = ctx.test.first() {
            hit.touch_txn(t.txn);
        }
        MVerdict {
            matched: true,
            confidence: self.confidence,
            evidence: hit,
            matcher: id,
        }
    }
}

/// A plugin's NaN, negative or above-1 confidence never reaches an issue
/// unclamped (an issue's confidence is a finite `0..=1`, or there is no
/// issue), and never panics the run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugin_confidence_outside_0_1_is_never_reported_as_is() {
    for c in [f64::NAN, f64::INFINITY, -3.0, 7.5] {
        let (reg, _h) = registry_with(Arc::new(RawConfidence {
            meta: MatcherMeta::new(MATCHER, "Raw", MatcherKind::Signature),
            confidence: c,
        }));
        let check = load(MATCHER, &reg).unwrap_or_else(|e| panic!("does not load: {e}"));
        let run = run_check(check, true).await;
        let report = run
            .report
            .as_ref()
            .unwrap_or_else(|e| panic!("confidence {c}: run error {e}"));
        if let Some(issue) = report.issue() {
            assert!(
                issue.confidence.is_finite() && (0.0..=1.0).contains(&issue.confidence),
                "confidence {c} reported as {}",
                issue.confidence
            );
            assert!(
                issue.hit.confidence.is_finite() && (0.0..=1.0).contains(&issue.hit.confidence),
                "confidence {c}: evidence says {}",
                issue.hit.confidence
            );
        }
        assert!(reg.take_faults().is_empty(), "confidence {c}: a fault");
    }
}
