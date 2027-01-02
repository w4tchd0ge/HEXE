//! Scan tasks (Q5): per-run overrides on a clone, the check as run, and the
//! persisted task book (round trip, bounds, hostile files).

use super::check::{
    Check, NoFileResolver, OverrideError, PayloadResolver, RecipeResolver, RunOverrides,
    MAX_OVERRIDE_REQUESTS,
};
use super::task::{
    parse_target, LoadReport, RecipeChoice, ScanId, ScanSpec, SpecError, TaskBook, TaskState,
    MAX_TASKS,
};
use super::CheckRegistry;
use crate::http::{EditSource, HttpMessage, Span};
use crate::insertion::InsertionPoint;
use crate::net::{Scheme, Target};
use crate::recipe::{self, Recipe};

const SEQ: &str = r#"
[check]
id = "jar"
kind = "sequence"
payloads = ["p"]
[[check.step]]
id = "login"
source = "template"
request = "GET /login HTTP/1.1\nHost: t\n"
no_cookie_jar = true
[[check.step]]
id = "probe"
source = "insertion"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["x"]
[check.run]
shared_cookies = false
max_requests = 40
"#;

fn builtin(id: &str) -> Check {
    CheckRegistry::builtin()
        .expect("builtins")
        .get(id)
        .cloned()
        .expect("check")
}

fn base() -> HttpMessage {
    HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec())
}

fn spec() -> ScanSpec {
    let msg = base();
    let point = InsertionPoint::from_selection(&msg, Span::new(9, 12)).expect("point");
    ScanSpec::new(
        Target::new(Scheme::Http, "127.0.0.1", 9000),
        msg,
        point,
        builtin("reflected-input"),
    )
}

#[test]
fn each_override_changes_only_its_knob() {
    let check = builtin("reflected-input");
    let before = *check.run_config();
    let o = RunOverrides {
        calibrate: Some(false),
        ..RunOverrides::default()
    };
    let c = check.with_overrides(&o).expect("valid");
    assert!(!c.run_config().calibrate);
    assert_eq!(c.run_config().max_requests, before.max_requests);
    let c = check
        .with_overrides(&RunOverrides {
            control_samples: Some(5),
            ..RunOverrides::default()
        })
        .expect("valid");
    assert_eq!(c.run_config().control_samples, 5);
    // The registry's check is untouched (a clone was changed).
    assert_eq!(*check.run_config(), before);
    // Empty overrides change nothing.
    let same = check.with_overrides(&RunOverrides::default()).expect("ok");
    assert_eq!(*same.run_config(), before);
}

#[test]
fn max_requests_can_be_raised_and_lowered_up_to_the_ceiling() {
    let check = builtin("reflected-input");
    assert_eq!(check.run_config().max_requests, 40);
    for n in [5, 60, MAX_OVERRIDE_REQUESTS] {
        let c = check
            .with_overrides(&RunOverrides {
                max_requests: Some(n),
                ..RunOverrides::default()
            })
            .expect("in range");
        assert_eq!(c.run_config().max_requests, n);
    }
    for bad in [0, MAX_OVERRIDE_REQUESTS + 1] {
        let err = check
            .with_overrides(&RunOverrides {
                max_requests: Some(bad),
                ..RunOverrides::default()
            })
            .expect_err("refused, not clamped");
        assert!(matches!(err, OverrideError::MaxRequests { .. }), "{err}");
    }
    let err = check
        .with_overrides(&RunOverrides {
            control_samples: Some(9),
            ..RunOverrides::default()
        })
        .expect_err("refused");
    assert!(matches!(err, OverrideError::ControlSamples { .. }));
}

#[test]
fn a_profile_cap_still_beats_a_raised_override() {
    let check = builtin("reflected-input")
        .with_overrides(&RunOverrides {
            max_requests: Some(900),
            ..RunOverrides::default()
        })
        .expect("valid")
        .with_max_requests(50);
    assert_eq!(check.run_config().max_requests, 50);
}

#[test]
fn shared_cookies_override_keeps_a_steps_opt_out() {
    let check = Check::from_toml(SEQ.as_bytes(), &NoFileResolver).expect("loads");
    assert!(check.steps().iter().all(|s| !s.use_cookie_jar));
    let on = check
        .with_overrides(&RunOverrides {
            shared_cookies: Some(true),
            ..RunOverrides::default()
        })
        .expect("valid");
    let login = &on.steps()[0];
    let probe = &on.steps()[1];
    assert!(!login.use_cookie_jar, "the opted-out step stays out");
    assert!(probe.use_cookie_jar);
    assert!(on.run_config().shared_cookies);
}

#[test]
fn source_digest_is_stable_and_follows_the_text() {
    let a = builtin("reflected-input");
    let b = builtin("reflected-input");
    assert_eq!(a.source_digest(), b.source_digest());
    let changed = a
        .source_text()
        .replace("max_requests = 40", "max_requests = 41");
    let c = Check::from_toml(changed.as_bytes(), &NoFileResolver).expect("loads");
    assert_ne!(a.source_digest(), c.source_digest());
}

#[test]
fn with_recipe_swaps_the_transform() {
    let check = builtin("reflected-input");
    assert_eq!(check.transform(b"a b").unwrap(), b"a b");
    let r = recipe::single("url-encode", serde_json::json!({}));
    let with = check.with_recipe(Some(r.clone())).expect("builds");
    assert_ne!(with.transform(b"a b").unwrap(), b"a b".to_vec());
    assert_eq!(with.recipe(), Some(&r));
    let none = with.with_recipe(None).expect("ok");
    assert_eq!(none.transform(b"a b").unwrap(), b"a b");
}

/// A recipe that fails on a payload yields the reason and no bytes, so the
/// runner skips the payload instead of sending it half-transformed (before
/// TX-T1 the failing step's input went out).
#[test]
fn a_recipe_that_fails_on_a_payload_yields_no_bytes() {
    let mut r = recipe::Recipe::new("decode");
    r.operations.push(recipe::RecipeOp::new("upper-case"));
    r.operations.push(recipe::RecipeOp::new("hex-decode"));
    let check = builtin("reflected-input")
        .with_recipe(Some(r))
        .expect("builds");
    assert_eq!(check.transform(b"6a").unwrap(), b"j");
    let reason = check.transform(b"zz").expect_err("fails");
    assert!(reason.starts_with("step 2 (Hex decode): "), "{reason}");
    // Loops are refused where a recipe runs per payload.
    let looping = recipe::single("jump", serde_json::json!({}));
    let err = builtin("reflected-input")
        .with_recipe(Some(looping))
        .expect_err("refused");
    assert!(err.to_string().contains("loops are not allowed"), "{err}");
}

struct Fixed;
impl PayloadResolver for Fixed {
    fn resolve(&self, _r: &str) -> Result<Vec<Vec<u8>>, String> {
        Ok(vec![b"one".to_vec(), b"two".to_vec()])
    }
}
impl RecipeResolver for Fixed {
    fn resolve(&self, _n: &str) -> Result<Recipe, String> {
        Ok(recipe::single("url-encode", serde_json::json!({})))
    }
}

#[test]
fn a_stored_check_recompiles_without_its_folders() {
    let src = r#"
[check]
id = "filed"
kind = "single"
payloads = "@list.txt"
recipe = "lib"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
"#;
    let live = Check::from_toml_with(src.as_bytes(), &Fixed, &Fixed).expect("loads");
    assert!(live.payloads_from_file());
    let back = Check::from_stored(
        live.source_text(),
        Some(live.payloads().to_vec()),
        live.recipe().cloned(),
    )
    .expect("recompiles");
    assert_eq!(back.payloads(), live.payloads());
    assert_eq!(back.source_digest(), live.source_digest());
    assert_eq!(back.transform(b"a b"), live.transform(b"a b"));
    // Without the kept list it cannot be rebuilt.
    assert!(Check::from_stored(live.source_text(), None, live.recipe().cloned()).is_err());
}

#[test]
fn effective_check_applies_recipe_then_overrides() {
    let mut s = spec();
    s.overrides.max_requests = Some(5);
    s.recipe = RecipeChoice::Named {
        name: "enc".into(),
        recipe: recipe::single("url-encode", serde_json::json!({})),
    };
    let c = s.effective_check().expect("runs");
    assert_eq!(c.run_config().max_requests, 5);
    assert_ne!(c.transform(b"<").unwrap(), b"<".to_vec());
    assert_eq!(s.budget(), 5);
    // The kept check is unchanged.
    assert_eq!(
        s.check.as_ref().map(|c| c.run_config().max_requests),
        Some(40)
    );

    let mut bad = spec();
    bad.overrides.max_requests = Some(0);
    assert!(matches!(bad.effective_check(), Err(SpecError::Override(_))));
    let mut gone = spec();
    gone.base = None;
    assert_eq!(gone.effective_check().err(), Some(SpecError::NoRequest));
    let mut stale = spec();
    stale.base = Some(HttpMessage::request(b"GET /y HTTP/1.1\r\n\r\n".to_vec()));
    assert_eq!(stale.effective_check().err(), Some(SpecError::StalePoint));
    let mut nocheck = spec();
    nocheck.check = None;
    assert!(matches!(
        nocheck.effective_check(),
        Err(SpecError::NoCheck(_))
    ));
}

#[test]
fn scan_ids_are_unique_and_parse() {
    let a = ScanId::generate();
    let b = ScanId::generate();
    assert_ne!(a, b);
    assert!(a.as_str().starts_with("q-") && a.as_str().len() == 14);
    assert_eq!(ScanId::parse(a.as_str()), Some(a.clone()));
    assert_eq!(a.session(), format!("scan:{a}"));
    for bad in ["", "q-", "quick-1", "q-ab/c", "x-abc"] {
        assert!(ScanId::parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn the_book_round_trips_and_running_loads_interrupted() {
    let mut book = TaskBook::new();
    let first = book.create(spec(), None, 1_000);
    book.update(&first.id, |t| {
        t.state = TaskState::Matched;
        t.requests_sent = 14;
        t.issues = 1;
        t.txns = vec![1, 2, 3];
    });
    let mut changed = spec();
    changed.overrides.max_requests = Some(60);
    let rerun = book.create(changed, Some(&first.id), 2_000);
    assert_eq!(rerun.number, 2);
    assert_eq!(rerun.parent.as_ref().map(|p| p.number), Some(1));
    assert_eq!(rerun.budget, 60);

    let text = book.to_jsonl();
    assert_eq!(text.lines().count(), 2);
    let (back, report) = TaskBook::from_jsonl_bytes(text.as_bytes());
    assert_eq!(
        report,
        LoadReport {
            loaded: 2,
            interrupted: 1,
            ..LoadReport::default()
        }
    );
    let t0 = &back.tasks()[0];
    assert_eq!(t0.id, first.id);
    assert_eq!(t0.state, TaskState::Matched);
    assert_eq!((t0.requests_sent, t0.issues), (14, 1));
    assert_eq!(t0.txns, vec![1, 2, 3]);
    let s0 = &t0.spec;
    assert_eq!(
        s0.base.as_ref().map(|b| b.as_bytes().to_vec()),
        Some(base().as_bytes().to_vec())
    );
    assert_eq!(s0.point, spec().point);
    let kept = s0.check.as_ref().expect("check recompiled");
    assert_eq!(
        kept.source_digest(),
        builtin("reflected-input").source_digest()
    );
    let t1 = &back.tasks()[1];
    assert_eq!(
        t1.state,
        TaskState::Interrupted,
        "never running after a load"
    );
    assert_eq!(t1.parent.as_ref().map(|p| &p.id), Some(&first.id));
    assert_eq!(t1.spec.overrides.max_requests, Some(60));
    // Numbers continue after the highest one read.
    let mut back = back;
    assert_eq!(back.create(spec(), None, 3_000).number, 3);
}

#[test]
fn the_book_is_bounded_and_never_evicts_a_running_task() {
    let mut book = TaskBook::new();
    let keep = book.create(spec(), None, 0);
    for i in 0..MAX_TASKS + 5 {
        let t = book.create(spec(), None, i as u64);
        book.update(&t.id, |t| t.state = TaskState::Clean);
    }
    assert_eq!(book.tasks().len(), MAX_TASKS);
    assert!(book.get(&keep.id).is_some(), "the running task stays");
    assert_eq!(book.clear_finished(), MAX_TASKS - 1);
    assert_eq!(book.tasks().len(), 1);
}

#[test]
fn a_hostile_file_skips_bad_lines_and_never_panics() {
    let mut book = TaskBook::new();
    let good = book.create(spec(), None, 0);
    let line = book.to_jsonl();
    let mut text = String::new();
    text.push_str("not json\n");
    text.push_str(&line);
    text.push_str(&line); // the same id again: a later line replaces it
    text.push_str(&line.replace("\"v\":1", "\"v\":9")); // another format
    text.push_str(&line.replace(good.id.as_str(), "q-../../x")); // bad id
    text.push_str(&"x".repeat(super::task::MAX_LINE + 1));
    text.push('\n');
    text.push_str("{\"v\":1}\n");
    let (back, report) = TaskBook::from_jsonl_bytes(text.as_bytes());
    assert_eq!(back.tasks().len(), 1);
    assert_eq!(report.skipped, 5);
    assert_eq!(report.superseded, 1);

    // A base request the point does not fit is dropped (the task stays,
    // without a copy to rerun).
    let other = base_with_other_query();
    let encoded = base64_of(other.as_bytes());
    let tampered = line.replace(&base64_of(base().as_bytes()), &encoded);
    let (back, _) = TaskBook::from_jsonl_bytes(tampered.as_bytes());
    assert!(back.tasks()[0].spec.base.is_none());

    // A check source that no longer compiles leaves the check out.
    let broken = line.replace("[check.detect]", "[check.detect.bogus]");
    let (back, _) = TaskBook::from_jsonl_bytes(broken.as_bytes());
    assert!(back.tasks()[0].spec.check.is_none());

    // QA-1741: a stored host with a control, bidi or delimiter character
    // (shown in the list, dialled on a rerun) skips the line; port 0 too.
    let host = format!("\"host\":\"{}\"", spec().target.host);
    for bad in [
        "\"host\":\"t.test\\u001b[2J\"",
        "\"host\":\"t.test\\u202e\"",
        "\"host\":\"evil.test/x\"",
        "\"host\":\"a@b\"",
        "\"host\":\"a b\"",
    ] {
        let crafted = line.replace(&host, bad);
        assert_ne!(crafted, line, "the host field was found");
        let (back, report) = TaskBook::from_jsonl_bytes(crafted.as_bytes());
        assert!(back.tasks().is_empty(), "{bad}");
        assert_eq!(report.skipped, 1, "{bad}");
    }
    let port = format!("\"port\":{}", spec().target.port);
    let (back, _) = TaskBook::from_jsonl_bytes(line.replace(&port, "\"port\":0").as_bytes());
    assert!(back.tasks().is_empty(), "port 0");

    // Random bytes never panic.
    let mut seed = 0x1234_5678u32;
    for _ in 0..200 {
        let bytes: Vec<u8> = (0..256)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let _ = TaskBook::from_jsonl_bytes(&bytes);
    }
}

fn base_with_other_query() -> HttpMessage {
    HttpMessage::request(b"GET /x?q=zzz HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec())
}

fn base64_of(b: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(b)
}

#[test]
fn edited_targets_parse_strictly() {
    let t = parse_target("http://127.0.0.1:9000").expect("ok");
    assert_eq!(
        (t.scheme, t.host.as_str(), t.port),
        (Scheme::Http, "127.0.0.1", 9000)
    );
    let t = parse_target(" https://app.test/ ").expect("ok");
    assert_eq!(t.port, 443);
    for bad in [
        "",
        "ftp://x",
        "http://",
        "http://a/b",
        "http://u@a",
        "http://a:0",
        "http://a:x",
    ] {
        assert!(parse_target(bad).is_err(), "{bad}");
    }
}

/// QA-1745: a base request over the cap is not kept in memory either.
#[test]
fn an_over_cap_base_is_not_kept_in_memory() {
    let mut big = b"POST /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec();
    big.resize(super::task::MAX_STORED_BASE + 1, b'a');
    let msg = HttpMessage::request(big);
    let point = InsertionPoint::from_selection(&msg, Span::new(10, 13)).expect("point");
    let mut s = ScanSpec::new(
        Target::new(Scheme::Http, "127.0.0.1", 9000),
        msg,
        point,
        builtin("reflected-input"),
    );
    s.base_row = Some(14);
    let mut book = TaskBook::new();
    let t = book.create(s, None, 0);
    assert!(t.spec.base.is_none(), "not kept in the task");
    assert!(book.tasks()[0].spec.base.is_none(), "nor in the book");
    assert_eq!(t.spec.base_row, Some(14), "the row a rerun reads");
    // Within the cap it is kept.
    let mut book = TaskBook::new();
    assert!(book.create(spec(), None, 0).spec.base.is_some());
}

/// QA-1745: the book journals its changes, so the writer appends one line
/// per changed task instead of rewriting the whole book, and the log reads
/// back as the book (a later line replaces, a `gone` line removes).
#[test]
fn the_append_log_reads_back_as_the_book() {
    let mut book = TaskBook::new();
    let a = book.create(spec(), None, 0);
    let b = book.create(spec(), None, 1);
    let first = book.take_changes();
    assert!(!first.rewrite);
    assert_eq!(first.upserts.len(), 2);
    let mut file = first.to_jsonl();
    assert!(book.take_changes().is_empty(), "taken once");

    // Ten state changes of one task: one line each time, never the book.
    for n in 0..10 {
        book.update(&a.id, |t| t.requests_sent = n);
        let c = book.take_changes();
        assert_eq!((c.rewrite, c.upserts.len()), (false, 1));
        assert_eq!(c.upserts[0].id, a.id);
        file.push_str(&c.to_jsonl());
    }
    // Coalesced: many changes before a write are one line per task.
    for n in 0..5 {
        book.update(&a.id, |t| {
            t.requests_sent = 100 + n;
            t.state = TaskState::Matched;
        });
        book.update(&b.id, |t| t.state = TaskState::Clean);
    }
    let c = book.take_changes();
    assert_eq!(c.upserts.len(), 2);
    file.push_str(&c.to_jsonl());

    let (back, report) = TaskBook::from_jsonl_bytes(file.as_bytes());
    assert_eq!(report.skipped, 0);
    assert_eq!(report.superseded, 12, "10 + the coalesced pair");
    assert_eq!(back.tasks(), book.tasks(), "same tasks, same order");
    assert_eq!(back.tasks()[0].requests_sent, 104);

    // Eviction past the bound journals a `gone` line.
    let mut book = TaskBook::new();
    let mut ids = Vec::new();
    for i in 0..MAX_TASKS {
        let t = book.create(spec(), None, i as u64);
        book.update(&t.id, |t| t.state = TaskState::Clean);
        ids.push(t.id);
    }
    let mut file = book.take_changes().to_jsonl();
    book.create(spec(), None, 999);
    let c = book.take_changes();
    assert_eq!(c.removed, vec![ids[0].clone()]);
    file.push_str(&c.to_jsonl());
    let (back, _) = TaskBook::from_jsonl_bytes(file.as_bytes());
    let ids_of = |b: &TaskBook| b.tasks().iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids_of(&back), ids_of(&book));
    assert!(back.get(&ids[0]).is_none(), "the gone line removed it");

    // Clear finished asks for a rewrite (compacts the file).
    assert!(book.clear_finished() > 0);
    assert!(book.take_changes().rewrite);
}

/// A load that skipped a line (junk, a torn last line) is rewritten at the
/// next write rather than appended to.
#[test]
fn a_messy_load_asks_for_a_rewrite() {
    let mut book = TaskBook::new();
    book.create(spec(), None, 0);
    let line = book.to_jsonl();
    let (mut clean, _) = TaskBook::from_jsonl_bytes(line.as_bytes());
    assert!(clean.take_changes().is_empty());
    let torn = format!("{line}{}", &line[..line.len() / 2]);
    let (mut messy, report) = TaskBook::from_jsonl_bytes(torn.as_bytes());
    assert_eq!(report.skipped, 1);
    assert!(messy.take_changes().rewrite);
}

/// QA-2402: an Apprentice task says so after a round trip; a stored task
/// without the field (every task before it) is the operator's.
#[test]
fn who_started_a_task_round_trips_and_defaults_to_the_operator() {
    use super::task::TaskBy;
    let mut book = TaskBook::new();
    let op = book.create(spec(), None, 1_000);
    let agent = book.create_by(spec(), None, 2_000, TaskBy::Apprentice);
    assert_eq!(op.by, TaskBy::Operator);
    assert_eq!(agent.by, TaskBy::Apprentice);
    let text = book.to_jsonl();
    let mut lines = text.lines();
    assert!(!lines.next().unwrap_or_default().contains("\"by\""));
    assert!(lines
        .next()
        .unwrap_or_default()
        .contains("\"by\":\"apprentice\""));
    let (back, _) = TaskBook::from_jsonl_bytes(text.as_bytes());
    assert_eq!(back.tasks()[0].by, TaskBy::Operator);
    assert_eq!(back.tasks()[1].by, TaskBy::Apprentice);
    assert_eq!(back.tasks()[1].number, 2);
}

/// QA-CAP-3: a stored scan keeps which `{{name}}`s the user wrote; a line
/// without them (an older hexe's) has text only.
#[test]
fn a_stored_scan_keeps_whose_names_its_base_holds() {
    let names = |book: &TaskBook| -> Vec<String> {
        let base = book.tasks()[0].spec.base.as_ref().unwrap();
        base.variables().iter().map(|p| p.name.to_owned()).collect()
    };
    let store = |base: HttpMessage| {
        let mut spec = spec();
        spec.base = Some(base);
        let mut book = TaskBook::new();
        book.create(spec, None, 1_000);
        book.to_jsonl()
    };
    let mut mixed = base().typed();
    mixed.set_header("X-Recorded", b"{{password}}").unwrap();
    let end = mixed.body_span().start - 2;
    let mine = b"X-Mine: {{tok}}\r\n";
    mixed
        .replace_as(Span::new(end, end), mine, EditSource::User)
        .unwrap();
    let text = store(mixed);
    let (back, _) = TaskBook::from_jsonl_bytes(text.as_bytes());
    assert_eq!(names(&back), ["tok"]);

    let mut line: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    fn drop_vars(v: &mut serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                m.remove("base_vars").is_some() || m.values_mut().any(drop_vars)
            }
            _ => false,
        }
    }
    assert!(drop_vars(&mut line));
    let (old, _) = TaskBook::from_jsonl_bytes(line.to_string().as_bytes());
    assert!(names(&old).is_empty());
}
