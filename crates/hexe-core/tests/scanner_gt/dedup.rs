//! SC1.a acceptance: the `IssueBook` (H2, active half). The key is
//! `(check_id, scheme, host, port, method, path template, point label,
//! variant)` (D3: `variant` only for `stop_on_first = false`), the path template collapses numeric and UUID segments, a repeat is an
//! occurrence on the existing issue and the highest confidence wins.
//!
//! The issues come from a real run of a tiny always-firing check against
//! the fixture server, so these tests do not depend on any shipped check.

use hexe_core::findings::Severity;
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{
    path_template, Check, InsertionTarget, Issue, IssueBook, IssueKey, NoFileResolver, Recorded,
};

use crate::apps::echo;
use crate::fixture::{find_point, get, run, Case, Expect, Fixture, RunOpts};
use crate::req::Src;

const PROBE: &str = r#"
[check]
id = "dedup-probe"
kind = "single"
severity = "low"
contexts = ["param.value"]
payloads = ["hexeDedupProbe1"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
  where = "body"
[check.run]
calibrate = false
max_requests = 2
"#;

/// The probe check.
fn probe() -> Check {
    Check::from_toml(PROBE.as_bytes(), &NoFileResolver).unwrap()
}

/// One real issue of the probe check at `/<path>?q=` plus its target.
async fn issue_at(path: &str) -> (InsertionTarget, Issue) {
    let f = Fixture::new(
        "dedup-probe",
        "issue",
        Case::Tp,
        Expect::Fire(None),
        get(&format!("{path}?q=hello"), &[]),
        "q",
        echo(Src::Query("q"), |v| format!("<p>{v}</p>")),
    );
    let check = probe();
    let r = run(
        &f,
        RunOpts {
            check: Some(check),
            skip_offer_check: true,
            ..RunOpts::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("HARNESS ERROR: dedup probe: {e}"));
    let issue = r
        .report
        .as_ref()
        .ok()
        .and_then(|r| r.issue().cloned())
        .unwrap_or_else(|| panic!("HARNESS ERROR: the dedup probe did not fire"));
    (r.target, issue)
}

/// `target` aimed at another host (same template and point).
fn on_host(target: &InsertionTarget, host: &str) -> InsertionTarget {
    let mut t = target.clone();
    t.target = Target::new(Scheme::Http, host, target.target.port);
    t
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_identical_runs_give_one_issue_with_two_occurrences() {
    let (t, i) = issue_at("/app/1/search").await;
    let (t2, i2) = issue_at("/app/1/search").await;
    // The two runs used two servers (two ports): aim both at one.
    let t2 = InsertionTarget {
        target: t.target.clone(),
        ..t2
    };
    let c = probe();
    let mut book = IssueBook::new();
    assert!(matches!(book.record(&c, &t, &i), Recorded::New(_)));
    let second = book.record(&c, &t2, &i2);
    assert_eq!(book.len(), 1, "dedup: {} issues, want 1", book.len());
    assert_eq!(
        second,
        Recorded::Repeat(0),
        "dedup: the repeat is not an occurrence"
    );
    assert_eq!(book.entries()[0].occurrences, 2, "dedup: occurrences");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn numeric_path_segments_map_to_one_issue() {
    let (t1, i1) = issue_at("/users/1/search").await;
    let (t2, i2) = issue_at("/users/2/search").await;
    let t2 = InsertionTarget {
        target: t1.target.clone(),
        ..t2
    };
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &t1, &i1);
    book.record(&c, &t2, &i2);
    assert_eq!(book.len(), 1, "dedup: /users/1 and /users/2 are one issue");
    assert_eq!(book.entries()[0].occurrences, 2, "dedup: occurrences");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_check_at_the_same_point_gives_two_issues() {
    let (t, i) = issue_at("/app/1/search").await;
    let mut other = i.clone();
    other.check_id = "another-check".into();
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &t, &i);
    book.record(&c, &t, &i);
    let c2 = Check::from_toml(
        PROBE.replace("dedup-probe", "another-check").as_bytes(),
        &NoFileResolver,
    )
    .unwrap();
    book.record(&c2, &t, &other);
    assert_eq!(book.len(), 2, "dedup: {} issues, want 2", book.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_host_gives_two_issues() {
    let (t, i) = issue_at("/app/1/search").await;
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &t, &i);
    book.record(&c, &t, &i);
    book.record(&c, &on_host(&t, "127.0.0.2"), &i);
    assert_eq!(book.len(), 2, "dedup: {} issues, want 2", book.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_point_gives_two_issues() {
    let (t, i) = issue_at("/app/1/search").await;
    let msg = HttpMessage::request(get("/app/1/search?q=hello&r=hello", &[]).into_bytes());
    let mut t_r = t.clone();
    t_r.point = find_point(&msg, "r");
    t_r.template = msg;
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &t, &i);
    book.record(&c, &t, &i);
    book.record(&c, &t_r, &i);
    assert_eq!(book.len(), 2, "dedup: {} issues, want 2", book.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lower_confidence_repeat_does_not_lower_the_confidence() {
    let (t, i) = issue_at("/app/1/search").await;
    let mut high = i.clone();
    high.confidence = 0.9;
    let mut low = i;
    low.confidence = 0.4;
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &t, &high);
    book.record(&c, &t, &low);
    assert_eq!(book.len(), 1, "dedup: {} issues, want 1", book.len());
    assert!(
        (book.entries()[0].issue.confidence - 0.9).abs() < 1e-9,
        "dedup: confidence lowered to {}",
        book.entries()[0].issue.confidence
    );
    // And the other order: a higher repeat raises it.
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &t, &low);
    book.record(&c, &t, &high);
    assert!(
        (book.entries()[0].issue.confidence - 0.9).abs() < 1e-9,
        "dedup: the higher repeat did not win ({})",
        book.entries()[0].issue.confidence
    );
}

/// The port is part of the origin (plan SC1.a key): the same flaw on
/// another port of the same host is another issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_port_gives_two_issues() {
    let (t, i) = issue_at("/app/1/search").await;
    let mut other = t.clone();
    other.target = Target::new(Scheme::Http, t.target.host.clone(), t.target.port ^ 1);
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &t, &i);
    book.record(&c, &other, &i);
    assert_eq!(book.len(), 2, "dedup: {} issues, want 2", book.len());
}

/// SC1 review nit: host names are case-insensitive (RFC 3986 §3.2.2), so
/// `Shop.Test` and `shop.test` are one origin and one issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_case_does_not_split_an_issue() {
    let (t, i) = issue_at("/app/1/search").await;
    let lower = on_host(&t, "shop.test");
    let upper = on_host(&t, "Shop.TEST");
    let c = probe();
    let mut book = IssueBook::new();
    book.record(&c, &lower, &i);
    let second = book.record(&c, &upper, &i);
    assert_eq!(book.len(), 1, "dedup: host case split the issue in two");
    assert_eq!(second, Recorded::Repeat(0), "dedup: host case");
    assert_eq!(book.entries()[0].occurrences, 2, "dedup: occurrences");
    assert_eq!(
        IssueKey::of(&c, &upper, &i),
        IssueKey::of(&c, &lower, &i),
        "dedup: the key must not depend on the host case"
    );
}

/// SC1 review nit: a repeat raised to a higher severity (a `[[check.raise]]`
/// floor) keeps the higher severity, whichever order the two arrive in and
/// even when the higher-severity repeat has the lower confidence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_higher_severity_repeat_keeps_the_higher_severity() {
    let (t, i) = issue_at("/app/1/search").await;
    let mut plain = i.clone();
    plain.severity = Severity::Low;
    plain.confidence = 0.9;
    let mut raised = i;
    raised.severity = Severity::High;
    raised.confidence = 0.7;
    let c = probe();
    for (first, second) in [(&plain, &raised), (&raised, &plain)] {
        let mut book = IssueBook::new();
        book.record(&c, &t, first);
        book.record(&c, &t, second);
        assert_eq!(book.len(), 1, "dedup: {} issues, want 1", book.len());
        assert_eq!(
            book.entries()[0].issue.severity,
            Severity::High,
            "dedup: a repeat lowered the severity (first {:?}, then {:?})",
            first.severity,
            second.severity
        );
        assert!(
            book.entries()[0].issue.confidence >= 0.9 - 1e-9,
            "dedup: the highest confidence must still win ({})",
            book.entries()[0].issue.confidence
        );
    }
}

#[test]
fn path_templates_collapse_numbers_and_uuids_only() {
    let same = |a: &str, b: &str| path_template(a) == path_template(b);
    assert!(same("/users/1", "/users/2"), "dedup: numeric segments");
    assert!(
        same("/users/1/orders/77", "/users/9/orders/3"),
        "dedup: numeric segments"
    );
    assert!(
        same(
            "/files/0b6f3c52-8f39-4c39-9d5e-3f2c1a7b9e10/meta",
            "/files/7d0e1f4a-1b2c-4d3e-8f90-a1b2c3d4e5f6/meta"
        ),
        "dedup: UUID segments"
    );
    assert!(
        !same("/users/me", "/users/1"),
        "dedup: a word is not a number"
    );
    assert!(!same("/users/1x", "/users/2x"), "dedup: 1x is not a number");
    assert!(!same("/a/1", "/b/1"), "dedup: different literals");
}

const CLASSES: &str = r#"
[check]
id = "dedup-classes"
kind = "single"
severity = "low"
contexts = ["param.value"]
payloads = ["hexeDedupClass<", "hexeDedupClass'"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
  where = "body"
[check.run]
calibrate = false
stop_on_first = false
max_requests = 4
"#;

/// D3: a `stop_on_first = false` check keeps each surviving class as its
/// own issue at one point; a second run adds occurrences, not issues.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_class_of_a_stop_on_first_false_check_is_its_own_issue() {
    let check = Check::from_toml(CLASSES.as_bytes(), &NoFileResolver).unwrap();
    let f = Fixture::new(
        "dedup-classes",
        "issue",
        Case::Tp,
        Expect::Fire(None),
        get("/app/1/search?q=hello", &[]),
        "q",
        echo(Src::Query("q"), |v| format!("<p>{v}</p>")),
    );
    let opts = || RunOpts {
        check: Some(check.clone()),
        skip_offer_check: true,
        ..RunOpts::default()
    };
    let a = run(&f, opts())
        .await
        .unwrap_or_else(|e| panic!("HARNESS ERROR: {e}"));
    let b = run(&f, opts())
        .await
        .unwrap_or_else(|e| panic!("HARNESS ERROR: {e}"));
    let (ra, rb) = (a.report.as_ref().unwrap(), b.report.as_ref().unwrap());
    assert_eq!(
        ra.issues().count(),
        2,
        "HARNESS ERROR: the class probe did not report both classes"
    );
    let tb = InsertionTarget {
        target: a.target.target.clone(),
        ..b.target.clone()
    };
    let mut book = IssueBook::new();
    book.record_report(&check, &a.target, ra);
    book.record_report(&check, &tb, rb);
    assert_eq!(
        book.len(),
        2,
        "dedup: {} issues, want one per class (2)",
        book.len()
    );
    for e in book.entries() {
        assert!(
            e.key.variant.is_some(),
            "dedup: no variant in the key of a stop_on_first = false check"
        );
        assert_eq!(e.occurrences, 2, "dedup: occurrences");
    }
    // A stop_on_first = true check never sets a variant.
    let (t, i) = issue_at("/app/1/search").await;
    let key = hexe_core::scanner::IssueKey::of(&probe(), &t, &i);
    assert_eq!(key.variant, None, "dedup: variant on a stop_on_first check");
}
