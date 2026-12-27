//! SC8.a — scan hints (`docs/design/scanner-sc8.md` §3), tests first.
//!
//! A check declares the name and value shapes it suits in `[check.hints]`
//! (`name = "regex"`, `value = "regex"`); `Check::hinted(point)` says whether
//! every declared hint holds at a point; `CheckRegistry::checks_for_point`
//! lists hinted checks first, then by severity (then registration order).
//! Hints only reorder: they never hide a check and never send anything.
//!
//! Written against the SC8.a compile stub (`Check::hinted` is always false,
//! `[check.hints]` is still an unknown key), so every test that needs hints
//! fails today for that reason. QA ids QA-2820..QA-2829 (baseline
//! `docs/design/scanner-checks-sc8-baseline.md`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::collections::BTreeSet;
use std::time::Duration;

use hexe_core::findings::Severity;
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::scanner::{
    share, Check, CheckLoadError, CheckRegistry, NoFileResolver, HINT_VALUE_CAP,
};

// ---- fixtures ---------------------------------------------------------------

fn points(raw: &str) -> Vec<InsertionPoint> {
    let msg = HttpMessage::request(raw.as_bytes().to_vec());
    discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: false,
        },
    )
    .points
}

/// The query parameter value point named `name` in `GET /<path>`.
fn param(path_and_query: &str, name: &str) -> InsertionPoint {
    let raw = format!("GET {path_and_query} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    points(&raw)
        .into_iter()
        .find(|p| p.name == name && p.context.taxonomy() == "param.value")
        .unwrap_or_else(|| panic!("no param.value point `{name}` in {path_and_query}"))
}

fn ids(checks: &[&Check]) -> Vec<String> {
    checks.iter().map(|c| c.id().to_owned()).collect()
}

fn rank(s: Severity) -> u8 {
    match s {
        Severity::Critical => 5,
        Severity::High => 4,
        Severity::Medium => 3,
        Severity::Low => 2,
        Severity::Info => 1,
        Severity::None => 0,
    }
}

/// A minimal single check with `extra` inside `[check]` (before detect).
fn check_toml(id: &str, extra: &str) -> String {
    format!(
        r#"
[check]
id = "{id}"
kind = "single"
severity = "info"
contexts = ["param.value"]
payloads = ["x"]
{extra}
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
"#
    )
}

fn load(text: &str) -> Result<Check, CheckLoadError> {
    Check::from_toml(text.as_bytes(), &NoFileResolver)
}

/// Asserts the full SC8.a order contract over `offered` at `point`: the
/// hinted checks form a prefix; inside each group severity never rises;
/// inside one severity band registration order holds.
fn assert_order(reg: &CheckRegistry, point: &InsertionPoint, offered: &[&Check]) {
    let pos = |id: &str| reg.all().iter().position(|c| c.id() == id).unwrap();
    let flags: Vec<bool> = offered.iter().map(|c| c.hinted(point)).collect();
    let k = flags.iter().take_while(|h| **h).count();
    assert!(
        flags[k..].iter().all(|h| !h),
        "hinted checks are not a prefix at {}: {:?} / {flags:?}",
        point.name,
        ids(offered)
    );
    for group in [&offered[..k], &offered[k..]] {
        for w in group.windows(2) {
            let (a, b) = (rank(w[0].severity()), rank(w[1].severity()));
            assert!(a >= b, "severity rises inside a group: {:?}", ids(offered));
            if a == b {
                assert!(
                    pos(w[0].id()) < pos(w[1].id()),
                    "registration order broken in a band: {:?}",
                    ids(offered)
                );
            }
        }
    }
}

// ---- QA-2820: a URL in `next` ranks the two URL checks first -----------------

#[test]
fn qa2820_next_holding_a_url_ranks_open_redirect_and_external_interaction_first() {
    let reg = CheckRegistry::builtin().unwrap();
    let p = param("/login?next=https://shop.test/account", "next");
    let offered = reg.checks_for_point(&p);
    let got = ids(&offered);
    assert!(got.len() > 2, "{got:?}");
    let first: BTreeSet<&str> = got[..2].iter().map(String::as_str).collect();
    let want: BTreeSet<&str> = ["open-redirect", "external-interaction"].into();
    assert_eq!(first, want, "order at next=<url>: {got:?}");
    for id in ["open-redirect", "external-interaction"] {
        assert!(reg.get(id).unwrap().hinted(&p), "`{id}` not hinted");
    }
    // Inside the hinted group, severity still orders (medium before low).
    assert_eq!(got[0], "open-redirect", "{got:?}");
    assert_order(&reg, &p, &offered);
}

// ---- QA-2821: `next=5` leaves the severity order unchanged -----------------

#[test]
fn qa2821_next_holding_a_number_keeps_the_severity_order() {
    let reg = CheckRegistry::builtin().unwrap();
    let p = param("/list?next=5", "next");
    let offered = reg.checks_for_point(&p);
    // Nothing is hinted: `next` is no id name and `5` no URL.
    let hinted: Vec<&str> = offered
        .iter()
        .filter(|c| c.hinted(&p))
        .map(|c| c.id())
        .collect();
    assert!(hinted.is_empty(), "hinted at next=5: {hinted:?}");
    // The order is exactly the pre-SC8 order: stable by severity.
    let mut by_severity: Vec<&Check> = reg
        .all()
        .iter()
        .filter(|c| c.plugins_available() && c.fits_point(&p))
        .collect();
    by_severity.sort_by_key(|c| std::cmp::Reverse(rank(c.severity())));
    assert_eq!(ids(&offered), ids(&by_severity));
}

// ---- QA-2822: the built-in hints ----------------------------------------------

#[test]
fn qa2822_builtin_hints_fire_on_their_shapes_only() {
    let reg = CheckRegistry::builtin().unwrap();
    let hinted = |p: &InsertionPoint| -> BTreeSet<String> {
        reg.checks_for_point(p)
            .into_iter()
            .filter(|c| c.hinted(p))
            .map(|c| c.id().to_owned())
            .collect()
    };
    // An id-named numeric value: the neighbour check.
    let p = param("/order?id=1042", "id");
    assert!(
        hinted(&p).contains("object-reference-neighbour"),
        "{:?}",
        hinted(&p)
    );
    // A file-ish value under a file-ish name: traversal.
    let p = param("/view?file=docs/report.pdf", "file");
    assert!(hinted(&p).contains("path-traversal"), "{:?}", hinted(&p));
    // Free text under a neutral name: none of the four.
    let p = param("/search?q=hello", "q");
    let none = hinted(&p);
    for id in [
        "open-redirect",
        "external-interaction",
        "object-reference-neighbour",
        "path-traversal",
    ] {
        assert!(!none.contains(id), "`{id}` hinted at q=hello: {none:?}");
    }
    // The four built-ins carry a `[check.hints]` table in their source.
    for id in [
        "open-redirect",
        "external-interaction",
        "object-reference-neighbour",
        "path-traversal",
    ] {
        let c = reg.get(id).unwrap();
        assert!(
            c.source_text().contains("[check.hints]"),
            "`{id}` declares no hints"
        );
    }
}

// ---- QA-2823: a parameter literally named `name` ------------------------------

#[test]
fn qa2823_name_hint_reads_the_point_name_and_value_hint_the_value() {
    let by_name = load(&check_toml("by-name", "[check.hints]\nname = '^name$'")).unwrap();
    let by_value = load(&check_toml("by-value", "[check.hints]\nvalue = '^name$'")).unwrap();
    let both = load(&check_toml(
        "both",
        "[check.hints]\nname = '^name$'\nvalue = '^[0-9]+$'",
    ))
    .unwrap();
    let plain = load(&check_toml("plain", "")).unwrap();

    let named = param("/u?name=alice", "name");
    let holds_name = param("/u?other=name", "other");
    let named_num = param("/u?name=7", "name");

    assert!(by_name.hinted(&named), "name hint on a param named `name`");
    assert!(!by_name.hinted(&holds_name), "name hint read the value");
    assert!(
        by_value.hinted(&holds_name),
        "value hint on the value `name`"
    );
    assert!(!by_value.hinted(&named), "value hint read the name");
    // Every declared hint must hold.
    assert!(both.hinted(&named_num));
    assert!(!both.hinted(&named), "value shape fails: not hinted");
    assert!(!both.hinted(&holds_name), "name fails: not hinted");
    // No hints: never hinted.
    assert!(!plain.hinted(&named) && !plain.hinted(&holds_name));
}

// ---- QA-2824: load errors ------------------------------------------------------

#[test]
fn qa2824_unknown_key_under_hints_is_a_positioned_toml_error() {
    let err = load(&check_toml("k", "[check.hints]\nnmae = 'next'")).unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, CheckLoadError::Toml(_)), "{err:?}");
    // The unknown key itself is named (not the whole `hints` table).
    assert!(msg.contains("nmae"), "{msg}");
    assert!(msg.contains("line"), "positioned: {msg}");
}

#[test]
fn qa2824_bad_hint_regex_is_a_positioned_load_error() {
    for (key, extra) in [
        ("hints.name", "[check.hints]\nname = '('"),
        ("hints.value", "[check.hints]\nvalue = '[a-'"),
    ] {
        let err = load(&check_toml("r", extra)).unwrap_err();
        let msg = err.to_string();
        assert!(
            matches!(err, CheckLoadError::Invalid { .. }),
            "{key}: {err:?}"
        );
        assert!(msg.contains(key), "{key}: names the key: {msg}");
        assert!(msg.contains("line"), "{key}: positioned: {msg}");
    }
}

// ---- QA-2825: a huge value is capped before the regex runs ------------------

#[test]
fn qa2825_huge_value_is_cut_to_the_cap_before_the_regex() {
    let c = load(&check_toml(
        "cap",
        "[check.hints]\nvalue = 'evil\\.example'",
    ))
    .unwrap();
    let mut p = param("/r?u=x", "u");
    // Inside the cap: read.
    let mut v = b"https://evil.example/".to_vec();
    v.resize(8 << 20, b'a');
    p.base_value = v;
    assert!(
        c.hinted(&p),
        "a shape inside the first {HINT_VALUE_CAP} bytes"
    );
    // Only past the cap: never read.
    let mut v = vec![b'a'; HINT_VALUE_CAP];
    v.extend_from_slice(b"https://evil.example/");
    p.base_value = v;
    assert!(!c.hinted(&p), "a shape past the cap was read");
    // Bounded time: 200 rankings of an 8 MiB value that does not match.
    p.base_value = vec![b'a'; 8 << 20];
    let t = test_clock::Work::start();
    for _ in 0..200 {
        assert!(!c.hinted(&p));
    }
    assert!(
        t.cpu() < Duration::from_secs(2),
        "200 hint checks took {:?}",
        t.cpu()
    );
}

// ---- QA-2826: hints never change the offered set ------------------------------

#[test]
fn qa2826_hints_reorder_only_the_offered_set_is_unchanged() {
    let reg = CheckRegistry::builtin().unwrap();
    let raw =
        "GET /files/1042?next=https://shop.test/&id=7&file=a/b.txt&name=x&q=hello HTTP/1.1\r\n\
               Host: shop.test\r\nReferer: https://shop.test/\r\nCookie: session=abc\r\n\r\n";
    let all = points(raw);
    assert!(all.len() >= 6, "{}", all.len());
    let mut any_hinted = false;
    for p in &all {
        let offered = reg.checks_for_point(p);
        let got: BTreeSet<String> = offered.iter().map(|c| c.id().to_owned()).collect();
        let without: BTreeSet<String> = reg
            .all()
            .iter()
            .filter(|c| c.plugins_available() && c.fits_point(p))
            .map(|c| c.id().to_owned())
            .collect();
        assert_eq!(
            got,
            without,
            "offered set changed at {}",
            p.context.taxonomy()
        );
        assert_eq!(offered.len(), got.len(), "a check listed twice");
        assert_order(&reg, p, &offered);
        any_hinted |= offered.iter().any(|c| c.hinted(p));
    }
    assert!(
        any_hinted,
        "the fixture hints nothing: the order test is vacuous"
    );
}

// ---- QA-2827: ranking sends nothing --------------------------------------------

#[test]
fn qa2827_ranking_sends_zero_requests() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let reg = CheckRegistry::builtin().unwrap();
    let raw = format!(
        "GET /go?next=http://127.0.0.1:{port}/&id=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    );
    let mut hinted = 0;
    for p in points(&raw) {
        for c in reg.checks_for_point(&p) {
            hinted += usize::from(c.hinted(&p));
        }
        for c in reg.all() {
            let _ = c.hinted(&p);
        }
    }
    assert!(
        hinted > 0,
        "nothing hinted: the zero-request test is vacuous"
    );
    std::thread::sleep(Duration::from_millis(50));
    match listener.accept() {
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
        other => panic!("ranking connected to the target: {other:?}"),
    }
}

// ---- QA-2828: the share string keeps hints -------------------------------------

#[test]
fn qa2828_share_string_round_trip_keeps_hints() {
    let text = check_toml("shared", "[check.hints]\nname = '^(next|url)$'");
    let c = load(&text).unwrap();
    let s = share::encode(c.source_text().as_bytes());
    let back = share::decode(&s).unwrap();
    let c2 = load(std::str::from_utf8(&back).unwrap()).unwrap();
    let p = param("/l?next=x", "next");
    assert!(
        c.hinted(&p) && c2.hinted(&p),
        "hints lost in the round trip"
    );
    assert!(!c2.hinted(&param("/l?q=x", "q")));
}

// ---- QA-2829: the built-ins still load with hints, and a project check
// keeps its own hints when it shadows a built-in --------------------------------

#[test]
fn qa2829_a_shadowing_project_check_brings_its_own_hints() {
    let mut reg = CheckRegistry::builtin().unwrap();
    // A project copy of `path-traversal` hinted on `doc` only.
    // Severity `info`: it can only lead the list through its hint.
    let mine = load(&check_toml(
        "path-traversal",
        "[check.hints]\nname = '^doc$'",
    ))
    .unwrap();
    reg.push(mine);
    let p = param("/v?doc=a", "doc");
    let offered = reg.checks_for_point(&p);
    assert_eq!(offered[0].id(), "path-traversal", "{:?}", ids(&offered));
    assert!(offered[0].hinted(&p));
    let p = param("/v?file=docs/report.pdf", "file");
    assert!(
        !reg.get("path-traversal").unwrap().hinted(&p),
        "the built-in's hints leaked into the project copy"
    );
}

// ---- QA-2833: an empty `[check.hints]` and hints on a passive check -------------

/// An empty table is a typo (a hint that can never hold would silently do
/// nothing), and a passive check has no point to hint at: both refused at
/// load, naming why.
#[test]
fn qa2833_empty_hints_and_passive_hints_are_load_errors() {
    let err = load(&check_toml("empty", "[check.hints]")).unwrap_err();
    assert!(matches!(err, CheckLoadError::Invalid { .. }), "{err:?}");
    assert!(err.to_string().contains("[check.hints]"), "{err}");

    let passive = r#"
[check]
id = "p"
kind = "passive"
severity = "info"
[check.hints]
name = "^next$"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["x"]
"#;
    let err = load(passive).unwrap_err();
    assert!(matches!(err, CheckLoadError::Invalid { .. }), "{err:?}");
    assert!(err.to_string().contains("passive"), "{err}");
    // Without hints the same passive check loads (the refusal is the hints).
    load(&passive.replace("[check.hints]\nname = \"^next$\"\n", "")).unwrap();
}

// ---- QA-2834: hostile hint input never panics -------------------------------------

/// Non-UTF-8, NUL, CR/LF, a value exactly at and one past the cap, an empty
/// value and a multi-byte character split by the cap: no panic, the cap
/// still applies (a shape starting at byte `HINT_VALUE_CAP - 2` is cut).
#[test]
fn qa2834_hostile_values_never_panic() {
    let c = load(&check_toml("h", "[check.hints]\nvalue = '(?-u)evil'")).unwrap();
    let mut p = param("/r?u=x", "u");
    for v in [
        Vec::new(),
        vec![0xff, 0xfe, 0x00, b'\r', b'\n'],
        vec![b'a'; HINT_VALUE_CAP],
        vec![b'a'; HINT_VALUE_CAP + 1],
        {
            let mut v = vec![b'a'; HINT_VALUE_CAP - 1];
            v.extend_from_slice("é".as_bytes());
            v
        },
    ] {
        p.base_value = v;
        assert!(!c.hinted(&p));
    }
    let mut v = vec![b'a'; HINT_VALUE_CAP - 2];
    v.extend_from_slice(b"evil");
    p.base_value = v;
    assert!(!c.hinted(&p), "bytes past the cap were read");
}

// ---- QA-2880: the cap boundary is inclusive (Phase-4 adversarial) -------------

/// A shape whose last byte sits at `HINT_VALUE_CAP - 1` is read (the window is
/// the first `HINT_VALUE_CAP` bytes, inclusive); the same shape shifted so its
/// first byte is exactly at `HINT_VALUE_CAP` is one byte over the window and is
/// never read.
#[test]
fn qa2880_cap_boundary_is_inclusive_to_the_last_byte() {
    let c = load(&check_toml("edge", "[check.hints]\nvalue = 'needle'")).unwrap();
    let mut p = param("/r?u=x", "u");

    // "needle" ends exactly at the cap: its last byte is index HINT_VALUE_CAP-1.
    let mut v = vec![b'a'; HINT_VALUE_CAP - b"needle".len()];
    v.extend_from_slice(b"needle");
    assert_eq!(
        v.len(),
        HINT_VALUE_CAP,
        "HARNESS: the value is exactly the cap"
    );
    p.base_value = v;
    assert!(
        c.hinted(&p),
        "a shape ending at the last in-window byte was not read"
    );

    // "needle" begins exactly at the cap: one byte over the window.
    let mut v = vec![b'a'; HINT_VALUE_CAP];
    v.extend_from_slice(b"needle");
    p.base_value = v;
    assert!(
        !c.hinted(&p),
        "a shape beginning one byte over the cap was read"
    );
}

// ---- QA-2881: a valid but pathological hint regex is bounded ------------------

/// A hint regex that parses but whose compiled program would exceed the
/// scanner's `size_limit` is refused at load as a positioned error naming the
/// key — not a panic, a hang, or a check that loads with an unbounded matcher.
#[test]
fn qa2881_oversize_hint_regex_is_a_positioned_load_error() {
    // Syntactically valid, but a counted repetition over a wide class unrolls
    // past the 10 MiB program limit.
    let pattern = "[0-9a-z]{4000000}";
    for (key, extra) in [
        ("hints.name", format!("[check.hints]\nname = '{pattern}'")),
        ("hints.value", format!("[check.hints]\nvalue = '{pattern}'")),
    ] {
        let err = load(&check_toml("big", &extra)).unwrap_err();
        assert!(
            matches!(err, CheckLoadError::Invalid { .. }),
            "{key}: {err:?}"
        );
        let msg = err.to_string();
        assert!(msg.contains(key), "{key}: names the key: {msg}");
        assert!(msg.contains("line"), "{key}: positioned: {msg}");
    }
}

// ---- QA-2882: a name-only and a value-only hint each lead the dropdown --------

/// A check carrying only a `name` hint and one carrying only a `value` hint are
/// both "hinted" at a point that fits each, so each leads its severity band in
/// `checks_for_point` — the sort key treats either declared hint alone as a
/// lead (not only the two-hint case).
#[test]
fn qa2882_name_only_and_value_only_hints_each_lead() {
    let mut reg = CheckRegistry::builtin().unwrap();
    // Two info-severity project checks that can only lead through their hint.
    reg.push(load(&check_toml("name-only", "[check.hints]\nname = '^tok$'")).unwrap());
    reg.push(
        load(&check_toml(
            "value-only",
            "[check.hints]\nvalue = '^[0-9]+$'",
        ))
        .unwrap(),
    );

    // The name-only hint leads where the name matches and the value is numeric.
    let p = param("/a?tok=42", "tok");
    let offered = reg.checks_for_point(&p);
    assert!(
        offered[0].id() == "name-only" || offered[0].id() == "value-only",
        "neither single-hint check led: {:?}",
        ids(&offered)
    );
    assert!(
        reg.get("name-only").unwrap().hinted(&p),
        "name-only not hinted"
    );
    assert!(
        reg.get("value-only").unwrap().hinted(&p),
        "value-only not hinted"
    );

    // Only the value shape holds: the value-only check still leads, name-only
    // does not.
    let p = param("/a?other=7", "other");
    assert!(
        !reg.get("name-only").unwrap().hinted(&p),
        "name-only hinted on a wrong name"
    );
    assert!(
        reg.get("value-only").unwrap().hinted(&p),
        "value-only not hinted on a number"
    );
    let offered = reg.checks_for_point(&p);
    assert_eq!(offered[0].id(), "value-only", "{:?}", ids(&offered));
    assert_order(&reg, &p, &offered);
}
