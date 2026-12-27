//! SC3 engine acceptance (plan §3 SC3, §6): late hits (an interaction after
//! `oast_wait_secs` reopens the task as an issue marked `late`; one for a
//! deleted task is dropped), the `smtp` channel, the check shapes the plan
//! states (intrusive, time-based members), and the `oast` profile offered
//! only when an Oracle backend is configured. Every failure message starts
//! with its reason class (`unknown check`, `no issue`, `unexpected issue`).

use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, SystemTime};

use hexe_core::findings::Severity;
use hexe_core::matcher::MatcherKind;
use hexe_core::oast::{Interaction, InteractionFilter, InteractionId, InteractionKind, PayloadId};
use hexe_core::scanner::{
    offered_builtin_profiles, Check, CheckRegistry, Issue, LateWatch, NoFileResolver, ScanSpec,
    TaskBook, TaskState, Verdict,
};

use crate::assert::{describe, fixture, report_of, run_or_panic};
use crate::fixture::{self, Band, Fixture, Run, RunOpts};
use crate::server::{OastMode, OastSide};

/// The SC3 checks that are safe (on in the `oast` profile).
const SAFE_OOB: &[&str] = &[
    "oob-interaction",
    "external-interaction",
    "blind-injection-oast",
    "canary-oracle",
];

/// An interaction of `kind` on payload `id`, stamped `offset_secs` from now
/// (negative: in the past).
fn interaction(id: &PayloadId, kind: InteractionKind, offset_secs: i64, n: u32) -> Interaction {
    let now = SystemTime::now();
    let off = Duration::from_secs(offset_secs.unsigned_abs());
    let at = if offset_secs < 0 {
        now.checked_sub(off).unwrap_or(SystemTime::UNIX_EPOCH)
    } else {
        now + off
    };
    Interaction {
        no_server_time: false,
        id: InteractionId::new(format!("virt{n}")),
        kind,
        at,
        client_ip: IpAddr::V4(Ipv4Addr::new(192, 0, 2, 44)),
        client_port: 41_000,
        dns: None,
        http: None,
        smtp: None,
        payload_id: id.clone(),
        custom_data: None,
        server: Some(OastSide::location()),
        provider: None,
    }
}

/// The run's late watch, or a `no issue` failure.
fn watch_of<'a>(f: &Fixture, run: &'a Run) -> &'a LateWatch {
    let report = report_of(f, run);
    assert!(
        matches!(report.verdict, Verdict::Inconclusive { .. }),
        "{}: unexpected issue: the in-run verdict is {}, want inconclusive",
        f.id,
        describe(&report.verdict)
    );
    match &run.late {
        Some(w) => w,
        None => panic!(
            "{}: no issue: the inconclusive out-of-band run left no late watch",
            f.id
        ),
    }
}

/// A callback for every planted payload, 30 s (virtual) after now.
fn virtual_late_hits(watch: &LateWatch) -> Vec<Interaction> {
    watch
        .payload_ids()
        .iter()
        .enumerate()
        .map(|(n, id)| interaction(id, InteractionKind::Http, 30, n as u32))
        .collect()
}

/// The issue a late watch judges, or a `no issue` failure.
fn late_issue(f: &Fixture, watch: &LateWatch, hits: &[Interaction]) -> Issue {
    match watch.judge(hits) {
        Some(i) => i,
        None => panic!("{}: no issue: the late callback was not judged", f.id),
    }
}

fn assert_late(f: &Fixture, run: &Run, issue: &Issue, check: &str, severity: Severity) {
    assert_eq!(issue.check_id, check, "{}: wrong check id", f.id);
    assert!(
        issue.is_late(),
        "{}: no issue: the issue is not marked late",
        f.id
    );
    assert_eq!(issue.severity, severity, "{}: grade: severity", f.id);
    assert!(
        Band::Certain.holds(issue.confidence),
        "{}: grade: confidence {:.3}, want certain",
        f.id,
        issue.confidence
    );
    assert!(
        !issue.oast.is_empty(),
        "{}: evidence: no out-of-band interaction on the late issue",
        f.id
    );
    let txns = &report_of(f, run).transactions;
    assert!(
        issue.hit.txns.iter().any(|t| txns.contains(t)),
        "{}: evidence: the late issue names none of the run's probe txns ({:?})",
        f.id,
        issue.hit.txns
    );
}

// --- late hits ----------------------------------------------------------------

/// `rendered-fetch` TP (plan §6): the renderer fetches 2.5 s after the probe,
/// after the 1 s wait. The run is inconclusive; the callback, fetched later
/// from the Oracle, gives a `late` issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rendered_fetch_late_callback_gives_a_late_issue() {
    let f = fixture("rendered-fetch", "trap_late_in_run");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    assert_eq!(watch.check_id(), "rendered-fetch");
    assert!(
        !watch.payload_ids().is_empty(),
        "{}: no issue: the watch holds no planted payload",
        f.id
    );
    tokio::time::sleep(Duration::from_millis(3_000)).await;
    let client = run
        .oast_client
        .as_ref()
        .expect("HARNESS ERROR: no Oracle client on an out-of-band run");
    let filter = InteractionFilter::Or(
        watch
            .payload_ids()
            .iter()
            .cloned()
            .map(InteractionFilter::by_payload_id)
            .collect(),
    );
    let hits = client
        .interactions(&filter)
        .await
        .expect("HARNESS ERROR: Oracle poll");
    assert!(
        !hits.is_empty(),
        "HARNESS ERROR: the fixture's late callback was not recorded"
    );
    let issue = late_issue(&f, watch, &hits);
    assert_late(&f, &run, &issue, "rendered-fetch", Severity::Medium);
}

/// `rendered-fetch` TP with a virtual clock: a callback stamped 30 s after
/// the scan ended still gives a `late` issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rendered_fetch_virtual_callback_30s_after_the_scan() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let issue = late_issue(&f, watch, &virtual_late_hits(watch));
    assert_late(&f, &run, &issue, "rendered-fetch", Severity::Medium);
}

/// A late watch ignores a callback for another payload id and one stamped
/// before the probe was sent (a stale label).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn late_watch_ignores_other_ids_and_stale_hits() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    // A payload of another client of the same backend.
    let other = {
        use hexe_core::oast::{OastBackend as _, PayloadOptions};
        let backend = run
            .oast_backend
            .as_ref()
            .expect("HARNESS ERROR: no Oracle backend on an out-of-band run");
        let c = backend
            .create_client()
            .await
            .expect("HARNESS ERROR: client");
        c.generate_payload(None, PayloadOptions::default())
            .expect("HARNESS ERROR: payload")
            .id()
            .clone()
    };
    let foreign = [interaction(&other, InteractionKind::Http, 30, 1)];
    if let Some(i) = watch.judge(&foreign) {
        panic!(
            "{}: unexpected issue: a late hit for another payload id ({:.2})",
            f.id, i.confidence
        );
    }
    let stale: Vec<Interaction> = watch
        .payload_ids()
        .iter()
        .enumerate()
        .map(|(n, id)| interaction(id, InteractionKind::Http, -3_600, n as u32))
        .collect();
    if let Some(i) = watch.judge(&stale) {
        panic!(
            "{}: unexpected issue: a hit stamped an hour before the probe ({:.2})",
            f.id, i.confidence
        );
    }
    // And the real thing still fires (so the quiet halves are not vacuous).
    let issue = late_issue(&f, watch, &virtual_late_hits(watch));
    assert!(issue.is_late(), "{}: no issue: not marked late", f.id);
}

/// The general rule (plan §3 SC3), on the shipped `oob-interaction`: its
/// late-callback trap stays inconclusive in the run, and the callback that
/// arrives after the wait gives a `late` issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oob_interaction_late_callback_gives_a_late_issue() {
    let f = fixture("oob-interaction", "trap_late_callback");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let issue = late_issue(&f, watch, &virtual_late_hits(watch));
    assert_late(&f, &run, &issue, "oob-interaction", Severity::Medium);
}

/// An issue inside the wait is not late.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_in_window_issue_is_not_late() {
    let f = fixture("rendered-fetch", "tp");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    let Some(issue) = report.issue() else {
        panic!("{}: no issue: {}", f.id, describe(&report.verdict));
    };
    assert!(!issue.is_late(), "{}: unexpected issue: marked late", f.id);
}

/// A task for `run`'s check and target, finished inconclusive.
fn finished_task(book: &mut TaskBook, f: &Fixture, run: &Run) -> hexe_core::scanner::ScanId {
    let check =
        fixture::load_check(f.check, &f.patches).unwrap_or_else(|e| panic!("{}: {e}", f.id));
    let point = run
        .target
        .point
        .clone()
        .expect("HARNESS ERROR: the fixture ran at a point");
    let spec = ScanSpec::new(
        run.target.target.clone(),
        run.target.template.clone(),
        point,
        check,
    );
    let task = book.create(spec, None, 1_000);
    let _ = book.update(&task.id, |t| {
        t.state = TaskState::Inconclusive {
            reason: "no out-of-band interaction within 1 s".into(),
        };
        t.ended_ms = Some(2_000);
    });
    let _ = book.take_changes();
    task.id
}

/// The late issue reopens its task: matched, one issue, its severity, and
/// the change is journalled for the task file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_issue_reopens_its_task() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let issue = late_issue(&f, watch, &virtual_late_hits(watch));
    let mut book = TaskBook::new();
    let id = finished_task(&mut book, &f, &run);
    assert!(
        book.record_late(&id, &issue, 40_000),
        "{}: no issue: the late issue did not reopen its task",
        f.id
    );
    let task = book.get(&id).expect("the task is still there");
    assert_eq!(
        task.state,
        TaskState::Matched,
        "{}: no issue: task state",
        f.id
    );
    assert_eq!(task.issues, 1, "{}: no issue: task issue count", f.id);
    assert_eq!(task.worst, Some(Severity::Medium), "{}: grade: worst", f.id);
    assert!(
        !book.take_changes().is_empty(),
        "{}: no issue: the reopened task is not journalled",
        f.id
    );
}

/// A late hit whose task was deleted is dropped, never a crash, and books
/// nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_hit_for_a_deleted_task_is_dropped() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let issue = late_issue(&f, watch, &virtual_late_hits(watch));
    let mut book = TaskBook::new();
    let id = finished_task(&mut book, &f, &run);
    assert_eq!(book.clear_finished(), 1, "HARNESS ERROR: task not cleared");
    assert!(
        !book.record_late(&id, &issue, 40_000),
        "{}: unexpected issue: a late hit reopened a deleted task",
        f.id
    );
    assert!(
        book.tasks().is_empty(),
        "{}: unexpected issue: a deleted task came back",
        f.id
    );
}

// --- smtp channel -------------------------------------------------------------

/// A check may listen on `smtp` (the channel exists in the grammar).
#[test]
fn a_callback_member_may_listen_on_smtp() {
    let src = r#"
[check]
id = "gt-smtp"
name = "smtp channel"
kind = "single"
severity = "low"
contexts = ["param.value"]
payloads = ["hexe@{{oast.host}}"]

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "callback"
  channels = ["smtp"]

[check.run]
calibrate = false
oast_wait_secs = 1
"#;
    let c = Check::from_toml(src.as_bytes(), &NoFileResolver).expect("smtp channel loads");
    assert!(c.has_callback());
}

/// `mail-interaction` listens on smtp, and a dns + http check never fires
/// on an smtp-only interaction.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dns_http_check_ignores_an_smtp_only_hit() {
    let f = fixture("oob-interaction", "tp").oast(OastMode::Prompt(&[InteractionKind::Smtp]));
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    assert!(
        matches!(report.verdict, Verdict::Inconclusive { .. }),
        "{}: unexpected issue: an smtp-only hit on a dns/http check gave {}",
        f.id,
        describe(&report.verdict)
    );
}

// --- check shapes -------------------------------------------------------------

fn sc3_check(id: &str) -> Check {
    fixture::load_check(id, &[]).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn has_kind(c: &Check, kind: MatcherKind) -> bool {
    c.detect().of.iter().any(|m| m.matcher.meta().kind == kind)
}

/// Plan §6 + Q4: `rendered-fetch` (stores a marker) and `mail-interaction`
/// (sends mail through the target) are intrusive; the other SC3 checks are
/// not. Every SC3 check plants an Oracle payload and listens for it.
#[test]
fn sc3_checks_are_classed_as_the_plan_says() {
    for id in crate::catalogue::SC3_CHECKS {
        let c = sc3_check(id);
        assert!(c.uses_oast(), "{id}: no issue: plants no Oracle payload");
        assert!(c.has_callback(), "{id}: no issue: no callback member");
        let want = matches!(*id, "rendered-fetch" | "mail-interaction");
        assert_eq!(
            c.is_intrusive(),
            want,
            "{id}: unexpected issue: intrusive is {}, plan says {want}",
            c.is_intrusive()
        );
    }
}

/// `blind-injection-oast` is `any` of signature and callback, with **no**
/// time member (plan §20.1: a delay is `time-delay`'s job, so the check can
/// run in the enabled `oast` profile); `canary-oracle` is `any` of reflect
/// and callback.
#[test]
fn sc3_detect_members_are_as_the_plan_says() {
    let blind = sc3_check("blind-injection-oast");
    for k in [MatcherKind::Signature, MatcherKind::Callback] {
        assert!(
            has_kind(&blind, k),
            "blind-injection-oast: no issue: no {k:?} member"
        );
    }
    assert!(
        !has_kind(&blind, MatcherKind::Time),
        "blind-injection-oast: unexpected issue: a time member (plan §20.1)"
    );
    let canary = sc3_check("canary-oracle");
    for k in [MatcherKind::Reflect, MatcherKind::Callback] {
        assert!(
            has_kind(&canary, k),
            "canary-oracle: no issue: no {k:?} member"
        );
    }
}

// --- the `oast` profile -----------------------------------------------------

fn selected(p: &hexe_core::scanner::Profile) -> Vec<Check> {
    let mut registry = CheckRegistry::builtin().expect("built-in checks load");
    p.register_into(&mut registry);
    p.selected_checks(&registry).into_iter().cloned().collect()
}

/// Without an Oracle backend no `oast` profile is offered, and no offered
/// profile runs a check that plants an Oracle payload.
#[test]
fn no_oast_profile_without_a_backend() {
    let offered = offered_builtin_profiles(false).expect("built-in profiles load");
    for p in &offered {
        assert_ne!(
            p.id(),
            "oast",
            "unexpected issue: the oast profile is offered without a backend"
        );
        for c in selected(p) {
            assert!(
                !c.uses_oast(),
                "unexpected issue: profile `{}` runs out-of-band check `{}` without a backend",
                p.id(),
                c.id()
            );
        }
    }
}

/// With a backend the `oast` profile is offered beside every other
/// profile; it runs the safe SC3 checks, and no intrusive or time-based
/// check (R4).
#[test]
fn the_oast_profile_is_offered_with_a_backend() {
    let without: Vec<String> = offered_builtin_profiles(false)
        .expect("built-in profiles load")
        .iter()
        .map(|p| p.id().to_owned())
        .collect();
    let with = offered_builtin_profiles(true).expect("built-in profiles load");
    for id in &without {
        assert!(
            with.iter().any(|p| p.id() == id),
            "unexpected issue: profile `{id}` is not offered with a backend"
        );
    }
    let Some(oast) = with.iter().find(|p| p.id() == "oast") else {
        panic!("unknown check: no built-in profile `oast` is offered with a backend");
    };
    let checks = selected(oast);
    let ids: Vec<&str> = checks.iter().map(Check::id).collect();
    for want in SAFE_OOB {
        assert!(
            ids.contains(want),
            "no issue: `oast` does not run `{want}` ({ids:?})"
        );
    }
    for c in &checks {
        assert!(
            c.uses_oast(),
            "unexpected issue: `oast` runs `{}`, which plants no label",
            c.id()
        );
        assert!(
            !c.is_intrusive(),
            "unexpected issue: `oast` runs intrusive `{}`",
            c.id()
        );
        assert!(
            !has_kind(c, MatcherKind::Time),
            "unexpected issue: `oast` runs time-based `{}` by default",
            c.id()
        );
    }
}

// --- QA (Phase 4) adversarial late-hit cases --------------------------------

/// The same late hits recorded twice on one task count one issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_a_repeated_late_hit_counts_once_on_its_task() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let hits = virtual_late_hits(watch);
    let first = late_issue(&f, watch, &hits);
    let again = late_issue(&f, watch, &hits);
    let mut book = TaskBook::new();
    let id = finished_task(&mut book, &f, &run);
    assert!(book.record_late(&id, &first, 40_000), "{}: no issue", f.id);
    let _ = book.record_late(&id, &again, 41_000);
    let task = book.get(&id).expect("task");
    assert_eq!(
        task.issues, 1,
        "{}: unexpected issue: one late flaw counted {} times",
        f.id, task.issues
    );
}

/// 10 000 late hits (a flood or a hostile Oracle) judge quickly to one
/// issue carrying a bounded number of interactions.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_a_late_hit_flood_is_bounded() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let id = watch.payload_ids()[0].clone();
    let flood: Vec<Interaction> = (0..10_000u32)
        .map(|n| interaction(&id, InteractionKind::Http, 30, n))
        .collect();
    let t = crate::test_clock::Work::start();
    let issue = late_issue(&f, watch, &flood);
    assert!(
        t.cpu() < Duration::from_secs(2),
        "{}: took {:?}",
        f.id,
        t.cpu()
    );
    assert!(
        issue.oast.len() <= hexe_core::scanner::oast::MAX_ISSUE_INTERACTIONS,
        "{}: unexpected issue: {} interactions on one issue",
        f.id,
        issue.oast.len()
    );
}

/// A late hit over a channel the check does not listen on is dropped
/// (`rendered-fetch` listens on dns/http, not smtp).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_a_late_hit_on_an_unclaimed_channel_is_dropped() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let smtp: Vec<Interaction> = watch
        .payload_ids()
        .iter()
        .enumerate()
        .map(|(n, id)| interaction(id, InteractionKind::Smtp, 30, n as u32))
        .collect();
    if let Some(i) = watch.judge(&smtp) {
        panic!(
            "{}: unexpected issue: a late smtp hit on a dns/http check ({:.2})",
            f.id, i.confidence
        );
    }
}

/// A late hit with a hostile, oversized interaction id keeps the issue's
/// copy bounded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_a_hostile_interaction_id_is_bounded() {
    let f = fixture("rendered-fetch", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let mut hit = interaction(&watch.payload_ids()[0], InteractionKind::Http, 30, 0);
    hit.id = InteractionId::new(format!("x\u{202e}\u{1b}[31m{}", "A".repeat(10_000)));
    let issue = late_issue(&f, watch, &[hit]);
    for o in &issue.oast {
        assert!(
            o.interaction_id.chars().count() <= 128,
            "{}: unexpected issue: a {}-char interaction id on the issue",
            f.id,
            o.interaction_id.chars().count()
        );
    }
}

/// The DNS-only late lead of `mail-interaction` stays tentative (as in the
/// run, plan §6).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_a_late_dns_only_mail_hit_stays_tentative() {
    let f = fixture("mail-interaction", "twin");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let watch = watch_of(&f, &run);
    let dns: Vec<Interaction> = watch
        .payload_ids()
        .iter()
        .enumerate()
        .map(|(n, id)| interaction(id, InteractionKind::Dns, 30, n as u32))
        .collect();
    let issue = late_issue(&f, watch, &dns);
    assert!(issue.is_late(), "{}: no issue: not marked late", f.id);
    assert!(
        Band::Tentative.holds(issue.confidence),
        "{}: grade: a late dns-only mail lead graded {:.2}",
        f.id,
        issue.confidence
    );
}
