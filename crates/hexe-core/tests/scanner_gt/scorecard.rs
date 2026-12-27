//! `scanner_scorecard`: runs every catalogued fixture and prints a
//! TP/FP/TN/FN matrix per check. With `HEXE_SCORECARD_WRITE=1` it rewrites
//! `docs/design/scanner-scorecard.md`. It reports and never fails on a
//! mismatch: the per-check tests hold the bar. Also T8 (determinism).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use hexe_core::scanner::Verdict;
use tokio::sync::Semaphore;

use crate::catalogue::{self, PASSIVE_CHECKS, SC1_CHECKS, SC3_CHECKS};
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
         `docs/design/scanner-checks-plan.md` (§2 bar, §4 SC1 checks, §5 SC2 passive checks, §6 SC3 out-of-band checks, §7 SC4 structural, SC5 and SC6 checks, §8 SC7 detector checks; SR2 surface checks and the SR3 injection signal family: `docs/design/scanner-roadmap.md` §5 M2/M3).\n"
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
        (
            "## Out-of-band checks (SC3)\n\nRun against the Oracle mock \
             (`MemoryBackend::simulate`); a miss is inconclusive, which scores TN on a twin or \
             trap and FN on a TP or variant.\n",
            SC3_CHECKS,
        ),
    ] {
        table(&mut s, title, checks, rows);
    }
    let sc4 = crate::checks::structural::sc4_bar_checks();
    table(
        &mut s,
        "## Structural-point checks (SC4)\n\nPoints are SC4.a structural points \
         (`DiscoverOptions::structural`).\n",
        &sc4,
        rows,
    );
    table(
        &mut s,
        "## Variable, step and pair checks (SC5)\n\n`@base`, `{{nonce}}`, scan-time \
         parameters, `source = \"original\"` steps and `[[check.pair]]`. The `time-delay` \
         scaling fixtures score under SC1.\n",
        crate::checks::sc5::SC5_CHECKS,
        rows,
    );
    table(
        &mut s,
        "## Race and rate checks (SC6)\n\nIntrusive, off by default, `state-changing` profile \
         only. The race fixtures model a check-then-commit window, so only overlapping \
         requests diverge.\n",
        crate::checks::sc6::SC6_CHECKS,
        rows,
    );
    table(
        &mut s,
        "## Detector checks (SC7)\n\nRun at points the SC7 detectors find through the \
         plugin boundary (JWT claims, the XML prolog, the GraphQL document, multipart file \
         metadata). `xml-external-resolution` runs against the Oracle mock.\n",
        crate::checks::sc7::SC7_CHECKS,
        rows,
    );
    table(
        &mut s,
        "## Host and URL surface checks (SR2)\n\nSafe GET/OPTIONS probes at the path suffix, \
         the whole path and the method (roadmap §5 M2). Traps are the catch-alls real hosts \
         answer with: the home page or a dynamic page for every name, a 200 soft 404 echoing \
         the path, a redirect to a login page, a router that ignores the suffix, quoted \
         marker text.\n",
        crate::checks::sr2::SR2_CHECKS,
        rows,
    );
    table(
        &mut s,
        "## Injection signal family (SR3)\n\nError-signature checks at the value points \
         (roadmap §5 M3). `ldap-injection-signal` ships two minimal non-destructive \
         syntax-breaker probes (`hexeLDAP(` / `hexeLDAP)`, one unbalanced parenthesis \
         each — user decision 2026-12-22); the fixture apps judge the LDAP filter built \
         from the value (unbalanced → error; RFC 4515-escaped → quiet), so the score \
         proves the detection logic, not a payload. `command-injection-signal` adds a \
         shell error-signature channel (`hexeCMD|` / `hexeCMD\"`, a dangling pipe and an \
         unbalanced quote) and a bounded timing channel (the benign `hexeTIMING_DELAY` \
         marker, with `[check.scale]` corroboration); its fixture apps judge shell syntax \
         (malformed `echo <value>` → error; argv → quiet) and the calibrated delay, and \
         it is NOT in any default-on profile. `xpath-injection-signal` works like the LDAP \
         check, with `hexeXPath(` / `hexeXPath)` against a query built from the value. \
         `crlf-response-splitting` plants one line-break canary shape (raw CR/LF plus the \
         marker header name `X-Hexe-Canary`) and judges the raw response head with a \
         line-anchored `new_only` signature; its fixture apps copy the decoded value into \
         a response header (split head → fire) or strip CR/LF first (quiet). `ssti-expression-eval` ships tag-wrapped products of two four-digit numbers in common delimiters (nothing else inside the delimiters) and judges them with a new_only signature for the evaluated product in five digit-group formats (plain, comma, dot, space, no-break space) alone — the product is strong evidence and needs no diff, so a hit inside a ~60 KB stable page still fires (coordinator Review 2, 2026-12-23); its sibling `ssti-error-signal` carries the division-by-zero probes and keeps the family mode-all configuration (new_only signature for public engine error text AND a diff). Fixture apps evaluate the arithmetic shape (product page or engine error page, fire) or echo verbatim (quiet). `deserialization-signal` ships public format-header markers (Java stream magic, .NET BinaryFormatter header, PHP serialized-object header, pickle and Ruby Marshal headers) plus plain-text twins and judges them with a new_only signature for public deserializer error text AND a diff member (mode all); its fixture apps answer marker shapes with a deserializer error page (fire) or treat values as opaque text (quiet). Traps are the pages that quote the error \
         text, generic and random 500s, WAF block pages, another family's error text, \
         dynamic pages, and (for the timing channel) slow-baseline and jitter.\n",
        crate::checks::sr3::SR3_CHECKS,
        rows,
    );
    let _ = writeln!(
        s,
        "### Deferred (SC7)\n\nNot built and not scored (their fixtures exist and fail \
         until then; they are not false negatives):\n"
    );
    for (c, reason) in crate::checks::sc7::SC7_DEFERRED {
        let _ = writeln!(s, "- `{c}`: {reason}");
    }
    let _ = writeln!(s);
    let pending = crate::checks::structural::PENDING;
    if !pending.is_empty() {
        let mut why = String::from(
            "## Pending (not held to their milestone's bar)\n\nScored for information only; \
             the per-check tests are ignored until the named milestone.\n\n",
        );
        for (c, reason) in pending {
            let _ = writeln!(why, "- `{c}`: {reason}");
        }
        let names: Vec<&str> = pending.iter().map(|(c, _)| *c).collect();
        table(&mut s, &why, &names, rows);
    }
    sc8_section(&mut s);
    s
}

/// The SC8 section: scan hints (SC8.a, reorder-only) and the stored-input
/// tracer (SC8.c, scored off its own surfacing scenarios, not the catalogue —
/// the tracer judges a later recorded transaction, which the fixture `run`
/// path does not model). SC8.b/SC8.d are deferred, shown as deferred and not
/// scored (not false negatives).
fn sc8_section(s: &mut String) {
    use hexe_core::findings::{Severity, Side};
    use hexe_core::history::ToolSource;
    use hexe_core::http::HttpMessage;
    use hexe_core::matcher::{PayloadView, TransactionId};
    use hexe_core::scanner::{
        Check, NoFileResolver, ScanId, StoredInputTracer, Surfacing, TracerPlant,
    };
    use std::time::{Duration, UNIX_EPOCH};

    use crate::fixture::find_point;

    const MARK: &str = "hexeTRACE";
    let base = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let later = base + Duration::from_secs(1200);

    let check = Check::from_toml(
        hexe_core::scanner::STORED_INPUT_TRACER_CHECK.as_bytes(),
        &NoFileResolver,
    )
    .expect("the tracer check loads");
    let canary = hexe_core::canary::CanaryId::generate().expect("token");
    let payload = format!("<{MARK}:{}>", canary.as_str()).into_bytes();
    let point = find_point(
        &HttpMessage::request(
            b"GET /review?comment=hexe HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
        ),
        "comment",
    )
    .expect("a comment point")
    .context;
    let watch = StoredInputTracer::from_check(
        &check,
        ScanId::generate(),
        canary.clone(),
        TracerPlant {
            canary: canary.clone(),
            payload: PayloadView::transformed(payload.clone(), payload.clone()),
            insertion: point,
            txn: TransactionId(1),
            planted_at: base,
        },
    )
    .expect("the tracer leaves a watch");

    let html = |inner: &[u8]| -> Vec<u8> {
        let mut r =
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<li>".to_vec();
        r.extend_from_slice(inner);
        r.extend_from_slice(b"</li>");
        r
    };
    let req = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n";
    let surf = |txn: i64, side: Side, response: Vec<u8>| -> Surfacing<'static> {
        // Leak the response so the Surfacing's borrow outlives this closure
        // (test-only; the process exits straight after).
        let response: &'static [u8] = Box::leak(response.into_boxed_slice());
        Surfacing {
            txn: TransactionId(txn),
            source: ToolSource::Proxy,
            side,
            request: req,
            response,
            at: later,
            in_scope: true,
        }
    };

    // (label, should-fire, expected-severity-when-it-fires)
    let mut tp = 0usize; // expected-fire that fired at the check's grade
    let mut twin = 0usize; // encoded surfacing graded info
    let mut fp = 0usize; // a trap that fired
    let mut fn_ = 0usize; // expected-fire that stayed quiet
    let mut tn = 0usize; // a trap that stayed quiet

    // TP: raw surfacing on a second URL, 20 min later.
    match watch.judge(&surf(2, Side::Response, html(&payload))) {
        Some(i) if i.severity == Severity::Medium => tp += 1,
        _ => fn_ += 1,
    }
    // FN variants (all expected-fire): nested JSON, Set-Cookie, scanner row.
    {
        let mut body = br#"{"c":[{"text":""#.to_vec();
        body.extend_from_slice(&payload);
        body.extend_from_slice(br#""}]}"#);
        if watch.judge(&surf(3, Side::Response, body)).is_some() {
            tp += 1
        } else {
            fn_ += 1
        }
    }
    {
        let mut resp = b"HTTP/1.1 200 OK\r\nSet-Cookie: last=".to_vec();
        resp.extend_from_slice(&payload);
        resp.extend_from_slice(b"; Path=/\r\nContent-Length: 2\r\n\r\nok");
        if watch.judge(&surf(4, Side::Response, resp)).is_some() {
            tp += 1
        } else {
            fn_ += 1
        }
    }
    {
        let mut s2 = surf(5, Side::Response, html(&payload));
        s2.source = ToolSource::Scanner;
        if watch.judge(&s2).is_some() {
            tp += 1
        } else {
            fn_ += 1
        }
    }
    // Safe twin: entity-encoded context surfaces (info, not medium).
    {
        let encoded = format!("&lt;{MARK}:{}&gt;", canary.as_str()).into_bytes();
        match watch.judge(&surf(6, Side::Response, html(&encoded))) {
            Some(i) if i.severity == Severity::Info => twin += 1,
            Some(_) => fp += 1,
            None => fn_ += 1,
        }
    }
    // FP traps (must stay quiet): echo in the plant's own response (txn 1),
    // marker only in a later request, a dynamic page with no marker.
    if watch
        .judge(&surf(1, Side::Response, html(&payload)))
        .is_some()
    {
        fp += 1
    } else {
        tn += 1
    }
    if watch
        .judge(&surf(7, Side::Request, html(&payload)))
        .is_some()
    {
        fp += 1
    } else {
        tn += 1
    }
    if watch
        .judge(&surf(8, Side::Response, html(b"<p>welcome back</p>")))
        .is_some()
    {
        fp += 1
    } else {
        tn += 1
    }

    let _ = writeln!(s, "## Stored-input and hints (SC8)\n");
    let _ = writeln!(
        s,
        "SC8.a scan hints and SC8.c the stored-input tracer. Scored outside the \
         catalogue: hints only reorder the dropdown (never a verdict), and the \
         tracer judges a later recorded transaction (`StoredInputTracer::judge`), \
         not a fixture `run`. Grades, dedup, scope, eviction and the engine wiring \
         are held by the per-item tests (`tests/sc8_hints.rs`, `scanner_gt::sc8_tracer`, \
         `scanner::tracer_tests`, `engine::tracer_tests`).\n"
    );
    let _ = writeln!(s, "### Scan hints (SC8.a) — reorder only\n");
    let _ = writeln!(
        s,
        "Hints lead matching checks in `checks_for_point`; they add, remove and send \
         nothing, so they have no TP/FP/FN. Built-ins carrying `[check.hints]`: \
         `open-redirect`, `external-interaction`, `object-reference-neighbour`, \
         `path-traversal`.\n"
    );
    let _ = writeln!(s, "### Stored-input tracer (SC8.c)\n");
    let _ = writeln!(s, "| Check | TP | Twin (info) | FP | FN | TN |");
    let _ = writeln!(s, "|---|---:|---:|---:|---:|---:|");
    let _ = writeln!(
        s,
        "| `stored-input-tracer` | {tp} | {twin} | {fp} | {fn_} | {tn} |\n"
    );
    let _ = writeln!(
        s,
        "TP = a raw second-order surfacing (second URL, nested JSON, Set-Cookie, \
         scanner row) graded at the check's severity; Twin = an entity-encoded \
         surfacing graded info; FP = a trap that fired (echo in the plant's own \
         response, a marker only in a later request, a dynamic page); FN = an \
         expected surfacing that stayed quiet; TN = a trap that stayed quiet.\n"
    );
    let _ = writeln!(s, "### Deferred (SC8)\n");
    let _ = writeln!(
        s,
        "Not built and not scored (not false negatives):\n\n\
         - `authorization-differential` (SC8.b): the identity-B replay / `none` \
         identity — deferred (13 ignored harness tests).\n\
         - SC8.d (identity B donor row and S6 Token) and SC8.e (backend profile): deferred.\n"
    );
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
/// `HEXE_T8_ONLY=<text>` runs the traps whose id contains it, to repeat one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn t8_seeded_traps_are_deterministic() {
    let only = std::env::var("HEXE_T8_ONLY").ok();
    let seeded: Vec<Fixture> = catalogue::all()
        .into_iter()
        .filter(|f| matches!(f.case, Case::Trap("random-500") | Case::Trap("dynamic")))
        .filter(|f| f.expect.runs())
        .filter(|f| only.as_deref().is_none_or(|o| f.id.contains(o)))
        .collect();
    assert!(!seeded.is_empty(), "no seeded trap matches {only:?}");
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
