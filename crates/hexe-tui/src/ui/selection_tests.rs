//! E6: mouse selection in every message pane, through the real input path.
//!
//! Each test draws a frame, finds the text on screen inside the pane under
//! test, and drives press → drag → release through that frame's hit map
//! and the click tracker (the [`App`] driver: [`crate::app::process_event`],
//! as the event loop does), then `ctrl+c`, and asserts that what landed on
//! the clipboard is exactly the dragged text. Response panes are the point
//! (the user report); request panes are a sanity check.

use crate::action::Action;
use crate::app::AppState;
use crate::hit::HitTarget;
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::tools::tab::TabId;
use crate::tools::ToolId;

fn state() -> AppState {
    match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    }
}

/// Drags from `skip` cells into the first `text` inside pane `pane`, `dx`
/// cells right and `dy` rows down, copies, and returns the clipboard text.
fn drag_in(app: &mut App, pane: usize, text: &str, skip: u16, dx: u16, dy: u16) -> Option<String> {
    let (x, y) = app.find_text_in(text, pane);
    let from = (x + skip, y);
    app.drag_copy(from, (from.0 + dx, from.1 + dy))
}

/// Double-clicks, then triple-clicks, `skip` cells into `text` in `pane`;
/// returns what each copied.
fn dbl_triple(app: &mut App, pane: usize, text: &str, skip: u16) -> (String, String) {
    let (x, y) = app.find_text_in(text, pane);
    let copy = |app: &mut App| {
        app.keys("ctrl+c");
        app.state
            .clipboard
            .internal()
            .unwrap_or_default()
            .to_owned()
    };
    app.dbl(x + skip, y);
    let word = copy(app);
    app.triple(x + skip, y);
    let line = copy(app);
    (word, line)
}

// ---- Proxy › HTTP history --------------------------------------------------

/// History panes: 0 table, 1 request, 2 response.
const H_REQUEST: usize = 1;
const H_RESPONSE: usize = 2;

fn history() -> App {
    let mut s = state();
    s.proxy.history = Some(20);
    s.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    app
}

#[test]
fn history_response_drag_copies_the_dragged_text() {
    let mut app = history();
    // One line, then across a line break.
    let got = drag_in(&mut app, H_RESPONSE, "HTTP/1.1 200 OK", 0, 12, 0);
    assert_eq!(got.as_deref(), Some("HTTP/1.1 200"), "{}", app.screen());
    let got = drag_in(&mut app, H_RESPONSE, "HTTP/1.1 200 OK", 9, 3, 1);
    assert_eq!(got.as_deref(), Some("200 OK\r\nContent-Type"));
}

#[test]
fn history_request_drag_copies_the_dragged_text() {
    let mut app = history();
    // The selected row is #19 (newest first, playtest B3).
    let got = drag_in(&mut app, H_REQUEST, "GET /search?q=hexe", 4, 7, 0);
    assert_eq!(got.as_deref(), Some("/search"), "{}", app.screen());
}

#[test]
fn history_response_double_and_triple_click_keep_e1_semantics() {
    let mut app = history();
    let (word, line) = dbl_triple(&mut app, H_RESPONSE, "text/html", 1);
    assert_eq!(word, "text/html");
    assert_eq!(line, "Content-Type: text/html");
}

#[test]
fn history_response_drag_starting_on_a_border_chip_selects_nothing() {
    let mut app = history();
    // The `render` view chip on the Response rule.
    let (x, y) = app.find_text("hex  render");
    let chip = (x + 5, y);
    assert!(
        matches!(app.hits().hit(chip.0, chip.1), Some(HitTarget::Button(_))),
        "{}",
        app.screen()
    );
    let got = app.drag_copy(chip, (chip.0, chip.1 + 3));
    assert_eq!(got, None);
}

// ---- Proxy › Intercept (held response) -------------------------------------

#[test]
fn intercept_held_response_drag_copies_the_dragged_text() {
    let s = crate::tools::proxy::intercept_tests::held_response_state("hello world");
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    // Intercept panes: 0 message, 1 queue.
    let got = drag_in(&mut app, 0, "hello world", 0, 5, 0);
    assert_eq!(got.as_deref(), Some("hello"), "{}", app.screen());
    let (word, line) = dbl_triple(&mut app, 0, "text/plain", 1);
    assert_eq!(word, "text/plain");
    assert_eq!(line, "Content-Type: text/plain");
}

/// Dragging past the bottom edge of a message pane scrolls it a row per
/// drag event and the selection follows into the scrolled-in text.
#[test]
fn drag_past_the_bottom_edge_scrolls_and_extends() {
    let body: String = (0..80).map(|i| format!("line {i:02}\n")).collect();
    let s = crate::tools::proxy::intercept_tests::held_response_state(&body);
    let mut app = App::with_state(s, 80, 24);
    app.settle();
    assert!(!app.screen().contains("line 40"), "{}", app.screen());
    let from = app.find_text_in("line 00", 0);
    // 40 drag events just below the pane.
    let (_, _, _, bottom) = pane_rect(&app, 0);
    app.drag_repeat(from, (from.0, bottom + 1), 40);
    let screen = app.screen();
    assert!(screen.contains("line 40"), "scrolled: {screen}");
    app.keys("ctrl+c");
    let copied = app
        .state
        .clipboard
        .internal()
        .unwrap_or_default()
        .to_owned();
    assert!(copied.starts_with("line 00\nline 01\n"), "{copied:?}");
    assert!(copied.contains("line 40\n"), "{copied:?}");
}

/// `(x, y, right, bottom)` of pane `pane`'s hit region in the active tool.
fn pane_rect(app: &App, pane: usize) -> (u16, u16, u16, u16) {
    let tool = app.state.active;
    let want = HitTarget::Pane { tool, pane };
    let (w, h) = app.size();
    let mut cells = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
    let cells: Vec<(u16, u16)> = cells
        .by_ref()
        .filter(|&(x, y)| app.hits().hit(x, y) == Some(&want))
        .collect();
    let min_x = cells.iter().map(|c| c.0).min().unwrap_or(0);
    let min_y = cells.iter().map(|c| c.1).min().unwrap_or(0);
    let max_x = cells.iter().map(|c| c.0).max().unwrap_or(0);
    let max_y = cells.iter().map(|c| c.1).max().unwrap_or(0);
    (min_x, min_y, max_x, max_y)
}

// ---- Recast -------------------------------------------------------------

/// Recast panes: 0 request, 1 response.
fn recast() -> App {
    let mut s = state();
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tab_with_response());
    s.apply(Action::SwitchToRecast);
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    app
}

#[tokio::test]
async fn recast_response_drag_copies_the_dragged_text() {
    let mut app = recast();
    let got = drag_in(&mut app, 1, "{\"ok\":true", 0, 10, 0);
    assert_eq!(got.as_deref(), Some("{\"ok\":true"), "{}", app.screen());
    let got = drag_in(&mut app, 1, "HTTP/1.1 200 OK", 9, 3, 1);
    assert_eq!(got.as_deref(), Some("200 OK\r\nContent-Type"));
    let (word, line) = dbl_triple(&mut app, 1, "application/json", 1);
    assert_eq!(word, "application/json");
    assert_eq!(line, "Content-Type: application/json");
}

#[tokio::test]
async fn recast_request_drag_copies_the_dragged_text() {
    let mut app = recast();
    let got = drag_in(&mut app, 0, "POST /api/login", 5, 10, 0);
    assert_eq!(got.as_deref(), Some("/api/login"), "{}", app.screen());
}

// ---- Logger ---------------------------------------------------------------

/// Logger panes: 0 log, 1 request, 2 response.
fn logger() -> App {
    let mut app = App::with_state(crate::tools::logger::tests::one_selected_state(), 120, 40);
    app.settle();
    app
}

#[test]
fn logger_response_drag_copies_the_dragged_text() {
    let mut app = logger();
    let got = drag_in(&mut app, 2, "HTTP/1.1 200 OK", 9, 3, 0);
    assert_eq!(got.as_deref(), Some("200"), "{}", app.screen());
    let (word, line) = dbl_triple(&mut app, 2, "text/html", 1);
    assert_eq!(word, "text/html");
    assert_eq!(line, "Content-Type: text/html");
}

#[test]
fn logger_request_drag_copies_the_dragged_text() {
    let mut app = logger();
    let got = drag_in(&mut app, 1, "User-Agent: hexe-test", 12, 4, 0);
    assert_eq!(got.as_deref(), Some("hexe"), "{}", app.screen());
}

// ---- Ritual › Results ---------------------------------------------------

/// Ritual Results panes: 0 table, 1 request, 2 response.
fn ritual() -> App {
    let mut app = App::sized(120, 40);
    app.install(Box::new(
        crate::tools::ritual::tests::results_with_response(),
    ));
    app.act(Action::SelectTab(TabId(3)));
    app.settle();
    app
}

#[test]
fn ritual_results_response_drag_copies_the_dragged_text() {
    let mut app = ritual();
    let got = drag_in(&mut app, 2, "Welcome admin", 0, 7, 0);
    assert_eq!(got.as_deref(), Some("Welcome"), "{}", app.screen());
    let (word, line) = dbl_triple(&mut app, 2, "text/plain", 1);
    assert_eq!(word, "text/plain");
    assert_eq!(line, "Content-Type: text/plain");
}

#[test]
fn ritual_results_request_drag_copies_the_dragged_text() {
    let mut app = ritual();
    let got = drag_in(&mut app, 1, "POST /login?q=abc", 5, 6, 0);
    assert_eq!(got.as_deref(), Some("/login"), "{}", app.screen());
}

// ---- Oracle › HTTP detail -------------------------------------------

/// Oracle panes: 0 table, 1 detail.
#[test]
fn oracle_http_detail_drag_copies_request_and_response_text() {
    let mut app = crate::tools::oracle::tests::http_detail_app(120, 40);
    let got = drag_in(&mut app, 1, "User-Agent: curl/8.5.0", 12, 4, 0);
    assert_eq!(got.as_deref(), Some("curl"), "{}", app.screen());
    // The Response part.
    let (x, y) = app.find_text(" Response ");
    app.click(x + 1, y);
    let got = drag_in(&mut app, 1, "<html><head>", 0, 6, 0);
    assert_eq!(got.as_deref(), Some("<html>"), "{}", app.screen());
    let (word, line) = dbl_triple(&mut app, 1, "Server: oast.fun", 9);
    assert_eq!(word, "oast.fun");
    assert_eq!(line, "Server: oast.fun");
}

// ---- Proxy › WebSockets ----------------------------------------------------

#[test]
fn websockets_message_drag_copies_the_dragged_text() {
    let s = crate::tools::proxy::websockets_tests::shown_state();
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    // The message pane shows under the table on `v` (shell.md L8 Sockets).
    app.keys("v");
    // WebSockets panes: 0 table, 1 message.
    let got = drag_in(&mut app, 1, "\"text\":\"hi there\"", 8, 8, 0);
    assert_eq!(got.as_deref(), Some("hi there"), "{}", app.screen());
}

// ---- Findings › evidence viewer -------------------------------------------

/// Findings panes: 0 list, 1 detail, 2 viewer; `response`: the
/// exchange's response side is shown.
fn findings(response: bool) -> App {
    let s = crate::tools::findings::tests::evidence_state(response);
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    app
}

#[test]
fn findings_evidence_drag_copies_request_and_response_text() {
    let mut app = findings(false);
    let got = drag_in(&mut app, 2, "user=admin'--", 5, 5, 0);
    assert_eq!(got.as_deref(), Some("admin"), "{}", app.screen());
    let mut app = findings(true);
    let got = drag_in(&mut app, 2, "SQLSTATE[42000]", 0, 8, 0);
    assert_eq!(got.as_deref(), Some("SQLSTATE"), "{}", app.screen());
}

#[test]
fn findings_evidence_double_and_triple_click_keep_e1_semantics() {
    let mut app = findings(false);
    let (word, line) = dbl_triple(&mut app, 2, "Host: api.shop.test", 7);
    assert_eq!(word, "api.shop.test");
    assert_eq!(line, "Host: api.shop.test");
}

// ---- Scry › diffs ------------------------------------------------------

#[test]
fn scry_diff_panes_drag_copies_the_dragged_text() {
    use crate::tools::scry::{DIFF1, DIFF2};
    use crate::tools::{AppRequest, CompareSource};
    use hexe_core::http::HttpMessage;
    let mut app = App::sized(120, 40);
    app.act(Action::SelectTab(TabId(7)));
    for (text, label) in [
        ("GET /left HTTP/1.1\r\nHost: one.test\r\n\r\n", "a"),
        ("GET /right HTTP/1.1\r\nHost: two.test\r\n\r\n", "b"),
    ] {
        app.request(AppRequest::SendToScry(CompareSource {
            bytes: HttpMessage::request(text.as_bytes().to_vec()),
            label: label.into(),
            origin: None,
            pasted: false,
        }));
    }
    app.keys("alt+w");
    let got = drag_in(&mut app, DIFF1, "Host: one.test", 6, 8, 0);
    assert_eq!(got.as_deref(), Some("one.test"), "{}", app.screen());
    let got = drag_in(&mut app, DIFF2, "Host: two.test", 6, 8, 0);
    assert_eq!(got.as_deref(), Some("two.test"), "{}", app.screen());
}

// ---- snapshots ------------------------------------------------------------

/// Rows `ys` of a styled dump (see [`crate::testkit::style`]), each with
/// its run line.
fn rows_of(styled: &str, ys: std::ops::Range<u16>) -> String {
    let mut out = String::new();
    let mut lines = styled.lines().peekable();
    let mut y = 0u16;
    while let Some(line) = lines.next() {
        let runs = if lines.peek().is_some_and(|n| n.starts_with("    · ")) {
            lines.next()
        } else {
            None
        };
        if ys.contains(&y) {
            out.push_str(&format!("{y:>2}| {line}\n"));
            if let Some(r) = runs {
                out.push_str(r);
                out.push('\n');
            }
        }
        y = y.saturating_add(1);
    }
    out
}

/// A drag selection in the Proxy history Response pane at 80×24, as the
/// theme paints it (`selection` over the dragged cells).
#[test]
fn snapshot_raw_response_selection_80x24() {
    let mut s = state();
    s.proxy.history = Some(20);
    s.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    let mut app = App::with_state(s, 80, 24);
    app.settle();
    // One column at 80 cells: open the exchange for its response pane.
    app.keys("enter");
    let (x, y) = app.find_text_in("HTTP/1.1 200 OK", H_RESPONSE);
    app.drag((x + 9, y), (x + 12, y + 1));
    let (_, top, _, bottom) = pane_rect(&app, H_RESPONSE);
    let styled = rows_of(&app.styled(), top..bottom + 1);
    assert!(styled.contains("selection"), "{styled}");
    insta::assert_snapshot!("e6_raw_response_selection_80x24", styled);
}

// ---- Render view (text output) --------------------------------------------

use std::sync::Arc;

use hexe_core::render::{
    Category, PixelPage, RenderOutput, Rendered, StyledText, TextLine, TextStyle, TEXT_ID,
};

/// A text render of `lines` (no notices).
fn text_render(category: Category, renderer: &'static str, lines: &[&str]) -> Arc<Rendered> {
    let mut text = StyledText::default();
    for l in lines {
        let mut t = TextLine::default();
        t.push(l, TextStyle::Plain);
        text.lines.push(t);
    }
    Arc::new(Rendered {
        category,
        renderer,
        renderer_name: "Decoded body",
        output: RenderOutput::Text(text),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![(TEXT_ID, "Decoded body")],
        decoded_len: 0,
        width: None,
    })
}

/// A 4×2 picture render.
fn picture_render() -> Arc<Rendered> {
    Arc::new(Rendered {
        category: Category::RasterImage,
        renderer: "image",
        renderer_name: "Image",
        output: RenderOutput::Pixels(PixelPage {
            id: 7,
            width: 4,
            height: 2,
            rgba: vec![200; 4 * 2 * 4],
            format: "PNG",
            source: (4, 2),
            text_not_drawn: false,
            page: None,
        }),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![("image", "Image"), (TEXT_ID, "Decoded body")],
        decoded_len: 0,
        width: None,
    })
}

fn history_rendering(r: Arc<Rendered>, w: u16, h: u16) -> App {
    let s = crate::tools::proxy::tests::rendering_state(r);
    let mut app = App::with_state(s, w, h);
    app.settle();
    if w < 100 {
        // One column: the exchange opens to show request │ response.
        app.keys("enter");
    }
    app
}

/// The decoded body and the notices above it select by drag; Copy
/// copies the text as displayed, lines joined with `\n`.
#[test]
fn render_text_and_notices_drag_copies_the_displayed_text() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    let got = drag_in(&mut app, H_RESPONSE, "<h1>Welcome</h1>", 4, 7, 0);
    assert_eq!(got.as_deref(), Some("Welcome"), "{}", app.screen());
    let got = drag_in(&mut app, H_RESPONSE, "<title>Login</title>", 7, 4, 1);
    assert_eq!(got.as_deref(), Some("Login</title>\n<h1>Welcome"));
    // Across a wrapped notice: the copy is the line, without the wrap.
    // A notice long enough to wrap in the 80-cell exchange's Response pane.
    let mut long = crate::render_view::two_notices();
    long.notes[1] = "Decoding stopped: corrupt gzip stream at byte 4096 of 9000 bytes".into();
    let mut narrow = history_rendering(Arc::new(long), 80, 24);
    let (x, y) = narrow.find_text_in("Decoding stopped", H_RESPONSE);
    let screen = narrow.screen();
    // The notice wraps after `stream`; the drag ends two cells into the
    // next row (`at`), joined by the space the wrap took, never a break.
    let got = narrow.drag_copy((x, y), (x, y + 1));
    assert_eq!(
        got.as_deref(),
        Some("Decoding stopped: corrupt gzip stream at"),
        "{screen}"
    );
    let got = drag_in(&mut app, H_RESPONSE, "Decoding stopped", 0, 8, 0);
    assert_eq!(got.as_deref(), Some("Decoding"));
    // A press alone selects nothing: Copy says so and copies nothing (not
    // the hidden editor's selection either).
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.state.clipboard = crate::clipboard::Clipboard::default();
    app.click(x, y);
    app.keys("ctrl+c");
    assert_eq!(app.state.clipboard.internal(), None);
    assert!(
        app.toast().starts_with("Nothing selected"),
        "{}",
        app.toast()
    );
}

#[test]
fn render_text_double_and_triple_click_select_word_and_line() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    let (word, line) = dbl_triple(&mut app, H_RESPONSE, "<h1>Welcome</h1>", 6);
    assert_eq!(word, "Welcome");
    assert_eq!(line, "<h1>Welcome</h1>");
}

/// A hex dump copies as shown (offsets, hex and the ASCII column), not
/// as the bytes: the Raw view copies bytes.
#[test]
fn render_hex_dump_copies_the_dump_as_shown() {
    let r = text_render(
        Category::Other,
        "hex",
        &[
            "00000000  48 54 54 50 2f 31 2e 31  |HTTP/1.1|",
            "00000008  20 32 30 30 20 4f 4b 0d  | 200 OK.|",
        ],
    );
    let mut app = history_rendering(r, 120, 40);
    let got = drag_in(&mut app, H_RESPONSE, "48 54 54 50", 0, 11, 0);
    assert_eq!(got.as_deref(), Some("48 54 54 50"), "{}", app.screen());
    app.keys("ctrl+a ctrl+c");
    assert_eq!(
        app.state.clipboard.internal(),
        Some(
            "00000000  48 54 54 50 2f 31 2e 31  |HTTP/1.1|\n\
             00000008  20 32 30 30 20 4f 4b 0d  | 200 OK.|"
        )
    );
}

/// Right-click → Copy in the Render view copies its selection (the menu
/// is the Render view's own, not the hidden editor's).
#[test]
fn render_menu_copy_copies_the_selection() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.drag((x + 4, y), (x + 11, y));
    app.state.clipboard = crate::clipboard::Clipboard::default();
    app.right_click(x + 5, y);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu:\n{}", app.screen());
    };
    assert!(m.item(&Action::Copy).is_some_and(|i| i.disabled.is_none()));
    click_menu(&mut app, &Action::Copy);
    assert_eq!(app.state.clipboard.internal(), Some("Welcome"));
}

/// Pictures have no text: a drag over one selects nothing, breaks nothing.
#[test]
fn render_picture_drag_selects_nothing() {
    let mut app = history_rendering(picture_render(), 120, 40);
    let (x, y, right, bottom) = pane_rect(&app, H_RESPONSE);
    let got = app.drag_copy((x + 3, y + 3), (right - 2, bottom - 2));
    assert_eq!(got, None);
    let got = app.drag_copy((x + 3, y + 3), (x + 3, bottom + 2));
    assert_eq!(got, None);
    assert!(app.screen().contains("PNG"), "{}", app.screen());
}

/// Past the bottom edge the Render view scrolls a row per drag event and
/// the selection follows.
#[test]
fn render_drag_past_the_bottom_edge_scrolls_and_extends() {
    let lines: Vec<String> = (0..80).map(|i| format!("row {i:02}")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut app = history_rendering(text_render(Category::Other, TEXT_ID, &refs), 80, 24);
    assert!(!app.screen().contains("row 40"));
    let from = app.find_text_in("row 00", H_RESPONSE);
    let (_, _, _, bottom) = pane_rect(&app, H_RESPONSE);
    app.drag_repeat(from, (from.0, bottom + 1), 40);
    assert!(app.screen().contains("row 40"), "{}", app.screen());
    app.keys("ctrl+c");
    let copied = app
        .state
        .clipboard
        .internal()
        .unwrap_or_default()
        .to_owned();
    assert!(copied.starts_with("row 00\nrow 01\n"), "{copied:?}");
    assert!(copied.contains("row 40\n"), "{copied:?}");
}

/// A drag held still below the Render view keeps scrolling on the app's
/// timer (one row per 50 ms) and stops when released.
#[test]
fn render_drag_held_past_the_edge_keeps_scrolling() {
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let lines: Vec<String> = (0..80).map(|i| format!("row {i:02}")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut app = history_rendering(text_render(Category::Other, TEXT_ID, &refs), 80, 24);
    let from = app.find_text_in("row 00", H_RESPONSE);
    let (_, _, _, bottom) = pane_rect(&app, H_RESPONSE);
    let mouse = |kind, (column, row): (u16, u16)| {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    let below = (from.0, bottom + 1);
    app.event(mouse(MouseEventKind::Down(MouseButton::Left), from));
    app.event(mouse(MouseEventKind::Drag(MouseButton::Left), below));
    // Nineteen rows show (the opened exchange at 80×24); the drag event
    // itself scrolled one.
    assert!(app.screen().contains("row 19"), "{}", app.screen());
    assert!(!app.screen().contains("row 20"), "{}", app.screen());
    // One more row per 50 ms held there.
    for _ in 0..20 {
        app.tick(50);
    }
    let screen = app.screen();
    assert!(
        screen.contains("row 39") && !screen.contains("row 40"),
        "{screen}"
    );
    app.event(mouse(MouseEventKind::Up(MouseButton::Left), below));
    let shown = app.screen();
    app.tick(500);
    assert_eq!(app.screen(), shown, "released: no more scrolling");
    app.keys("ctrl+c");
    let copied = app
        .state
        .clipboard
        .internal()
        .unwrap_or_default()
        .to_owned();
    assert!(copied.starts_with("row 00\n"), "{copied:?}");
    assert!(copied.ends_with("row 38\n"), "{copied:?}");
}

#[tokio::test]
async fn render_text_drag_in_recast_copies_the_displayed_text() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut s = state();
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tab_rendering(r));
    s.apply(Action::SwitchToRecast);
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    let got = drag_in(&mut app, 1, "<h1>Welcome</h1>", 4, 7, 0);
    assert_eq!(got.as_deref(), Some("Welcome"), "{}", app.screen());
}

#[test]
fn render_text_drag_in_oracle_copies_the_displayed_text() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = crate::tools::oracle::tests::http_rendering_app(r, 120, 40);
    let got = drag_in(&mut app, 1, "<h1>Welcome</h1>", 4, 7, 0);
    assert_eq!(got.as_deref(), Some("Welcome"), "{}", app.screen());
}

/// A drag selection in the Render view at 80×24.
#[test]
fn snapshot_render_selection_80x24() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 80, 24);
    // From a notice across its wrap (the body is below the fold here).
    let (x, y) = app.find_text_in("Decoding stopped", H_RESPONSE);
    app.drag((x, y), (x, y + 1));
    let (_, top, _, bottom) = pane_rect(&app, H_RESPONSE);
    let styled = rows_of(&app.styled(), top..bottom + 1);
    assert!(styled.contains("selection"), "{styled}");
    insta::assert_snapshot!("e6_render_selection_80x24", styled);
}

// ---- QA E6: Select all, menu, border status, sizes, glyphs ----------------

/// `r` with a `⚠` notice above its output.
fn with_notice(r: &Arc<Rendered>) -> Arc<Rendered> {
    let mut r = (**r).clone();
    r.notes = vec!["Content-Type says text/html; the bytes look like a picture".into()];
    Arc::new(r)
}

/// What `ctrl+c` put on hexe's clipboard (cleared first).
fn copy_now(app: &mut App) -> Option<String> {
    app.state.clipboard = crate::clipboard::Clipboard::default();
    app.keys("ctrl+c");
    app.state.clipboard.internal().map(str::to_owned)
}

/// The bottom border row of pane `pane`, as on screen.
fn bottom_border(app: &App, pane: usize) -> String {
    let (_, _, _, bottom) = pane_rect(app, pane);
    app.screen()
        .lines()
        .nth(usize::from(bottom))
        .unwrap_or_default()
        .to_owned()
}

/// UX E6 request 1: Select all takes the body, never the notices above.
#[test]
fn render_select_all_takes_the_body_not_the_notices() {
    const BODY: &str = "<!doctype html>\n<title>Login</title>\n<h1>Welcome</h1>";
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    // Focus the Render view (a press selects nothing).
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.click(x, y);
    app.keys("ctrl+a");
    assert_eq!(copy_now(&mut app).as_deref(), Some(BODY));
    // The menu's Select all does the same.
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.click(x, y);
    assert_eq!(copy_now(&mut app), None);
    app.right_click(x, y);
    click_menu(&mut app, &Action::SelectAll);
    assert_eq!(copy_now(&mut app).as_deref(), Some(BODY));
}

/// UX E6 request 1: a picture (with a notice) selects nothing on `Ctrl+A`.
#[test]
fn render_select_all_on_a_picture_selects_nothing() {
    let mut app = history_rendering(with_notice(&picture_render()), 120, 40);
    let (x, y, _, _) = pane_rect(&app, H_RESPONSE);
    app.click(x + 3, y + 3);
    app.keys("ctrl+a");
    assert_eq!(copy_now(&mut app), None);
    assert!(
        app.toast().starts_with("Nothing selected"),
        "{}",
        app.toast()
    );
    app.right_click(x + 3, y + 3);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu:\n{}", app.screen());
    };
    assert!(m
        .item(&Action::SelectAll)
        .is_some_and(|i| i.disabled.is_some()));
}

/// UX E6 request 2: the Render menu keeps the editor's message group
/// first, in the editor's order.
#[test]
fn render_menu_order_is_send_group_copy_select_all_then_view() {
    use crate::action::FindingsCmd;
    use crate::menu::Entry;
    use crate::render_view::RenderCmd;
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.right_click(x, y);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu:\n{}", app.screen());
    };
    let got: Vec<Option<Action>> = m
        .entries()
        .iter()
        .map(|e| match e {
            Entry::Item(i) => Some(i.action.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        got,
        vec![
            Some(Action::SendToRecast),
            Some(Action::SendToRitual),
            Some(Action::SendToTransmuter),
            Some(Action::SendToScry),
            // The app adds the Findings pair after the send group, as in Raw.
            Some(Action::Findings(FindingsCmd::CreateFrom)),
            Some(Action::Findings(FindingsCmd::AddEvidence)),
            None,
            Some(Action::Copy),
            Some(Action::SelectAll),
            None,
            Some(Action::Render(RenderCmd::ShowRaw)),
            Some(Action::Render(RenderCmd::Cycle)),
        ]
    );
    for a in [Action::SendToTransmuter, Action::SendToScry] {
        assert!(m.item(&a).is_some_and(|i| i.disabled.is_none()), "{a:?}");
    }
}

/// UX E6 request 2: Send to Transmuter from the Render view takes the
/// rendered selection, else the response bytes (never "nothing to send").
#[test]
fn render_send_to_transmuter_takes_the_selection_else_the_response() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.drag((x + 4, y), (x + 11, y));
    app.act(Action::SendToTransmuter);
    assert!(
        app.toast().starts_with("Sent 7 B to Transmuter"),
        "{}",
        app.toast()
    );
    // A press clears the selection: the whole response goes.
    let mut app = history_rendering(Arc::new(crate::render_view::two_notices()), 120, 40);
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.click(x, y);
    app.act(Action::SendToTransmuter);
    let toast = app.toast();
    assert!(
        toast.starts_with("Sent ") && !toast.starts_with("Sent 7 B"),
        "{toast}"
    );
}

/// UX E6 request 2: Send to Scry from the Render view takes the
/// rendered selection.
#[test]
fn render_send_to_scry_takes_the_selection() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.drag((x + 4, y), (x + 11, y));
    app.act(Action::SendToScry);
    app.act(Action::SelectTab(ToolId::Scry.tab()));
    let screen = app.screen();
    assert!(screen.contains("Response · selection"), "{screen}");
    assert!(screen.contains("Welcome"), "{screen}");
}

/// UX E6 request 4 and fold 5: `N ch sel` on the Render bottom border,
/// and the copy toast counts what is shown.
#[test]
fn render_border_shows_ch_sel_and_copy_says_as_shown() {
    // ST0.a: lens differs — a Render-view selection shows no `N ch sel` count anywhere (classic draws it on the bottom border)
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    app.classic();
    assert!(
        !bottom_border(&app, H_RESPONSE).contains("ch sel"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text_in("<title>Login</title>", H_RESPONSE);
    app.drag((x + 7, y), (x + 11, y + 1));
    // `Login</title>\n<h1>Welcome` is 13 + 1 + 11 characters.
    let border = bottom_border(&app, H_RESPONSE);
    assert!(border.contains(" 25 ch sel "), "{border}");
    assert_eq!(
        copy_now(&mut app).as_deref(),
        Some("Login</title>\n<h1>Welcome")
    );
    // The test clipboard is hexe's own; a 25 ch toast is too long for the
    // `· hexe clipboard only` suffix (44 cells), a 7 ch one fits.
    assert_eq!(app.toast(), "Copied to hexe clipboard only");
    let (wx, wy) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.drag((wx + 4, wy), (wx + 11, wy));
    assert_eq!(copy_now(&mut app).as_deref(), Some("Welcome"));
    assert_eq!(app.toast(), "Copied 7 ch (as shown) · hexe clipboard only");
    // With a system clipboard the toast is the count alone.
    let (text, _) = crate::clipboard::Copied::System.toast("Copied", "25 ch (as shown)");
    assert_eq!(text, "Copied 25 ch (as shown)");
    // A press clears it, and the border with it.
    app.click(x, y);
    assert!(
        !bottom_border(&app, H_RESPONSE).contains("ch sel"),
        "{}",
        app.screen()
    );
}

/// No panic at 0×0, 1×1, or on resizes while a Render selection is active
/// (stale text area from the last frame), and Copy still works after.
#[test]
fn render_selection_survives_tiny_sizes_and_resizes() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = history_rendering(r, 120, 40);
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.drag((x + 4, y), (x + 11, y));
    for (w, h) in [(0, 0), (1, 1), (2, 3), (41, 7), (80, 24), (0, 0), (120, 40)] {
        app.resize(w, h);
        // Pointer input against whatever the last frame recorded.
        app.drag_repeat((x + 4, y), (x + 11, y + 50), 3);
        app.drag_repeat((0, 0), (u16::MAX, u16::MAX), 3);
        app.drag_repeat((u16::MAX, u16::MAX), (0, 0), 3);
        app.keys("ctrl+a");
        app.tick(60);
        app.keys("ctrl+c");
    }
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", H_RESPONSE);
    app.drag((x + 4, y), (x + 11, y));
    assert_eq!(copy_now(&mut app).as_deref(), Some("Welcome"));
}

/// Copy equals what is on screen with wide glyphs (CJK), escapes the
/// renderer shows as text (`\x1b`, `\u{202e}`) and soft wraps.
#[test]
fn render_copy_matches_the_screen_with_wide_glyphs_escapes_and_wraps() {
    let long = format!("日本語テキスト {} end", "ab".repeat(40));
    let r = text_render(
        Category::Other,
        TEXT_ID,
        &["pre \\x1b[31m red \\u{202e} rtl", "日本語 x 中文 y", &long],
    );
    let mut app = history_rendering(r, 80, 24);
    // From `red` across the escape to past `rtl`.
    let (x, y) = app.find_text_in("red \\u", H_RESPONSE);
    let got = app.drag_copy((x, y), (x + 16, y));
    assert_eq!(
        got.as_deref(),
        Some("red \\u{202e} rtl"),
        "{}",
        app.screen()
    );
    // From `x` after three wide glyphs to past `y` after two more.
    let (x, y) = app.find_text_in("x 中文 y", H_RESPONSE);
    let got = app.drag_copy((x, y), (x + 8, y));
    assert_eq!(got.as_deref(), Some("x 中文 y"), "{}", app.screen());
    // The second cell of a wide glyph is that glyph.
    let (x, y) = app.find_text_in("中文 y", H_RESPONSE);
    let got = app.drag_copy((x + 1, y), (x + 3, y));
    assert_eq!(got.as_deref(), Some("中"), "{}", app.screen());
    // A soft-wrapped line copies without the wrap.
    app.keys("ctrl+a");
    let all = copy_now(&mut app).unwrap_or_default();
    assert!(all.ends_with(&long), "{all:?}");
    assert_eq!(all.lines().count(), 3, "{all:?}");
}

/// Every visible row copies exactly as shown: a press at a row's first
/// cell dragged to the next row's first cell takes that row's text (hex
/// dumps, CJK, emoji with skin tones, soft wraps).
#[test]
fn render_row_copies_equal_the_screen_rows() {
    let rows = [
        "00000000  e6 97 a5 e6 9c ac 1b 5b  |.......[|",
        "日本語のテキストと English mixed 中文 and more text to wrap around the edge",
        "thumbs 👍🏽 up · flag 🇩🇪 · end",
        "last",
    ];
    let mut app = history_rendering(text_render(Category::Other, TEXT_ID, &rows), 80, 24);
    let (left, top, right, bottom) = pane_rect(&app, H_RESPONSE);
    let screen = app.screen();
    // Text starts at the pane's left edge (no border or padding under the
    // lens), below the rule and the header.
    let x0 = left;
    let mut checked = 0;
    for y in top + 2..bottom - 1 {
        let line = screen.lines().nth(usize::from(y)).unwrap_or_default();
        let mut w = 0usize;
        let mut shown = String::new();
        for c in line.chars() {
            if w >= usize::from(x0) && w < usize::from(right) {
                shown.push(c);
            }
            w += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        }
        let shown = shown.trim_end().to_owned();
        if shown.is_empty() {
            continue;
        }
        let got = app.drag_copy((x0, y), (x0, y + 1)).unwrap_or_default();
        assert_eq!(got.trim_end(), shown, "row {y}:\n{screen}");
        checked += 1;
    }
    assert!(checked >= 4, "{screen}");
}

/// Clicks the open root menu's row for `action`.
fn click_menu(app: &mut App, action: &Action) {
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu:\n{}", app.screen());
    };
    let Some(row) = m
        .entries()
        .iter()
        .position(|e| matches!(e, crate::menu::Entry::Item(i) if i.action == *action))
    else {
        panic!("no {action:?} in the menu:\n{}", app.screen());
    };
    let at = app.find(|t| *t == HitTarget::MenuRow { level: 0, row });
    app.click(at.0, at.1);
}

/// The open menu's actions in order (`None` for a separator).
fn menu_actions(app: &App) -> Vec<Option<Action>> {
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu:\n{}", app.screen());
    };
    m.entries()
        .iter()
        .map(|e| match e {
            crate::menu::Entry::Item(i) => Some(i.action.clone()),
            _ => None,
        })
        .collect()
}

/// The Render menu after the host's send items.
fn render_menu_tail() -> Vec<Option<Action>> {
    use crate::action::FindingsCmd;
    use crate::render_view::RenderCmd;
    vec![
        Some(Action::SendToTransmuter),
        Some(Action::SendToScry),
        // The app adds the Findings pair after the send group, as in Raw.
        Some(Action::Findings(FindingsCmd::CreateFrom)),
        Some(Action::Findings(FindingsCmd::AddEvidence)),
        None,
        Some(Action::Copy),
        Some(Action::SelectAll),
        None,
        Some(Action::Render(RenderCmd::ShowRaw)),
        Some(Action::Render(RenderCmd::Cycle)),
    ]
}

/// UX E6 request 2 in Recast: the same message group, and Send to
/// Transmuter takes the rendered selection.
#[tokio::test]
async fn render_menu_and_send_to_transmuter_in_recast() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut s = state();
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tab_rendering(r));
    s.apply(Action::SwitchToRecast);
    let mut app = App::with_state(s, 120, 40);
    app.settle();
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", 1);
    app.drag((x + 4, y), (x + 11, y));
    app.right_click(x + 5, y);
    let mut want = vec![Some(Action::SendToRecast), Some(Action::SendToRitual)];
    want.extend(render_menu_tail());
    assert_eq!(menu_actions(&app), want);
    app.keys("escape");
    app.act(Action::SendToTransmuter);
    assert!(
        app.toast().starts_with("Sent 7 B to Transmuter"),
        "{}",
        app.toast()
    );
}

/// UX E6 request 2 in Oracle: it sends to Recast only, then the
/// same group.
#[test]
fn render_menu_in_oracle() {
    let r = Arc::new(crate::render_view::two_notices());
    let mut app = crate::tools::oracle::tests::http_rendering_app(r, 120, 40);
    let (x, y) = app.find_text_in("<h1>Welcome</h1>", 1);
    app.right_click(x, y);
    let mut want = vec![Some(Action::SendToRecast)];
    want.extend(render_menu_tail());
    assert_eq!(menu_actions(&app), want);
}
