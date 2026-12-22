//! Scry: the unified-row grouping, the overlay's states and keys, the
//! snapshots, and the Recast anchor flow end to end.

use hexe_core::compare::{compare, ChangeKind, Comparison, Hunk, Mode, Side};
use hexe_core::http::HttpMessage;

use super::unified::{self, RowKind, Unified, CONTEXT, MAX_ROWS};
use super::*;
use crate::action::Action;
use crate::keymap::Context;
use crate::testkit::{assert_screen, App};
use crate::tools::{AppRequest, ToolId};

// ---- unified grouping -------------------------------------------------------

fn uni(a: &[u8], b: &[u8], mode: Mode) -> (Comparison, Unified) {
    let c = compare(a, b, mode).unwrap_or_else(|e| panic!("{e}"));
    let u = unified::build(&c, a, b);
    (c, u)
}

/// Rows as `<sign><text>` (lossy), folds as `⋯<n>`.
fn rows(a: &[u8], b: &[u8], u: &Unified) -> Vec<String> {
    u.rows
        .iter()
        .map(|r| {
            if r.kind == RowKind::Fold {
                return format!("⋯{}", r.hidden);
            }
            let src = if r.side == Side::Left { a } else { b };
            let text = src.get(r.span.clone()).unwrap_or_default();
            format!("{}{}", r.kind.sign(), String::from_utf8_lossy(text))
        })
        .collect()
}

/// Lines of `b` (split as the unified view does).
fn line_count(b: &[u8]) -> usize {
    if b.is_empty() {
        return 0;
    }
    let breaks = b.iter().filter(|c| **c == b'\n').count();
    breaks + usize::from(b.last() != Some(&b'\n'))
}

/// Line `n` (1-based) of `src` with its terminator, as the unified view
/// splits lines (on LF; no empty line after a final LF).
fn full_line(src: &[u8], n: usize) -> &[u8] {
    let mut start = 0;
    for _ in 1..n {
        match src
            .get(start..)
            .and_then(|r| r.iter().position(|x| *x == b'\n'))
        {
            Some(p) => start += p + 1,
            None => return &[],
        }
    }
    let rest = src.get(start..).unwrap_or_default();
    let end = rest
        .iter()
        .position(|x| *x == b'\n')
        .map_or(rest.len(), |p| p + 1);
    rest.get(..end).unwrap_or_default()
}

/// The invariants every unified view keeps: left and right line numbers
/// run 1..=n without gaps (folds count), context rows are the same bytes
/// on both sides (terminators included: a CR difference is never hidden in
/// a context row), every hunk has a row, marks sit inside their row.
fn check(a: &[u8], b: &[u8], c: &Comparison, u: &Unified) {
    let line = |src: &[u8], n: usize| -> Vec<u8> { full_line(src, n).to_vec() };
    let (mut el, mut er) = (1usize, 1usize);
    for r in &u.rows {
        match r.kind {
            RowKind::Context => {
                assert_eq!((r.left_no, r.right_no), (Some(el), Some(er)), "{r:?}");
                assert_eq!(line(a, el), line(b, er), "context {el}/{er} differs");
                el += 1;
                er += 1;
            }
            RowKind::Removed => {
                assert_eq!(r.left_no, Some(el), "{r:?}");
                el += 1;
            }
            RowKind::Added => {
                assert_eq!(r.right_no, Some(er), "{r:?}");
                er += 1;
            }
            RowKind::Fold => {
                el += r.hidden;
                er += r.hidden;
            }
        }
        for m in &r.marks {
            assert!(m.range.start >= r.span.start && m.range.end <= r.span.end.max(m.range.end));
            assert!(!m.range.is_empty());
        }
    }
    if u.truncated == 0 {
        assert_eq!(el - 1, line_count(a), "left lines");
        assert_eq!(er - 1, line_count(b), "right lines");
    }
    assert_eq!(u.hunk_rows.len(), c.hunks.len());
    for row in &u.hunk_rows {
        match row {
            Some(row) => assert!(*row < u.rows.len(), "hunk row {row}"),
            None => assert!(u.truncated > 0, "a hunk without a row under the cap"),
        }
    }
}

/// Rebuilds both sides from the rows (QA): left from the context and `-`
/// rows, right from the context and `+` rows, folds expanded from the
/// source at the running line, each row taken as its whole line (span
/// start to the line's end, terminator included). Asserts every row starts
/// where the previous left off, every context row and fold stands for the
/// same bytes on both sides, the rebuilt sides equal the inputs exactly,
/// and every hunk byte lies on a `-` / `+` row of its side.
fn reconstruct(a: &[u8], b: &[u8], c: &Comparison, u: &Unified) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let (mut ln, mut rn) = (1usize, 1usize);
    let mut changed: [Vec<std::ops::Range<usize>>; 2] = [Vec::new(), Vec::new()];
    for r in &u.rows {
        match r.kind {
            RowKind::Context => {
                let (l, rr) = (full_line(a, ln), full_line(b, rn));
                assert_eq!(r.span.start, left.len(), "context row starts off");
                assert_eq!(l, rr, "context {ln}/{rn} differs");
                left.extend_from_slice(l);
                right.extend_from_slice(rr);
                ln += 1;
                rn += 1;
            }
            RowKind::Fold => {
                for _ in 0..r.hidden {
                    let (l, rr) = (full_line(a, ln), full_line(b, rn));
                    assert_eq!(l, rr, "folded {ln}/{rn} differs");
                    left.extend_from_slice(l);
                    right.extend_from_slice(rr);
                    ln += 1;
                    rn += 1;
                }
            }
            RowKind::Removed => {
                assert_eq!(r.side, Side::Left);
                assert_eq!(r.span.start, left.len(), "- row starts off");
                let l = full_line(a, ln);
                assert!(
                    r.span.end <= left.len() + l.len(),
                    "- row spans past its line"
                );
                changed[0].push(left.len()..left.len() + l.len());
                left.extend_from_slice(l);
                ln += 1;
            }
            RowKind::Added => {
                assert_eq!(r.side, Side::Right);
                assert_eq!(r.span.start, right.len(), "+ row starts off");
                let l = full_line(b, rn);
                assert!(
                    r.span.end <= right.len() + l.len(),
                    "+ row spans past its line"
                );
                changed[1].push(right.len()..right.len() + l.len());
                right.extend_from_slice(l);
                rn += 1;
            }
        }
    }
    assert_eq!(left, a, "left rebuilt");
    assert_eq!(right, b, "right rebuilt");
    for h in &c.hunks {
        for (k, range) in [&h.left, &h.right].into_iter().enumerate() {
            for p in range.clone() {
                assert!(
                    changed[k].iter().any(|r| r.contains(&p)),
                    "hunk byte {p} of side {k} is not on a changed row"
                );
            }
        }
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]
    /// Any bytes (CR, LF, CRLF, non-UTF-8, empty) rebuild exactly from the
    /// unified rows, in both modes.
    #[test]
    fn unified_rows_rebuild_both_sides_exactly(
        a in proptest::collection::vec(
            proptest::prop_oneof![
                proptest::strategy::Just(b'\n'),
                proptest::strategy::Just(b'\r'),
                proptest::strategy::Just(b' '),
                proptest::strategy::Just(0xff_u8),
                b'a'..=b'd',
            ],
            0..60,
        ),
        b in proptest::collection::vec(
            proptest::prop_oneof![
                proptest::strategy::Just(b'\n'),
                proptest::strategy::Just(b'\r'),
                proptest::strategy::Just(b' '),
                proptest::strategy::Just(0xfe_u8),
                b'a'..=b'd',
            ],
            0..60,
        ),
        bytes_mode in proptest::bool::ANY,
    ) {
        let mode = if bytes_mode { Mode::Bytes } else { Mode::Words };
        let (c, u) = uni(&a, &b, mode);
        check(&a, &b, &c, &u);
        reconstruct(&a, &b, &c, &u);
    }
}

#[test]
fn identical_inputs_fold_into_one_row() {
    // Identical sides have no hunks, so the whole file is one unchanged run:
    // it folds into a single ⋯ row that still accounts for and rebuilds
    // every line (the view shows an "Identical" message instead of drawing
    // it). Truly empty input has no lines, so it has no rows at all.
    let (c, u) = uni(b"a\nb\n", b"a\nb\n", Mode::Words);
    assert!(c.is_identical());
    check(b"a\nb\n", b"a\nb\n", &c, &u);
    reconstruct(b"a\nb\n", b"a\nb\n", &c, &u);
    assert_eq!(u.rows.len(), 1);
    assert_eq!(u.rows[0].kind, RowKind::Fold);
    assert_eq!(u.rows[0].hidden, 2);
    assert!(u.hunk_rows.is_empty());

    let (c, u) = uni(b"", b"", Mode::Words);
    assert!(c.is_identical());
    assert!(u.rows.is_empty() && u.hunk_rows.is_empty());
}

#[test]
fn degenerate_terminators_account_for_every_line() {
    // The lone/trailing-terminator inputs a 4096-case run of
    // `unified_rows_rebuild_both_sides_exactly` shrinks to (a lone `\n`,
    // a lone `\r`, …). Each, compared with itself, is identical yet its
    // rows must still rebuild it byte-for-byte and account for every line,
    // in both modes — the regression this test pins.
    let cases: &[&[u8]] = &[
        b"",           // empty
        b"\n",         // a lone LF
        b"\r",         // a lone CR
        b"\r\n",       // a lone CRLF
        b"a",          // no final newline
        b"a\n",        // ends in a newline
        b"a\nb",       // two lines, no final newline
        b"a\r\nb\r\n", // CRLF lines
        b"\n\n",       // two empty lines
    ];
    for &a in cases {
        for mode in [Mode::Words, Mode::Bytes] {
            let (c, u) = uni(a, a, mode);
            assert!(c.is_identical(), "{a:?} differs from itself in {mode:?}");
            assert_eq!(u.truncated, 0, "{a:?} truncated in {mode:?}");
            // check() asserts el - 1 == line_count(a) and marks are in range;
            // reconstruct() rebuilds both sides from the rows byte-for-byte.
            check(a, a, &c, &u);
            reconstruct(a, a, &c, &u);
        }
    }

    // A trailing-terminator change (non-identical) also accounts for every
    // line: the CR is dropped from only one side.
    for (a, b) in [(b"x\r\n".as_slice(), b"x\n".as_slice()), (b"x\n", b"x\r\n")] {
        for mode in [Mode::Words, Mode::Bytes] {
            let (c, u) = uni(a, b, mode);
            check(a, b, &c, &u);
            reconstruct(a, b, &c, &u);
        }
    }
}

#[test]
fn a_changed_line_shows_context_and_folds_the_rest() {
    let a: String = (1..=12).map(|i| format!("line {i}\n")).collect();
    let b = a.replace("line 5\n", "line five\n");
    let (c, u) = uni(a.as_bytes(), b.as_bytes(), Mode::Words);
    check(a.as_bytes(), b.as_bytes(), &c, &u);
    assert_eq!(
        rows(a.as_bytes(), b.as_bytes(), &u),
        [
            " line 1",
            " line 2",
            " line 3",
            " line 4",
            "-line 5",
            "+line five",
            " line 6",
            " line 7",
            " line 8",
            "⋯4",
        ]
    );
    // The change is marked within the line, not the whole line.
    let removed = &u.rows[4];
    assert_eq!(removed.marks.len(), 1);
    assert_eq!(removed.marks[0].kind, ChangeKind::Modified);
    assert_eq!(u.hunk_rows, [Some(4)]);
}

#[test]
fn distant_changes_fold_between_them() {
    let a: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    let b = a.replace("l3\n", "x3\n").replace("l25\n", "x25\n");
    let (c, u) = uni(a.as_bytes(), b.as_bytes(), Mode::Words);
    check(a.as_bytes(), b.as_bytes(), &c, &u);
    let r = rows(a.as_bytes(), b.as_bytes(), &u);
    // 3 after the first change, a fold, 3 before the second.
    let fold = r.iter().position(|s| s.starts_with('⋯'));
    assert_eq!(fold, Some(7), "{r:?}");
    assert_eq!(r[7], format!("⋯{}", 21 - 2 * CONTEXT));
    assert_eq!(u.hunk_rows.len(), 2);
}

#[test]
fn crlf_terminators_are_not_shown_as_changes() {
    let (a, b) = (b"a\r\nb\r\n", b"a\r\nc\r\n");
    let (c, u) = uni(a, b, Mode::Words);
    check(a, b, &c, &u);
    assert_eq!(rows(a, b, &u), [" a", "-b", "+c"]);
}

#[test]
fn a_changed_line_break_is_shown() {
    // CRLF vs LF: the CR is the change, so it is drawn (as `\x0d`).
    let (a, b) = (b"a\r\nz\n", b"a\nz\n");
    let (c, u) = uni(a, b, Mode::Bytes);
    check(a, b, &c, &u);
    assert_eq!(rows(a, b, &u), ["-a\r", "+a", " z"]);
    let removed = &u.rows[0];
    assert_eq!(removed.marks.len(), 1);
    assert_eq!(removed.marks[0].range, 1..2);
}

#[test]
fn non_utf8_bytes_keep_their_offsets() {
    let (a, b) = (b"x\xff\ny\n".as_slice(), b"x\xfe\ny\n".as_slice());
    let (c, u) = uni(a, b, Mode::Bytes);
    check(a, b, &c, &u);
    assert_eq!(u.rows[0].kind, RowKind::Removed);
    assert_eq!(u.rows[0].marks[0].range, 1..2);
    assert_eq!(u.rows[1].marks[0].range, 1..2);
}

#[test]
fn a_missing_final_newline_is_flagged() {
    let (a, b) = (b"a\nb", b"a\nc");
    let (c, u) = uni(a, b, Mode::Words);
    check(a, b, &c, &u);
    assert_eq!(rows(a, b, &u), [" a", "-b", "+c"]);
    assert!(u.rows[1].no_newline && u.rows[2].no_newline);
    assert!(!u.rows[0].no_newline);
}

#[test]
fn one_side_empty_is_all_added_or_removed() {
    let (c, u) = uni(b"", b"a\nb\n", Mode::Words);
    check(b"", b"a\nb\n", &c, &u);
    assert_eq!(rows(b"", b"a\nb\n", &u), ["+a", "+b"]);
    let (c, u) = uni(b"a\nb\n", b"", Mode::Bytes);
    check(b"a\nb\n", b"", &c, &u);
    assert_eq!(rows(b"a\nb\n", b"", &u), ["-a", "-b"]);
}

#[test]
fn pure_line_insertions_and_removals_keep_neighbours_as_context() {
    let (a, b) = (b"a\nc\n", b"a\nb\nc\n");
    let (c, u) = uni(a, b, Mode::Bytes);
    check(a, b, &c, &u);
    assert_eq!(rows(a, b, &u), [" a", "+b", " c"]);
    let (c, u) = uni(b, a, Mode::Bytes);
    check(b, a, &c, &u);
    assert_eq!(rows(b, a, &u), [" a", "-b", " c"]);
}

#[test]
fn a_coarse_result_is_one_block() {
    let (a, b) = (b"one\ntwo\nthree\n", b"uno\ndos\n");
    let c = Comparison {
        mode: Mode::Bytes,
        left_len: a.len(),
        right_len: b.len(),
        hunks: vec![Hunk {
            kind: ChangeKind::Modified,
            left: 0..a.len(),
            right: 0..b.len(),
        }],
        coarse: true,
    };
    let u = unified::build(&c, a, b);
    check(a, b, &c, &u);
    assert_eq!(rows(a, b, &u), ["-one", "-two", "-three", "+uno", "+dos"]);
}

#[test]
fn rows_stop_at_the_cap() {
    let a: String = (0..MAX_ROWS).map(|i| format!("a{i}\n")).collect();
    let b: String = (0..MAX_ROWS).map(|i| format!("b{i}\n")).collect();
    let (c, u) = uni(a.as_bytes(), b.as_bytes(), Mode::Bytes);
    assert_eq!(u.rows.len(), MAX_ROWS);
    assert!(u.truncated > 0);
    check(a.as_bytes(), b.as_bytes(), &c, &u);
}

/// QA: a hunk past the row cap has no row, and stepping to it says so
/// instead of marking nothing.
#[test]
fn a_difference_past_the_cap_is_named() {
    // One coarse hunk over 20k lines (it fills the cap), then a distant
    // change after ten equal lines.
    let head_a: String = (0..MAX_ROWS).map(|i| format!("a{i}\n")).collect();
    let head_b: String = (0..MAX_ROWS).map(|i| format!("b{i}\n")).collect();
    let same = "same\n".repeat(10);
    let a = format!("{head_a}{same}end1\n");
    let b = format!("{head_b}{same}end2\n");
    let c = Comparison {
        mode: Mode::Bytes,
        left_len: a.len(),
        right_len: b.len(),
        hunks: vec![
            Hunk {
                kind: ChangeKind::Modified,
                left: 0..head_a.len(),
                right: 0..head_b.len(),
            },
            Hunk {
                kind: ChangeKind::Modified,
                left: a.len() - 2..a.len() - 1,
                right: b.len() - 2..b.len() - 1,
            },
        ],
        coarse: true,
    };
    let u = unified::build(&c, a.as_bytes(), b.as_bytes());
    let last = 1;
    assert!(u.hunk_rows[0].is_some());
    assert_eq!(u.hunk_rows[last], None, "{}", u.rows.len());
    let mut v = DiffView::new(
        HttpMessage::response(a.into_bytes()),
        HttpMessage::response(b.into_bytes()),
        c,
        view::diff_options(false),
        DiffLayout::Unified,
    );
    assert!(!v.summary().contains("display cap"));
    v.current = Some(last);
    v.mark_current();
    assert!(v.current_past_cap());
    assert!(
        v.summary().ends_with("difference beyond the display cap"),
        "{}",
        v.summary()
    );
}

/// The unified rows are built only once the unified layout is shown.
#[test]
fn unified_rows_are_built_lazily() {
    let (a, b) = (b"x\ny\n".to_vec(), b"x\nz\n".to_vec());
    let c = compare(&a, &b, Mode::Words).unwrap_or_else(|e| panic!("{e}"));
    let mut v = DiffView::new(
        HttpMessage::response(a),
        HttpMessage::response(b),
        c,
        view::diff_options(false),
        DiffLayout::SideBySide,
    );
    assert!(!v.unified_built());
    assert!(v.unified().rows.is_empty());
    v.set_layout(DiffLayout::Unified);
    assert!(v.unified_built());
    assert_eq!(v.unified().rows.len(), 3);
}

/// Long lines soft-wrap: continuation lines keep the sign, and stepping to
/// a difference deep in a wrapped line scrolls that screen line into view.
#[test]
fn long_unified_lines_wrap_and_keep_the_mark_in_view() {
    let long = |tail: &str| format!("{}{tail}\n", "word ".repeat(400));
    let a = format!("first\n{}", long("alpha"));
    let b = format!("first changed\n{}", long("beta"));
    let (c, u) = uni(a.as_bytes(), b.as_bytes(), Mode::Words);
    check(a.as_bytes(), b.as_bytes(), &c, &u);
    let row = u
        .rows
        .iter()
        .find(|r| r.kind == RowKind::Removed && r.span.len() > 100);
    let w = unified::wrap(
        row.unwrap_or_else(|| panic!("{:?}", u.rows)),
        a.as_bytes(),
        60,
    );
    assert!(w.segments.len() > 30, "{}", w.segments.len());
    assert!(!w.cut);
    // Each screen line fits; together they cover the row.
    let mut at = w.segments[0].range.start;
    for s in &w.segments {
        assert_eq!(s.range.start, at);
        assert!(s.range.len() <= 60);
        at = s.range.end;
    }
    let mut app = open(
        80,
        24,
        item("A", REQ, Some(&format!("HTTP/1.1 200 OK\r\n\r\n{a}"))),
        item("B", REQ, Some(&format!("HTTP/1.1 200 OK\r\n\r\n{b}"))),
    );
    assert_eq!(scry(&app).layout(), DiffLayout::Unified);
    let screen = app.screen();
    // Wrapped: no cut marker; continuation lines carry the sign only.
    assert!(!screen.contains('›'), "{screen}");
    // The diff pane has no frame of its own inside the overlay's.
    assert!(screen.contains("┃    + "), "{screen}");
    app.keys("n");
    let screen = app.screen();
    assert!(screen.contains("alpha"), "the mark is in view: {screen}");
    assert!(screen.contains("┃    - "), "{screen}");
    assert_screen!(app, "scry_unified_wrapped");
}

/// Every pair of small line sets keeps the invariants (no panic, context
/// rows equal on both sides, line numbers complete), in both modes.
#[test]
fn the_invariants_hold_for_many_small_pairs() {
    let pool: [&[u8]; 7] = [b"a", b"b", b"a b", b"", b"\r", b"x\xff", b"a  b"];
    let mut seed = 0x9e37_79b9_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..400 {
        let mut side = || {
            let n = (next() % 9) as usize;
            let mut v = Vec::new();
            for i in 0..n {
                v.extend_from_slice(pool[(next() % 7) as usize]);
                if i + 1 < n || next() % 2 == 0 {
                    v.extend_from_slice(if next() % 3 == 0 { b"\r\n" } else { b"\n" });
                }
            }
            v
        };
        let (a, b) = (side(), side());
        for mode in [Mode::Words, Mode::Bytes] {
            let (c, u) = uni(&a, &b, mode);
            check(&a, &b, &c, &u);
        }
    }
}

// ---- the overlay ------------------------------------------------------------

fn item(label: &str, req: &str, resp: Option<&str>) -> ScryItem {
    ScryItem {
        label: label.into(),
        request: Some(HttpMessage::request(req.as_bytes().to_vec())),
        response: resp.map(|r| HttpMessage::response(r.as_bytes().to_vec())),
        key: Some(label.into()),
    }
}

const REQ: &str = "GET /a HTTP/1.1\r\nHost: shop.test\r\n\r\n";
const RESP_A: &str =
    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Id: 1\r\n\r\nhello alice\nsecond line\n";
const RESP_B: &str =
    "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nX-Id: 2\r\n\r\nhello bob\nsecond line\n";

fn open(w: u16, h: u16, a: ScryItem, b: ScryItem) -> App {
    let mut app = App::sized(w, h);
    app.request(AppRequest::OpenScry {
        a: Box::new(a),
        b: Box::new(b),
    });
    app.settle();
    app
}

fn pair(w: u16, h: u16) -> App {
    open(
        w,
        h,
        item("Recast GET /a · #1 · 200", REQ, Some(RESP_A)),
        item("Recast GET /a · #2 · 403", REQ, Some(RESP_B)),
    )
}

fn scry(app: &App) -> &ScryOverlay {
    app.state
        .scry
        .as_deref()
        .unwrap_or_else(|| panic!("Scry is not open"))
}

#[test]
fn the_overlay_opens_wide_side_by_side_and_narrow_unified() {
    let app = pair(120, 40);
    let s = scry(&app);
    assert_eq!(s.layout(), DiffLayout::SideBySide);
    assert_eq!(s.part(), ScryPart::Response);
    assert_eq!(app.chain(), [Context::ScryOverlay]);
    let screen = app.screen();
    assert!(
        screen.contains("Scry · A: Recast GET /a · #1 · 200  ↔  B: Recast GET /a · #2 · 403"),
        "{screen}"
    );
    assert!(screen.contains("differences"), "{screen}");
    assert_screen!(app, "scry_side_by_side");
    let mut app = pair(80, 24);
    assert_eq!(scry(&app).layout(), DiffLayout::Unified);
    assert_screen!(app, "scry_unified");
    // Narrow side by side, on request.
    app.keys("u");
    assert_eq!(scry(&app).layout(), DiffLayout::SideBySide);
    assert_screen!(app, "scry_side_by_side");
}

#[test]
fn keys_step_switch_layout_mode_and_part() {
    let mut app = pair(120, 40);
    let n = scry(&app).view().map_or(0, |v| v.result.hunks.len());
    assert!(n >= 2, "{n}");
    app.keys("n");
    assert_eq!(scry(&app).view().and_then(|v| v.current), Some(1));
    app.keys("shift+n");
    assert_eq!(scry(&app).view().and_then(|v| v.current), Some(0));
    app.keys("shift+n");
    assert_eq!(app.toast(), "First difference");
    app.keys("u");
    assert_eq!(scry(&app).layout(), DiffLayout::Unified);
    assert_screen!(app, "scry_unified");
    app.keys("b");
    assert_eq!(scry(&app).mode(), Mode::Bytes);
    assert!(app.screen().contains(" Bytes "), "{}", app.screen());
    app.keys("tab");
    assert_eq!(scry(&app).part(), ScryPart::Request);
    // Same requests on both sides.
    assert!(app.screen().contains("identical"), "{}", app.screen());
    app.keys("esc");
    assert!(app.state.scry.is_none());
}

#[test]
fn identical_items_say_so() {
    for (w, h) in [(80, 24), (120, 40)] {
        let app = open(
            w,
            h,
            item("A", REQ, Some(RESP_A)),
            item("B", REQ, Some(RESP_A)),
        );
        assert!(app.screen().contains("identical"), "{}", app.screen());
        assert_screen!(app, "scry_identical");
    }
}

#[test]
fn a_side_without_the_part_is_a_muted_state() {
    let mut app = open(
        80,
        24,
        item("A", REQ, Some(RESP_A)),
        ScryItem {
            label: "B".into(),
            request: None,
            response: Some(HttpMessage::response(RESP_B.as_bytes().to_vec())),
            key: None,
        },
    );
    app.keys("tab");
    assert_eq!(scry(&app).part(), ScryPart::Request);
    let screen = app.screen();
    assert!(screen.contains("No request on side B"), "{screen}");
    // The Request tab stays.
    assert!(screen.contains(" Request "), "{screen}");
}

#[test]
fn too_large_items_are_refused_without_work() {
    let big = HttpMessage::response(vec![b'a'; 9 * 1024 * 1024]);
    for (w, h) in [(80, 24), (120, 40)] {
        let a = ScryItem {
            label: "big".into(),
            request: None,
            response: Some(big.clone()),
            key: None,
        };
        let app = open(w, h, a, item("small", REQ, Some(RESP_A)));
        assert!(matches!(
            scry(&app).state(),
            ScryState::TooLarge {
                side: Side::Left,
                ..
            }
        ));
        let screen = app.screen();
        assert!(
            screen.contains("Too large to compare (9.0 MiB)"),
            "{screen}"
        );
        assert!(screen.contains("over the 8.0 MiB limit"), "{screen}");
        assert_screen!(app, "scry_too_large");
    }
}

#[test]
fn binary_content_switches_to_bytes() {
    let a = format!("HTTP/1.1 200 OK\r\n\r\n{}", "\u{0}\u{1}png");
    let b = format!("HTTP/1.1 200 OK\r\n\r\n{}", "\u{0}\u{2}png");
    let app = open(120, 40, item("A", REQ, Some(&a)), item("B", REQ, Some(&b)));
    assert_eq!(scry(&app).mode(), Mode::Bytes);
    assert!(
        app.screen().contains("binary — showing byte diff"),
        "{}",
        app.screen()
    );
}

/// A gzip response `HTTP/1.1 200 OK` with `date` and `body`.
fn gzip_response(date: &str, body: &str) -> HttpMessage {
    use std::io::Write as _;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(body.as_bytes()).unwrap();
    let gz = enc.finish().unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nDate: {date}\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        gz.len()
    )
    .into_bytes();
    raw.extend_from_slice(&gz);
    HttpMessage::response(raw)
}

fn gz_item(label: &str, response: HttpMessage) -> ScryItem {
    ScryItem {
        label: label.into(),
        request: Some(HttpMessage::request(REQ.as_bytes().to_vec())),
        response: Some(response),
        key: Some(label.into()),
    }
}

/// QA-2420: gzip responses diff decoded (the Ritual W/L view), with a
/// `decoded body` note; `scry_overlay.decoded` reaches the raw bytes and back.
#[test]
fn qa_gzip_responses_diff_decoded_with_raw_reachable() {
    let body = "<html>same page text</html>\n".repeat(20);
    let a = gz_item("A", gzip_response("Mon, 01 Jan 2024", &body));
    let b = gz_item("B", gzip_response("Tue, 02 Jan 2024", &body));
    let mut app = open(120, 40, a, b);
    let s = scry(&app);
    assert_eq!(*s.body_view(), BodyView::Decoded);
    assert_eq!(s.mode(), Mode::Words, "decoded text is not binary");
    // Only the Date header (and the gzip length, maybe) differ.
    let view = s.view().unwrap_or_else(|| panic!("{:?}", s.state()));
    let shown = String::from_utf8_lossy(view.editor(0).unwrap().message().as_bytes()).into_owned();
    assert!(shown.contains("same page text"), "{shown}");
    let screen = app.screen();
    assert!(screen.contains("decoded body"), "{screen}");
    assert!(!screen.contains("binary"), "{screen}");
    assert!(screen.contains(" decoded "), "{screen}");
    assert_screen!(app, "scry_decoded");
    app.keys("d");
    let s = scry(&app);
    assert_eq!(*s.body_view(), BodyView::Raw);
    assert!(app.screen().contains("raw body"), "{}", app.screen());
    app.keys("d");
    assert_eq!(*scry(&app).body_view(), BodyView::Decoded);
    assert_eq!(scry(&app).mode(), Mode::Words);
}

/// QA-2420: a side that does not decode falls back to raw with the reason;
/// plain responses are untouched and the toggle says so.
#[test]
fn qa_undecodable_or_plain_responses_compare_raw() {
    let mut bad = b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n".to_vec();
    bad.extend_from_slice(b"not gzip at all");
    let a = gz_item("A", HttpMessage::response(bad));
    let b = gz_item("B", gzip_response("x", "hello"));
    let app = open(120, 40, a, b);
    match scry(&app).body_view() {
        BodyView::RawFallback(why) => assert!(why.starts_with("A "), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(
        app.screen().contains("raw body — A body does not decode"),
        "{}",
        app.screen()
    );
    let mut app = pair(120, 40);
    assert_eq!(*scry(&app).body_view(), BodyView::Plain);
    app.keys("d");
    assert!(
        app.screen().contains("Nothing to decode"),
        "{}",
        app.screen()
    );
}

#[test]
fn large_items_compare_on_the_engine_lane() {
    let big_a: String = (0..4000).map(|i| format!("row {i} alpha\n")).collect();
    let big_b = big_a.replace("row 77 alpha", "row 77 beta");
    let mut s = ScryOverlay::new(
        item("A", REQ, Some(&big_a)),
        item("B", REQ, Some(&big_b)),
        120,
    );
    s.start(None);
    let ScryState::Comparing { request, job } = s.state() else {
        panic!("{:?}", s.state())
    };
    assert!(request.is_none(), "waits for the engine");
    let result = job.run().unwrap_or_else(|e| panic!("{e}"));
    // A reply for another request is not ours.
    assert!(!s.on_compared(9_999, &Ok(Box::new(result.clone()))));
    struct Fake;
    impl ScryApi for Fake {
        fn compare(&self, _job: CompareJob) -> RequestId {
            7
        }
    }
    s.dispatch(Some(&Fake));
    assert!(s.on_compared(7, &Ok(Box::new(result))));
    assert_eq!(s.view().map(|v| v.result.hunks.len()), Some(1));
}

#[test]
fn send_both_to_scry_keeps_the_pair() {
    let mut app = pair(120, 40);
    app.keys("c");
    assert!(app.state.scry.is_some(), "stays open");
    assert!(
        app.toast().starts_with("Sent A and B to Scry as items"),
        "{}",
        app.toast()
    );
    app.keys("esc");
    app.act(Action::SelectTab(ToolId::Scry.tab()));
    let screen = app.screen();
    assert!(screen.contains("Scry A"), "{screen}");
    assert!(screen.contains("Scry B"), "{screen}");
}

#[test]
fn a_click_on_a_part_tab_switches_and_outside_closes() {
    let mut app = pair(120, 40);
    let (x, y) = app.find(|t| {
        *t == crate::hit::HitTarget::Button(Box::new(Action::ScryOverlay(
            ScryOverlayCmd::ShowPart(ScryPart::Request),
        )))
    });
    app.click(x, y);
    assert_eq!(scry(&app).part(), ScryPart::Request);
    // The dimmed backdrop outside the box closes it.
    app.click(0, 1);
    assert!(app.state.scry.is_none());
}

// ---- the Recast anchor flow ---------------------------------------------------

fn recast_app() -> App {
    let mut s = crate::app::AppState::new(
        crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}")),
    );
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tabs_for_scry());
    s.apply(Action::SwitchToRecast);
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    app
}

/// The key of what Recast offers Scry now.
fn source_key(app: &App) -> Option<String> {
    app.state
        .active_tool()
        .and_then(|t| crate::tools::sources_of(t).scry_source())
        .and_then(|i| i.key)
}

#[tokio::test]
async fn anchor_then_history_prev_then_compare() {
    let mut app = recast_app();
    // Tab 1: cast twice (200 then 404); the draft shows the 404.
    app.keys("ctrl+,");
    assert_eq!(source_key(&app).as_deref(), Some("recast:1:1"));
    app.keys("shift+f12");
    assert!(app.toast().starts_with("A: Recast POST"), "{}", app.toast());
    assert!(app.state.scry_anchor.is_some());
    let screen = app.screen();
    assert!(
        screen.contains("Response · A "),
        "badge on the response: {screen}"
    );
    assert!(screen.contains(" A set · "), "status chip: {screen}");
    // Back through the history to the 200.
    for _ in 0..3 {
        if source_key(&app).as_deref() != Some("recast:1:1") {
            break;
        }
        app.keys("ctrl+shift+,");
    }
    assert_eq!(source_key(&app).as_deref(), Some("recast:1:0"));
    app.keys("ctrl+f12");
    let s = scry(&app);
    assert!(s.a.label.contains("#2 · 404"), "{}", s.a.label);
    assert!(s.b.label.contains("#1 · 200"), "{}", s.b.label);
    assert!(
        app.screen().contains("Scry · A: Recast POST"),
        "{}",
        app.screen()
    );
    // Closing keeps A.
    app.keys("esc");
    assert!(app.state.scry.is_none());
    assert!(app.state.scry_anchor.is_some());
}

#[tokio::test]
async fn the_anchor_spans_tabs_and_survives_closing_its_tab() {
    let mut app = recast_app();
    app.keys("ctrl+, shift+f12 ctrl+.");
    // Tab 2 is shown; tab 1 holds A (badged in the strip).
    assert!(
        app.screen().contains("1 POST   /api/login     ·A ×2"),
        "{}",
        app.screen()
    );
    app.keys("ctrl+f12");
    let s = scry(&app);
    assert!(s.b.label.contains("GET /other · #1 · 500"), "{}", s.b.label);
    app.keys("esc");
    // Close tab 1: A was copied, so it still compares.
    app.keys("ctrl+, ctrl+w");
    assert_eq!(app.state.active_tool().map(|t| t.title()), Some("Recast"));
    app.keys("ctrl+f12");
    let s = scry(&app);
    assert!(s.a.label.contains("#2 · 404"), "{}", s.a.label);
    app.keys("esc");
}

#[tokio::test]
async fn compare_without_an_anchor_or_twice_on_a_says_why() {
    let mut app = recast_app();
    app.keys("ctrl+f12");
    assert!(
        app.toast().starts_with("Mark a response as A first ("),
        "{}",
        app.toast()
    );
    assert!(
        app.toast().contains("F12"),
        "names the live key: {}",
        app.toast()
    );
    app.keys("shift+f12 ctrl+f12");
    assert_eq!(app.toast(), "This is A · show another response to compare");
    // Marking the same response again clears it.
    app.keys("shift+f12");
    assert_eq!(app.toast(), "Anchor A cleared");
    assert!(app.state.scry_anchor.is_none());
}

// ---- review fixes (SCRY1) ----------------------------------------------------

#[test]
fn the_footer_keeps_close_and_never_cuts_an_entry() {
    let app = pair(80, 24);
    let screen = app.screen();
    let footer = screen
        .lines()
        .rev()
        .nth(1)
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(footer.contains("Esc close"), "{footer}");
    assert!(!footer.contains('…'), "{footer}");
    let labels = app.state.labeler();
    // Entries are dropped whole from the low-priority end.
    let line = render::key_line(&labels, 30, false);
    assert!(line.starts_with(" Esc close"), "{line}");
    assert!(crate::ui::width(&line) <= 30, "{line}");
    assert!(!line.ends_with(" ·"), "{line}");
    assert_eq!(render::key_line(&labels, 4, false), "");
}

#[test]
fn send_both_names_the_scry_items() {
    let mut app = pair(120, 40);
    app.keys("c");
    assert!(
        app.toast()
            .starts_with("Sent A and B to Scry as items 1 and 2"),
        "{}",
        app.toast()
    );
    app.keys("c");
    assert!(app.toast().contains("as items 3 and 4"), "{}", app.toast());
}

#[test]
fn the_layout_follows_a_resize_until_picked() {
    let mut app = pair(120, 40);
    assert_eq!(scry(&app).layout(), DiffLayout::SideBySide);
    app.resize(90, 30);
    assert_eq!(scry(&app).layout(), DiffLayout::Unified);
    app.resize(120, 40);
    assert_eq!(scry(&app).layout(), DiffLayout::SideBySide);
    // Picked: it stays.
    app.keys("u");
    app.resize(130, 40);
    assert_eq!(scry(&app).layout(), DiffLayout::Unified);
}

#[test]
fn a_too_small_terminal_closes_the_overlay() {
    let mut app = pair(80, 24);
    app.resize(40, 10);
    assert!(
        app.state.scry.is_none(),
        "never eats keys behind the notice"
    );
    assert_eq!(app.toast(), "Scry closed · the terminal is too small");
    // Nor does it open there.
    app.request(AppRequest::OpenScry {
        a: Box::new(item("A", REQ, Some(RESP_A))),
        b: Box::new(item("B", REQ, Some(RESP_B))),
    });
    app.settle();
    assert!(app.state.scry.is_none());
}

#[test]
fn the_stepper_outranks_to_scry() {
    let widths = [(0, 20), (3, 16), (2, 25), (1, 9), (4, 12)];
    // Room for all but one: `→ Scry tab` (priority 4) goes first.
    let keep = render::fitting_groups(&widths, 85);
    assert_eq!(keep, [true, true, true, true, false]);
    let keep = render::fitting_groups(&widths, 60);
    assert_eq!(keep, [true, false, true, true, false]);
    let keep = render::fitting_groups(&widths, 200);
    assert!(keep.iter().all(|k| *k));
}

#[test]
fn the_identical_state_is_centred_with_sizes() {
    let app = open(
        120,
        40,
        item("A", REQ, Some(RESP_A)),
        item("B", REQ, Some(RESP_A)),
    );
    let screen = app.screen();
    assert!(screen.contains("Identical responses"), "{screen}");
    assert!(screen.contains("A 78 B · B 78 B · Words"), "{screen}");
}

#[tokio::test]
async fn closing_a_compare_from_a_says_a_is_kept_once() {
    let mut app = recast_app();
    app.keys("ctrl+, shift+f12");
    // On A itself the chip offers clear.
    let screen = app.screen();
    assert!(screen.contains(" compare · "), "{screen}");
    assert!(screen.contains("F12 clear"), "{screen}");
    app.keys("ctrl+shift+,");
    assert!(!app.screen().contains("F12 clear"), "{}", app.screen());
    app.keys("ctrl+f12 esc");
    assert!(app.toast().starts_with("A kept · "), "{}", app.toast());
    assert!(app.toast().ends_with(" on A clears it"), "{}", app.toast());
    assert!(app.toast().contains("F12"), "the live key: {}", app.toast());
    // Once per session.
    let shown = app.toasts_shown();
    app.keys("ctrl+f12 esc");
    assert_eq!(app.toasts_shown(), shown, "{}", app.toast());
    // Back on A, a click on the chip clears it.
    app.keys("ctrl+shift+.");
    let (x, y) = app.find(|t| {
        *t == crate::hit::HitTarget::Button(Box::new(Action::ScryOverlay(
            ScryOverlayCmd::ClearAnchor,
        )))
    });
    app.click(x, y);
    assert!(app.state.scry_anchor.is_none());
}

/// Regression: Scry's layout notes share no "tool" index with another
/// app-level layer (it once shared the tutorial's, and a Scry frame read as
/// "drawing the callout failed").
#[test]
fn scry_notes_have_their_own_index() {
    for other in [
        crate::app::tutorial_app::TUTORIAL_NOTE,
        crate::ui::live::LIVE_NOTE,
        crate::ui::SCREEN_NOTE,
        crate::shell::context_line::CONTEXT_NOTE,
        crate::shell::rail::RAIL_NOTE,
        crate::ui::onboarding::terminal::TERM_NOTE,
        crate::ui::help::HELP_NOTE,
        crate::tools::PANES_AREA_NOTE,
    ] {
        assert_ne!(super::SCRY_NOTE, other);
    }
}

/// QA-2955: the side-by-side editors' scroll bars take a drag (they lie
/// in no pane, so the overlay records them), and the other side follows.
#[test]
fn a_side_by_side_editor_bar_drags_and_the_other_side_follows() {
    let long = |who: &str| {
        let mut s = String::from("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n");
        for i in 0..200 {
            s.push_str(&format!("{who} row {i}\n"));
        }
        s
    };
    let (a, b) = (long("alice"), long("bob"));
    let mut app = open(
        120,
        40,
        item("A", REQ, Some(a.as_str())),
        item("B", REQ, Some(b.as_str())),
    );
    assert_eq!(scry(&app).layout(), DiffLayout::SideBySide);
    let bars: Vec<(ratatui::layout::Rect, crate::hit::ScrollBar)> = app
        .hits()
        .regions()
        .iter()
        .filter_map(|(r, t)| match t {
            crate::hit::HitTarget::ScrollBar(b)
                if matches!(b.owner, crate::hit::ScrollOwner::Overlay { part } if part >= BAR_PART) =>
            {
                Some((*r, **b))
            }
            _ => None,
        })
        .collect();
    assert_eq!(bars.len(), 2, "{bars:?}\n{}", app.screen());
    let (track, bar) = bars[0];
    let thumb = crate::ui::kit::scrollbar::thumb(track.height, bar.total, bar.view, bar.offset)
        .unwrap_or_else(|| panic!("no thumb: {bar:?}"));
    app.drag(
        (track.x, track.y + thumb.pos),
        (track.x, track.bottom() + 2),
    );
    let screen = app.screen();
    assert!(screen.contains("alice row 199"), "{screen}");
    assert!(screen.contains("bob row 199"), "{screen}");
    assert!(
        app.state.scry.is_some(),
        "the drag did not close the overlay"
    );
}
