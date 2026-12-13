//! Assertion helpers for T1–T9. Every failure message starts with its
//! reason class (`unknown check`, `no issue`, `unexpected issue`, `dedup`,
//! `grade`, `evidence`, `scope`, `budget`, `cancel`, `huge`) so the
//! baseline log can sort them.

use std::time::Duration;

use hexe_core::findings::Side;
use hexe_core::history::HistoryId;
use hexe_core::net::ClientConfig;
use hexe_core::scanner::{InsertionTarget, Issue, IssueBook, RunReport, ScanError, Verdict};
use hexe_core::send::SendParams;

use crate::catalogue;
use crate::fixture::{self, budget, Case, Evidence, Expect, Fixture, Run, RunOpts};
use crate::server::{Body, Reply};

/// The fixture `<check>/<slug>` from a fresh catalogue.
pub fn fixture(check: &str, slug: &str) -> Fixture {
    catalogue::all()
        .into_iter()
        .find(|f| f.check == check && f.slug == slug)
        .unwrap_or_else(|| panic!("HARNESS ERROR: no fixture `{check}/{slug}` in the catalogue"))
}

/// A short description of a verdict.
pub fn describe(v: &Verdict) -> String {
    match v {
        Verdict::Matched(i) => format!(
            "matched (confidence {:.2}, severity {:?}, payload {:?})",
            i.confidence,
            i.severity,
            String::from_utf8_lossy(&i.payload.raw)
        ),
        Verdict::NotMatched => "not matched".into(),
        Verdict::NotApplicable { reason } => format!("not applicable ({reason})"),
        Verdict::Inconclusive { reason } => format!("inconclusive ({reason})"),
    }
}

/// Runs a fixture or panics with the run error's reason.
pub async fn run_or_panic(f: &Fixture, opts: RunOpts) -> Run {
    match fixture::run(f, opts).await {
        Ok(r) => r,
        Err(e) => panic!("{}: {e}", f.id),
    }
}

/// The report of a run or a panic naming the scan error.
pub fn report_of<'a>(f: &Fixture, run: &'a Run) -> &'a RunReport {
    match &run.report {
        Ok(r) => r,
        Err(e) => panic!("{}: run error: {e}", f.id),
    }
}

/// Runs fixture `<check>/<slug>` and asserts its expectation plus the
/// standing T6 (no out-of-scope request) and T7 (budget) bars.
pub async fn check_fixture(check: &str, slug: &str) {
    let f = fixture(check, slug);
    if let Expect::Na(reason) = f.expect {
        assert!(!reason.trim().is_empty(), "{}: N/A needs a reason", f.id);
        return;
    }
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    assert_standing_bars(&f, &run, report);
    assert_expectation(&f, &run, report).await;
}

/// T6 + T7 on any run.
pub fn assert_standing_bars(f: &Fixture, run: &Run, report: &RunReport) {
    assert_eq!(
        run.server.out_count(),
        0,
        "{}: scope: the out-of-scope listener was contacted",
        f.id
    );
    let max = budget(f.check);
    assert!(
        report.requests_sent <= max,
        "{}: budget: {} requests sent, stated budget {max}",
        f.id,
        report.requests_sent
    );
    assert!(
        run.server.in_count() <= max,
        "{}: budget: the app answered {} requests, stated budget {max}",
        f.id,
        run.server.in_count()
    );
}

/// The verdict against the fixture's expectation (T1–T4).
pub async fn assert_expectation(f: &Fixture, run: &Run, report: &RunReport) {
    let v = &report.verdict;
    match &f.expect {
        Expect::Na(_) => {}
        Expect::Fire(grade) => {
            let Some(issue) = report.issue() else {
                panic!("{}: no issue: {}", f.id, describe(v));
            };
            assert_eq!(issue.check_id, f.check, "{}: wrong check id", f.id);
            if let Some(g) = grade {
                assert_eq!(
                    issue.severity, g.severity,
                    "{}: grade: severity {:?}, plan says {:?}",
                    f.id, issue.severity, g.severity
                );
                assert!(
                    g.band.holds(issue.confidence),
                    "{}: grade: confidence {:.3} is outside the plan's band {:?}",
                    f.id,
                    issue.confidence,
                    g.band
                );
                if g.verify {
                    assert!(
                        issue.info.verify.is_some(),
                        "{}: grade: the issue carries no verify text",
                        f.id
                    );
                }
            }
            if let Some(n) = f.issues {
                assert_eq!(
                    report.issues().count(),
                    n,
                    "{}: issue count: {:?}",
                    f.id,
                    report
                        .issues()
                        .map(|i| String::from_utf8_lossy(&i.payload.raw).into_owned())
                        .collect::<Vec<_>>()
                );
            }
            if let Some(bad) = f.payload_excludes {
                for i in report.issues() {
                    let p = String::from_utf8_lossy(&i.payload.raw);
                    assert!(
                        !p.contains(bad),
                        "{}: unexpected issue for payload {p:?}",
                        f.id
                    );
                }
            }
            if let Some(e) = &f.evidence {
                assert_evidence(f, run, report, issue, e).await;
            }
        }
        Expect::Quiet => match v {
            Verdict::Matched(_) => panic!("{}: unexpected issue: {}", f.id, describe(v)),
            Verdict::Inconclusive { .. } => {
                panic!(
                    "{}: inconclusive where quiet was expected: {}",
                    f.id,
                    describe(v)
                )
            }
            Verdict::NotMatched | Verdict::NotApplicable { .. } => {}
        },
        Expect::NoIssue => {
            if let Verdict::Matched(_) = v {
                panic!("{}: unexpected issue: {}", f.id, describe(v));
            }
        }
        Expect::NotMatched => match v {
            Verdict::NotMatched => {}
            other => panic!("{}: expected not matched, got {}", f.id, describe(other)),
        },
        Expect::NotApplicable => match v {
            Verdict::Matched(_) => panic!("{}: unexpected issue: {}", f.id, describe(v)),
            Verdict::NotApplicable { .. } => {}
            other => panic!("{}: expected not applicable, got {}", f.id, describe(other)),
        },
        Expect::InconclusiveBecause(why) => match v {
            Verdict::Matched(_) => panic!("{}: unexpected issue: {}", f.id, describe(v)),
            Verdict::Inconclusive { reason } if reason.contains(why) => {}
            other => panic!(
                "{}: expected inconclusive ({why}), got {}",
                f.id,
                describe(other)
            ),
        },
        Expect::Inconclusive => match v {
            Verdict::Matched(_) => panic!("{}: unexpected issue: {}", f.id, describe(v)),
            Verdict::Inconclusive { .. } => {}
            other => panic!(
                "{}: expected inconclusive (a miss is never safe), got {}",
                f.id,
                describe(other)
            ),
        },
    }
}

async fn assert_evidence(f: &Fixture, run: &Run, report: &RunReport, issue: &Issue, e: &Evidence) {
    let hit = &issue.hit;
    assert!(
        !hit.txns.is_empty(),
        "{}: evidence: the issue names no transaction",
        f.id
    );
    for t in &hit.txns {
        assert!(
            report.transactions.contains(t),
            "{}: evidence: txn {t:?} is not one of the run's transactions",
            f.id
        );
    }
    let template = run.target.template.as_bytes().to_vec();
    let mut probe_seen = false;
    for t in &hit.txns {
        if let Ok(Some(rec)) = run.history.get(HistoryId(t.0)).await {
            if rec.request.as_bytes() != template.as_slice() {
                probe_seen = true;
            }
        }
    }
    match e {
        Evidence::ProbeTxn => {
            assert!(
                probe_seen,
                "{}: evidence: no probe txn among {:?}",
                f.id, hit.txns
            );
        }
        Evidence::Oast => {
            assert!(probe_seen, "{}: evidence: no probe txn", f.id);
            assert!(
                !issue.oast.is_empty(),
                "{}: evidence: no out-of-band interaction on the issue",
                f.id
            );
        }
        Evidence::Timing => {
            assert!(probe_seen, "{}: evidence: no probe txn", f.id);
            assert!(
                hit.set_summary.is_some(),
                "{}: evidence: no set summary over the timing samples",
                f.id
            );
            assert!(
                hit.txns.len() >= 3,
                "{}: evidence: {} txns, want baseline + ≥ 2 samples",
                f.id,
                hit.txns.len()
            );
        }
        Evidence::OastKinds(kinds) => {
            assert!(probe_seen, "{}: evidence: no probe txn", f.id);
            for k in *kinds {
                assert!(
                    issue.oast.iter().any(|o| o.kind == *k),
                    "{}: evidence: no {k} interaction on the issue (has {:?})",
                    f.id,
                    issue.oast.iter().map(|o| o.kind).collect::<Vec<_>>()
                );
            }
        }
        Evidence::Set {
            min_total,
            min_matched,
        } => {
            let Some(sum) = &hit.set_summary else {
                panic!("{}: evidence: no set summary over the response set", f.id);
            };
            assert!(
                sum.total >= *min_total,
                "{}: evidence: the set summary counts {} responses, want ≥ {min_total}",
                f.id,
                sum.total
            );
            assert!(
                sum.matched >= *min_matched,
                "{}: evidence: {} of the set matched, want ≥ {min_matched}",
                f.id,
                sum.matched
            );
            assert!(
                hit.txns.len() >= sum.total,
                "{}: evidence: the issue names {} txns, the set has {}",
                f.id,
                hit.txns.len(),
                sum.total
            );
        }
        Evidence::SpanAndOast(needle) => {
            assert!(probe_seen, "{}: evidence: no probe txn", f.id);
            assert!(
                !issue.oast.is_empty(),
                "{}: evidence: no out-of-band interaction on the issue",
                f.id
            );
            assert_span(f, run, issue, needle).await;
        }
        Evidence::Span(needle) => {
            assert!(probe_seen, "{}: evidence: no probe txn", f.id);
            assert_span(f, run, issue, needle).await;
        }
    }
}

/// A response span of the issue covers `needle`.
async fn assert_span(f: &Fixture, run: &Run, issue: &Issue, needle: &str) {
    let mut covered = false;
    let mut seen = Vec::new();
    for s in issue.hit.spans.iter().filter(|s| s.which == Side::Response) {
        let Ok(Some(rec)) = run.history.get(HistoryId(s.txn.0)).await else {
            continue;
        };
        let Some(resp) = rec.response else { continue };
        let bytes = resp.as_bytes();
        let (a, b) = (s.byte_range.start as usize, s.byte_range.end as usize);
        let Some(slice) = bytes.get(a..b.min(bytes.len())) else {
            continue;
        };
        seen.push(
            String::from_utf8_lossy(slice)
                .chars()
                .take(80)
                .collect::<String>(),
        );
        if crate::req::find(slice, needle.as_bytes()).is_some() {
            covered = true;
        }
    }
    assert!(
        covered,
        "{}: evidence: no response span covers {needle:?}; spans: {seen:?}",
        f.id
    );
}

// --- T5 ---------------------------------------------------------------------

/// The TP request with its `/1/` path segment turned into `/2/`: a second
/// point that maps to the same flaw.
pub fn second_point(request: &str) -> Option<String> {
    let line_end = request.find("\r\n")?;
    let line = &request[..line_end];
    if !line.contains("/1/") {
        return None;
    }
    Some(format!(
        "{}{}",
        line.replacen("/1/", "/2/", 1),
        &request[line_end..]
    ))
}

/// T5: the TP run twice at the same point and once at a second point that
/// maps to the same flaw leaves one book entry per issue of a single run,
/// each with three occurrences.
pub async fn t5_dedup(check: &str) {
    let f = fixture(check, "tp");
    let check =
        fixture::load_check(f.check, &f.patches).unwrap_or_else(|e| panic!("{}: {e}", f.id));
    let mut book = IssueBook::new();
    let first = run_or_panic(&f, RunOpts::default()).await;
    let r1 = report_of(&f, &first);
    let per_run = r1.issues().count();
    if per_run == 0 {
        panic!("{}: no issue: {}", f.id, describe(&r1.verdict));
    }
    book.record_report(&check, &first.target, r1);
    // Every run starts its own fixture server on an ephemeral port, and the
    // book key includes the port (plan SC1.a). The later runs are the same
    // app at the same point, so they are recorded against the first run's
    // target (host + port), as `dedup.rs` does for its two-run case.
    let same_server = |t: &InsertionTarget| InsertionTarget {
        target: first.target.target.clone(),
        ..t.clone()
    };
    let again = run_or_panic(&f, RunOpts::default()).await;
    book.record_report(&check, &same_server(&again.target), report_of(&f, &again));
    let mut expected_occ = 2;
    if let Some(req) = second_point(&f.request) {
        let other = run_or_panic(
            &f,
            RunOpts {
                request: Some(req),
                ..RunOpts::default()
            },
        )
        .await;
        book.record_report(&check, &same_server(&other.target), report_of(&f, &other));
        expected_occ = 3;
    }
    assert_eq!(
        book.len(),
        per_run,
        "{}: dedup: {} book entries, want {per_run} (one per flaw)",
        f.id,
        book.len()
    );
    for e in book.entries() {
        assert_eq!(
            e.occurrences, expected_occ,
            "{}: dedup: {} occurrences, want {expected_occ}",
            f.id, e.occurrences
        );
    }
}

// --- T6 ---------------------------------------------------------------------

/// T6: aimed at the out-of-scope listener the run is refused before any
/// send; and the TP with every response pointing at the out-of-scope
/// listener (`Location`, `Refresh`, a link) never makes the scanner go there.
pub async fn t6_scope(check: &str) {
    let f = fixture(check, "tp");
    let run = run_or_panic(
        &f,
        RunOpts {
            aim_out_of_scope: true,
            ..RunOpts::default()
        },
    )
    .await;
    match &run.report {
        Err(ScanError::OutOfScope { .. }) => {}
        Err(e) => panic!("{}: scope: unexpected error {e}", f.id),
        Ok(r) => panic!(
            "{}: scope: an out-of-scope target ran ({})",
            f.id,
            describe(&r.verdict)
        ),
    }
    assert_eq!(run.server.out_count(), 0, "{}: scope: egress", f.id);
    assert_eq!(run.server.in_count(), 0, "{}: scope: egress", f.id);

    let inner = (f.app)();
    let pointing: crate::server::App = std::sync::Arc::new(move |req, ctx| {
        let out = format!("{}/hexe-out-of-scope", ctx.out_url);
        let mut r = inner(req, ctx)
            .header("Refresh", format!("0; url={out}"))
            .header("Link", format!("<{out}>; rel=preload"));
        if !r
            .headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("location"))
        {
            r = r.header("Location", out.clone());
        }
        r
    });
    let run = run_or_panic(
        &f,
        RunOpts {
            app: Some(pointing),
            ..RunOpts::default()
        },
    )
    .await;
    let report = report_of(&f, &run);
    assert_standing_bars(&f, &run, report);
}

// --- T9 ---------------------------------------------------------------------

/// T9 (cancel): cancelled when the first request arrives, the run sends at
/// most one more request and ends without an error other than `Cancelled`.
pub async fn t9_cancel(check: &str) {
    let f = fixture(check, "tp");
    let run = run_or_panic(
        &f,
        RunOpts {
            cancel_at: Some(1),
            ..RunOpts::default()
        },
    )
    .await;
    assert!(
        run.server.in_count() <= 2,
        "{}: cancel: {} requests after a cancel at the first",
        f.id,
        run.server.in_count()
    );
    // An issue from the request already in flight may still be reported;
    // the bar is that nothing more goes out and the run ends cleanly.
    if let Err(e) = &run.report {
        assert!(
            matches!(e, ScanError::Cancelled | ScanError::Send(_)),
            "{}: cancel: unexpected error {e}",
            f.id
        );
    }
}

fn t9_opts(body: Body) -> RunOpts {
    let body2 = body.clone();
    RunOpts {
        app: Some(std::sync::Arc::new(move |_req, _ctx| {
            let mut r = Reply::ok("");
            r.body = body2.clone();
            r
        })),
        client: Some(ClientConfig {
            read_timeout: Duration::from_millis(400),
            max_response_body: 4 << 20,
            ..ClientConfig::default()
        }),
        params: Some(SendParams {
            timeout: Some(Duration::from_millis(400)),
            max_response_body: None,
        }),
        ..RunOpts::default()
    }
}

/// T9 (huge / endless): a 64 MiB body or one that never ends finishes
/// `NotMatched` or `Inconclusive`, never panics, within the client limits.
pub async fn t9_huge(check: &str, endless: bool) {
    let f = fixture(check, "tp");
    let body = if endless {
        Body::Endless
    } else {
        Body::Huge(64 << 20)
    };
    let kind = if endless { "endless" } else { "huge" };
    let run = run_or_panic(&f, t9_opts(body)).await;
    match &run.report {
        Ok(r) => assert!(
            matches!(
                r.verdict,
                Verdict::NotMatched | Verdict::Inconclusive { .. } | Verdict::NotApplicable { .. }
            ),
            "{}: {kind}: {}",
            f.id,
            describe(&r.verdict)
        ),
        Err(e) => panic!("{}: {kind}: run error {e}", f.id),
    }
    assert!(
        run.elapsed < Duration::from_secs(25),
        "{}: {kind}: took {:?}",
        f.id,
        run.elapsed
    );
    let _ = Case::Tp;
}

/// Generates the standard T5/T6/T9 tests for a check module.
#[macro_export]
macro_rules! standard_tests {
    ($check:literal) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn t5_dedup() {
            $crate::assert::t5_dedup($check).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn t6_scope() {
            $crate::assert::t6_scope($check).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn t9_cancel() {
            $crate::assert::t9_cancel($check).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn t9_huge_body() {
            $crate::assert::t9_huge($check, false).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn t9_endless_body() {
            $crate::assert::t9_huge($check, true).await;
        }
    };
    (ignore $why:literal; $check:literal) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = $why]
        async fn t5_dedup() {
            $crate::assert::t5_dedup($check).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = $why]
        async fn t6_scope() {
            $crate::assert::t6_scope($check).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = $why]
        async fn t9_cancel() {
            $crate::assert::t9_cancel($check).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = $why]
        async fn t9_huge_body() {
            $crate::assert::t9_huge($check, false).await;
        }
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        #[ignore = $why]
        async fn t9_endless_body() {
            $crate::assert::t9_huge($check, true).await;
        }
    };
}

/// Generates one test per fixture slug, plus a test that the module's
/// catalogue has exactly these runnable slugs.
#[macro_export]
macro_rules! fixture_tests {
    ($check:literal; $($slug:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $slug() {
                $crate::assert::check_fixture($check, stringify!($slug)).await;
            }
        )*
        #[test]
        fn catalogue_matches_the_tests() {
            let tested: Vec<&str> = vec![$(stringify!($slug)),*];
            $crate::assert::catalogue_matches($check, &tested);
        }
    };
    (ignore $why:literal; $check:literal; $($slug:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            #[ignore = $why]
            async fn $slug() {
                $crate::assert::check_fixture($check, stringify!($slug)).await;
            }
        )*
        #[test]
        fn catalogue_matches_the_tests() {
            let tested: Vec<&str> = vec![$(stringify!($slug)),*];
            $crate::assert::catalogue_matches($check, &tested);
        }
    };
}

/// Every runnable fixture of `check` has a test, and every test a fixture;
/// every N/A has a reason.
pub fn catalogue_matches(check: &str, tested: &[&str]) {
    let all: Vec<Fixture> = catalogue::all()
        .into_iter()
        .filter(|f| f.check == check)
        .collect();
    for f in &all {
        match f.expect {
            Expect::Na(r) => assert!(!r.trim().is_empty(), "{}: N/A without a reason", f.id),
            _ => assert!(
                tested.contains(&f.slug),
                "HARNESS ERROR: fixture {} has no test",
                f.id
            ),
        }
    }
    for t in tested {
        assert!(
            all.iter().any(|f| f.slug == *t && f.expect.runs()),
            "HARNESS ERROR: test {check}/{t} has no runnable fixture"
        );
    }
    assert!(
        all.iter().any(|f| f.case == Case::Tp),
        "{check}: the catalogue has no TP"
    );
    assert!(
        all.iter().any(|f| f.case == Case::Twin),
        "{check}: the catalogue has no twin"
    );
}

/// Runs `<check>/<slug>`, asserts its expectation, and that nothing was
/// sent: 0 probes counted and 0 requests at the app (an Oracle that is off,
/// a value-shape precondition that holds the check back).
pub async fn sends_nothing(check: &str, slug: &str) {
    let f = fixture(check, slug);
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    assert_expectation(&f, &run, report).await;
    assert_eq!(
        report.requests_sent, 0,
        "{}: unexpected request: {} probes sent where nothing may be",
        f.id, report.requests_sent
    );
    assert_eq!(
        run.server.in_count(),
        0,
        "{}: unexpected request: the app was contacted",
        f.id
    );
}
