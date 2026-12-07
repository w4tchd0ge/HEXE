//! `scanner_scorecard`: runs every catalogued fixture and prints a
//! TP/FP/TN/FN matrix per check. With `HEXE_SCORECARD_WRITE=1` it rewrites
//! `docs/design/scanner-scorecard.md`. It reports and never fails on a
//! mismatch: the per-check tests hold the bar. Also T8 (determinism).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use hexe_core::scanner::Verdict;
use tokio::sync::Semaphore;

use crate::catalogue::{self, PASSIVE_CHECKS, SC1_CHECKS};
use crate::fixture::{run, Case, Expect, Fixture, RunError, RunOpts};

/// How one fixture scored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Score {
    Tp,
    Fp,
    Tn,
    Fn,
    /// The run did not produce a verdict (unknown check, no point, error).
    Err,
}

#[derive(Default)]
struct Row {
    tp: usize,
    fp: usize,
    tn: usize,
    fn_: usize,
    err: usize,
    na: usize,
    wrong: Vec<String>,
}

fn verdict_word(v: &Verdict) -> &'static str {
    match v {
        Verdict::Matched(_) => "issue",
        Verdict::NotMatched => "not matched",
        Verdict::NotApplicable { .. } => "not applicable",
        Verdict::Inconclusive { .. } => "inconclusive",
    }
}

async fn score(f: Fixture) -> (Fixture, Score, String) {
    let r = run(&f, RunOpts::default()).await;
    let (score, note) = match r {
        Err(e @ RunError::UnknownCheck(_)) => (Score::Err, e.to_string()),
        Err(e) => (Score::Err, e.to_string()),
        Ok(run) => match &run.report {
            Err(e) => (Score::Err, format!("run error: {e}")),
            Ok(rep) => {
                let fired = rep.verdict.matched();
                let s = match (&f.expect, fired) {
                    (Expect::Fire(_), true) => Score::Tp,
                    (Expect::Fire(_), false) => Score::Fn,
                    (_, true) => Score::Fp,
                    (_, false) => Score::Tn,
                };
                (s, verdict_word(&rep.verdict).to_owned())
            }
        },
    };
    (f, score, note)
}

/// Scores one passive fixture (plan §5) through the passive driver.
async fn score_passive(
    f: crate::passive::PassiveFixture,
) -> (String, String, String, Score, String) {
    use crate::passive::{run_passive, POpts};
    let r = run_passive(&f, POpts::default()).await;
    let (score, note) = match r {
        Err(e) => (Score::Err, e.to_string()),
        Ok(run) => {
            let fired = !run.entries(f.check).is_empty();
            let s = match (&f.expect, fired) {
                (Expect::Fire(_), true) => Score::Tp,
                (Expect::Fire(_), false) => Score::Fn,
                (_, true) => Score::Fp,
                (_, false) => Score::Tn,
            };
            (s, if fired { "issue" } else { "no issue" }.to_owned())
        }
    };
    (
        f.check.to_owned(),
        f.slug.to_owned(),
        f.case.label(),
        score,
        note,
    )
}

/// Scores the whole catalogue (eight runs at a time).
async fn score_all() -> (BTreeMap<String, Row>, usize) {
    let sem = Arc::new(Semaphore::new(8));
    let mut handles = Vec::new();
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    let all = catalogue::all();
    let total = all.len();
    for f in all {
        if let Expect::Na(_) = f.expect {
            rows.entry(f.check.to_owned()).or_default().na += 1;
            continue;
        }
        let sem = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            score(f).await
        }));
    }
    for h in handles {
        let Ok((f, s, note)) = h.await else { continue };
        let row = rows.entry(f.check.to_owned()).or_default();
        match s {
            Score::Tp => row.tp += 1,
            Score::Fp => row.fp += 1,
            Score::Tn => row.tn += 1,
            Score::Fn => row.fn_ += 1,
            Score::Err => row.err += 1,
        }
        if matches!(s, Score::Fp | Score::Fn | Score::Err) {
            row.wrong.push(format!(
                "`{}` ({}, {:?}): {note}",
                f.slug,
                f.case.label(),
                s
            ));
        }
    }
    let passive = catalogue::passive();
    let total = total + passive.len();
    let mut phandles = Vec::new();
    for f in passive {
        if let Expect::Na(_) = f.expect {
            rows.entry(f.check.to_owned()).or_default().na += 1;
            continue;
        }
        let sem = sem.clone();
        phandles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            score_passive(f).await
        }));
    }
    for h in phandles {
        let Ok((check, slug, case, s, note)) = h.await else {
            continue;
        };
        let row = rows.entry(check).or_default();
        match s {
            Score::Tp => row.tp += 1,
            Score::Fp => row.fp += 1,
            Score::Tn => row.tn += 1,
            Score::Fn => row.fn_ += 1,
            Score::Err => row.err += 1,
        }
        if matches!(s, Score::Fp | Score::Fn | Score::Err) {
            row.wrong.push(format!("`{slug}` ({case}, {s:?}): {note}"));
        }
    }
    for r in rows.values_mut() {
        r.wrong.sort();
    }
    (rows, total)
}

fn render(rows: &BTreeMap<String, Row>, total: usize) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "# Scanner scorecard (Phase SC)\n");
    let _ = writeln!(
        s,
        "Generated by `cargo test -p hexe-core --test scanner_gt scanner_scorecard` with \
         `HEXE_SCORECARD_WRITE=1`. Do not edit by hand. Plan: \
         `docs/design/scanner-checks-plan.md` (§2 bar, §4 SC1 checks, §5 SC2 passive checks).\n"
    );
    let _ = writeln!(
        s,
        "A fixture that expects an issue scores **TP** when the check fires and **FN** when it \
         does not; every other fixture (twin, traps, not-applicable, inconclusive, not-claimed) \
         scores **FP** when the check fires and **TN** when it does not. **Err** is a run with no \
         verdict (unknown check, no insertion point). Grades, evidence, dedup, scope and budget \
         are held by the per-check tests, not here. {total} fixtures catalogued.\n"
    );
    for (title, checks) in [
        ("## Active checks (SC1)\n", SC1_CHECKS),
        (
            "## Passive checks (SC2)\n\nRun through the passive driver (history → \
             `PassiveRunner` observer → `IssueBook`); a fixture fires when the book holds an \
             entry for its check.\n",
            PASSIVE_CHECKS,
        ),
    ] {
        table(&mut s, title, checks, rows);
    }
    s
}

/// One section: the matrix of `checks` and its mismatches.
fn table(s: &mut String, title: &str, checks: &[&str], rows: &BTreeMap<String, Row>) {
    let _ = writeln!(s, "{title}");
    let _ = writeln!(s, "| Check | TP | FP | TN | FN | Err | N/A |");
    let _ = writeln!(s, "|---|---:|---:|---:|---:|---:|---:|");
    let mut sum = Row::default();
    for c in checks {
        let Some(r) = rows.get(*c) else { continue };
        let _ = writeln!(
            s,
            "| `{c}` | {} | {} | {} | {} | {} | {} |",
            r.tp, r.fp, r.tn, r.fn_, r.err, r.na
        );
        sum.tp += r.tp;
        sum.fp += r.fp;
        sum.tn += r.tn;
        sum.fn_ += r.fn_;
        sum.err += r.err;
        sum.na += r.na;
    }
    let _ = writeln!(
        s,
        "| **all** | {} | {} | {} | {} | {} | {} |\n",
        sum.tp, sum.fp, sum.tn, sum.fn_, sum.err, sum.na
    );
    let _ = writeln!(s, "### Mismatches\n");
    let mut any = false;
    for c in checks {
        let Some(r) = rows.get(*c) else { continue };
        if r.wrong.is_empty() {
            continue;
        }
        any = true;
        let _ = writeln!(s, "- `{c}`");
        for w in &r.wrong {
            let _ = writeln!(s, "  - {w}");
        }
    }
    if !any {
        let _ = writeln!(s, "None.\n");
    } else {
        let _ = writeln!(s);
    }
}

/// The scorecard: a report, never a failure on mismatches.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scanner_scorecard() {
    let (rows, total) = score_all().await;
    let text = render(&rows, total);
    println!("{text}");
    if std::env::var("HEXE_SCORECARD_WRITE").as_deref() == Ok("1") {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/design/scanner-scorecard.md");
        std::fs::write(&path, text).expect("write the scorecard");
    }
}

/// T8: the seeded traps give the same verdict five runs in a row.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn t8_seeded_traps_are_deterministic() {
    let seeded: Vec<Fixture> = catalogue::all()
        .into_iter()
        .filter(|f| matches!(f.case, Case::Trap("random-500") | Case::Trap("dynamic")))
        .filter(|f| f.expect.runs())
        .collect();
    let mut flaky = Vec::new();
    for f in &seeded {
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..5 {
            let word = match run(f, RunOpts::default()).await {
                Err(e @ RunError::UnknownCheck(_)) => {
                    // Not built yet: nothing to compare.
                    let _ = e;
                    break;
                }
                Err(e) => format!("error: {e}"),
                Ok(r) => match &r.report {
                    Ok(rep) => verdict_word(&rep.verdict).to_owned(),
                    Err(e) => format!("run error: {e}"),
                },
            };
            seen.push(word);
        }
        seen.dedup();
        if seen.len() > 1 {
            flaky.push(format!("{}: {seen:?}", f.id));
        }
    }
    assert!(flaky.is_empty(), "determinism: {flaky:?}");
}
