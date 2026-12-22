//! The tab list, its search and the action row (`docs/ux/recast.md` §A,
//! §H; feedback F2, F6, F7, F9, F14): state, keys, mouse, the highlight,
//! tree and cell snapshots, and the cost of a frame with hundreds of tabs.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::recast::HistoryView;
use hexe_core::tree::{NodeState, Role};

use super::tests::*;
use super::*;
use crate::action::ListCmd;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::testkit::App;

fn cx() -> ToolCx {
    ToolCx::new(None)
}

fn key(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

fn list(cmd: ListCmd) -> Action {
    Action::RecastList(cmd)
}

/// Opens a tab for `method path` with `body` on `host`.
fn open(r: &mut Recast, method: &str, path: &str, body: &str, host: &str) {
    let raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let req = AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()),
        target: Target::new(Scheme::Https, host, 443),
    };
    assert!(r.receive(&req, &mut cx()));
}

/// Casts the shown tab and answers it with `status` and `body`.
fn cast(r: &mut Recast, status: &str, body: &str) {
    begin(r);
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    complete(r, &resp, 12);
}

/// Types `text` into the search box (the scan runs inline: no engine).
fn search(r: &mut Recast, text: &str) {
    r.handle(&list(ListCmd::Search), &mut cx());
    for c in text.chars() {
        r.handle(&key(Key::Char(c)), &mut cx());
    }
}

/// Five tabs on one host. Tab 2 was cast three times: only its first
/// attempt sent `hunter2`. Tab 4's response holds `hunter2` too.
fn five() -> Recast {
    let mut r = Recast::default();
    open(&mut r, "GET", "/api/cart", "", "shop.test");
    cast(&mut r, "200 OK", "{\"items\":[]}");
    open(
        &mut r,
        "POST",
        "/api/login",
        "{\"user\":\"alice\",\"pass\":\"hunter2\"}",
        "shop.test",
    );
    cast(&mut r, "401 Unauthorized", "{\"error\":\"bad password\"}");
    // The same tab again with another password, twice.
    retype_body(&mut r, "{\"user\":\"alice\",\"pass\":\"letmein\"}");
    cast(&mut r, "401 Unauthorized", "{\"error\":\"bad password\"}");
    cast(&mut r, "302 Found", "");
    open(&mut r, "GET", "/api/orders?id=7", "", "shop.test");
    open(&mut r, "GET", "/api/profile", "", "shop.test");
    cast(
        &mut r,
        "200 OK",
        "{\"user\":\"alice\",\"hint\":\"hunter2\"}",
    );
    open(&mut r, "DELETE", "/api/session", "", "shop.test");
    cast(&mut r, "500 Internal Server Error", "boom");
    r
}

/// Replaces the shown request with the same head and `body`.
fn retype_body(r: &mut Recast, body: &str) {
    let Some(id) = r.set.active_id() else {
        panic!("no tab");
    };
    let raw = format!(
        "POST /api/login HTTP/1.1\r\nHost: shop.test\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let Some(ui) = r.tabs.get_mut(&id) else {
        panic!("no tab ui");
    };
    ui.request
        .set_message(HttpMessage::request(raw.into_bytes()));
    r.handle(&Action::SelectAll, &mut cx());
    // An edit marks the tab as changed: retype the last byte.
    r.handle(&key(Key::End), &mut cx());
    r.handle(&key(Key::Backspace), &mut cx());
    r.handle(&key(Key::Char('}')), &mut cx());
}

fn listed_ids(r: &Recast) -> Vec<u64> {
    r.listed()
        .iter()
        .filter_map(|i| r.set.tabs().get(*i))
        .map(|t| t.id().0)
        .collect()
}

fn lens_app(r: Recast, w: u16, h: u16) -> App {
    let mut state = lens(r);
    state.apply(Action::Resize {
        width: w,
        height: h,
    });
    let mut app = App::with_state(state, w, h);
    app.settle();
    app
}

fn recast(app: &App) -> &Recast {
    match app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

// ---- search (F7) ----------------------------------------------------------

#[tokio::test]
async fn search_lists_the_tabs_that_hold_the_text_and_says_where() {
    let mut r = five();
    assert_eq!(listed_ids(&r), [1, 2, 3, 4, 5]);
    search(&mut r, "hunter2");
    assert_eq!(listed_ids(&r), [2, 4], "request of #2, response of #4");
    assert_eq!(tabs::count_text(&r), "2 of 5 · 2 hits");
    // Case-insensitive, and the path, the status and the host are searched.
    search(&mut r, "");
    r.handle(&list(ListCmd::SearchClear), &mut cx());
    search(&mut r, "ORDERS");
    assert_eq!(listed_ids(&r), [3]);
    r.handle(&list(ListCmd::SearchClear), &mut cx());
    search(&mut r, "500");
    assert_eq!(listed_ids(&r), [5]);
    r.handle(&list(ListCmd::SearchClear), &mut cx());
    assert_eq!(listed_ids(&r), [1, 2, 3, 4, 5], "cleared: every tab again");
    search(&mut r, "no such text anywhere");
    assert!(listed_ids(&r).is_empty());
    assert_eq!(tabs::count_text(&r), "no tab of 5 holds it");
}

#[tokio::test]
async fn opening_a_result_jumps_to_the_tab_and_the_attempt_and_marks_the_match() {
    let mut r = five();
    search(&mut r, "hunter2");
    // Row 0 is tab 2: only its first attempt sent the text.
    r.handle(&list(ListCmd::Pick(0)), &mut cx());
    let tab = active(&r);
    assert_eq!(tab.id().0, 2);
    assert_eq!(tab.view(), HistoryView::Entry(0), "the attempt of the hit");
    let ui = active_ui(&r);
    let (found, current) = ui.request.hits();
    assert_eq!(found.len(), 1);
    let span = found[0];
    assert_eq!(
        ui.request.message().as_bytes().get(span.start..span.end),
        Some(&b"hunter2"[..])
    );
    assert_eq!(current, Some(0), "the shown hit");
    assert_eq!(ui.request.cursor(), span.start, "scrolled to it");
    assert!(ui.response.hits().0.is_empty());
    // The keys went to the pane with the match.
    assert!(!r.list.has_keys());
    assert_eq!(r.panes.focus(), REQUEST);
    // Row 1 is tab 4: the hit is in its response.
    r.handle(&list(ListCmd::Pick(1)), &mut cx());
    assert_eq!(active(&r).id().0, 4);
    assert_eq!(r.panes.focus(), RESPONSE);
    assert_eq!(active_ui(&r).response.hits().0.len(), 1);
    // Another attempt of tab 2 shows no mark: it never sent the text.
    r.handle(&Action::RecastSelectTab(1), &mut cx());
    r.handle(&Action::RecastHistorySelect(Some(1)), &mut cx());
    assert!(active_ui(&r).request.hits().0.is_empty());
    // Clearing the search clears the marks; no byte ever changed.
    r.handle(&Action::RecastHistorySelect(Some(0)), &mut cx());
    assert_eq!(active_ui(&r).request.hits().0.len(), 1);
    let before = active_ui(&r).request.message().as_bytes().to_vec();
    r.handle(&list(ListCmd::SearchClear), &mut cx());
    assert!(active_ui(&r).request.hits().0.is_empty());
    assert_eq!(active_ui(&r).request.message().as_bytes(), &before[..]);
}

#[tokio::test]
async fn next_and_previous_hit_step_and_wrap_in_the_pane() {
    let mut r = Recast::default();
    open(&mut r, "POST", "/a", "x=aa&y=aa&z=aa", "shop.test");
    search(&mut r, "aa");
    r.handle(&key(Key::Enter), &mut cx());
    let cur = |r: &Recast| active_ui(r).request.hits().1;
    assert_eq!(active_ui(&r).request.hits().0.len(), 3);
    assert_eq!(cur(&r), Some(0));
    r.handle(&list(ListCmd::HitNext), &mut cx());
    assert_eq!(cur(&r), Some(1));
    r.handle(&list(ListCmd::HitNext), &mut cx());
    r.handle(&list(ListCmd::HitNext), &mut cx());
    assert_eq!(cur(&r), Some(0), "wraps");
    r.handle(&list(ListCmd::HitPrev), &mut cx());
    assert_eq!(cur(&r), Some(2));
    assert_eq!(r.hit_position().as_deref(), Some("hit 3/3"));
    // With no search there is nothing to step: said, not silent.
    r.handle(&list(ListCmd::SearchClear), &mut cx());
    let mut c = cx();
    r.handle(&list(ListCmd::HitNext), &mut c);
    assert!(toasts(&c.take_requests())
        .iter()
        .any(|t| t.contains("No search hit")));
}

#[tokio::test]
async fn a_cast_that_lands_is_searched_too() {
    let mut r = Recast::default();
    open(&mut r, "GET", "/a", "", "shop.test");
    open(&mut r, "GET", "/b", "", "shop.test");
    search(&mut r, "needle");
    assert!(listed_ids(&r).is_empty());
    r.handle(&Action::RecastSelectTab(0), &mut cx());
    cast(&mut r, "200 OK", "a needle in the body");
    assert_eq!(listed_ids(&r), [1]);
}

// ---- keys -------------------------------------------------------------------

#[tokio::test]
async fn the_list_keys_walk_the_tabs_and_stop_at_the_ends() {
    let mut r = five();
    r.list.shown = true;
    r.handle(&list(ListCmd::Focus), &mut cx());
    assert_eq!(r.focus_chain(), [Context::List, Context::Recast]);
    assert_eq!(active(&r).id().0, 5);
    r.handle(&Action::ScrollUp, &mut cx());
    assert_eq!(active(&r).id().0, 4);
    r.handle(&Action::ScrollTop, &mut cx());
    assert_eq!(active(&r).id().0, 1);
    r.handle(&Action::ScrollUp, &mut cx());
    assert_eq!(active(&r).id().0, 1, "stops at the first tab");
    r.handle(&Action::ScrollBottom, &mut cx());
    assert_eq!(active(&r).id().0, 5);
    r.handle(&Action::ScrollDown, &mut cx());
    assert_eq!(active(&r).id().0, 5, "never on to the next tool");
    // `/` goes to the search box, Esc back to the list, Enter to the pane.
    r.handle(&Action::Search, &mut cx());
    assert_eq!(r.focus_chain(), [Context::TextInput, Context::Recast]);
    r.handle(&Action::Cancel, &mut cx());
    assert!(r.list.focused && !r.list.typing);
    r.handle(&Action::Confirm, &mut cx());
    assert!(!r.list.has_keys());
    assert_eq!(r.focus_chain(), r.pane_chain(REQUEST));
}

#[tokio::test]
async fn tab_order_runs_through_the_list_while_its_page_is_drawn() {
    let mut r = five();
    r.list.shown = true;
    r.panes.set_focus(REQUEST);
    r.handle(&Action::FocusPrev, &mut cx());
    assert!(r.list.focused, "Shift+Tab from the request: the list");
    r.handle(&Action::FocusNext, &mut cx());
    assert!(!r.list.has_keys());
    assert_eq!(r.panes.focus(), REQUEST);
    r.handle(&Action::FocusNext, &mut cx());
    assert_eq!(r.panes.focus(), RESPONSE);
    r.handle(&Action::FocusNext, &mut cx());
    assert!(r.list.focused, "Tab from the last pane: the list");
    // Without the page the panes cycle as before.
    r.leave_list();
    r.list.shown = false;
    r.panes.set_focus(REQUEST);
    r.handle(&Action::FocusPrev, &mut cx());
    assert!(!r.list.has_keys());
}

#[tokio::test]
async fn in_the_search_box_arrows_walk_results_and_esc_clears_then_leaves() {
    let mut r = five();
    search(&mut r, "hunter2");
    r.handle(&key(Key::Down), &mut cx());
    assert_eq!(active(&r).id().0, 2, "the first result opens as reached");
    assert_eq!(active(&r).view(), HistoryView::Entry(0));
    assert!(r.list.typing, "the box keeps the keys");
    r.handle(&key(Key::Down), &mut cx());
    assert_eq!(active(&r).id().0, 4);
    r.handle(&key(Key::Down), &mut cx());
    assert_eq!(active(&r).id().0, 4, "stops at the last result");
    r.handle(&Action::Cancel, &mut cx());
    assert!(r.list.typing && !r.list.searching(), "Esc: the text first");
    r.handle(&Action::Cancel, &mut cx());
    assert!(!r.list.typing && r.list.focused, "then the box");
}

#[tokio::test]
async fn places_hides_the_page_until_recast_is_shown_again() {
    let mut r = five();
    assert!(r.side_page().is_some());
    r.handle(&list(ListCmd::Places), &mut cx());
    assert!(r.side_page().is_none());
    r.handle(&list(ListCmd::Tabs), &mut cx());
    assert!(r.side_page().is_some());
    r.handle(&list(ListCmd::Places), &mut cx());
    crate::tools::Lifecycle::on_show(&mut r, &mut cx());
    assert!(r.side_page().is_some(), "coming back to Recast");
}

/// Real-app run 2026-12-21: after `← Places` a click on the rail's Recast
/// row (Recast still the active view) did nothing: the tab list stayed
/// away. Picking Recast again brings it back.
#[tokio::test]
async fn picking_recast_on_the_rail_brings_the_tab_list_back() {
    let mut app = lens_app(five(), 160, 40);
    let (x, y) = app.find_text("← Places");
    app.click(x, y);
    let screen = app.screen();
    assert!(!screen.contains("← Places"), "{screen}");
    assert!(app.state.rail_shown());
    let (x, y) = app.find_text("Recast  ");
    assert!(x < 17, "the rail's row, at {x}\n{screen}");
    app.click(x, y);
    let screen = app.screen();
    assert!(screen.contains("← Places"), "{screen}");
    assert!(screen.contains("5 tabs"), "{screen}");
}

// ---- the real frame: mouse, layout ----------------------------------------------

#[tokio::test]
async fn the_page_takes_the_left_bar_from_100_cells_and_the_wheel_steps_tabs() {
    let mut app = lens_app(five(), 160, 40);
    let screen = app.screen();
    assert!(screen.contains("← Places"), "{screen}");
    assert!(screen.contains("5 tabs · shop.test"), "{screen}");
    // The page is the left bar's (§8.2): its entries, not the places; no
    // tab titles on the context line.
    assert!(app.state.rail_shown());
    assert!(recast(&app).list.on_rail);
    assert!(!screen.contains("  Traffic"), "{screen}");
    let first = screen.lines().nth(app.below_bar(1)).unwrap_or_default();
    assert!(!first.contains("/api/cart"), "{first}");
    // Click the row of tab 3.
    let (x, y) = app.find_text("/api/orders");
    app.click(x, y);
    assert_eq!(active(recast(&app)).id().0, 3);
    // The wheel over the list steps, and stops at the ends.
    app.wheel(x, y, 1);
    assert_eq!(active(recast(&app)).id().0, 4);
    app.wheel(x, y, 5);
    assert_eq!(active(recast(&app)).id().0, 5);
    assert_eq!(app.active(), ToolId::Recast, "never on to the next tool");
    app.wheel(x, y, -2);
    assert_eq!(active(recast(&app)).id().0, 3);
    // The wheel over a pane still scrolls the pane.
    let (px, py) = app.pane(REQUEST);
    app.wheel(px, py, 1);
    assert_eq!(active(recast(&app)).id().0, 3);
    // `← Places`: the rail is back, the context line has the switcher.
    let (bx, by) = app.find_text("← Places");
    app.click(bx, by);
    let screen = app.screen();
    assert!(app.state.rail_shown(), "{screen}");
    assert!(!screen.contains("← Places"), "{screen}");
    assert!(screen.contains("Tab list"), "{screen}");
    let (tx, ty) = app.find_text("Tab list");
    app.click(tx, ty);
    assert!(app.screen().contains("← Places"));
    assert!(recast(&app).list.focused);
}

#[tokio::test]
async fn clicking_the_search_box_types_and_a_click_on_a_result_opens_it() {
    let mut app = lens_app(five(), 160, 40);
    let (x, y) = app.find_text("search tabs");
    app.click(x, y);
    assert_eq!(app.chain().first(), Some(&Context::TextInput));
    app.type_text("hunter2");
    let screen = app.screen();
    assert!(screen.contains("2 of 5 · 2 hits"), "{screen}");
    assert!(screen.contains("req #1"), "{screen}");
    assert!(screen.contains("resp #1"), "{screen}");
    assert!(!screen.contains("/api/cart"), "{screen}");
    let (rx, ry) = app.find_text("resp #1");
    app.click(rx, ry);
    let r = recast(&app);
    assert_eq!(active(r).id().0, 4);
    assert_eq!(r.panes.focus(), RESPONSE);
    assert_eq!(active_ui(r).response.hits().0.len(), 1);
}

#[tokio::test]
async fn under_100_cells_the_page_stands_in_place_of_the_panes_while_it_has_the_keys() {
    let mut app = lens_app(five(), 80, 24);
    let screen = app.screen();
    assert!(!screen.contains("← Places"), "{screen}");
    assert!(screen.contains("Tab list"), "{screen}");
    app.act(Action::RecastList(ListCmd::Search));
    app.type_text("orders");
    let screen = app.screen();
    assert!(screen.contains("1 of 5"), "{screen}");
    assert!(screen.contains("/api/orders"), "{screen}");
    app.act(Action::Confirm);
    let screen = app.screen();
    assert!(!screen.contains("1 of 5"), "the panes are back\n{screen}");
    assert_eq!(active(recast(&app)).id().0, 3);
}

// ---- the action row (§A) and the compact target (F2) ------------------------

#[tokio::test]
async fn the_action_row_weighs_its_controls_and_says_each_fact_once() {
    let mut r = five();
    r.handle(&Action::RecastSelectTab(1), &mut cx());
    let app = lens_app(r, 160, 40);
    let screen = app.screen();
    let row = screen
        .lines()
        .find(|l| l.contains("▶ Cast"))
        .unwrap_or_else(|| panic!("no cast row\n{screen}"));
    // Left to right: Cast, the attempts between ‹ ›, method, redirects,
    // Ritual; the rare three at the right.
    let at = |s: &str| row.find(s).unwrap_or_else(|| panic!("no `{s}` in\n{row}"));
    let order = [
        "▶ Cast",
        "‹",
        "1 401",
        "2 401",
        "3 302",
        "›",
        "POST ▾",
        "redirects",
        "→ Ritual",
        "Group…",
        "Cast Settings",
        "+ New",
    ];
    for pair in order.windows(2) {
        assert!(
            at(pair[0]) < at(pair[1]),
            "{} before {}\n{row}",
            pair[0],
            pair[1]
        );
    }
    // Each fact once: no `3/3`, no `attempts` strip on the context line.
    assert!(!screen.contains("3/3"), "{screen}");
    assert!(!screen.contains("attempts "), "{screen}");
    // F2: HTTPS on 443 is the silent default; no `to`.
    let line = screen
        .lines()
        .find(|l| l.contains("Recast ▾"))
        .unwrap_or_default();
    assert!(line.contains("shop.test"), "{line}");
    assert!(
        !line.contains("https://") && !line.contains(":443"),
        "{line}"
    );
    assert!(!line.contains(" to "), "{line}");
}

#[test]
fn the_compact_target_says_only_what_differs_from_https_443() {
    let t = |s, h, p| input::compact_target(&Target::new(s, h, p));
    assert_eq!(
        t(Scheme::Https, "shop.test", 443),
        (String::new(), "shop.test".into())
    );
    assert_eq!(t(Scheme::Https, "shop.test", 8443).1, "shop.test:8443");
    assert_eq!(
        t(Scheme::Http, "127.0.0.1", 8080),
        ("http ".into(), "127.0.0.1:8080".into())
    );
    assert_eq!(
        t(Scheme::Http, "a.test", 80),
        ("http ".into(), "a.test".into())
    );
    assert_eq!(t(Scheme::Https, "::1", 443).1, "[::1]");
}

#[tokio::test]
async fn a_click_on_an_attempt_cell_shows_it_and_the_steppers_step() {
    let mut r = five();
    r.handle(&Action::RecastSelectTab(1), &mut cx());
    let mut app = lens_app(r, 160, 40);
    let (x, y) = app.find_text("1 401");
    app.click(x, y);
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(0));
    let (x, y) = app.find_text("›");
    app.click(x, y);
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(1));
    let (x, y) = app.find_text("‹");
    app.click(x, y);
    assert_eq!(active(recast(&app)).view(), HistoryView::Entry(0));
}

// ---- the tree (rule 10) -------------------------------------------------------

#[tokio::test]
async fn the_tree_has_the_page_the_list_and_the_search_as_nodes() {
    let mut r = five();
    r.list.shown = true;
    search(&mut r, "hunter2");
    let tcx = tree::TreeCx {
        show_focus: true,
        scope_enforced: true,
        points_key: None,
        cast_keys: [None, None],
        page: true,
        rail: false,
    };
    let b = tree::build(&r, &tcx);
    let t = crate::tree::TreeBuilder::new().build(b.spec.clone());
    assert_eq!(t.problems(), []);
    let list = match t.get(b.ids.tabs) {
        Some(n) => n,
        None => panic!("no tab list"),
    };
    assert_eq!(list.role, Role::TabList);
    let shown: Vec<_> = t
        .children(list)
        .iter()
        .filter(|n| !n.state.contains(NodeState::HIDDEN))
        .map(|n| n.label.text.clone())
        .collect();
    assert_eq!(shown, ["#2", "#4"], "a search hides the tabs without a hit");
    // The search box has the keys: the chain comes from the tree.
    let view = crate::dispatch::View::ported(r.tree());
    assert_eq!(view.chain(), r.focus_chain());
    assert_eq!(view.chain(), [Context::TextInput, Context::Recast]);
    insta::assert_snapshot!("tree__recast__list_search", crate::tree::snapshot(&t));
    // The list with the keys.
    r.handle(&Action::Cancel, &mut cx());
    r.handle(&Action::Cancel, &mut cx());
    let view = crate::dispatch::View::ported(r.tree());
    assert_eq!(view.chain(), [Context::List, Context::Recast]);
}

// ---- cells ------------------------------------------------------------------

#[tokio::test]
async fn snapshot_the_list_and_the_action_row() {
    let mut r = five();
    r.handle(&Action::RecastSelectTab(1), &mut cx());
    let mut app = lens_app(r, 120, 30);
    insta::assert_snapshot!("list__120x30", app.screen());
    app.resize(200, 60);
    insta::assert_snapshot!("list__200x60", app.screen());
    app.resize(80, 24);
    insta::assert_snapshot!("list__80x24", app.screen());
}

#[tokio::test]
async fn snapshot_a_search_with_its_highlights() {
    let mut r = five();
    search(&mut r, "hunter2");
    r.handle(&key(Key::Down), &mut cx());
    let mut app = lens_app(r, 120, 30);
    insta::assert_snapshot!("list_search__120x30", app.styled());
    insta::assert_snapshot!(
        "list_search__120x30__none",
        app.styled_at(crate::theme::Depth::None)
    );
}

#[tokio::test]
async fn hostile_rows_are_escaped() {
    let mut r = Recast::default();
    open(
        &mut r,
        "GET",
        "/a\u{1b}[31m\u{202e}b\u{200b}",
        "",
        "shop.test",
    );
    let app = lens_app(r, 120, 30);
    let screen = app.screen();
    for c in ['\u{1b}', '\u{202e}', '\u{200b}'] {
        assert!(!screen.contains(c), "{c:?} reached the screen");
    }
}

// ---- cost -------------------------------------------------------------------

/// 250 tabs: only the rows in view are read, so a frame costs what it
/// costs with five (printed for the record; the shared build host's clock
/// is not asserted, the work done is).
#[tokio::test]
async fn a_frame_with_250_tabs_reads_only_the_rows_in_view() {
    use std::time::Instant;
    let mut r = Recast::default();
    for i in 0..250 {
        open(&mut r, "GET", &format!("/api/item/{i}"), "", "shop.test");
    }
    r.handle(&Action::RecastSelectTab(120), &mut cx());
    let mut app = lens_app(r, 200, 60);
    let screen = app.screen();
    assert!(screen.contains("250 tabs · shop.test"), "{screen}");
    assert!(
        screen.contains("/api/item/120"),
        "the shown tab is in view\n{screen}"
    );
    assert!(!screen.contains("/api/item/249"), "{screen}");
    let mut times: Vec<u128> = (0..15)
        .map(|_| {
            let t0 = Instant::now();
            app.act(Action::Resize {
                width: 200,
                height: 60,
            });
            t0.elapsed().as_micros()
        })
        .collect();
    times.sort_unstable();
    eprintln!(
        "recast frame, 250 tabs, 200x60: {} µs",
        times.get(times.len() / 2).copied().unwrap_or_default()
    );
    // The search over them runs off this path entirely; the list narrows.
    app.act(Action::RecastList(ListCmd::Search));
    app.type_text("item/24");
    let screen = app.screen();
    assert!(screen.contains("11 of 250"), "{screen}");
}

/// The left bar hidden (`shell.rail_toggle`): no page beside the panes at
/// any width; the context line's switcher and the row's `Tab list` are the
/// way to the tabs, and the page stands in place of the panes while it has
/// the keys.
#[tokio::test]
async fn with_the_left_bar_hidden_the_switcher_and_tab_list_stand_in() {
    let mut app = lens_app(five(), 160, 40);
    assert!(app.screen().contains("← Places"), "{}", app.screen());
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::RailToggle,
    ));
    let screen = app.screen();
    assert!(!screen.contains("← Places"), "{screen}");
    assert!(!app.state.rail_shown());
    let line = screen.lines().nth(app.below_bar(1)).unwrap_or_default();
    assert!(
        line.contains("5 DELETE /api/session"),
        "the switcher: {line}"
    );
    let (x, y) = app.find_text("Tab list");
    app.click(x + 1, y);
    assert!(recast(&app).list.focused);
    assert!(app.screen().contains("← Places"), "{}", app.screen());
    app.act(Action::Confirm);
    assert!(!app.screen().contains("← Places"), "{}", app.screen());
}

/// Real-app run 2026-12-21: with the keys in the list or its search box
/// the status line names that place, not the pane last focused.
#[tokio::test]
async fn the_status_line_names_the_list_while_it_has_the_keys() {
    let mut app = lens_app(five(), 160, 40);
    let status = |app: &App| app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(
        status(&app).starts_with(" Recast › Request"),
        "{}",
        status(&app)
    );
    app.act(list(ListCmd::Focus));
    assert!(
        status(&app).starts_with(" Recast › Tab list"),
        "{}",
        status(&app)
    );
    app.act(list(ListCmd::Search));
    assert!(
        status(&app).starts_with(" Recast › Search"),
        "{}",
        status(&app)
    );
}

/// Real-app run 2026-12-21: a search that narrows the list under its
/// scroll shows its results from the top (one row and an empty list
/// before).
#[tokio::test]
async fn a_new_search_shows_its_results_from_the_top() {
    let mut r = five();
    r.list.scroll = 4;
    search(&mut r, "hunter2");
    assert_eq!(r.list.scroll, 0);
    assert_eq!(listed_ids(&r), [2, 4]);
}

/// Real-app run 2026-12-21: with the tab list on the left bar the context
/// line has no switcher to anchor a menu at; the method picker opens under
/// the view's own line, not at the screen's left edge over the list.
#[tokio::test]
async fn the_method_picker_opens_beside_the_tab_list_not_over_it() {
    let mut app = lens_app(five(), 160, 40);
    app.act(Action::RecastMethodMenu);
    let (x, _) = app.find_text("┏");
    assert!(x >= 37, "the menu's edge is at {x}\n{}", app.screen());
    assert!(app.screen().contains("← Places"), "{}", app.screen());
}

/// Find lane hand-over 2026-12-21: the tab list node offers `nav.search`,
/// so the one find chord reaches the list's search box, and with the keys
/// in the list that action opens the box.
#[tokio::test]
async fn the_list_node_offers_nav_search_and_it_opens_the_box() {
    let mut r = five();
    r.list.shown = true;
    let tcx = tree::TreeCx {
        show_focus: true,
        scope_enforced: true,
        points_key: None,
        cast_keys: [None, None],
        page: true,
        rail: false,
    };
    let b = tree::build(&r, &tcx);
    let t = crate::tree::TreeBuilder::new().build(b.spec.clone());
    let node = t.get(b.ids.tabs).expect("the tab list");
    assert!(
        node.actions.iter().any(|a| a.name.as_str() == "nav.search"),
        "{:?}",
        node.actions
    );
    r.handle(&list(ListCmd::Focus), &mut cx());
    r.handle(&Action::Search, &mut cx());
    assert!(r.list.typing);
}

/// Coordinator hand-over 2026-12-21: the one find chord (`find.open`)
/// opens the tab list's search box while the list has the keys, and the
/// pane's own find bar while a pane has them.
#[tokio::test]
async fn find_open_goes_to_the_search_box_from_the_list_and_to_the_bar_from_a_pane() {
    let mut app = lens_app(five(), 160, 40);
    let find = Action::Find(crate::action::FindCmd::Open);
    app.act(find.clone());
    assert!(!recast(&app).list.typing, "a pane has the keys: its bar");
    app.act(Action::Cancel);
    app.act(list(ListCmd::Focus));
    assert!(recast(&app).list.focused);
    app.act(find);
    assert!(recast(&app).list.typing, "{}", app.screen());
}

/// One highlight: with a pane's find bar open the hit layer is the
/// find's; the tab search does not set its own marks over it.
#[tokio::test]
async fn the_tab_search_leaves_a_pane_with_an_open_find_bar_alone() {
    let mut r = five();
    // Tab 2's request pane has its find bar open.
    r.handle(&Action::RecastSelectTab(1), &mut cx());
    r.handle(&Action::RecastHistorySelect(Some(0)), &mut cx());
    r.handle(&Action::Find(crate::action::FindCmd::Open), &mut cx());
    search(&mut r, "hunter2");
    r.handle(&list(ListCmd::Pick(0)), &mut cx());
    assert_eq!(active(&r).id().0, 2);
    assert!(
        active_ui(&r).request.hits().0.is_empty(),
        "the open find bar owns the request's hits"
    );
}

/// The `ListCmd`s reviewed as safe for agents: they move the keys, filter
/// the list or step between marked hits. Exhaustive, so a new variant is
/// reviewed here before an agent can reach it.
fn list_cmd_reviewed(c: ListCmd) -> bool {
    match c {
        ListCmd::Focus
        | ListCmd::Search
        | ListCmd::SearchClear
        | ListCmd::Places
        | ListCmd::Tabs
        | ListCmd::HitNext
        | ListCmd::HitPrev => true,
        // Mouse forms: a press on a row, the wheel.
        ListCmd::Pick(_) | ListCmd::Step(_) => false,
    }
}

/// The `FindCmd`s reviewed as safe for agents: open, close and step.
/// Exhaustive for the same reason; everything that edits bytes (replace,
/// replace all, a recipe) or changes what a replace would touch is out.
fn find_cmd_reviewed(c: crate::action::FindCmd) -> bool {
    use crate::action::FindCmd as F;
    match c {
        F::Open | F::Next | F::Prev | F::Close => true,
        F::ReplaceField
        | F::Mode
        | F::Case
        | F::Selection
        | F::Replace
        | F::ReplaceAll
        | F::Recipe => false,
    }
}

/// Agent reach (D13 review 2026-12-21, modelled on the Apprentice's
/// `no_card_button_is_agent_runnable`): no `RecastList` / `Find` action an
/// agent can reach sends traffic or edits bytes. With the tab search and
/// both panes' find bars (replace fields too) on screen, every such node
/// action is either a reviewed read-only one, or `agent = never`, refused
/// by the allowlist and by `ui_act`'s resolver; and running each reachable
/// one leaves the request bytes and the attempts as they were.
#[tokio::test]
async fn no_list_or_find_action_an_agent_reaches_sends_or_edits() {
    use crate::a11y::allow::{self, Refusal};
    use crate::action::FindCmd;
    use hexe_core::tree::AgentExposure;

    // The reviewed table and the allowlist agree, variant by variant.
    let mut cmds = ListCmd::all();
    cmds.extend([ListCmd::Pick(0), ListCmd::Step(true), ListCmd::Step(false)]);
    for c in &cmds {
        assert_eq!(
            allow::agent_may_run(&list(*c)),
            list_cmd_reviewed(*c),
            "{c:?}"
        );
    }
    for c in FindCmd::all() {
        assert_eq!(
            allow::agent_may_run(&Action::Find(c)),
            find_cmd_reviewed(c),
            "{c:?}"
        );
        for response in [false, true] {
            assert_eq!(
                allow::agent_may_run(&Action::PaneFind { response, cmd: c }),
                find_cmd_reviewed(c),
                "{c:?}"
            );
        }
    }

    // The window with everything on screen: the tab search with results,
    // the request's find bar with its replace field.
    let mut r = five();
    search(&mut r, "hunter2");
    r.handle(&list(ListCmd::Pick(0)), &mut cx());
    r.handle(&Action::Find(FindCmd::ReplaceField), &mut cx());
    let app = lens_app(r, 160, 40);
    let view = app.state.window_view().expect("window view");
    let (mut seen, mut reachable) = (0, Vec::new());
    for n in view.tree().nodes() {
        for a in &n.actions {
            let Some(action) = view.resolve(n.id, a.name.as_str()) else {
                continue;
            };
            let reviewed = match action {
                Action::RecastList(c) => list_cmd_reviewed(*c),
                Action::Find(c) | Action::PaneFind { cmd: c, .. } => find_cmd_reviewed(*c),
                _ => continue,
            };
            seen += 1;
            if reviewed {
                if a.agent != AgentExposure::Never {
                    reachable.push(action.clone());
                }
                continue;
            }
            assert_eq!(
                a.agent,
                AgentExposure::Never,
                "{} offered to agents",
                a.name
            );
            assert!(
                matches!(
                    allow::resolve(&view, n.id, a.name.as_str()),
                    Err(Refusal::NotAllowed(_))
                ),
                "ui_act would run {action:?}"
            );
        }
    }
    assert!(
        seen >= 8,
        "the list's and the bar's actions are nodes: {seen}"
    );
    assert!(
        reachable.iter().any(|a| matches!(a, Action::RecastList(_)))
            && reachable
                .iter()
                .any(|a| matches!(a, Action::Find(_) | Action::PaneFind { .. })),
        "{reachable:?}"
    );

    // Running each reachable one: no byte of any request changes, no cast
    // starts, no attempt is added.
    let facts = |r: &Recast| -> Vec<(Vec<u8>, usize, bool)> {
        r.set
            .tabs()
            .iter()
            .map(|t| {
                (
                    t.request().as_bytes().to_vec(),
                    t.history().len(),
                    t.is_sending(),
                )
            })
            .collect()
    };
    for action in reachable {
        let mut r = five();
        search(&mut r, "hunter2");
        r.handle(&list(ListCmd::Pick(0)), &mut cx());
        r.handle(&Action::Find(FindCmd::ReplaceField), &mut cx());
        let before = facts(&r);
        r.handle(&action, &mut cx());
        assert_eq!(facts(&r), before, "{action:?} changed a request or cast");
    }
}

/// D13 review 2026-12-21: `Tab` at the view's edge stays in the view
/// while its page is on the left bar, so the way into the bar by key is
/// offered on Recast's own node (help and the palette list it there), and
/// it puts the keys in the tab list.
#[tokio::test]
async fn rail_focus_is_offered_on_recast_and_focuses_the_tab_list() {
    let rail_focus = Action::Shell(crate::shell::quick_menu::ShellCmd::RailFocus);
    let mut app = lens_app(five(), 160, 40);
    let view = app.state.window_view().expect("window view");
    let place = view
        .tree()
        .nodes()
        .iter()
        .find(|n| matches!(&n.role, Role::Place(p) if p == "recast"))
        .expect("Recast's node");
    assert_eq!(
        view.resolve(place.id, rail_focus.id()),
        Some(&rail_focus),
        "{:?}",
        place.actions
    );
    // On the focus path: the help overlay and the palette list it for
    // Recast, with its live binding.
    assert!(view.focus().iter().any(|n| n.id == place.id));
    assert!(!recast(&app).list.focused);
    app.act(rail_focus.clone());
    assert!(recast(&app).list.focused, "{}", app.screen());
    assert!(
        !app.state.rail_focused(),
        "the places did not take the keys"
    );
    // Without the page (under 100 cells) the node does not offer it.
    let app = lens_app(five(), 90, 30);
    let view = app.state.window_view().expect("window view");
    let place = view
        .tree()
        .nodes()
        .iter()
        .find(|n| matches!(&n.role, Role::Place(p) if p == "recast"))
        .expect("Recast's node");
    assert_eq!(view.resolve(place.id, rail_focus.id()), None);
}
