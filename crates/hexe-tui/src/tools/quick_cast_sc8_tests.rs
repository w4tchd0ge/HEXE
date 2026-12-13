//! SC8.a scan hints in the insertion dropdown (`docs/design/scanner-sc8.md`
//! §3): a hinted check leads its `Checks for …` list and its row carries a
//! "suggested" cue — the word itself, so the cue survives 16 colours and
//! `none` (no colour) at 80×24; a check that is not hinted has no cue.
//! Hints only reorder: intrusive hiding and the Oracle hold are unchanged.
//!
//! Written before the cue (SC8 phase 2): the cue assertions run *before*
//! each snapshot, so no cue-less frame can be accepted by mistake; the
//! snapshots `quick_cast_sc8_suggested_80x24_{c16,none}` are pending
//! (`.snap.new`) until the implementer reviews them. QA-2830..QA-2832.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use hexe_core::cast::CastRegistry;
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{Check, CheckRegistry};

use super::{menu, At};
use crate::app::Overlay;
use crate::testkit::engine::RealEngine;
use crate::testkit::App;
use crate::theme::Depth;

const NEXT_URL: &str =
    "GET /login?next=https://shop.test/account HTTP/1.1\r\nHost: shop.test\r\n\r\n";

fn next_point(raw: &str) -> InsertionPoint {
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
    .into_iter()
    .find(|p| p.name == "next" && p.context.taxonomy() == "param.value")
    .expect("a `next` value point")
}

/// What `EngineHandle::scanner_checks` offers by default: no intrusive,
/// disabled or (without an Oracle) out-of-band check.
fn offered(point: &InsertionPoint) -> Vec<Check> {
    CheckRegistry::builtin()
        .unwrap()
        .checks_for_point(point)
        .into_iter()
        .filter(|c| !c.is_disabled() && !c.is_intrusive() && !c.uses_oast())
        .cloned()
        .collect()
}

/// The dropdown at `point` with its `Checks for …` list open, on screen.
fn dropdown(app: &mut App, point: &InsertionPoint, checks: &[Check]) {
    let target = Target::new(Scheme::Https, "shop.test", 443);
    let mut m = menu(
        At::Point {
            point,
            target: Some(&target),
        },
        checks,
        false,
        &CastRegistry::new(),
        "",
        None,
        false,
    );
    let label = format!("Checks for param.value · {}", checks.len());
    assert!(m.open_submenu(&label), "no `{label}` row");
    app.state.overlay = Some(Overlay::Menu(m));
}

/// The screen line showing the row that starts with `prefix` (a check name
/// is cut at a narrow width, so the first words find it).
fn row<'a>(screen: &'a str, prefix: &str) -> &'a str {
    screen
        .lines()
        .find(|l| l.contains(prefix))
        .unwrap_or_else(|| panic!("no row `{prefix}…` on screen:\n{screen}"))
}

/// QA-2830: the hinted row says `suggested` at every colour depth; the
/// rows that are not hinted do not.
#[test]
fn qa2830_hinted_rows_carry_the_suggested_cue_at_every_depth() {
    let p = next_point(NEXT_URL);
    let checks = offered(&p);
    let redirect = checks
        .iter()
        .find(|c| c.id() == "open-redirect")
        .expect("open-redirect offered at next=<url>");
    let traversal = checks
        .iter()
        .find(|c| c.id() == "path-traversal")
        .expect("path-traversal offered at next=<url>");
    // (The order itself is the core's, QA-2820/QA-2832: this test pins
    // only the cue, so it fails on the cue alone.)
    let lead = |c: &Check| c.name().chars().take(12).collect::<String>();
    let mut app = App::sized(80, 24);
    dropdown(&mut app, &p, &checks);
    for depth in [Depth::TrueColor, Depth::C16, Depth::None] {
        let screen = app.styled_at(depth);
        let hinted = row(&screen, &lead(redirect));
        assert!(
            hinted.contains("suggested"),
            "{depth:?}: {hinted}\n{screen}"
        );
        let plain = row(&screen, &lead(traversal));
        assert!(!plain.contains("suggested"), "{depth:?}: {plain}");
        // Exactly one suggested row: only open-redirect is hinted and
        // offered here (external-interaction waits for an Oracle).
        let n = screen.lines().filter(|l| l.contains("suggested")).count();
        assert_eq!(n, 1, "{depth:?}:\n{screen}");
    }
    insta::assert_snapshot!(
        "quick_cast_sc8_suggested_80x24_c16",
        app.styled_at(Depth::C16)
    );
    insta::assert_snapshot!(
        "quick_cast_sc8_suggested_80x24_none",
        app.styled_at(Depth::None)
    );
}

/// QA-2831: a point no hint matches shows no cue anywhere.
#[test]
fn qa2831_no_cue_where_nothing_is_hinted() {
    let p = next_point("GET /list?next=5 HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let checks = offered(&p);
    assert!(checks.iter().all(|c| !c.hinted(&p)));
    let mut app = App::sized(80, 24);
    dropdown(&mut app, &p, &checks);
    for depth in [Depth::TrueColor, Depth::C16, Depth::None] {
        let screen = app.styled_at(depth);
        assert!(!screen.contains("suggested"), "{depth:?}:\n{screen}");
    }
}

/// QA-2832: through the real engine, hints reorder what is offered and hide
/// nothing — intrusive checks stay hidden while `[scanner]
/// intrusive_checks` is off (and their count is unchanged), and with it on
/// they are offered behind the hinted checks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa2832_intrusive_hiding_is_unchanged_by_hints() {
    let p = next_point(NEXT_URL);
    let reg = CheckRegistry::builtin().unwrap();
    let joined: Vec<&Check> = reg
        .checks_for_point(&p)
        .into_iter()
        .filter(|c| !c.is_disabled())
        .collect();
    let intrusive = joined.iter().filter(|c| c.is_intrusive()).count();
    assert!(intrusive > 0, "the fixture offers no intrusive check");

    let off = RealEngine::start().await;
    let got = off.engine.handle().scanner_checks(&p);
    assert!(got.iter().all(|c| !c.is_intrusive()));
    assert_eq!(off.engine.handle().scanner_intrusive_hidden(&p), intrusive);
    assert_eq!(got.first().map(Check::id), Some("open-redirect"));
    let want: Vec<&str> = joined
        .iter()
        .filter(|c| !c.is_intrusive() && !c.uses_oast())
        .map(|c| c.id())
        .collect();
    assert_eq!(got.iter().map(Check::id).collect::<Vec<_>>(), want);

    let on = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.intrusive_checks = true;
    })
    .await;
    let got = on.engine.handle().scanner_checks(&p);
    // QA-2832 (test fix): an intrusive check that is also out-of-band
    // (`mail-interaction`, `rendered-fetch`) stays held without an Oracle
    // backend — the SC3 hold, older than hints — so only the others show.
    let runnable = joined
        .iter()
        .filter(|c| c.is_intrusive() && !c.uses_oast())
        .count();
    assert!(runnable > 0, "no runnable intrusive check in the fixture");
    assert_eq!(
        got.iter().filter(|c| c.is_intrusive()).count(),
        runnable,
        "intrusive checks offered once enabled"
    );
    assert_eq!(
        on.engine.handle().scanner_checks_need_oracle(&p).len(),
        joined.iter().filter(|c| c.uses_oast()).count(),
        "the Oracle hold is unchanged by hints"
    );
    assert_eq!(on.engine.handle().scanner_intrusive_hidden(&p), 0);
    assert_eq!(got.first().map(Check::id), Some("open-redirect"));
}

/// The style run (`a-b token[ flags]`) of a trace run line that covers
/// column `col`.
fn run_at(runs: &str, col: usize) -> Option<String> {
    runs.trim_start()
        .trim_start_matches('·')
        .split(" | ")
        .map(str::trim)
        .find(|r| {
            let Some((a, b)) = r.split(' ').next().and_then(|s| s.split_once('-')) else {
                return false;
            };
            matches!((a.parse::<usize>(), b.parse::<usize>()), (Ok(a), Ok(b)) if a <= col && col < b)
        })
        .map(str::to_owned)
}

/// QA-2835 (UX should-fix): with the cursor on another row, the hinted row
/// keeps its cue in `accent` (16 colours) and as the bare word in `none`,
/// and the highlight is elsewhere. Snapshots pending.
#[test]
fn qa2835_the_cue_on_a_row_that_is_not_selected() {
    let p = next_point(NEXT_URL);
    let checks = offered(&p);
    let redirect = checks.iter().find(|c| c.id() == "open-redirect").unwrap();
    let lead: String = redirect.name().chars().take(12).collect();
    let mut app = App::sized(80, 24);
    dropdown(&mut app, &p, &checks);
    if let Some(Overlay::Menu(m)) = &mut app.state.overlay {
        let _ = m.handle(&crate::action::Action::ScrollDown);
    }
    for depth in [Depth::C16, Depth::None] {
        let screen = app.styled_at(depth);
        let lines: Vec<&str> = screen.lines().collect();
        let i = lines
            .iter()
            .position(|l| l.contains(&lead))
            .unwrap_or_else(|| panic!("no hinted row:\n{screen}"));
        assert!(lines[i].contains("suggested"), "{depth:?}: {}", lines[i]);
        assert!(!lines[i].contains("▸ Open"), "still selected:\n{screen}");
        // The style runs of that row: the cue cells are `accent` in 16
        // colours, plain (no reverse) in `none`.
        let runs = lines.get(i + 1).copied().unwrap_or_default();
        let byte = lines[i].find("suggested").unwrap();
        let cue_run = run_at(runs, lines[i][..byte].chars().count())
            .unwrap_or_else(|| panic!("no run over the cue: {runs}"));
        match depth {
            Depth::C16 => assert!(cue_run.contains("accent"), "{cue_run}"),
            _ => assert!(
                !cue_run.ends_with(" r") && !cue_run.contains(" br"),
                "{cue_run}"
            ),
        }
    }
    insta::assert_snapshot!(
        "quick_cast_sc8_suggested_unselected_80x24_c16",
        app.styled_at(Depth::C16)
    );
    insta::assert_snapshot!(
        "quick_cast_sc8_suggested_unselected_80x24_none",
        app.styled_at(Depth::None)
    );
}

/// QA-2836 (UX should-fix): give-way on a narrow row — the right column
/// (tag or note) stays whole, then the cue is dropped *whole* (never cut to
/// `sugg…`) once the label would get under 12 cells, then the label is cut.
#[test]
fn qa2836_the_cue_is_dropped_whole_on_a_narrow_row() {
    use crate::menu::{Entry, Item, Menu};
    let label = "A check name long enough to be cut in every menu width here";
    let mut kept = false;
    let mut dropped = false;
    for n in 0..=40usize {
        let note: String = "n".repeat(n.max(1));
        let item = Item::new(crate::action::Action::Insertion(
            crate::action::InsertionCmd::Open,
        ))
        .label(label)
        .cue(super::SUGGESTED);
        let item = if n == 0 {
            item.tag("med")
        } else {
            item.note(note.clone())
        };
        let mut m = Menu::new(vec![Entry::Item(item)]);
        m.select_first();
        let mut app = App::sized(80, 24);
        app.state.overlay = Some(Overlay::Menu(m));
        let screen = app.styled_at(Depth::None);
        let row = row(&screen, "A check");
        // The right column never gives way.
        let right = if n == 0 { "med".to_owned() } else { note };
        assert!(row.contains(&right), "n={n}: right column cut: {row}");
        if row.contains("suggested") {
            kept = true;
            // The label keeps at least 12 cells (11 + `…`) beside the cue.
            assert!(row.contains("A check nam"), "n={n}: {row}");
        } else {
            assert!(!row.contains("sugg"), "n={n}: cue cut, not dropped: {row}");
            dropped = true;
        }
    }
    assert!(
        kept && dropped,
        "the sweep never crossed the give-way point"
    );
}
