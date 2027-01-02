//! U3: the lens Traffic list through the whole app — the brief's 20-row
//! data (mocks 1–4: one host, `127.0.0.1:9000`), path widths at 80×24 and
//! 160×45, folding (filter, scrolling, pending facets), the crumb, the
//! mouse, plain glyphs, 16 colours and `none`, 100k rows, hostile paths
//! and the `[ui] glyphs` key.

use std::sync::Arc;

use hexe_core::history::facets::FacetBuilder;
use hexe_core::history::MimeKind;

use super::*;
use crate::config::watch::ConfigEvent;
use crate::hit::HitTarget;
use crate::shell::glyphs::Glyphs;
use crate::shell::quick_menu::{ShellCmd, ShellMode};
use crate::theme::Depth;
use crate::tools::proxy::lens_list::{
    self, boundary_of, layout, Col, LensColumns, MARKER, PROXY_SET, WIDTH_MAX,
};

/// The brief's twenty requests (mocks 1–4), all to `127.0.0.1:9000`.
pub(crate) fn mock_rows() -> Vec<HistorySummary> {
    let data: [(&str, &str, u16, u64, MimeKind); 20] = [
        ("GET", "/", 200, 481, MimeKind::Html),
        ("GET", "/static/app.js", 200, 3784, MimeKind::Script),
        ("GET", "/static/site.css", 200, 3770, MimeKind::Css),
        ("POST", "/login", 302, 217, MimeKind::Empty),
        ("GET", "/account", 200, 441, MimeKind::Html),
        (
            "GET",
            "/search?q=hexe&sort=name&page=1",
            200,
            2844,
            MimeKind::Html,
        ),
        ("GET", "/api/v1/users/42", 200, 266, MimeKind::Json),
        ("GET", "/api/v1/users/1", 403, 219, MimeKind::Json),
        ("GET", "/api/v1/users/9001", 404, 196, MimeKind::Json),
        ("GET", "/api/v1/orders", 200, 2299, MimeKind::Json),
        ("POST", "/api/v1/cart", 201, 193, MimeKind::Json),
        (
            "GET",
            "/api/v1/export?fmt=csv&from=2026-01-01",
            500,
            264,
            MimeKind::Text,
        ),
        ("GET", "/admin", 401, 216, MimeKind::Html),
        (
            "GET",
            "/search?q=%3Cscript%3E&sort=price",
            200,
            2852,
            MimeKind::Html,
        ),
        ("PUT", "/api/v1/users/42", 200, 266, MimeKind::Json),
        ("DELETE", "/api/v1/users/42", 200, 266, MimeKind::Json),
        ("GET", "/favicon.ico", 404, 182, MimeKind::Html),
        ("GET", "/api/v1/orders", 200, 2299, MimeKind::Json),
        ("GET", "/account", 200, 441, MimeKind::Html),
        (
            "GET",
            "/search?q=shoes&sort=name&page=2",
            200,
            2844,
            MimeKind::Html,
        ),
    ];
    data.iter()
        .enumerate()
        .map(|(i, (method, url, status, len, mime))| {
            let id = i as i64 + 1;
            let mut r = row(id);
            r.scheme = Scheme::Http;
            r.host = "127.0.0.1".into();
            r.port = 9000;
            r.method = (*method).into();
            r.url = (*url).into();
            r.status = Some(*status);
            r.response_len = Some(*len);
            r.mime = Some(*mime);
            r.title = None;
            r.timings.total = Some(Duration::from_millis(match id {
                1 => 2,
                2 => 1,
                _ => 0,
            }));
            r
        })
        .collect()
}

pub(super) fn facets_of(rows: &[HistorySummary]) -> hexe_core::history::HistoryFacets {
    let mut b = FacetBuilder::new();
    for r in rows {
        b.push_summary(r);
    }
    let mut f = b.finish(true, rows.last().map(|r| r.id));
    let mut tags = std::collections::BTreeMap::<String, u64>::new();
    for t in rows.iter().flat_map(|r| &r.tags) {
        *tags.entry(t.clone()).or_default() += 1;
    }
    f.counts.set_tags(tags);
    f
}

/// A Proxy over `all` with row index `sel` selected and the facets read.
pub(super) fn proxy_over(all: &[HistorySummary], sel: u64, facets: bool) -> (Fake, Proxy) {
    let fake = Fake::default();
    let mut p = loaded(all, &fake);
    p.table.select(sel, Some(&fake));
    serve(&mut p, &fake, all);
    if facets {
        p.table.set_facets_for_test(facets_of(all));
    }
    (fake, p)
}

/// The lens app over the mock rows, #11 selected, facets read, the peek
/// open (U4: with it closed the list holds all 20 rows at 80×24, so the
/// clipped-list cases below need it; `peek_tests.rs` covers it closed).
fn mock_app(w: u16, h: u16) -> App {
    let all = mock_rows();
    let (_, p) = proxy_over(&all, 10, true);
    let mut app = App::with_state(state_with(p), w, h);
    app.lens();
    // U5: from 100 cells the exchange column previews (no peek; `v` would
    // focus the column).
    if w < crate::shell::levels::TWO_COLUMNS {
        app.keys("v").settle();
    }
    // These cases are about the list and its line; the page beside them
    // (§19) is `page_tests.rs`'s.
    app.act(Action::History(HistoryAction::Places)).settle();
    app
}

/// Path cells, from the header: `Path` starts its column and `Status` is
/// right-aligned to the 3-cell Status column, one gap after Path.
fn path_cells(app: &App) -> usize {
    let screen = app.screen();
    // (Under the stats bar's row in the lens shell.)
    let header = screen
        .lines()
        .find(|l| l.contains("Path ") && l.contains("Status"))
        .unwrap_or_default()
        .to_owned();
    let chars: Vec<char> = header.chars().collect();
    let find = |w: &str| {
        let w: Vec<char> = w.chars().collect();
        (0..chars.len()).find(|i| chars[*i..].starts_with(&w))
    };
    match (find("Path"), find("Status")) {
        (Some(p), Some(s)) => s + 6 - 3 - 1 - p,
        _ => panic!("no header:\n{screen}"),
    }
}

// ---- acceptance ---------------------------------------------------------------

/// Brief acceptance (U1–U5) for the list as it stands: at 80×24 the list
/// above request │ response is clipped (11 of 20 rows), draws the minimap
/// and gives Path 38 cells; a list that holds every row (taller terminal,
/// same width) gives 40. The host is a crumb, not a column.
#[test]
fn path_gets_38_cells_clipped_and_40_whole_at_80_columns() {
    let mut app = mock_app(80, 24);
    // Layout A: the size bar is off until it is asked for, and Path has
    // its five cells and the gap; UTC stays away at 80.
    let screen = app.screen();
    assert!(!screen.contains("UTC"), "{screen}");
    assert!(path_cells(&app) > 38, "{screen}");
    app.act(Action::History(HistoryAction::SizeBar)).settle();
    let screen = app.screen();
    assert_eq!(path_cells(&app), 38, "{screen}");
    assert!(screen.contains('▀'), "minimap on a clipped list:\n{screen}");
    assert!(
        !screen.lines().skip(2).any(|l| l.contains("127.0.0.1")),
        "{screen}"
    );
    // UX-02-04: at 80 the folded host crumb gives way before the status
    // chips (it stays in the row and view menus).
    assert_eq!(
        screen
            .lines()
            .nth(app.below_bar(1))
            .map(|l| l.matches("127.0.0.1:9000").count()),
        Some(0)
    );
    insta::assert_snapshot!("lens_traffic_80x24", screen);
    app.resize(80, 60).settle();
    let screen = app.screen();
    assert_eq!(path_cells(&app), 40, "{screen}");
    // (The top bar's panel ends in a row of them.)
    let view = screen.lines().skip(app.below_bar(1));
    assert!(
        !view.clone().any(|l| l.contains('▀')),
        "unclipped: no minimap\n{screen}"
    );
}

/// QA-1922: at 80×24 with the peek closed the chrome is 4 rows (stats
/// bar, context line, header rule, status line), so the list holds
/// 24 − 4 = 20 rows — the mock's 20 all fit (`shell.md` §8: "at least
/// 20"). A 22-row history shows rows 1–20 and clips the rest.
#[test]
fn the_closed_list_holds_20_rows_at_80x24() {
    let mut all = mock_rows();
    for n in 1..=2 {
        let mut r = all[0].clone();
        r.id = hexe_core::history::HistoryId(20 + n);
        r.url = format!("/extra/{n}");
        all.push(r);
    }
    let (_, p) = proxy_over(&all, 0, true);
    let mut app = App::with_state(state_with(p), 80, 24);
    app.lens();
    let screen = app.screen();
    assert_eq!(screen.lines().count(), 24);
    assert!(screen.contains("/api/v1/"), "{screen}");
    let shown = (1..=20)
        .filter(|n| {
            screen.contains(&format!("\n{:>5} ", n)) || screen.contains(&format!("▸{:>4} ", n))
        })
        .count();
    assert_eq!(shown, 20, "rows 1–20:\n{screen}");
    assert!(
        !screen.contains("/extra/1"),
        "the 21st is clipped:\n{screen}"
    );
    assert!(screen.contains('▀'), "clipped: the minimap\n{screen}");
}

/// At 160×45 Path has at least 32 cells, no drawn column repeats one value
/// across the rows and the host shows once, as a crumb.
#[test]
fn at_160_columns_no_drawn_column_is_constant() {
    let app = mock_app(160, 45);
    let screen = app.screen();
    assert!(
        path_cells(&app) >= usize::from(lens_list::PATH_MIN),
        "{screen}"
    );
    // The host is never a column (UX-02-04: its crumb may give way).
    assert!(screen.matches("127.0.0.1:9000").count() <= 1, "{screen}");
    let all = mock_rows();
    let (_, p) = proxy_over(&all, 10, true);
    let plan = lens_list::plan(
        &lens_list::PROXY_SET,
        &p.lens,
        &p.hidden,
        &p.table,
        // U5: at 160 the list is the three-column form's 62 cells.
        crate::shell::levels::LIST_THREE,
        20,
        true,
        &app.state.theme,
    );
    for (c, _) in &plan.cols {
        if let Col::Hist(h) = c {
            let mut values: Vec<String> = all.iter().map(|r| columns::cell(*h, r)).collect();
            values.sort();
            values.dedup();
            assert!(values.len() > 1, "{h:?} repeats one value: {values:?}");
        }
    }
    assert!(!plan.cols.contains(&(Col::Hist(HistoryColumn::Host), 16)));
    insta::assert_snapshot!("lens_traffic_160x45", screen);
}

#[test]
fn lens_traffic_snapshots() {
    let mut app = mock_app(120, 40);
    insta::assert_snapshot!("lens_traffic_120x40", app.screen());
    app.resize(200, 60).settle();
    insta::assert_snapshot!("lens_traffic_200x60", app.screen());
    app.resize(80, 24).settle();
    app.keys("v").settle();
    let none = app.styled_at(Depth::None);
    assert!(!none.contains('▀'), "no minimap without colour:\n{none}");
    insta::assert_snapshot!("lens_traffic_80x24_none", none);
    let c16 = app.styled_at(Depth::C16);
    assert!(c16.contains('▀'), "{c16}");
    insta::assert_snapshot!("lens_traffic_80x24_c16", c16);
    insta::assert_snapshot!("lens_traffic_80x24_styled", app.styled());
}

/// Plain glyphs: bars are `#`, no minimap (Path gets its cells back).
#[test]
fn plain_glyphs_draw_hashes_and_no_minimap() {
    let mut app = mock_app(80, 24);
    app.act(Action::History(HistoryAction::SizeBar)).settle();
    app.plain_glyphs();
    let screen = app.screen();
    assert!(!screen.contains('▀') && !screen.contains('█'), "{screen}");
    assert!(screen.contains("2852 ###  html"), "{screen}");
    assert!(screen.contains(" 193 #    json"), "{screen}");
    assert_eq!(path_cells(&app), 40, "{screen}");
    insta::assert_snapshot!("lens_traffic_80x24_plain", screen);
}

// ---- folding -----------------------------------------------------------------

fn tick(p: &mut Proxy, fake: &Fake) {
    p.table
        .on_tick(Instant::now() + Duration::from_secs(5), Some(fake));
}

/// Facets are asked off the UI thread only once the lens list wants them,
/// folded columns follow the filter, scrolling changes nothing, and while
/// a new answer is pending the old picture stays.
#[test]
fn folds_follow_the_filter_and_stay_while_scrolling() {
    let all = mock_rows();
    let (fake, mut p) = proxy_over(&all, 0, false);
    assert!(p.folds().is_empty(), "pending: nothing folds");
    tick(&mut p, &fake);
    assert!(
        !fake.take().iter().any(|c| matches!(c, Call::Facets(..))),
        "classic never asks"
    );
    p.table.set_facets_wanted(true);
    tick(&mut p, &fake);
    let calls = serve(&mut p, &fake, &all);
    assert!(calls.iter().any(|c| matches!(c, Call::Facets(..))));
    let cols = |p: &Proxy| p.folds().iter().map(|f| f.col).collect::<Vec<_>>();
    assert_eq!(cols(&p), [HistoryColumn::Host]);
    // Scrolling asks nothing and keeps the folds.
    for _ in 0..15 {
        act(&mut p, &fake, Action::ScrollDown);
    }
    let calls = serve(&mut p, &fake, &all);
    assert!(
        !calls.iter().any(|c| matches!(c, Call::Facets(..))),
        "{calls:?}"
    );
    assert_eq!(cols(&p), [HistoryColumn::Host]);
    // A filter: users/42 is GET, PUT, DELETE, all 200 and 266 bytes.
    p.table.set_text("users/42", Instant::now());
    tick(&mut p, &fake);
    // Pending: the old picture (Host only) stays until the answer.
    assert_eq!(cols(&p), [HistoryColumn::Host]);
    serve(&mut p, &fake, &all);
    assert_eq!(
        cols(&p),
        [
            HistoryColumn::Host,
            HistoryColumn::Status,
            HistoryColumn::Length,
            HistoryColumn::Mime,
        ]
    );
    let crumbs = lens_list::crumbs(&p.folds());
    let texts: Vec<&str> = crumbs.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["127.0.0.1:9000", "200", "266 B", "json"]);
    // An answer for an older filter is dropped and asked again.
    p.table.set_text("", Instant::now());
    tick(&mut p, &fake);
    p.table.set_text("users/1", Instant::now());
    tick(&mut p, &fake);
    serve(&mut p, &fake, &all);
    assert!(
        cols(&p).contains(&HistoryColumn::Status),
        "users/1: 403 only"
    );
}

/// Live rows read the facets again, debounced.
#[test]
fn new_rows_refresh_the_facets_once() {
    let all = mock_rows();
    let (fake, mut p) = proxy_over(&all, 0, false);
    p.table.set_facets_wanted(true);
    tick(&mut p, &fake);
    serve(&mut p, &fake, &all);
    let now = Instant::now();
    let mut more = all.clone();
    for i in 21..=25 {
        let mut r = mock_rows()[0].clone();
        r.id = HistoryId(i);
        r.host = "other.test".into();
        more.push(r.clone());
        p.table.on_added(&r, more.len() as u64, now, Some(&fake));
    }
    let facet_calls = |c: &[Call]| c.iter().filter(|c| matches!(c, Call::Facets(..))).count();
    assert_eq!(facet_calls(&fake.take()), 0, "debounced");
    p.table.on_tick(now + table::FACET_REFRESH, Some(&fake));
    let calls = serve(&mut p, &fake, &more);
    assert_eq!(facet_calls(&calls), 1, "{calls:?}");
    assert!(p.folds().is_empty(), "two hosts now: {:?}", p.folds());
}

/// QA-1664 (U3 review): a slow pass stretches the live refresh to four
/// times its cost (capped), so under steady traffic a big history is not
/// re-read back to back.
#[test]
fn a_slow_facet_pass_stretches_the_live_refresh() {
    let all = mock_rows();
    let (fake, mut p) = proxy_over(&all, 0, false);
    p.table.set_facets_wanted(true);
    tick(&mut p, &fake);
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.facet_interval(), table::FACET_REFRESH, "fast pass");
    p.table.set_facet_cost_for_test(Duration::from_millis(800));
    assert_eq!(p.table.facet_interval(), Duration::from_millis(3200));
    p.table.set_facet_cost_for_test(Duration::from_secs(60));
    assert_eq!(p.table.facet_interval(), table::FACET_REFRESH_MAX);
    p.table.set_facet_cost_for_test(Duration::from_millis(800));
    let now = Instant::now();
    let mut r = all[0].clone();
    r.id = HistoryId(21);
    p.table.on_added(&r, 21, now, Some(&fake));
    fake.take();
    let facet_calls = |c: &[Call]| c.iter().filter(|c| matches!(c, Call::Facets(..))).count();
    p.table.on_tick(now + table::FACET_REFRESH, Some(&fake));
    assert_eq!(facet_calls(&fake.take()), 0, "not yet");
    p.table
        .on_tick(now + Duration::from_millis(3200), Some(&fake));
    assert_eq!(facet_calls(&fake.take()), 1);
}

/// QA-1662 (U3 review): unfiltered, a live row from a second host unfolds
/// Host in the same frame (before, the new row sat in the list without its
/// host for the debounce plus a whole facet pass). A filtered list cannot
/// tell whether the row matches, so it waits for the pass.
#[test]
fn a_second_host_unfolds_at_once_without_a_filter() {
    let all = mock_rows();
    let (fake, mut p) = proxy_over(&all, 0, true);
    let has_host = |p: &Proxy| p.folds().iter().any(|f| f.col == HistoryColumn::Host);
    assert!(has_host(&p));
    let mut r = all[0].clone();
    r.id = HistoryId(21);
    r.host = "other.test".into();
    r.response_len = Some(9_000);
    p.table.on_added(&r, 21, Instant::now(), Some(&fake));
    assert!(!has_host(&p), "{:?}", p.folds());
    assert_eq!(p.table.facets().map(|f| f.max_response_len), Some(9_000));
    // A filtered list keeps its picture until the pass answers.
    let (fake, mut p) = proxy_over(&all, 0, true);
    p.table.filter.set_text("static:yes");
    p.table.on_added(&r, 21, Instant::now(), Some(&fake));
    assert!(has_host(&p));
}

// ---- mouse --------------------------------------------------------------------

/// A row click selects that row; a header click sorts by the column under
/// the label (Status reaches left over Path's last cells); a crumb click
/// opens the crumb menu, whose Show row draws the column again.
#[test]
fn mouse_on_rows_headers_and_crumbs() {
    // At 80 the crumb gives way to the chips' counts (§19).
    let mut app = mock_app(99, 24);
    let (x, y) = app.find_text("/api/v1/export");
    app.click(x, y).settle();
    let row = app
        .screen()
        .lines()
        .nth(usize::from(y))
        .unwrap_or_default()
        .to_owned();
    assert!(row.starts_with("▸  12"), "{row}");
    let (x, y) = app.find_text("Status");
    app.click(x, y).settle();
    assert!(app.screen().contains("Status▲"), "{}", app.screen());
    let (x, y) = app.find_text("127.0.0.1:9000");
    assert_eq!(
        y,
        app.below_bar(1),
        "the crumb is on the context line, under the bar"
    );
    app.click(x + 1, y).settle();
    let screen = app.screen();
    assert!(screen.contains("Show column Host"), "{screen}");
    assert!(screen.contains("Copy 127.0.0.1:9000"), "{screen}");
    let (x, y) = app.find_text("Show column Host");
    app.click(x, y).settle();
    let screen = app.screen();
    assert!(
        screen
            .lines()
            .nth(app.below_bar(2))
            .is_some_and(|l| l.contains("Host")),
        "{screen}"
    );
    assert!(
        !screen
            .lines()
            .nth(app.below_bar(1))
            .is_some_and(|l| l.contains("127.0.0.1:9000")),
        "{screen}"
    );
    // The palette row folds it again.
    app.act(Action::History(HistoryAction::Unfold(HistoryColumn::Host)))
        .settle();
    assert!(app
        .screen()
        .lines()
        .nth(app.below_bar(1))
        .is_some_and(|l| l.contains("127.0.0.1:9000")));
    // Copy value from the keyboard path.
    app.act(Action::History(HistoryAction::CopyFolded(
        HistoryColumn::Host,
    )))
    .settle();
    assert!(app.toast().contains("Copied"), "{}", app.toast());
}

/// Under the lens the column toggle turns the extras on (off by default)
/// and the header menu lists the lens columns.
#[test]
fn the_column_toggle_shows_extras() {
    let mut app = mock_app(99, 45);
    assert!(!app
        .screen()
        .lines()
        .nth(app.below_bar(2))
        .is_some_and(|l| l.contains("TLS")));
    app.act(Action::History(HistoryAction::ToggleColumn(
        HistoryColumn::Tls,
    )))
    .settle();
    assert!(
        app.screen()
            .lines()
            .nth(app.below_bar(2))
            .is_some_and(|l| l.contains("TLS")),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("Method");
    app.right_click(x, y).settle();
    let screen = app.screen();
    assert!(
        screen.contains("Size") || screen.contains("Type"),
        "{screen}"
    );
}

/// P-DE-15: the list says when each request was sent, so a burst reads as
/// one; the column goes first when room is short.
#[test]
fn the_list_shows_the_time_of_each_request() {
    let head = |w: u16| {
        let app = mock_app(w, 45);
        app.screen()
            .lines()
            .nth(app.below_bar(2))
            .unwrap_or_default()
            .to_owned()
    };
    assert!(head(99).contains("UTC"), "{}", head(99));
    assert!(!head(60).contains("UTC"), "{}", head(60));
}

/// P-DE-14: a set width is kept as text, read back, and gives way only
/// when Path would have no room; broken parts are left out.
#[test]
fn column_widths_are_set_kept_and_give_way() {
    let host = Col::Hist(HistoryColumn::Host);
    let path = Col::Hist(HistoryColumn::Url);
    let core = PROXY_SET.core;
    let mut lc = LensColumns::default();
    assert_eq!(lc.to_text(), None);
    lc.resize(HistoryColumn::Host, 24);
    assert_eq!(lc.to_text().as_deref(), Some("host 40"));
    let of = |lc: &LensColumns, w: u16, c: Col| {
        layout(lc, w, 3, core, &[])
            .into_iter()
            .find(|(x, _)| *x == c)
            .map(|(_, w)| w)
            .unwrap_or_default()
    };
    assert_eq!(of(&lc, 120, host), 40);
    // Narrow: the set width gives way, the row still fits.
    for w in [20u16, 40, 50, 60, 80] {
        let cols = layout(&lc, w, 3, core, &[]);
        let gaps = u16::try_from(cols.len()).unwrap() - 1;
        let sum: u16 = cols.iter().map(|(_, w)| *w).sum();
        if w >= 40 {
            assert_eq!(MARKER + gaps + sum, w, "{cols:?}");
            assert!(of(&lc, w, path) >= 8, "{cols:?}");
        }
    }
    let mut back = LensColumns::default();
    back.apply_text("host 40, path 9, nope 3, title x, status 9999, , host");
    assert_eq!(back.widths.get(&HistoryColumn::Host), Some(&40));
    assert_eq!(back.widths.get(&HistoryColumn::Status), Some(&WIDTH_MAX));
    assert_eq!(back.widths.len(), 2);
    let mut other = LensColumns::default();
    other.restore(&back.snapshot());
    assert_eq!(other.widths, back.widths);
    // Back at the default: nothing to keep.
    lc.resize(HistoryColumn::Host, -24);
    assert_eq!(lc.to_text(), None);
    // `#` and Path have no width of their own.
    assert_eq!(boundary_of(HistoryColumn::Url), None);
    lc.resize(HistoryColumn::Id, 5);
    assert!(lc.widths.is_empty());
}

/// P-DE-14 in the app: dragging a heading's edge sizes the column and
/// queues it for the config; Resize panes does the same by keyboard.
#[test]
fn a_heading_edge_drags_and_the_width_is_saved() {
    let mut app = mock_app(99, 45);
    let method = boundary_of(HistoryColumn::Method).unwrap();
    let edge = |app: &App| {
        app.find(|t| matches!(t, HitTarget::PaneGutter { boundary, .. } if *boundary == method))
    };
    let from = edge(&app);
    assert_eq!(app.buffer()[from].symbol(), "│");
    app.press(from.0, from.1);
    app.drag(from, (from.0 + 5, from.1));
    app.release(from.0 + 5, from.1);
    app.settle();
    assert_eq!(edge(&app), (from.0 + 5, from.1));
    let saved = |app: &App| {
        let tool = app.state.active_tool().expect("Traffic");
        tool.resizable().saved_columns().flatten()
    };
    assert_eq!(saved(&app).as_deref(), Some("method 11"));
    let edits = app.state.tool_layout_edits(app.state.active);
    assert!(format!("{edits:?}").contains("columns"), "{edits:?}");
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    for _ in 0..20 {
        if matches!(app.state.mode, Some(ShellMode::Resize { boundary, .. }) if boundary == method)
        {
            break;
        }
        app.act(Action::Shell(ShellCmd::ResizeNext)).settle();
    }
    app.act(Action::Shell(ShellCmd::ResizeReset)).settle();
    assert_eq!(edge(&app), from);
    assert_eq!(saved(&app), None);
}

// ---- performance and hostile content ---------------------------------------

/// 100k rows: drawing the lens list costs the same as 20 (it reads the
/// window and the bounded facet marks, never the set).
#[test]
fn a_100k_row_list_draws_within_budget() {
    let all = rows(100_000);
    let (_, p) = proxy_over(&all, 50_000, true);
    assert_eq!(p.table.facets().map(|f| f.scanned), Some(100_000));
    let mut app = App::with_state(state_with(p), 160, 45);
    app.lens();
    let w = crate::testkit::cpu::Work::start();
    for _ in 0..20 {
        app.resize(160, 45).settle();
    }
    assert!(
        w.cpu() < Duration::from_secs(4),
        "20 frames took {:?} CPU ({:?} wall)",
        w.cpu(),
        w.wall()
    );
    assert!(app.screen().contains('▀'));
}

/// Hostile paths (very long, invalid UTF-8, wide, controls, bidi) never
/// panic or overflow; cut cells end in `…`.
#[test]
fn hostile_paths_do_not_break_the_list() {
    let mut all = mock_rows();
    all[0].url = format!("/{}", "x".repeat(50_000));
    all[1].url = String::from_utf8_lossy(b"/\xff\xfe\x1b[2Jboom").into_owned();
    all[2].url = "/日本語/日本語/日本語/日本語/日本語/日本語/日本語/日本語".into();
    all[3].url = "/\u{202e}gpj.exe\u{200b}".into();
    all[4].method = "VERYLONGMETHOD\x07".into();
    let (_, p) = proxy_over(&all, 0, true);
    let mut app = App::with_state(state_with(p), 80, 24);
    app.lens();
    let screen = app.screen();
    assert!(
        !screen.contains('\x1b') && !screen.contains('\u{202e}'),
        "{screen}"
    );
    assert!(screen.contains('…'), "{screen}");
    for w in [60u16, 79, 121, 200] {
        app.resize(w, 24).settle();
        for line in app.screen().lines() {
            assert_eq!(columns::cells(line), usize::from(w), "{line}");
        }
    }
}

// ---- U3 review fixes ----------------------------------------------------------

/// The context line at 80×24 over the mock rows (Traffic › proxy): mock 3
/// with `proxy` for `all`, the gaps two cells (the view name is two cells
/// longer) and `static scope` kept.
#[test]
fn the_80_column_line_keeps_static_scope() {
    let app = mock_app(80, 24);
    let screen = app.screen();
    let first = screen
        .lines()
        .nth(app.below_bar(1))
        .unwrap_or_default()
        .trim_end()
        .to_owned();
    // UX-02-04: the crumb gives way before any chip; the status chips are
    // kept beside `static scope` (§19: with their counts where they fit).
    assert!(first.starts_with(" Traffic ▾ proxy ▾"), "{screen}");
    assert!(!first.contains("127.0.0.1:9000"), "{screen}");
    let at = |w: &str| first.rfind(w).unwrap_or_else(|| panic!("{w}: {first}"));
    let places = ["2xx", "3xx", "4xx", "5xx", "static", "scope", "20"].map(at);
    assert!(places.is_sorted(), "{first}");
}

/// U5 review, mock 1: over the 62-cell list (160×45, the rail beside it)
/// the status chips give way before `static scope`, which are state they
/// do not carry, and ` flows` takes the room back.
#[test]
fn the_62_cell_list_keeps_static_scope_and_flows() {
    let app = mock_app(160, 45);
    let screen = app.screen();
    let first = screen.lines().nth(app.below_bar(1)).unwrap_or_default();
    let list: String = first.split('│').nth(1).unwrap_or_default().to_owned();
    assert_eq!(columns::cells(&list), 62, "{first}");
    assert!(list.contains("static") && list.contains("scope"), "{list}");
    assert!(list.trim_end().ends_with("20 flows"), "{list}");
    // UX-02-04: the status chips are controls; the crumb goes first.
    for chip in ["2xx", "3xx", "4xx", "5xx"] {
        assert!(list.contains(chip), "{chip} dropped: {list}");
    }
}

/// Mock 1: the line shows `static scope` after the status chips; an unset
/// `mime:all` and `params` are not chips (their palette rows reach them),
/// and each appears once set.
#[test]
fn only_set_filters_beyond_static_scope_are_chips() {
    // One column (U5): the line has the whole width for its chips.
    let mut app = mock_app(99, 45);
    let first = |app: &App| {
        app.screen()
            .lines()
            .nth(app.below_bar(1))
            .unwrap_or_default()
            .to_owned()
    };
    let line = first(&app);
    assert!(line.contains("5xx") && line.contains("static"), "{line}");
    assert!(
        !line.contains("mime:") && !line.contains("params"),
        "{line}"
    );
    app.act(Action::History(HistoryAction::Filter(
        FilterToggle::HasParams,
    )))
    .settle();
    // An active chip is named by a glyph in every colour mode (UX-02-04).
    assert!(first(&app).contains("● params"), "{}", first(&app));
    app.act(Action::History(HistoryAction::Filter(
        FilterToggle::MimeNext,
    )))
    .settle();
    let line = first(&app);
    assert!(line.contains("mime:html"), "{line}");
    assert!(!line.contains("mime:all"), "{line}");
}

/// A crumb's menu opens at that crumb, from a click and from the palette
/// (not under the view switcher).
#[test]
fn the_crumb_menu_opens_at_its_crumb() {
    // UX-02-04: at 80 the crumb gives way to the chips; one column at 99
    // has room for it.
    let mut app = mock_app(99, 24);
    let (cx, cy) = app.find_text("127.0.0.1:9000");
    assert_eq!(cy, 1);
    app.act(Action::History(HistoryAction::CrumbMenu)).settle();
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no crumb menu\n{}", app.screen());
    };
    assert_eq!(m.anchor, Some(ratatui::layout::Position::new(cx, 2)));
    let mut app = mock_app(99, 24);
    app.click(cx + 5, cy).settle();
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no crumb menu\n{}", app.screen());
    };
    assert_eq!(m.anchor, Some(ratatui::layout::Position::new(cx, 2)));
}

/// QA-1667: a minimap click scrolls the slice it shows into view; it never
/// selects a row (the selection stays on #11).
#[test]
fn a_minimap_click_scrolls_and_keeps_the_selection() {
    let mut app = mock_app(80, 24);
    let screen = app.screen();
    assert!(!screen.contains("    1 GET    /  "), "{screen}");
    let (x, y) = app.find_text("▀");
    assert_eq!(x, 79);
    app.click(x, y).settle();
    let screen = app.screen();
    assert!(
        screen
            .lines()
            .nth(app.below_bar(3))
            .is_some_and(|l| l.starts_with("    1 GET    /")),
        "scrolled to the top slice:\n{screen}"
    );
    assert!(
        screen.lines().last().is_some_and(|l| l.contains("11/20")),
        "the selection stays:\n{screen}"
    );
    assert!(!screen.contains("▸   1"), "{screen}");
    // The minimap is the list's scroll bar (playtest A3): one control, a
    // hover region of its own; its colours are its encoding, so the hover
    // keeps them (`Theme::hovered`).
    let r = app.hits().hover_at(x, y).map(|h| h.rect);
    assert!(
        r.is_some_and(|r| r.x == x && r.width == 1 && r.y <= y),
        "{r:?}"
    );
}

/// QA-1685: the wheel over the minimap column scrolls the list exactly as
/// it does over a row beside it; it moves neither focus nor the selection.
#[test]
fn the_wheel_over_the_minimap_scrolls_the_list() {
    let mut beside = mock_app(80, 24);
    let mut over = mock_app(80, 24);
    let before = over.screen();
    let (x, y) = over.find_text("▀");
    assert_eq!(x, 79);
    over.wheel(x, y, -1).settle();
    beside.wheel(x - 9, y, -1).settle();
    let screen = over.screen();
    assert_ne!(
        screen, before,
        "the wheel over the minimap scrolled nothing"
    );
    assert_eq!(
        screen.lines().nth(over.below_bar(3)),
        beside.screen().lines().nth(beside.below_bar(3)),
        "same scroll as over a row:\n{screen}"
    );
    assert!(
        screen.lines().last().is_some_and(|l| l.contains("11/20")),
        "the selection stays:\n{screen}"
    );
    // And back down.
    over.wheel(x, y, 1).settle();
    assert_eq!(
        over.screen().lines().nth(over.below_bar(3)),
        before.lines().nth(over.below_bar(3))
    );
}

/// QA-1666: a new filter supersedes the facet pass in flight at once (the
/// engine cancels the old one); a pass for the same filter is waited for.
#[test]
fn a_new_filter_asks_for_facets_without_waiting() {
    let all = mock_rows();
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    serve(&mut p, &fake, &all);
    p.table.set_facets_wanted(true);
    p.table.on_tick(Instant::now(), Some(&fake));
    let asks = |fake: &Fake| {
        fake.calls
            .borrow()
            .iter()
            .filter(|c| matches!(c, Call::Facets(..)))
            .count()
    };
    assert_eq!(asks(&fake), 1);
    // Live rows while the pass runs: wait for it.
    p.table.on_changed(30, Some(&fake));
    assert_eq!(asks(&fake), 1);
    // A filter change: ask now.
    p.table.toggle_filter(FilterToggle::HideStatic, Some(&fake));
    assert_eq!(asks(&fake), 2, "a superseded pass is not waited for");
}

// ---- [ui] glyphs ---------------------------------------------------------------

fn load(text: &str) -> crate::config::Config {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

/// `[ui] glyphs` hot-reloads: plain drops the minimap at once; a bad value
/// is a warning naming the choices and means auto.
#[test]
fn glyphs_hot_reload_and_a_bad_value_warns() {
    let mut app = mock_app(80, 24);
    assert!(app.screen().contains('▀'));
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\nshell = \"lens\"\nglyphs = \"plain\"\n",
        ))));
    app.settle();
    assert_eq!(app.state.theme.glyphs, Glyphs::Plain);
    assert!(!app.screen().contains('▀'), "{}", app.screen());
    let c = load("[ui]\nglyphs = \"ascii\"\n");
    let w: Vec<&str> = c.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(
        w.contains(&"[ui] glyphs `ascii` is not \"auto\", \"unicode\" or \"plain\"; using auto"),
        "{w:?}"
    );
    assert!(load("[ui]\nglyphs = \"unicode\"\n").warnings.is_empty());
}

/// Playtest B8 (QA-2325): every header label that is drawn sorts on a
/// click, the last column's (`Type`, next to the list│exchange gutter)
/// included, at the playtest's widths.
#[test]
fn every_sortable_header_sorts_on_a_click_including_type() {
    for w in [100u16, 160, 200] {
        let mut app = mock_app(w, 40);
        let header = app
            .screen()
            .lines()
            .nth(app.below_bar(2))
            .unwrap_or_default()
            .to_owned();
        for label in ["Status", "Size", "Type", "Path"] {
            let Some(col) = header.find(label) else {
                continue;
            };
            let x = u16::try_from(header[..col].chars().count()).unwrap_or(0);
            for dx in 0..u16::try_from(label.len()).unwrap_or(0) {
                let mut a = mock_app(w, 40);
                a.click(x + dx, a.below_bar(2)).settle();
                let line = a
                    .screen()
                    .lines()
                    .nth(a.below_bar(2))
                    .unwrap_or_default()
                    .to_owned();
                assert!(
                    line.contains(&format!("{label}▲")),
                    "{w} cols, {label} cell {dx}: {line}"
                );
            }
        }
        let _ = &mut app;
    }
}

/// TRAFFICVIEW-10: a column Path squeezed below its set width narrows at
/// the first cell, by drag and by key.
#[test]
fn a_squeezed_column_narrows_from_what_is_drawn() {
    let host = HistoryColumn::Host;
    let mut lc = LensColumns::default();
    lc.resize(host, 24);
    lc.note_drawn(host, 20);
    // A drag starts from its snapshot.
    let start = lc.snapshot();
    lc.restore(&start);
    lc.resize(host, -1);
    assert_eq!(lc.widths.get(&host), Some(&19));
    lc.note_drawn(host, 19);
    lc.resize(host, -1);
    assert_eq!(lc.widths.get(&host), Some(&18));
    // Set wide, squeezed to just the default width.
    lc.widths.insert(host, 24);
    lc.note_drawn(host, 16);
    let start = lc.snapshot();
    lc.restore(&start);
    lc.resize(host, -1);
    assert_eq!(lc.widths.get(&host), Some(&15));
}

/// TRAFFICR2-1: the same for a column that was never sized; restoring its
/// snapshot sets no width.
#[test]
fn a_squeezed_column_of_default_width_narrows_at_the_first_cell() {
    let host = HistoryColumn::Host;
    let mut lc = LensColumns::default();
    lc.note_drawn(host, 10);
    let start = lc.snapshot();
    lc.restore(&start);
    assert_eq!(lc.to_text(), None);
    lc.resize(host, -1);
    assert_eq!(lc.widths.get(&host), Some(&9));
}

/// TRAFFICVIEW-8: "turn" on a column's edge leaves the panes as they are.
#[test]
fn turning_a_column_edge_changes_no_pane() {
    let mut app = mock_app(80, 24);
    app.keys("v").settle();
    let split = |app: &App| {
        app.state
            .active_tool()
            .map(|t| t.resizable().split_persist())
    };
    let before = split(&app);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    assert!(
        matches!(app.state.mode, Some(ShellMode::Resize { boundary, .. })
            if boundary >= crate::tools::COLUMN_BOUNDARY),
        "{:?}",
        app.state.mode
    );
    app.act(Action::Shell(ShellCmd::ResizeTurn)).settle();
    assert_eq!(split(&app), before);
}
