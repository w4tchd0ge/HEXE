//! U4 in Recast (lens shell): the request's view switch `brief  raw  hex`
//! with the brief view read-only (an edit switches to raw, never applied),
//! and the response rule's header correction (`Response · 97 B · 87 ms`,
//! the status only while line 1 is off screen).

use super::*;
use crate::action::ViewCmd;

fn lens_app() -> App {
    let mut app = App::with_state(app_with(tab_with_response()), 80, 24);
    app.lens();
    app
}

fn request_bytes(app: &App) -> Vec<u8> {
    app.state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.focused_editor())
        .map(|f| f.editor.message().as_bytes().to_vec())
        .unwrap_or_default()
}

/// The response rule carries size and time, no status: line 1 shows it.
#[tokio::test]
async fn the_response_rule_does_not_repeat_the_status() {
    let app = lens_app();
    let screen = app.screen();
    let rule = screen.lines().nth(3).unwrap_or_default();
    // Row 3 (under the Q2 action bar). 39 cells: the time gives way first
    // (mock 5 drops it too).
    assert!(rule.contains("─ Response ─"), "{screen}");
    assert!(screen.contains("97 B"), "{screen}");
    assert!(!rule.contains("200 OK"), "{rule}");
    assert!(screen.contains("HTTP/1.1 200 OK"), "{screen}");
    assert!(rule.contains("brief  raw  pretty  hex"), "{rule}");
    insta::assert_snapshot!("recast_lens_rules_80x24", screen);
}

/// Brief is a read-only view: typing switches to raw with a toast and the
/// key is not applied; the bytes never change; Copy takes the shown bytes.
#[tokio::test]
async fn brief_is_read_only_and_typing_switches_to_raw() {
    let mut app = lens_app();
    let before = request_bytes(&app);
    assert!(!before.is_empty());
    app.act(Action::View(ViewCmd::Brief)).settle();
    let screen = app.screen();
    assert!(
        screen.contains("+1 Content-Length"),
        "the fold line:\n{screen}"
    );
    insta::assert_snapshot!("recast_lens_brief_80x24", screen);
    app.act(Action::Copy).settle();
    assert!(app.toast().contains("Copied"), "{}", app.toast());
    app.type_text("x");
    assert_eq!(app.toast(), BRIEF_READ_ONLY);
    assert_eq!(request_bytes(&app), before, "the key was not applied");
    let screen = app.screen();
    assert!(
        screen.lines().nth(3).is_some_and(|l| l.contains("raw")),
        "{screen}"
    );
    // Raw again: typing edits.
    app.type_text("x");
    assert_ne!(request_bytes(&app), before);
}

/// Hex is the editor's hex view; raw comes back.
#[tokio::test]
async fn hex_and_back() {
    let mut app = lens_app();
    app.act(Action::View(ViewCmd::Hex)).settle();
    let screen = app.screen();
    assert!(
        screen.contains("50 4f 53 54") || screen.contains("504f"),
        "{screen}\ntoast: {}",
        app.toast()
    );
    app.act(Action::View(ViewCmd::Raw)).settle();
    assert!(
        app.screen().contains("POST /api/login HTTP/1.1"),
        "{}",
        app.screen()
    );
}

/// QA-1724: insertion mode needs the editor on screen (its points are
/// overlays on it): F9 in brief shows raw first, and switching to brief
/// leaves the mode, so no point is ever hot but invisible.
#[tokio::test]
async fn insertion_mode_never_runs_over_the_brief_view() {
    let mut app = lens_app();
    let before = request_bytes(&app);
    app.act(Action::View(ViewCmd::Brief)).settle();
    assert!(
        app.screen().contains("+1 Content-Length"),
        "{}",
        app.screen()
    );
    app.keys("f9");
    app.settle();
    assert!(app.state.insertion.is_some());
    let screen = app.screen();
    assert!(
        screen.contains("Host: shop.test") && !screen.contains("+1 Content-Length"),
        "raw is shown in the mode:\n{screen}"
    );
    // The points are cells on screen (hit regions), at raw offsets.
    let points = (0..24u16)
        .flat_map(|y| (0..80u16).map(move |x| (x, y)))
        .filter(|(x, y)| {
            app.hits()
                .hit(*x, *y)
                .and_then(crate::hit::HitTarget::point_index)
                .is_some()
        })
        .count();
    assert!(points > 0, "no point is drawn:\n{screen}");
    // Brief from the mode: the mode ends first.
    app.act(Action::View(ViewCmd::Brief)).settle();
    assert!(app.state.insertion.is_none());
    assert!(
        app.screen().contains("+1 Content-Length"),
        "{}",
        app.screen()
    );
    assert_eq!(request_bytes(&app), before);
}

fn request_read_only(app: &App) -> bool {
    app.state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.focused_editor())
        .is_some_and(|f| f.editor.options().read_only)
}

/// QA-1725: the guard is structural: the request editor itself is
/// read-only while brief is shown, so an edit action no list names (here
/// the external editor's result) is refused through the one place that
/// switches to raw, never applied.
#[tokio::test]
async fn any_edit_in_brief_is_refused_by_the_editor_and_switches_to_raw() {
    let mut app = lens_app();
    let before = request_bytes(&app);
    assert!(!request_read_only(&app), "raw is editable");
    let edits = [
        // Stands in for an edit action added later: the old list missed it.
        Action::ExternalEdited(crate::external_editor::EditedBytes(b"GET /evil".to_vec())),
        Action::Paste("x".into()),
        Action::Undo,
        Action::InsertText("x".into()),
        Action::FixContentLength,
    ];
    for edit in edits {
        app.act(Action::View(ViewCmd::Brief)).settle();
        assert!(request_read_only(&app), "brief: the editor is read-only");
        app.act(edit.clone()).settle();
        assert_eq!(app.toast(), BRIEF_READ_ONLY, "{edit:?}");
        assert_eq!(request_bytes(&app), before, "{edit:?} was not applied");
        assert!(!request_read_only(&app), "{edit:?}: raw again, editable");
        assert!(
            app.screen()
                .lines()
                .nth(app.below_bar(2))
                .is_some_and(|l| !l.contains("+1 Content-Length")),
            "{}",
            app.screen()
        );
    }
    // A tab opened while brief is shown is guarded too.
    app.act(Action::View(ViewCmd::Brief)).settle();
    app.act(Action::RecastNewTab).settle();
    assert!(request_read_only(&app), "a new tab in brief");
}

/// QA-1727: scrolling the brief counts the body's lines once per shown
/// request, not on every step (a 10 MiB body used to be walked per notch).
#[tokio::test]
async fn brief_scrolling_counts_the_lines_once() {
    let mut body = Vec::with_capacity(10 << 20);
    while body.len() < (10 << 20) {
        body.extend_from_slice(b"{\"line\": 1234567890}\n");
    }
    let mut raw = format!(
        "POST /big HTTP/1.1\r\nHost: shop.test\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(&body);
    let mut r = Recast::default();
    r.open(RecastTab::new(HttpMessage::request(raw), None));
    r.set_req_view(crate::tools::peek::MsgView::Brief);
    let id = r.set.active_id().unwrap_or(TabId(0));
    let w = crate::testkit::cpu::Work::start();
    let mut cx = ToolCx::default();
    for _ in 0..200 {
        r.scroll_pane(REQUEST, 1, &Action::ScrollDown, &mut cx);
    }
    assert_eq!(r.brief_lines.misses(), 1, "one count for 200 steps");
    assert_eq!(r.req_scroll(), 200);
    assert!(w.cpu() < std::time::Duration::from_secs(2), "{:?}", w.cpu());
    // A changed request is counted again.
    r.refresh(id);
    let _ = r.brief_line_count(id);
    assert_eq!(r.brief_lines.misses(), 2);
}
