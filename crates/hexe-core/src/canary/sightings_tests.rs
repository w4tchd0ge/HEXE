#![allow(clippy::unwrap_used)]

use super::*;
use proptest::prelude::*;
use serde_json::json;

const ID: &str = "cnry_7fQ2xZabcd";

fn body(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => unreachable!("an object"),
    }
}

fn good() -> Value {
    json!({
        "id": ID,
        "url": "https://shop.example/profile?x=1#frag",
        "frame_url": "https://shop.example/profile",
        "where": "innerHTML",
        "snippet": format!("<div class=\"bio\">{ID}</div>"),
        "stack": "at render (https://shop.example/app.js:12:5)",
        "when_ms": 1_766_142_192_000u64,
    })
}

fn with(field: &str, v: Value) -> Map<String, Value> {
    let mut b = body(good());
    b.insert(field.to_owned(), v);
    b
}

fn field_of(e: SightingError) -> &'static str {
    match e {
        SightingError::Bad { field, .. } => field,
    }
}

#[test]
fn a_good_body_parses() {
    let r = parse_sighting(&body(good())).unwrap();
    assert_eq!(r.canary.as_str(), ID);
    assert_eq!(r.page.to_string(), "https://shop.example/profile?x=1");
    assert_eq!(r.frame_url, "https://shop.example/profile");
    assert_eq!(r.sink, Sink::InnerHtml);
    assert!(r.stack.contains("app.js"));
    assert_eq!(r.when_ms, 1_766_142_192_000);
}

#[test]
fn every_sink_round_trips_its_name() {
    for s in Sink::ALL {
        assert_eq!(Sink::parse(s.as_str()), Some(s));
        let r = parse_sighting(&with("where", json!(s.as_str()))).unwrap();
        assert_eq!(r.sink, s);
    }
    assert_eq!(Sink::parse("eval"), None, "eval is left out (§10.2)");
}

#[test]
fn each_field_is_checked_and_named() {
    let cases: Vec<(&str, Value)> = vec![
        ("id", json!("nope")),
        ("id", json!(7)),
        ("id", json!(format!("cnry_{}", "a".repeat(80)))),
        ("url", json!("javascript:alert(1)")),
        (
            "url",
            json!(format!("https://a.example/{}", "a".repeat(MAX_URL))),
        ),
        ("url", json!(null)),
        ("frame_url", json!("chrome://settings")),
        ("frame_url", json!(1)),
        ("where", json!("eval")),
        ("where", json!(null)),
        ("snippet", json!("")),
        ("snippet", json!("no token here")),
        ("snippet", json!(format!("{ID}{}", "x".repeat(MAX_SNIPPET)))),
        ("stack", json!("x".repeat(MAX_STACK + 1))),
        ("stack", json!(["at"])),
        ("when_ms", json!(-1)),
        ("when_ms", json!(1.5)),
        ("when_ms", json!(9_007_199_254_740_992u64)),
    ];
    for (field, v) in cases {
        let e = parse_sighting(&with(field, v.clone())).unwrap_err();
        assert_eq!(field_of(e), field, "{field} = {v}");
    }
    let mut b = body(good());
    b.remove("when_ms");
    assert_eq!(field_of(parse_sighting(&b).unwrap_err()), "when_ms");
}

#[test]
fn caps_count_characters_not_bytes() {
    // 512 three-byte characters including the token: at the cap, accepted.
    let s = format!("{ID}{}", "é".repeat(MAX_SNIPPET - ID.len()));
    assert_eq!(s.chars().count(), MAX_SNIPPET);
    assert!(parse_sighting(&with("snippet", json!(s))).is_ok());
    let stack = "€".repeat(MAX_STACK);
    assert!(parse_sighting(&with("stack", json!(stack))).is_ok());
    assert!(
        parse_sighting(&with("stack", json!(null))).is_ok(),
        "stack is optional"
    );
}

#[test]
fn about_frames_are_taken() {
    for f in ["about:blank", "about:srcdoc"] {
        assert_eq!(
            parse_sighting(&with("frame_url", json!(f)))
                .unwrap()
                .frame_url,
            f
        );
    }
}

fn report(snippet: &str, sink: Sink) -> SightingReport {
    let mut r = parse_sighting(&body(good())).unwrap();
    r.snippet = snippet.to_owned();
    r.sink = sink;
    r
}

#[test]
fn a_repeat_folds_into_its_row() {
    let store = SightingStore::in_memory();
    let a = store.record(&report(ID, Sink::InnerHtml), None, 10);
    assert_eq!((a.n, a.new, a.page), (1, true, None));
    let b = store.record(&report(ID, Sink::InnerHtml), Some(12), 20);
    assert_eq!((b.n, b.new, b.page), (1, false, Some(12)));
    let c = store.record(&report(ID, Sink::InnerHtml), None, 30);
    assert_eq!(c.page, Some(12), "a later miss keeps the link");
    let rows = store.snapshot();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].count, rows[0].seen_ms, rows[0].last_ms),
        (3, 10, 30)
    );
    let d = store.record(&report(ID, Sink::DocumentWrite), None, 40);
    assert_eq!((d.n, d.new), (2, true), "another sink is another row");
}

/// A report of `snippet` from a page (and frame) on `origin`.
fn report_on(origin: &str, snippet: &str) -> SightingReport {
    let mut r = report(snippet, Sink::InnerHtml);
    r.page = validate::http_url(&format!("{origin}/p")).unwrap();
    r.frame_url = format!("{origin}/p");
    r
}

#[test]
fn an_origin_keeps_its_newest_up_to_its_cap() {
    let store = SightingStore::in_memory();
    for i in 0..(MAX_PER_ORIGIN + 5) {
        store.record(&report(&format!("{ID} {i}"), Sink::InnerHtml), None, 1);
    }
    let rows = store.snapshot();
    assert_eq!(rows.len(), MAX_PER_ORIGIN);
    assert_eq!(rows[0].n, 6, "its own five oldest went");
    assert_eq!(
        store.evicted().get("https://shop.example:443"),
        Some(&5),
        "counted under its origin"
    );
}

/// Security review (BX7 fix round): a hostile watched page looping
/// `innerHTML = token + Math.random()` makes a new row per sighting. It
/// only ever gives up its own rows: another site's stay, and so does its
/// room for new ones.
#[test]
fn a_flooding_origin_never_evicts_another_origins_rows() {
    let store = SightingStore::in_memory();
    for i in 0..10 {
        store.record(
            &report_on("https://victim.example", &format!("{ID} v{i}")),
            None,
            1,
        );
    }
    for i in 0..20_000 {
        store.record(
            &report_on("https://evil.example", &format!("{ID}{i}")),
            None,
            2,
        );
    }
    assert_eq!(
        store.kept_for("https://victim.example:443"),
        10,
        "every victim row stays"
    );
    assert_eq!(store.kept_for("https://evil.example:443"), MAX_PER_ORIGIN);
    let ev = store.evicted();
    assert_eq!(
        ev.get("https://evil.example:443"),
        Some(&(20_000 - MAX_PER_ORIGIN as u64))
    );
    assert_eq!(ev.get("https://victim.example:443"), None);
    let r = store.record(
        &report_on("https://victim.example", &format!("{ID} new")),
        None,
        3,
    );
    assert!(r.new);
    assert_eq!(
        store.kept_for("https://victim.example:443"),
        11,
        "and it still has room"
    );
}

/// With the store full, a new row's room comes from the origin holding the
/// most rows, never from a smaller one.
#[test]
fn a_full_store_takes_room_from_the_largest_origin() {
    let store = SightingStore::in_memory();
    let origins: Vec<String> = (0..MAX_SIGHTINGS / MAX_PER_ORIGIN)
        .map(|k| format!("https://o{k}.example"))
        .collect();
    for o in &origins {
        for i in 0..MAX_PER_ORIGIN {
            store.record(&report_on(o, &format!("{ID} {i}")), None, 1);
        }
    }
    assert_eq!(store.len(), MAX_SIGHTINGS);
    for i in 0..3 {
        store.record(
            &report_on("https://e.example", &format!("{ID} e{i}")),
            None,
            2,
        );
    }
    assert_eq!(store.len(), MAX_SIGHTINGS);
    assert_eq!(store.kept_for("https://e.example:443"), 3);
    let total_evicted: u64 = store.evicted().values().sum();
    assert_eq!(total_evicted, 3);
    // e now floods: it takes room only from origins holding more than it
    // does, so none ends below its fair share (e's count less one), and
    // past that e gives up its own oldest.
    for i in 3..2_000 {
        store.record(
            &report_on("https://e.example", &format!("{ID} e{i}")),
            None,
            3,
        );
    }
    let e = store.kept_for("https://e.example:443");
    let fair = MAX_SIGHTINGS / (origins.len() + 1);
    assert!(e <= fair + 1, "e holds about its fair share: {e}");
    for o in &origins {
        let kept = store.kept_for(&format!("{o}:443"));
        assert!(
            kept + 1 >= e && kept + 1 >= fair,
            "{o} keeps its fair share: {kept}"
        );
    }
    assert_eq!(store.len(), MAX_SIGHTINGS);
}

#[test]
fn a_reopened_file_is_cut_back_per_origin() {
    let dir = tempfile::tempdir().unwrap();
    let store = SightingStore::open(dir.path()).0;
    for i in 0..5 {
        store.record(
            &report_on("https://victim.example", &format!("{ID} v{i}")),
            None,
            1,
        );
    }
    let mut rows = store.snapshot();
    for i in 0..(MAX_PER_ORIGIN + 40) {
        let mut r = rows[0].clone();
        r.n = 100 + i as u64;
        r.url = "https://evil.example/p".to_owned();
        r.frame_url = "https://evil.example/p".to_owned();
        rows.push(r);
    }
    let file = json!({ "version": 1, "next": 1, "sightings": rows, "evicted": { "https://evil.example:443": 7 } });
    std::fs::write(dir.path().join(FILE), file.to_string()).unwrap();
    let (store, err) = SightingStore::open(dir.path());
    assert!(err.is_none());
    assert_eq!(store.kept_for("https://victim.example:443"), 5);
    assert_eq!(store.kept_for("https://evil.example:443"), MAX_PER_ORIGIN);
    assert_eq!(
        store.snapshot().last().map(|s| s.n),
        Some(100 + MAX_PER_ORIGIN as u64 + 39),
        "the newest kept"
    );
    assert_eq!(store.evicted().get("https://evil.example:443"), Some(&7));
}

#[test]
fn unknown_ids_are_counted_and_deleting_a_canary_drops_its_rows() {
    let store = SightingStore::in_memory();
    assert_eq!(store.note_unknown(), 1);
    assert_eq!(store.note_unknown(), 2);
    assert_eq!(store.unknown(), 2);
    store.record(&report(ID, Sink::InnerHtml), None, 1);
    let mut other = report("cnry_other1", Sink::InnerHtml);
    other.canary = CanaryId::parse("cnry_other1").unwrap();
    store.record(&other, None, 1);
    assert_eq!(store.remove_canary(&CanaryId::parse(ID).unwrap()), 1);
    assert_eq!(store.len(), 1);
    assert_eq!(store.of(&other.canary).len(), 1);
}

#[tokio::test]
async fn it_persists_across_a_reopen_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let (store, err) = SightingStore::open(dir.path());
    assert!(err.is_none());
    store.record(&report(ID, Sink::InnerHtml), Some(7), 5);
    store.note_unknown();
    store.save().await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join(FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let (again, err) = SightingStore::open(dir.path());
    assert!(err.is_none());
    assert_eq!(again.snapshot(), store.snapshot());
    assert_eq!(again.unknown(), 1);
    let next = again.record(&report(&format!("{ID}!"), Sink::InnerHtml), None, 6);
    assert_eq!(next.n, 2, "numbers are never reused");
}

#[test]
fn a_corrupt_file_is_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), b"{ not json").unwrap();
    let (store, err) = SightingStore::open(dir.path());
    assert!(matches!(err, Some(StoreError::Corrupt { .. })));
    assert!(store.is_empty());
    assert!(!dir.path().join(FILE).exists(), "moved, not deleted");
}

#[test]
fn a_hand_edited_file_is_cut_back_to_what_a_sighting_can_make() {
    let dir = tempfile::tempdir().unwrap();
    let row = |n: u64, snippet: &str, url: &str| {
        json!({
            "n": n, "canary": ID, "where": "innerHTML", "url": url,
            "frame_url": "about:blank", "snippet": snippet, "stack": "",
            "when_ms": 1, "seen_ms": 1, "last_ms": 1, "count": 1
        })
    };
    let file = json!({
        "version": 1, "next": 2, "unknown": 4,
        "sightings": [
            row(1, ID, "https://a.example/"),
            row(2, "no token", "https://a.example/"),
            row(3, ID, "file:///etc/passwd"),
            row(4, &format!("{ID}{}", "x".repeat(MAX_SNIPPET)), "https://a.example/"),
            row(9, ID, "https://b.example/"),
            row(9, ID, "https://c.example/"),
        ]
    });
    std::fs::write(dir.path().join(FILE), file.to_string()).unwrap();
    let (store, err) = SightingStore::open(dir.path());
    assert!(err.is_none());
    let rows = store.snapshot();
    assert_eq!(rows.iter().map(|s| s.n).collect::<Vec<_>>(), vec![1, 9]);
    assert_eq!(store.unknown(), 4);
    let next = store.record(&report(&format!("{ID}?"), Sink::InnerHtml), None, 1);
    assert_eq!(next.n, 10, "past every kept row");
}

proptest! {
    /// Hostile bodies never panic; whatever parses holds every cap.
    #[test]
    fn parse_never_panics_and_caps_hold(
        id in "(cnry_[A-Za-z0-9]{0,12}|[ -~]{0,20})",
        url in "(https?://[a-z.]{1,12}/[ -~]{0,40}|[ -~\\PC]{0,40})",
        frame in "(about:(blank|srcdoc|x)|https://f.example/[a-z]{0,8}|\\PC{0,20})",
        sink in "(innerHTML|setAttribute|document.write|eval|[a-zA-Z.]{0,16})",
        snippet in "\\PC{0,600}",
        stack in "\\PC{0,64}",
        when in any::<i64>(),
        mix_token in any::<bool>(),
    ) {
        let snippet = if mix_token { format!("{snippet}{id}") } else { snippet };
        let b = body(json!({
            "id": id, "url": url, "frame_url": frame, "where": sink,
            "snippet": snippet, "stack": stack, "when_ms": when,
        }));
        if let Ok(r) = parse_sighting(&b) {
            prop_assert!(r.snippet.chars().count() <= MAX_SNIPPET);
            prop_assert!(r.stack.chars().count() <= MAX_STACK);
            prop_assert!(r.page.to_string().len() <= MAX_URL + 16);
            prop_assert!(r.snippet.contains(r.canary.as_str()));
            prop_assert!(r.when_ms >= 0);
            let store = SightingStore::in_memory();
            let rec = store.record(&r, None, 1);
            prop_assert!(rec.new);
        }
    }

    /// Any JSON value in any field is an error or a sighting, never a panic.
    #[test]
    fn any_value_shape_is_safe(field in "(id|url|frame_url|where|snippet|stack|when_ms)", n in any::<f64>(), s in "\\PC{0,30}", pick in 0u8..5) {
        let v = match pick {
            0 => json!(n),
            1 => json!(s),
            2 => json!([s]),
            3 => json!({ "x": s }),
            _ => Value::Null,
        };
        let _ = parse_sighting(&with(&field, v));
    }
}
