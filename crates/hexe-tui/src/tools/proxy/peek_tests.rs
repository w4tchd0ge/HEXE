//! U4: the peek and the brief view through the whole app — the brief's
//! 20-row session with #11 `POST /api/v1/cart` selected (mock 4), the chrome
//! and path widths at 80×24 open and closed, the header correction on the
//! peek rule and the message rules, keyboard and mouse, sizes, colour
//! depths, plain glyphs, the fold-list key and the budgets.

use std::sync::Arc;

use super::lens_u3::{mock_rows, proxy_over};
use super::*;
use crate::action::ViewCmd;
use crate::config::watch::ConfigEvent;
use crate::theme::Depth;

/// #11's request as mock 4 draws it.
pub(crate) const CART_REQUEST: &str = "POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0\r\nAccept: */*\r\nProxy-Connection: Keep-Alive\r\nCookie: sid=c0ffee1234\r\nContent-Type: application/json\r\nContent-Length: 45\r\n\r\n{\"sku\":\"A-1001\",\"qty\":3,\"coupon\":\"WELCOME10\"}";
/// #11's response as mock 4 draws it.
pub(crate) const CART_RESPONSE: &str = "HTTP/1.1 201 Created\r\nServer: BaseHTTP/0.6 Python/3.13.18\r\nDate: Wed, 18 Nov 2026 13:46:10 GMT\r\nContent-Type: application/json\r\nContent-Length: 24\r\nServer: shopd/2.4\r\n\r\n{\"ok\": true, \"items\": 3}";

/// 2026-11-18 13:46:10 UTC.
const AT: u64 = 1_795_009_570;

/// The mock rows with #11 at 13:46:10 and its response as long as the
/// record's.
pub(super) fn rows_11() -> Vec<HistorySummary> {
    let mut all = mock_rows();
    if let Some(r) = all.get_mut(10) {
        r.started = UNIX_EPOCH + Duration::from_secs(AT);
        r.response_len = Some(CART_RESPONSE.len() as u64);
        r.request_len = CART_REQUEST.len() as u64;
    }
    all
}

pub(super) fn cart_record(s: &HistorySummary) -> HistoryRecord {
    HistoryRecord {
        summary: s.clone(),
        request: HttpMessage::request(CART_REQUEST.as_bytes().to_vec()),
        response: Some(HttpMessage::response(CART_RESPONSE.as_bytes().to_vec())),
        request_original: None,
    }
}

/// The lens app over the 20-row session, #11 selected and loaded.
pub(super) fn app_at(w: u16, h: u16) -> App {
    let all = rows_11();
    let (_, mut p) = proxy_over(&all, 10, true);
    p.show_record_for_test(cart_record(&all[10]));
    let mut app = App::with_state(state_with(p), w, h);
    app.lens();
    // The list and its exchange; the filters' page beside them (§19) puts
    // the pair elsewhere and has its own cases in `page_tests.rs`.
    app.act(Action::History(HistoryAction::Places)).settle();
    app
}

fn line(app: &App, y: usize) -> String {
    app.screen().lines().nth(y).unwrap_or_default().to_owned()
}

/// Rows of the list showing a request (`#` in the id column).
fn list_rows(app: &App) -> usize {
    app.screen()
        .lines()
        .filter(|l| {
            let t = l.trim_start_matches(['▸', ' ']);
            // A numbered message line (`  1 POST /api/v1/cart HTTP/1.1`,
            // U5) is not a list row.
            !l.contains(" HTTP/1.1")
                && t.split_whitespace()
                    .next()
                    .is_some_and(|w| w.parse::<u32>().is_ok())
                && (l.contains(" GET ")
                    || l.contains(" POST ")
                    || l.contains(" PUT ")
                    || l.contains(" DELETE "))
        })
        .count()
}

fn path_cells(app: &App) -> usize {
    let header = line(app, app.below_bar(2));
    let chars: Vec<char> = header.chars().collect();
    let find = |w: &str| {
        let w: Vec<char> = w.chars().collect();
        (0..chars.len()).find(|i| chars[*i..].starts_with(&w))
    };
    match (find("Path"), find("Status")) {
        (Some(p), Some(s)) => s + 6 - 3 - 1 - p,
        _ => panic!("no header:\n{}", app.screen()),
    }
}

// ---- acceptance (mock 4) -------------------------------------------------------

/// 80×24, peek closed: 4 rows of chrome (stats bar, context line, column
/// header, status line), all 20 requests, Path 40 cells. Open: 6 rows of
/// chrome (plus the peek rule and the dashed rule), 8 requests, Path 38, both
/// whole messages in brief view (mock 4, header correction applied).
#[test]
fn acceptance_at_80x24() {
    let mut app = app_at(80, 24);
    let screen = app.screen();
    assert_eq!(list_rows(&app), 20, "{screen}");
    // 40 and the size bar's 5, which is off by default (§19).
    assert_eq!(path_cells(&app), 45, "{screen}");
    assert!(
        !screen.contains('▀'),
        "nothing clipped: no minimap\n{screen}"
    );
    insta::assert_snapshot!("peek_closed_80x24", screen);

    app.keys("v").settle();
    let screen = app.screen();
    assert_eq!(list_rows(&app), 8, "{screen}");
    assert_eq!(path_cells(&app), 43, "{screen}");
    // The peek rule (L18): the exchange header, size and time, the switch.
    let rule = line(&app, app.below_bar(11));
    // At 80 the row's words (§19) take the cells of the time and the meta:
    // the Size and Took columns say those.
    // The host gives way to `tag…` (TAGS): the list and the request say it.
    assert!(rule.starts_with("─ #11 ─"), "{rule}");
    assert!(
        rule.ends_with(" → Recast   → Ritual   ● mark   note…   tag…   brief  raw ─"),
        "{rule}"
    );
    assert!(!rule.contains("201"), "line 1 is on screen: {rule}");
    let body: Vec<String> = (12..23)
        .map(|y| line(&app, y).trim_end().to_owned())
        .collect();
    assert_eq!(
        body,
        [
            " POST /api/v1/cart HTTP/1.1",
            " Host: 127.0.0.1:9000",
            " Cookie: sid=c0ffee1234",
            " Content-Type: application/json",
            " +4 User-Agent · Accept · Proxy-Connection · Content-Length",
            r#" {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}"#,
            &format!(" {}", "┄".repeat(78)),
            " HTTP/1.1 201 Created",
            " Content-Type: application/json",
            " +4 Server · Date · Content-Length · Server",
            r#" {"ok": true, "items": 3}"#,
        ]
    );
    insta::assert_snapshot!("peek_open_80x24", screen);
    insta::assert_snapshot!("peek_open_80x24_styled", app.styled());
}

// ---- sizes, colour depths, glyphs ------------------------------------------------

/// 99×40 (the widest one-column peek, still stacked: side by side from 110
/// cells of peek width is dormant since U5, L17 item 2), 60×16 (a shorter
/// peek), `none`, 16 colours and plain glyphs. From 100 cells `v` focuses
/// the exchange column instead (U5), so there is no peek to open.
#[test]
fn peek_snapshots_at_other_sizes_and_depths() {
    let mut app = app_at(99, 40);
    app.keys("v").settle();
    let screen = app.screen();
    assert!(screen.contains('┄'), "stacked under 110:\n{screen}");
    insta::assert_snapshot!("peek_open_99x40", screen);
    app.resize(120, 40).settle();
    assert!(
        !app.screen().contains('┄'),
        "no peek beside the exchange column"
    );
    assert!(app.screen().contains("─ Response"), "{}", app.screen());
    app.resize(60, 16).settle();
    let screen = app.screen();
    // 13 body rows under the stats bar: the peek takes min(10, 13 − 6) = 7
    // content rows.
    let rule = screen
        .lines()
        .position(|l| l.starts_with("─ #11"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert_eq!(rule, 7, "list header + 4 rows above the rule:\n{screen}");
    // U4 review (MUST): the selected row is on screen, with its cue.
    assert!(
        screen
            .lines()
            .take(rule)
            .any(|l| l.starts_with('▸') && l.contains(" 11 POST")),
        "the selection is visible:\n{screen}"
    );
    insta::assert_snapshot!("peek_open_60x16", screen);
    app.resize(80, 24).settle();
    insta::assert_snapshot!("peek_open_80x24_none", app.styled_at(Depth::None));
    insta::assert_snapshot!("peek_open_80x24_c16", app.styled_at(Depth::C16));
    app.plain_glyphs();
    let screen = app.screen();
    assert!(screen.contains(&format!(" {}", "-".repeat(78))), "{screen}");
    assert!(!screen.contains('┄'), "{screen}");
    insta::assert_snapshot!("peek_open_80x24_plain", screen);
}

/// U4 review (MUST): at 60×16 with the peek open the selected row stays on
/// screen on open and on every move (the list keeps 4 rows; the peek
/// shrinks first), also after the window shrinks under an open peek.
#[test]
fn the_selection_stays_visible_over_a_short_peek() {
    let shown = |app: &App| {
        let screen = app.screen();
        let rule = screen
            .lines()
            .position(|l| l.starts_with("─ #"))
            .unwrap_or_else(|| panic!("{screen}"));
        let rows = screen
            .lines()
            .take(rule)
            .filter(|l| l.starts_with('▸'))
            .count();
        assert_eq!(rows, 1, "one selected row in view:\n{screen}");
        assert!(rule >= 7, "the list keeps 4 rows:\n{screen}");
    };
    let mut app = app_at(60, 16);
    app.keys("v").settle();
    shown(&app);
    for k in [
        "down", "down", "down", "down", "down", "up", "up", "pagedown", "home", "end",
    ] {
        app.keys(k).settle();
        shown(&app);
    }
    // Shrinking the window under an open peek (from a list that showed
    // every row) keeps the cursor in view too.
    let mut app = app_at(99, 40);
    app.keys("v").settle();
    app.resize(60, 16).settle();
    shown(&app);
}

// ---- keyboard ------------------------------------------------------------------

/// `v` opens and closes the peek; with it open the list keeps focus and
/// keeps navigating; Enter opens the exchange (request │ response), Esc goes
/// back to the list with the peek, Esc again closes it.
#[test]
fn keyboard_toggle_navigate_enter_esc() {
    let mut app = app_at(80, 24);
    app.keys("v").settle();
    assert!(
        line(&app, app.below_bar(11)).starts_with("─ #11"),
        "{}",
        app.screen()
    );
    // QA-2757 (ST0 ruling): below 100 `^G go to` gives way first, so the
    // kept `v close peek` shows at 80 beside `^P palette · Space menu`.
    let bar = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(bar.contains("v close peek"), "{bar}");
    assert!(!bar.contains("^G go to"), "{bar}");
    assert!(bar.contains("^P palette · Space menu"), "{bar}");
    app.keys("v").settle();
    assert_eq!(list_rows(&app), 20, "closed again:\n{}", app.screen());
    app.keys("v").settle();
    // Navigation: the list moves, focus stays on it; without an engine the
    // new record never arrives, so the old picture stays (no flash).
    app.keys("j").settle();
    let screen = app.screen();
    assert!(
        screen.lines().last().is_some_and(|l| l.contains("12/20")),
        "{screen}"
    );
    assert!(screen.contains("▸  12"), "{screen}");
    assert!(
        line(&app, app.below_bar(11)).starts_with("─ #11"),
        "old picture kept:\n{screen}"
    );
    app.keys("k").settle();
    // Enter: the exchange over the whole body, request │ response.
    app.keys("enter").settle();
    let screen = app.screen();
    // Size and time are the bottom bars' (F5).
    assert!(screen.contains("─ Response "), "{screen}");
    assert!(
        screen.contains("275 B") && screen.contains("193 B"),
        "{screen}"
    );
    assert!(
        !screen.contains("201 Created ·"),
        "status not repeated:\n{screen}"
    );
    assert!(screen.contains("brief  raw  pretty  hex"), "{screen}");
    assert_eq!(list_rows(&app), 0, "the list gives way:\n{screen}");
    insta::assert_snapshot!("exchange_80x24", screen);
    // Esc: back to the list with the peek, same row.
    app.keys("esc").settle();
    let screen = app.screen();
    assert!(
        line(&app, app.below_bar(11)).starts_with("─ #11"),
        "{screen}"
    );
    assert!(screen.contains("▸  11"), "{screen}");
    app.keys("esc").settle();
    assert_eq!(list_rows(&app), 20, "{}", app.screen());
}

/// The peek's chord is the same in the `proxy`, `all` (Logger) and
/// `sockets` views (keybindings.md §3.9).
#[test]
fn the_peek_chord_is_the_same_in_the_three_views() {
    let km = match crate::keymap::Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let v = KeyChord::new(Mods::NONE, Key::Char('v'));
    for chain in [
        vec![Context::List, Context::History, Context::Proxy],
        vec![Context::List, Context::History, Context::Logger],
        vec![Context::List, Context::WebSockets, Context::Proxy],
    ] {
        assert_eq!(
            km.lookup(&chain, &v),
            Some(&Action::View(ViewCmd::Peek)),
            "{chain:?}"
        );
    }
    // Text entry keeps `v` (the filter field types it).
    let field = [
        Context::TextInput,
        Context::List,
        Context::History,
        Context::Proxy,
    ];
    assert_ne!(km.lookup(&field, &v), Some(&Action::View(ViewCmd::Peek)));
}

/// The peek follows the selection: the record of the new row is asked off
/// the UI thread and the old one stays shown until it arrives.
#[test]
fn the_peek_follows_the_selection_off_the_ui_thread() {
    let all = rows_11();
    let (fake, mut p) = proxy_over(&all, 10, true);
    let _ = act(&mut p, &fake, Action::View(ViewCmd::Peek));
    assert!(p.traffic.peek.open);
    // #11's record arrives.
    serve(&mut p, &fake, &all);
    assert_eq!(
        p.loaded.as_ref().map(|l| l.record.summary.id),
        Some(HistoryId(11))
    );
    let _ = act(&mut p, &fake, Action::ScrollDown);
    let calls = fake.take();
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::Load(_, HistoryId(12)))),
        "{calls:?}"
    );
    assert_eq!(
        p.loaded.as_ref().map(|l| l.record.summary.id),
        Some(HistoryId(11))
    );
    // Esc closes it from the list.
    let _ = act(&mut p, &fake, Action::Cancel);
    assert!(!p.traffic.peek.open);
}

/// Traffic › `sockets`: the same `v` shows the message pane as a peek under
/// the table (it is not drawn otherwise), and closes it again.
#[test]
fn the_sockets_view_peeks_its_message() {
    let mut app = app_at(80, 24);
    app.act(Action::Intercept(
        super::actions::InterceptCmd::ShowWebSockets,
    ))
    .settle();
    assert!(!app.screen().contains("─ Message"), "{}", app.screen());
    app.keys("v").settle();
    let screen = app.screen();
    let rule = screen
        .lines()
        .position(|l| l.starts_with("─ Message"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert_eq!(rule, 11, "sized as the Traffic peek:\n{screen}");
    app.keys("v").settle();
    assert!(!app.screen().contains("─ Message"), "{}", app.screen());
}

/// QA-INS-1: insertion mode opens on the selected row's request only. The last
/// record stays loaded until that one is read: the mode opened on it, and then
/// its points stood over the new request. A check was refused, and Send to
/// Ritual took the last request to the new row's host.
#[test]
fn insertion_mode_opens_only_on_the_selected_rows_request() {
    let toggle = Action::Insertion(crate::action::InsertionCmd::Toggle);
    let mut app = app_at(120, 40);
    app.keys("enter").act(toggle.clone()).settle();
    assert!(app.state.insertion.is_some(), "{}", app.screen());

    // The next row is opened, and nothing answers: its record is not there.
    let mut app = app_at(120, 40);
    app.keys("down enter").act(toggle).settle();
    let facts = app.state.tutorial_probe().tool;
    assert!(facts.selection.is_some() && facts.request.is_none());
    assert!(app.state.insertion.is_none(), "{}", app.screen());
    let toast = app.toast();
    assert!(toast.contains("need a loaded request"), "{toast}");
}

/// QA-INS-3: insertion mode is on for one row, then `Go to request id…` shows
/// another one. The mode stayed on over it, and Send to Ritual took the first
/// request to the second one's host.
#[test]
fn insertion_mode_ends_with_its_request() {
    use crate::action::InsertionCmd;
    use crate::shell::quick_menu::ShellCmd;
    let marks = |app: &mut App| {
        let traffic = app.state.tools.get_mut(ToolId::Proxy.index());
        let traffic = traffic.and_then(|t| t.as_any_mut()?.downcast_ref::<Proxy>());
        let loaded = traffic.and_then(|p| p.loaded.as_ref());
        loaded.map(|l| l.request.overlays().len())
    };
    let goes = [
        ("another row", Action::Shell(ShellCmd::GoToId), "10"),
        ("the response", Action::FocusNext, ""),
        ("the list", Action::FocusPrev, ""),
        (
            "the find field",
            Action::Find(crate::action::FindCmd::Open),
            "",
        ),
        // The exchange closes: `Down` moved a point nobody saw, `Enter`
        // opened its list instead of the selected row.
        ("‹ back", Action::Shell(ShellCmd::Back), ""),
        (
            "Traffic's own key",
            Action::GoLens(crate::shell::lens::Lens::Traffic),
            "",
        ),
    ];
    for (name, go, typed) in goes {
        let mut app = app_at(120, 40);
        let toggle = Action::Insertion(InsertionCmd::Toggle);
        app.keys("enter").act(toggle).settle();
        assert!(app.state.insertion.is_some(), "{name}:\n{}", app.screen());
        assert!(marks(&mut app) > Some(0), "{name}");
        app.act(go);
        if !typed.is_empty() {
            app.type_text(typed).keys("enter");
        }
        app.settle();
        assert!(app.state.insertion.is_none(), "{name}:\n{}", app.screen());
        assert_eq!(marks(&mut app), Some(0), "{name}");
    }
}

/// QA-MENU-3: the text of the open request wraps anew (a tip strip closes,
/// the terminal changes its size) and a point moves with it. The first frame
/// after that already knows where, so a click right then opens the point.
#[test]
fn the_points_follow_the_text_in_the_same_draw() {
    let points = |app: &App| -> Vec<(ratatui::layout::Rect, crate::hit::HitTarget)> {
        let regions = app.hits().regions().iter();
        regions
            .filter(|(_, t)| matches!(t, crate::hit::HitTarget::Point { .. }))
            .cloned()
            .collect()
    };
    let toggle = Action::Insertion(crate::action::InsertionCmd::Toggle);
    let mut app = app_at(120, 40);
    app.keys("enter").act(toggle).settle();
    let mut before = points(&app);
    let mut moved = 0;
    for width in (100..120).rev() {
        app.resize(width, 40);
        let now = points(&app);
        assert!(!now.is_empty(), "{}", app.screen());
        moved += usize::from(now != before);
        app.state.dirty = true;
        app.settle();
        assert_eq!(points(&app), now, "{width} columns:\n{}", app.screen());
        before = now;
    }
    assert!(moved > 0, "the points never moved");
}

/// QA-INS-2: a request is open and has no answer yet. When the answer comes,
/// the record is read again and only the response is new: the points on the
/// request stay. The request of another row starts afresh.
#[test]
fn an_answer_that_comes_leaves_the_request_pane_alone() {
    use crate::editor::{Overlay, OverlayKind};
    let all = rows_11();
    let (_, mut p) = proxy_over(&all, 10, true);
    let mut waiting = cart_record(&all[10]);
    waiting.summary.outcome = HistoryOutcome::Pending;
    waiting.response = None;
    p.show_record_for_test(waiting);
    let point = Overlay {
        span: hexe_core::http::Span::new(5, 17),
        kind: OverlayKind::Insertion,
    };
    let l = p.loaded.as_mut().expect("the record is loaded");
    l.request.set_overlays(vec![point]);

    p.show_record_for_test(cart_record(&all[10]));
    let l = p.loaded.as_ref().expect("the record is loaded");
    assert!(l.response.is_some(), "the answer is there");
    assert_eq!(l.request.overlays(), [point]);

    p.show_record_for_test(cart_record(&all[9]));
    let l = p.loaded.as_ref().expect("the record is loaded");
    assert!(l.request.overlays().is_empty());
}

/// QA-1623: the selected row's comment rides the peek's rule, muted (the
/// list draws no comment under the lens), and the opened request's rule.
#[test]
fn the_comment_rides_the_peek_rule() {
    let mut all = rows_11();
    all[10].comment = Some("csrf missing".into());
    let (_, mut p) = proxy_over(&all, 10, true);
    p.show_record_for_test(cart_record(&all[10]));
    let mut app = App::with_state(state_with(p), 80, 24);
    app.lens();
    app.keys("v").settle();
    let rule = line(&app, app.below_bar(11));
    // It is the note word (§19).
    assert!(
        rule.ends_with(" ● mark   csrf missing   tag…   brief  raw ─"),
        "{rule}"
    );
    // From 100 cells the words, the comment among them, are on the list's
    // line (§19).
    app.resize(120, 40).settle();
    assert!(
        line(&app, app.below_bar(1)).contains("● mark csrf missing"),
        "{}",
        app.screen()
    );
    app.keys("enter").settle();
    assert!(
        line(&app, app.below_bar(1))
            .trim_end()
            .ends_with("csrf missing   tag…"),
        "{}",
        app.screen()
    );
    assert!(
        !line(&app, app.below_bar(2)).contains("csrf"),
        "{}",
        app.screen()
    );
}

/// Too short: below the room for three content rows the peek says so and
/// stays closed.
#[test]
fn a_too_short_body_refuses_the_peek() {
    let mut t = crate::tools::peek::TrafficLens {
        body: Some(Rect::new(0, 1, 80, 8)),
        ..Default::default()
    };
    assert_eq!(t.toggle_peek(), Err("Too short for a peek"));
    assert!(!t.peek.open);
    // The list's header and 4 rows, the rule, 3 content rows.
    t.body = Some(Rect::new(0, 1, 80, 9));
    assert_eq!(t.toggle_peek(), Ok(()));
    assert!(t.peek.open);
}

/// ST0 (QA-2764): no first-frame flag gates the peek any more: before any
/// frame (or while the terminal is too small to draw the list) the peek
/// key opens it, without a toast, and the next frame shows it.
#[test]
fn the_peek_opens_before_the_first_frame() {
    let all = rows_11();
    let (fake, mut p) = proxy_over(&all, 10, true);
    let mut cx = ToolCx::default();
    p.handle_with(&Action::View(ViewCmd::Peek), Some(&fake), &mut cx);
    assert!(p.traffic.peek.open);
    assert!(
        !cx.requests
            .iter()
            .any(|r| matches!(r, AppRequest::Toast(..) | AppRequest::ToastWithKeys(..))),
        "no toast"
    );
}

// ---- mouse ---------------------------------------------------------------------

/// The wheel over the peek scrolls it without moving focus (the response's
/// status joins the rule once its line 1 is off screen); a click in the
/// peek keeps the list focused; the switch items and the fold line are
/// buttons.
#[test]
fn mouse_on_the_peek() {
    let mut app = app_at(80, 24);
    app.keys("v").settle();
    let (x, y) = app.find_text("HTTP/1.1 201 Created");
    app.wheel(x, y, 1).settle();
    let rule = line(&app, app.below_bar(11));
    assert!(rule.contains(" 201   brief"), "{rule}");
    assert!(
        !app.screen().contains("HTTP/1.1 201 Created"),
        "{}",
        app.screen()
    );
    assert!(app.screen().contains("▸  11"), "the list keeps focus");
    app.wheel(x, y, -1).settle();
    assert!(
        !line(&app, app.below_bar(11)).contains("201"),
        "{}",
        line(&app, app.below_bar(11))
    );
    // A click in the peek: the list stays focused.
    let (x, y) = app.find_text("Cookie: sid");
    app.click(x, y).settle();
    assert_eq!(
        app.state.active_tool().map(|t| t.panes().focus()),
        Some(0),
        "{}",
        app.screen()
    );
    // The fold line opens raw.
    let (x, y) = app.find_text("+4 User-Agent");
    assert!(matches!(app.hits().hit(x, y), Some(HitTarget::Button(_))));
    app.click(x, y).settle();
    let screen = app.screen();
    assert!(screen.contains("User-Agent: Mozilla/5.0"), "raw:\n{screen}");
    assert!(!screen.contains("+4 User-Agent"), "{screen}");
    insta::assert_snapshot!("peek_raw_80x24", screen);
    // The `brief` item goes back.
    let (x, y) = app.find_text(" brief ");
    assert_eq!(y, 11);
    app.click(x + 1, y).settle();
    assert!(app.screen().contains("+4 User-Agent"), "{}", app.screen());
}

/// A double click on a row opens its exchange.
#[test]
fn a_double_click_opens_the_exchange() {
    let mut app = app_at(80, 24);
    let (x, y) = app.find_text("/api/v1/cart");
    app.dbl(x, y).settle();
    assert!(
        app.screen().contains("─ Response ") && app.screen().contains("275 B"),
        "{:?}\n{}",
        app.actions(),
        app.screen()
    );
}

// ---- the header correction -------------------------------------------------------

/// Message rules (L18): no status while line 1 is on screen; the status
/// once it is scrolled off; the request's switch `brief  raw  hex`, brief
/// a read-only view (fold line) with Copy taking the raw bytes shown.
#[test]
fn message_rules_show_the_status_only_off_screen() {
    let all = rows_11();
    let (_, mut p) = proxy_over(&all, 10, true);
    let mut rec = cart_record(&all[10]);
    let mut long = CART_RESPONSE.to_owned();
    for i in 0..60 {
        long.push_str(&format!("\nline {i}"));
    }
    rec.response = Some(HttpMessage::response(long.into_bytes()));
    p.show_record_for_test(rec);
    let mut app = App::with_state(state_with(p), 80, 24);
    app.lens();
    app.keys("enter").settle();
    let screen = app.screen();
    let rule = line(&app, app.below_bar(2));
    assert!(rule.contains("Response "), "{screen}");
    assert!(!rule.contains("201"), "line 1 on screen: {rule}");
    insta::assert_snapshot!("exchange_raw_top_80x24", screen);
    // Scrolled past line 1: the status joins the rule.
    let (x, y) = app.find_text("HTTP/1.1 201 Created");
    app.wheel(x, y, 3).settle();
    let rule = line(&app, app.below_bar(2));
    assert!(rule.contains("Response · 201"), "{rule}\n{}", app.screen());
    insta::assert_snapshot!("exchange_raw_scrolled_80x24", app.screen());
    // The request's brief view: read-only, folded, Copy = the shown bytes.
    app.act(Action::View(ViewCmd::Brief)).settle();
    let screen = app.screen();
    assert!(screen.contains("+4 User-Agent"), "{screen}");
    insta::assert_snapshot!("exchange_brief_80x24", screen);
    app.act(Action::Copy).settle();
    assert!(app.toast().contains("Copied"), "{}", app.toast());
}

// ---- the fold-list key -----------------------------------------------------------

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

/// `[ui] brief_fold_headers`: validated (a bad entry is a warning and means
/// the default), an array works too, hot-reloaded into the peek, listed in
/// Settings › Display.
#[test]
fn the_fold_list_key_validates_and_hot_reloads() {
    let c = load("[ui]\nbrief_fold_headers = \"Host, Ho*st\"\n");
    let w: Vec<&str> = c.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(
        w.iter()
            .any(|m| m.starts_with("[ui] brief_fold_headers: `Ho*st`")
                && m.ends_with("using the default list")),
        "{w:?}"
    );
    assert_eq!(
        c.settings.ui.fold_list(),
        hexe_core::http::brief::FoldList::default()
    );
    let c = load("[ui]\nbrief_fold_headers = [\"Cookie\", \"X-*\"]\n");
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert!(c.settings.ui.fold_list().folds(b"x-trace"));
    assert!(load("[ui]\nbrief_fold_headers = \"\"\n")
        .settings
        .ui
        .fold_list()
        .is_empty());
    // Hot reload: fold Cookie only.
    let mut app = app_at(80, 24);
    app.keys("v").settle();
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\nshell = \"lens\"\nbrief_fold_headers = \"Cookie\"\n",
        ))));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains(" Host: 127.0.0.1:9000"), "{screen}");
    assert!(screen.contains(" Server: BaseHTTP"), "{screen}");
    assert!(!screen.contains("+4 User-Agent"), "{screen}");
    // Settings lists it under Display as text.
    let s = crate::config::schema::SETTINGS
        .iter()
        .find(|s| s.is(&["ui"], "brief_fold_headers"))
        .unwrap_or_else(|| panic!("not in Settings"));
    assert!(matches!(s.kind, crate::config::schema::Kind::Str { .. }));
}

// ---- budgets -----------------------------------------------------------------------

/// A 10 MiB body and 100k rows: the peek lays out only the visible lines
/// (the viewer holds the first 256 KiB), so frames stay cheap.
#[test]
fn a_large_body_and_many_rows_stay_within_budget() {
    let mut all = super::rows(100_000);
    all[50_000].response_len = Some(10 * 1024 * 1024);
    let (_, mut p) = proxy_over(&all, 50_000, true);
    let mut body = String::from("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n");
    body.push_str(&"x".repeat(10 * 1024 * 1024));
    p.show_record_for_test(HistoryRecord {
        summary: all[50_000].clone(),
        request: HttpMessage::request(CART_REQUEST.as_bytes().to_vec()),
        response: Some(HttpMessage::response(body.into_bytes())),
        request_original: None,
    });
    let mut app = App::with_state(state_with(p), 160, 45);
    app.lens();
    app.keys("v").settle();
    let w = crate::testkit::cpu::Work::start();
    for _ in 0..20 {
        app.resize(160, 45).settle();
    }
    assert!(
        w.cpu() < Duration::from_secs(4),
        "20 frames took {:?} CPU",
        w.cpu()
    );
    assert!(app.screen().contains("xxxxxxxx"), "{}", app.screen());
}

// ---- UA2 (EDITOR-03): view switches follow the focused pane -----------------------

/// `View: hex` with the response focused shows the response as hex and
/// leaves the request alone; the response rule carries `raw  hex`, and a
/// chip switches the pane it sits on (focusing it) whichever is focused.
#[test]
fn view_switches_follow_the_focused_message_pane() {
    let mut app = app_at(121, 40);
    app.no_panel();
    app.keys("enter").settle();
    app.keys("tab").settle();
    let screen = app.screen();
    assert!(
        screen.contains("raw  decoded  pretty  hex"),
        "the response's chips: {screen}"
    );
    app.act(Action::View(ViewCmd::Hex)).settle();
    let screen = app.screen();
    assert!(
        screen.contains("00000000  48 54 54 50"),
        "the response as hex: {screen}"
    );
    assert!(
        screen.contains("POST /api/v1/cart HTTP/1.1"),
        "the request unchanged: {screen}"
    );
    insta::assert_snapshot!("ua2_exchange_response_hex_120x40", screen);
    // Brief is the request's view: said, nothing changes.
    app.act(Action::View(ViewCmd::Brief)).settle();
    assert_eq!(app.toast(), crate::tools::peek::RESPONSE_BRIEF_TOAST);
    assert!(app.screen().contains("00000000  48 54 54 50"));
    // The request's `hex` chip, clicked with the response focused.
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a) if **a == Action::Intercept(
            InterceptCmd::PaneView { response: false, view: ViewCmd::Hex }
        ))
    });
    app.click(x + 1, y).settle();
    let screen = app.screen();
    assert!(
        screen.contains("00000000  50 4f 53 54"),
        "request hex: {screen}"
    );
    assert!(
        screen.contains("━ ▸ Request"),
        "the chip focused it: {screen}"
    );
    // The response's `raw` chip.
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a) if **a == Action::Intercept(
            InterceptCmd::PaneView { response: true, view: ViewCmd::Raw }
        ))
    });
    app.click(x + 1, y).settle();
    let screen = app.screen();
    assert!(
        screen.contains("HTTP/1.1 201 Created"),
        "response raw: {screen}"
    );
    assert!(
        screen.contains("00000000  50 4f 53 54"),
        "request kept: {screen}"
    );
}

/// UA2 QA (tutorial): `message view is raw` reads the focused message
/// pane's view, and a `button:view.raw` anchor lights the request's chip,
/// not the response's drawn after it.
#[test]
fn the_tutorial_reads_the_focused_panes_view_and_anchors_the_requests_chip() {
    use crate::tutorial::anchor::{resolve, Anchor, Scene};
    let mut app = app_at(120, 40);
    app.keys("enter").settle();
    let facts = |app: &App| {
        app.state
            .tools
            .get(ToolId::Proxy.index())
            .map(|t| crate::tools::tutorial_facts_of(t.as_ref()))
            .and_then(|f| f.msg_view)
    };
    app.act(Action::View(ViewCmd::Brief)).settle();
    assert_eq!(facts(&app).as_deref(), Some("brief"));
    // The response focused: its view (raw), not the request's (brief).
    app.keys("tab").settle();
    assert_eq!(facts(&app).as_deref(), Some("raw"), "{}", app.screen());
    app.act(Action::View(ViewCmd::Hex)).settle();
    assert_eq!(facts(&app).as_deref(), Some("hex"));
    let anchor = Anchor::parse("button:view.raw").expect("anchor");
    let scene = Scene {
        screen: Rect::new(0, 0, 120, 40),
        ..Scene::default()
    };
    // As on main before UA2: the request's raw switch (the brief fold row,
    // drawn after its chip), never the response's `raw` chip.
    app.act(Action::View(ViewCmd::Brief)).settle();
    let lit = resolve(&anchor, app.hits(), &scene).expect("lit");
    let on = app
        .hits()
        .regions()
        .iter()
        .rev()
        .find(|(r, _)| *r == lit)
        .map(|(_, t)| t.clone());
    assert!(
        matches!(&on, Some(HitTarget::Button(a)) if **a == Action::Intercept(
            InterceptCmd::PaneView { response: false, view: ViewCmd::Raw }
        )),
        "{on:?} at {lit:?}\n{}",
        app.screen()
    );
}
