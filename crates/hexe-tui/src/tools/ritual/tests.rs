//! Ritual tests: positions (add, clear, auto, validation, following
//! edits), payload and option forms, the results table, dialogs and the
//! context menu at state level; Send to Ritual and whole attacks through
//! the A8 testkit (the real engine against a loopback echo origin); and
//! insta snapshots of every view at 80×24 and 120×40.

use crate::tools::Sources as _;
use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::Context as InsertionContext;
use hexe_core::net::{Scheme, Target};
use hexe_core::ritual::{AttackProgress, AttackResult, Delay, NumberRange};
use hexe_core::scope::{Scope, ScopeRule};

use super::actions::{ResultColumn, ResultFilter, RitualCmd, RitualView};
use super::setup::{SetKind, SetSetup};
use super::*;
use crate::keymap::KeyChord;
use crate::testkit::{assert_screen, counting_origin, echo_origin, App, RealEngine};
use crate::tools::proxy::actions::StatusClass;
use crate::tools::tab::TabId;
use crate::tools::Modal as _;

const RAW: &str = "POST /login?q=abc HTTP/1.1\r\nHost: a.test\r\nCookie: s=1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 15\r\n\r\nuser=al&pass=pw";

fn request() -> HttpMessage {
    HttpMessage::request(RAW.as_bytes().to_vec())
}

fn target() -> Target {
    Target::new(Scheme::Https, "a.test", 443)
}

/// Byte range of the first `needle` in [`RAW`] at or after `from`.
fn span_of(needle: &str) -> std::ops::Range<usize> {
    let start = RAW
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} not in RAW"));
    start..start + needle.len()
}

fn cx() -> ToolCx {
    ToolCx::new(None)
}

fn toasts(cx: &mut ToolCx) -> Vec<String> {
    cx.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t),
            _ => None,
        })
        .collect()
}

/// A Ritual with one tab holding [`RAW`] and `positions`.
fn with_positions(positions: Vec<std::ops::Range<usize>>) -> (Ritual, Vec<String>) {
    let mut i = Ritual::default();
    let mut cx = cx();
    let req = AppRequest::SendToRitual {
        request: request(),
        target: target(),
        positions,
    };
    assert!(i.receive(&req, &mut cx));
    let t = toasts(&mut cx);
    (i, t)
}

fn tab(i: &Ritual) -> &Tab {
    i.tab().unwrap_or_else(|| panic!("no tab"))
}

fn tab_mut(i: &mut Ritual) -> &mut Tab {
    i.tab_mut().unwrap_or_else(|| panic!("no tab"))
}

fn result(index: u64, payload: &str, status: Option<u16>) -> AttackResult {
    AttackResult {
        index,
        position: Some(0),
        payloads: vec![payload.as_bytes().to_vec()],
        status,
        length: Some(100 + index as usize),
        time_ms: Some(10 + index),
        error: status.is_none().then(|| "connection refused".to_owned()),
        timed_out: false,
        matched_grep: vec![index.is_multiple_of(2)],
        extracted: vec![format!("tok{index}")],
        history_id: None,
        redirects: 0,
        retries: 0,
        oracle: vec![],
        ..AttackResult::new(index)
    }
}

/// Puts `i`'s tab into a running attack with id 99 and feeds `results`.
fn feed(i: &mut Ritual, results: Vec<AttackResult>, total: u64) {
    let t = tab_mut(i);
    t.attack = AttackState::Running {
        id: 99,
        total,
        progress: AttackProgress::default(),
        paused: false,
    };
    let done = results.len() as u64;
    let notice = EngineNotice::ritual(
        99,
        RitualUpdate::Batch {
            results,
            skipped: vec![],
            progress: Some(AttackProgress {
                total,
                done,
                errors: 1,
                ..AttackProgress::default()
            }),
        },
    );
    i.on_engine(&notice, &mut cx());
}

// ---- F2: send to Ritual ---------------------------------------------------

#[test]
fn a_selection_becomes_a_classified_point_and_nothing_starts() {
    let (i, t) = with_positions(vec![span_of("abc")]);
    let tab = tab(&i);
    assert_eq!(tab.points.len(), 1);
    let p = tab.points.get(0).unwrap_or_else(|| panic!("point"));
    assert_eq!(p.context, InsertionContext::ParamValue);
    assert_eq!(p.name, "q");
    assert_eq!(tab.template.overlays().len(), 1, "drawn as an overlay");
    assert_eq!(tab.attack, AttackState::Idle, "rule 9: never starts");
    assert_eq!(t, ["Ritual #1 · 1 ¤ · {tab.select.4} shows it"]);
    assert_eq!(tab.target, Some(target()));
}

#[test]
fn an_invalid_selection_opens_the_tab_and_says_why() {
    // Splits the CRLF after the request line.
    let crlf = RAW.find("\r\n").unwrap_or(0);
    let (i, t) = with_positions(std::iter::once(crlf + 1..crlf + 3).collect());
    assert!(tab(&i).points.is_empty());
    assert!(tab(&i).pos_error.is_some());
    assert_eq!(t, ["Ritual #1 · selection is not a point"]);
}

/// Ctrl+I (Alt+I on legacy terminals) on a Recast selection, through the
/// real keymap: the selection arrives as a point.
#[test]
fn alt_i_on_a_recast_selection_sends_a_point() {
    let mut app = App::sized(120, 40);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(b"GET /?q=abc HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
        target: target(),
    });
    app.act(Action::SelectTab(TabId(2)))
        .keys("ctrl+home right right right right right right right right");
    app.keys("shift+right shift+right shift+right alt+i");
    assert_eq!(app.toast(), "Ritual #1 · 1 ¤ · goes to Ritual");
    app.act(Action::SelectTab(TabId(3)));
    let screen = app.screen();
    assert!(screen.contains("Template · 1 ¤"), "{screen}");
    assert!(
        screen.contains("q URL param · encode ‹ URL (form) ›"),
        "{screen}"
    );
    assert!(screen.contains("Positions · Single"), "{screen}");
}

// ---- Positions ----------------------------------------------------------------

#[test]
fn add_clear_and_auto_positions() {
    let (mut i, _) = with_positions(vec![]);
    let s = span_of("al");
    tab_mut(&mut i)
        .template
        .set_selection(Span::new(s.start, s.end));
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::AddPoint), &mut c);
    assert_eq!(tab(&i).points.len(), 1);
    assert_eq!(
        tab(&i).points.get(0).map(|p| p.context.clone()),
        Some(InsertionContext::BodyFormValue)
    );
    toasts(&mut c);
    i.handle(&Action::Ritual(RitualCmd::ClearPoints), &mut c);
    assert!(tab(&i).points.is_empty());
    assert!(tab(&i).template.overlays().is_empty());
    i.handle(&Action::Ritual(RitualCmd::AutoPoints), &mut c);
    let n = tab(&i).points.len();
    assert_eq!(n, 5, "path, q, s, user, pass; no headers");
    assert_eq!(tab(&i).template.overlays().len(), n);
    assert_eq!(toasts(&mut c), ["Cleared 1 position", "Marked 5 positions"]);
}

/// Review request 3: Clear points and Auto points say what they did.
#[test]
fn clear_and_auto_toast_their_counts() {
    let (mut i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::AutoPoints), &mut c);
    assert_eq!(toasts(&mut c), ["Marked 5 positions · replaced 2"]);
    i.handle(&Action::Ritual(RitualCmd::ClearPoints), &mut c);
    assert_eq!(toasts(&mut c), ["Cleared 5 positions"]);
    i.handle(&Action::Ritual(RitualCmd::ClearPoints), &mut c);
    assert_eq!(toasts(&mut c), ["No positions to clear"]);
}

/// Auto points with nothing to find keeps the hand-placed points.
#[test]
fn auto_with_nothing_found_keeps_the_points() {
    let mut i = Ritual::default();
    let mut c = cx();
    let req = AppRequest::SendToRitual {
        request: HttpMessage::request(b"GET / HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
        target: target(),
        positions: std::iter::once(4..5).collect(),
    };
    assert!(i.receive(&req, &mut c));
    toasts(&mut c);
    i.handle(&Action::Ritual(RitualCmd::AutoPoints), &mut c);
    assert_eq!(tab(&i).points.len(), 1);
    assert_eq!(toasts(&mut c), ["Nothing to mark · select text, add point"]);
}

/// Review request 10: Auto points marks no header; *Auto points including headers*
/// marks ordinary ones but never hop-by-hop, Host or Content-Length.
#[test]
fn auto_marks_headers_only_when_asked() {
    let raw = "GET /a HTTP/1.1\r\nHost: a.test\r\nUser-Agent: curl/8\r\nAccept: */*\r\n\
               Proxy-Connection: keep-alive\r\nContent-Length: 0\r\n\r\n";
    let mut i = Ritual::default();
    let mut c = cx();
    let req = AppRequest::SendToRitual {
        request: HttpMessage::request(raw.as_bytes().to_vec()),
        target: target(),
        positions: vec![],
    };
    assert!(i.receive(&req, &mut c));
    i.handle(&Action::Ritual(RitualCmd::AutoPoints), &mut c);
    let kinds: Vec<InsertionContext> = tab(&i).points.iter().map(|p| p.context.clone()).collect();
    assert_eq!(kinds, [InsertionContext::PathSegment]);
    i.handle(&Action::Ritual(RitualCmd::AutoPointsHeaders), &mut c);
    let names: Vec<String> = tab(&i).points.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["path[0]", "User-Agent", "Accept"]);
}

#[test]
fn an_overlapping_point_is_refused_with_an_error() {
    let (mut i, _) = with_positions(vec![span_of("user=al")]);
    let s = span_of("al&");
    tab_mut(&mut i)
        .template
        .set_selection(Span::new(s.start, s.start + 2));
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::AddPoint), &mut c);
    assert_eq!(tab(&i).points.len(), 1, "unchanged");
    let err = tab(&i).pos_error.clone().unwrap_or_default();
    assert!(err.contains("overlaps"), "{err}");
    let reqs = c.take_requests();
    assert!(reqs.iter().any(|r| matches!(r,
        AppRequest::Toast(t, ToastLevel::Error) if t == "Not added · overlaps another point")));
    // The error is drawn in the Positions pane.
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    assert!(
        app.screen().contains("Not added · insertion point"),
        "{}",
        app.screen()
    );
}

#[test]
fn points_follow_template_edits_and_vanish_with_their_bytes() {
    let (mut i, _) = with_positions(vec![span_of("pw")]);
    let before = tab(&i).points.get(0).map(|p| p.span);
    // Type a character at the very start.
    tab_mut(&mut i).template.set_cursor(0);
    let mut c = cx();
    let typed = Action::Key(KeyChord::new(Mods::NONE, Key::Char('X')));
    i.handle(&typed, &mut c);
    let after = tab(&i).points.get(0).map(|p| p.span);
    assert_eq!(
        after.map(|s| s.start),
        before.map(|s| s.start + 1),
        "shifted by the insert"
    );
    let msg = tab(&i).template.message().clone();
    assert!(tab(&i).points.get(0).is_some_and(|p| p.matches(&msg)));
    // Select the point's bytes and delete them: the point goes, with a toast.
    let span = after.unwrap_or_default();
    tab_mut(&mut i).template.set_selection(span);
    i.handle(
        &Action::Key(KeyChord::new(Mods::NONE, Key::Backspace)),
        &mut c,
    );
    assert!(tab(&i).points.is_empty());
    assert!(toasts(&mut c).contains(&"Edit removed 1 position".to_owned()));
}

#[test]
fn point_list_cycles_type_and_encoding_and_removes() {
    let (mut i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    i.views[0].set_focus(POINTS);
    let mut c = cx();
    let key = |k: Key| Action::Key(KeyChord::new(Mods::NONE, k));
    i.handle(&key(Key::Right), &mut c);
    assert_eq!(
        tab(&i).setup.attack_type,
        hexe_core::ritual::AttackType::Mirror
    );
    i.handle(&Action::ScrollDown, &mut c);
    i.handle(&Action::ScrollDown, &mut c);
    let enc = tab(&i).points.get(0).map(|p| p.encoding.clone());
    i.handle(&key(Key::Right), &mut c);
    assert_ne!(tab(&i).points.get(0).map(|p| p.encoding.clone()), enc);
    i.handle(&key(Key::Delete), &mut c);
    assert_eq!(tab(&i).points.len(), 1);
}

// ---- Payloads and options ---------------------------------------------------

#[test]
fn payload_count_follows_items_and_attack_type() {
    let (mut i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    tab_mut(&mut i).view = RitualView::Payloads;
    let mut c = cx();
    i.handle(&Action::Paste("a\nb\nc".into()), &mut c);
    assert_eq!(tab(&i).setup.estimate(2).label(), "6 requests", "single");
    i.handle(&Action::Ritual(RitualCmd::AttackType), &mut c);
    assert_eq!(tab(&i).setup.estimate(2).label(), "3 requests", "ram");
    let mut app = App::sized(80, 24);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    assert!(
        app.screen().contains("Payloads · 3 requests"),
        "{}",
        app.screen()
    );
}

#[test]
fn wordlist_paths_are_checked_off_the_ui_thread() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    let t = tab_mut(&mut i);
    t.setup.sets[0].kind = SetKind::Wordlist;
    t.setup.sets[0].path = "/dev/zero".into();
    t.setup.sets[0].file = FileCheck::Checking(41);
    i.on_engine(
        &EngineNotice::RitualFile {
            request: 41,
            result: Err("not a regular file".into()),
        },
        &mut cx(),
    );
    assert_eq!(
        tab(&i).setup.sets[0].file,
        FileCheck::Bad("not a regular file".into())
    );
    // Start refuses and shows the Payloads view.
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
    assert_eq!(tab(&i).view, RitualView::Payloads);
    assert_eq!(toasts(&mut c), ["Set 1: Wordlist: not a regular file"]);
}

#[test]
fn form_editing_commits_and_reports_bad_input() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Options;
    let mut c = cx();
    // First selectable row is Concurrency.
    i.handle(&Action::Confirm, &mut c);
    assert_eq!(i.focus_chain(), [Context::TextInput, Context::Ritual]);
    i.handle(&Action::Paste("0".into()), &mut c);
    i.handle(&Action::Confirm, &mut c);
    assert_eq!(toasts(&mut c), ["Between 1 and 1024"]);
    i.handle(&Action::SelectAll, &mut c);
    i.handle(&Action::Paste("3".into()), &mut c);
    i.handle(&Action::Confirm, &mut c);
    assert_eq!(tab(&i).setup.options.concurrency, 3);
    assert_eq!(i.focus_chain(), [Context::List, Context::Ritual]);
}

// ---- Results ------------------------------------------------------------------

#[test]
fn results_sort_filter_and_select() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    feed(
        &mut i,
        vec![
            result(2, "two", Some(404)),
            result(0, "zero", Some(200)),
            result(1, "one", None),
        ],
        3,
    );
    let t = tab(&i);
    let order: Vec<u64> = (0..3)
        .filter_map(|p| t.results.row(p))
        .map(|r| r.index)
        .collect();
    assert_eq!(order, [0, 1, 2]);
    assert_eq!(t.results.selected(), None, "Results is not the shown view");
    let mut c = cx();
    i.handle(
        &Action::Ritual(RitualCmd::Filter(ResultFilter::Status(
            StatusClass::Success,
        ))),
        &mut c,
    );
    assert_eq!(tab(&i).results.shown(), 1);
    assert_eq!(tab(&i).view, RitualView::Results);
    i.handle(&Action::Ritual(RitualCmd::FilterClear), &mut c);
    i.handle(
        &Action::Ritual(RitualCmd::SortBy(ResultColumn::Status)),
        &mut c,
    );
    let t = tab(&i);
    assert_eq!(
        t.results.row(0).map(|r| r.status),
        Some(None),
        "no status first"
    );
    i.handle(&Action::ScrollDown, &mut c);
    assert_eq!(tab(&i).results.selected(), Some(0));
    let viewer = tab(&i).viewer_note.clone().unwrap_or_default();
    assert!(viewer.contains("connection refused"), "{viewer}");
}

/// Review request 11: with Results shown, the first batch selects the
/// top row of the sort, and later arrivals above it take its place until
/// the user moves.
#[test]
fn the_automatic_selection_is_the_top_row() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Results;
    feed(&mut i, vec![result(4, "four", Some(200))], 6);
    let top = |i: &Ritual| tab(i).results.selected_row().map(|r| r.index);
    assert_eq!(top(&i), Some(4));
    let batch = |rows| {
        EngineNotice::ritual(
            99,
            RitualUpdate::Batch {
                results: rows,
                skipped: vec![],
                progress: None,
            },
        )
    };
    i.on_engine(&batch(vec![result(2, "two", Some(200))]), &mut cx());
    assert_eq!(top(&i), Some(2), "a new top row takes the selection");
    assert_eq!(tab(&i).results.selected(), Some(0));
    // The user moves: the selection stays on that row from now on.
    i.handle(&Action::ScrollDown, &mut cx());
    assert_eq!(top(&i), Some(4));
    i.on_engine(&batch(vec![result(0, "zero", Some(200))]), &mut cx());
    assert_eq!(top(&i), Some(4));
}

/// Review request 12: Enter or a double click on a result focuses the
/// Response viewer.
#[test]
fn enter_or_double_click_on_a_result_reads_the_response() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Results;
    feed(&mut i, vec![result(0, "zero", Some(200))], 1);
    let focus = |i: &Ritual| i.panes().focus();
    assert_eq!(focus(&i), TABLE);
    i.handle(&Action::Confirm, &mut cx());
    assert_eq!(focus(&i), RESPONSE);
    // Through the app: a double click on the row.
    let mut app = App::sized(120, 40);
    i.focus_pane(TABLE);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    let (x, y) = app.find_text("zero");
    app.dbl(x, y);
    let screen = app.screen();
    assert!(screen.contains("▸ Response"), "{screen}");
}

/// Review request 5: a running attack keeps each pane's hints (minus
/// Start); no pause/cancel override hides `^R Recast`.
#[test]
fn running_hints_are_the_panes_own() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    feed(&mut i, vec![result(0, "zero", Some(200))], 5);
    assert!(tab(&i).attack.is_live());
    let labels = |i: &Ritual| -> Vec<&str> { i.hints().iter().map(|h| h.verb).collect() };
    assert_eq!(labels(&i), ["add point", "view", "new tab"]);
    tab_mut(&mut i).view = RitualView::Payloads;
    assert_eq!(labels(&i), ["view", "new tab"]);
    tab_mut(&mut i).view = RitualView::Results;
    // No baseline and no outliers: neither QC3 hint (U1).
    assert_eq!(labels(&i), ["sort", "Recast", "view"]);
    tab_mut(&mut i).attack = AttackState::Idle;
    tab_mut(&mut i).view = RitualView::Positions;
    assert_eq!(labels(&i), ["add point", "start", "view", "new tab"]);
    // On screen at 80×24 while running.
    tab_mut(&mut i).view = RitualView::Results;
    feed(&mut i, vec![], 5);
    let mut app = App::sized(80, 24);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    // QA-2757 (ST0 ruling): below 100 cells `^G go to` gives way first,
    // so the pane's second hint fits at 80, before `F8 mode`.
    let bottom = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(bottom.contains("s sort · ^R recast"), "{bottom}");
    assert!(!bottom.contains("pause"), "{bottom}");
    app.resize(100, 30);
    let bottom = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(bottom.contains("s sort · ^R recast"), "{bottom}");
    assert!(bottom.contains("^G go to"), "{bottom}");
    assert!(!bottom.contains("pause"), "{bottom}");
}

#[test]
fn results_context_menu_offers_recast_and_copy() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    feed(&mut i, vec![result(0, "zero", Some(200))], 1);
    tab_mut(&mut i).view = RitualView::Results;
    i.handle(&Action::ScrollDown, &mut cx());
    let menu = i
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"));
    let actions = menu.actions();
    for want in [
        Action::SendToRecast,
        Action::Copy,
        Action::CopyAsCurl,
        Action::Ritual(RitualCmd::Cancel),
    ] {
        assert!(actions.contains(&want), "{want:?} in {actions:?}");
    }
    // Not loaded (no history here): Send to Recast is disabled, copying
    // the payload works.
    assert!(menu
        .item(&Action::SendToRecast)
        .is_some_and(|it| it.disabled.is_some()));
    // H3: Send to Scry (request / response) wait for the record too.
    for a in [Action::SendToScry, Action::SendResponseToScry] {
        assert_eq!(
            menu.item(&a).and_then(|it| it.disabled),
            Some("loading"),
            "{a:?}"
        );
    }
    assert!(i
        .compare_source(crate::tools::ComparePart::Request)
        .is_none());
    let mut c = cx();
    i.handle(&Action::Copy, &mut c);
    assert!(c
        .take_requests()
        .iter()
        .any(|r| matches!(r, AppRequest::Copy { text, what: "payload" } if text == "zero")));
    // Right click on a row through the app opens it there.
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    let (x, y) = app.find_text("zero");
    app.right_click(x, y);
    let screen = app.screen();
    assert!(screen.contains("Send to Recast"), "{screen}");
    assert!(screen.contains("Copy payload"), "{screen}");
}

/// QA-92: the Send to Scry label numbers the row as the table does
/// (1-based), not by the zero-based result index.
#[test]
fn compare_labels_number_rows_like_the_table() {
    use crate::tools::ComparePart;
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    let mut first = result(0, "zero", Some(200));
    first.history_id = Some(hexe_core::history::HistoryId(7));
    feed(&mut i, vec![first], 1);
    tab_mut(&mut i).view = RitualView::Results;
    i.handle(&Action::ScrollDown, &mut cx());
    let t = tab_mut(&mut i);
    t.shown = Some(hexe_core::history::HistoryId(7));
    t.request
        .set_message(&HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec()));
    t.response
        .set_message(&HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec()));
    let id = t.id;
    let label = |part| {
        i.compare_source(part)
            .map(|s| s.label)
            .unwrap_or_else(|| panic!("source"))
    };
    assert_eq!(
        label(ComparePart::Request),
        format!("Ritual #{id} · 1 request")
    );
    assert_eq!(
        label(ComparePart::Response),
        format!("Ritual #{id} · 1 response")
    );
}

#[test]
fn hostile_results_render_escaped() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    let mut evil = result(0, "\u{1b}]52;c;aGk=\u{7}\u{202e}gpj.exe", None);
    evil.error = Some("\u{1b}[2J\u{202e}boom\nsecond".into());
    evil.extracted = vec!["\u{1b}[31mred\u{200b}".into()];
    feed(&mut i, vec![evil], 1);
    tab_mut(&mut i).view = RitualView::Results;
    tab_mut(&mut i).setup.grep_extract = vec![hexe_core::ritual::GrepExtract::between("a", "b")];
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    let screen = app.screen();
    for bad in ['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}'] {
        assert!(!screen.contains(bad), "{bad:?} reached the screen");
    }
    // QA-2418: shown through the escape model, not dropped.
    assert!(screen.contains(r"\x1b]52;c"), "{screen}");
    assert_screen!(app, "ritual_hostile_results");
}

// ---- dialogs ------------------------------------------------------------------

/// UX-01-04 (F-KC-07): Start → `Replace N results?` → yes → the engine's
/// out-of-scope question → Esc keeps the old results; they go only when
/// the attack really starts.
#[test]
fn old_results_survive_a_declined_scope_confirm() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    feed(
        &mut i,
        vec![result(0, "a", Some(200)), result(1, "b", Some(404))],
        2,
    );
    assert_eq!(tab(&i).results.total(), 2);
    // What `start` leaves after the replace question was answered yes.
    let t = tab_mut(&mut i);
    t.attack = AttackState::Starting(7);
    t.reset_on_start = true;
    let mut c = cx();
    i.on_engine(
        &EngineNotice::ritual(
            7,
            RitualUpdate::NeedsConfirmation {
                target: target(),
                total: 3,
            },
        ),
        &mut c,
    );
    let dialog = c
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            AppRequest::ConfirmWhenFree(d) => Some(d),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no scope dialog"));
    assert_eq!(
        tab(&i).results.total(),
        2,
        "kept while the question is open"
    );
    let mut c = cx();
    i.on_dialog(dialog.id, false, &mut c);
    assert_eq!(tab(&i).attack, AttackState::Idle);
    assert_eq!(tab(&i).results.total(), 2, "Esc keeps the old results");
    assert!(!tab(&i).reset_on_start);
    // A start that goes ahead clears them when it starts.
    let t = tab_mut(&mut i);
    t.attack = AttackState::Starting(8);
    t.reset_on_start = true;
    let mut c = cx();
    i.on_engine(
        &EngineNotice::ritual(8, RitualUpdate::Started { total: 3 }),
        &mut c,
    );
    assert_eq!(tab(&i).results.total(), 0);
}

#[test]
fn out_of_scope_confirm_names_host_and_port_and_defaults_to_cancel() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).attack = AttackState::Starting(7);
    let mut c = cx();
    i.on_engine(
        &EngineNotice::ritual(
            7,
            RitualUpdate::NeedsConfirmation {
                target: Target::new(Scheme::Https, "victim.test", 8443),
                total: 3,
            },
        ),
        &mut c,
    );
    let reqs = c.take_requests();
    let dialog = reqs
        .iter()
        .find_map(|r| match r {
            AppRequest::ConfirmWhenFree(d) => Some(d.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no dialog: {reqs:?}"));
    assert_eq!(
        dialog.message[0],
        "https://victim.test:8443 is not in scope"
    );
    assert_eq!(dialog.message[1], "3 requests will be sent there");
    assert_eq!(dialog.selected, crate::dialog::Button::Cancel);
    // Review request 1: answer safety as the Oracle privacy dialog.
    assert_eq!(dialog.trigger, None, "Start chords must not confirm");
    assert!(!dialog.accelerators, "no y/n");
    assert_eq!(dialog.grace, SCOPE_GRACE);
    assert_eq!(
        dialog.keys,
        "Tab, Enter starts it · A adds to scope · Esc cancels"
    );
    let mut d = (*dialog).clone();
    for start in ["f4", "ctrl+enter", "y", "shift+y"] {
        for chord in crate::testkit::keys::parse_script(start) {
            assert_eq!(
                d.handle(&Action::Key(chord)),
                crate::dialog::Outcome::Open,
                "{start}"
            );
        }
    }
    assert_eq!(
        d.handle(&Action::Ritual(RitualCmd::Start)),
        crate::dialog::Outcome::Open
    );
    assert_eq!(
        d.handle(&Action::Confirm),
        crate::dialog::Outcome::Cancelled
    );
    assert_eq!(tab(&i).attack, AttackState::Confirming(7));
    // Cancel: nothing sent, the tab is idle again.
    let mut c = cx();
    i.on_dialog(dialog.id, false, &mut c);
    assert_eq!(tab(&i).attack, AttackState::Idle);
    assert_eq!(toasts(&mut c), ["Attack not started · nothing sent"]);
}

/// Review request 2: Start on a tab with results asks first; Cancel (the
/// default) keeps them, and no Start chord or letter answers it.
#[test]
fn starting_again_asks_before_replacing_results() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).setup.sets[0] = SetSetup {
        kind: SetKind::Numbers,
        numbers: NumberRange::new(1, 3),
        ..SetSetup::default()
    };
    feed(
        &mut i,
        vec![result(0, "a", Some(200)), result(1, "b", Some(200))],
        2,
    );
    tab_mut(&mut i).attack = AttackState::Idle;
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
    let reqs = c.take_requests();
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("one synchronous question: {reqs:?}");
    };
    assert_eq!(d.title, "Replace 2 results?");
    assert_eq!(d.message, ["The requests stay in Traffic"]);
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    assert_eq!(d.trigger, None);
    assert!(!d.accelerators);
    let mut copy = (**d).clone();
    for chord in crate::testkit::keys::parse_script("f4 ctrl+enter y") {
        assert_eq!(
            copy.handle(&Action::Key(chord)),
            crate::dialog::Outcome::Open
        );
    }
    // Cancel: the results stay, nothing was asked of the engine.
    i.on_dialog(d.id, false, &mut c);
    assert_eq!(tab(&i).results.total(), 2);
    assert_eq!(tab(&i).attack, AttackState::Idle);
    assert_eq!(toasts(&mut c), ["Attack not started · results kept"]);
    // Confirm: the start goes on (here: no engine yet, so it says so and
    // keeps the results).
    i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
    let id = match c.take_requests().as_slice() {
        [AppRequest::Confirm(d)] => d.id,
        other => panic!("{other:?}"),
    };
    // The first dialog's id answers nothing any more.
    i.on_dialog(d.id, true, &mut c);
    assert!(toasts(&mut c).is_empty());
    i.on_dialog(id, true, &mut c);
    assert_eq!(toasts(&mut c), ["The engine is still starting · try again"]);
    assert!(i.asked.is_empty());
}

#[test]
fn closing_a_tab_with_results_asks_first() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    feed(&mut i, vec![result(0, "a", Some(200))], 5);
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::TabClose), &mut c);
    let reqs = c.take_requests();
    let id = reqs
        .iter()
        .find_map(|r| match r {
            AppRequest::Confirm(d)
                if d.message[0].contains("closing cancels it")
                    && d.selected == crate::dialog::Button::Cancel =>
            {
                Some(d.id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{reqs:?}"));
    assert_eq!(i.tabs.len(), 1);
    assert_eq!(i.held(), ["1 Ritual attack will stop"]);
    i.on_dialog(id, true, &mut cx());
    assert!(i.tabs.is_empty());
    assert!(i.held().is_empty());
}

#[test]
fn tabs_open_rename_and_step() {
    let mut i = Ritual::default();
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::TabNew), &mut c);
    i.handle(&Action::Ritual(RitualCmd::TabNew), &mut c);
    assert_eq!((i.tabs.len(), i.active), (2, 1));
    assert_eq!(
        i.handle(&Action::Ritual(RitualCmd::TabNext), &mut c),
        Handled::Instead(Action::TabNext)
    );
    assert_eq!(
        i.handle(&Action::Ritual(RitualCmd::TabPrev), &mut c),
        Handled::Yes
    );
    assert_eq!(i.active, 0);
    i.handle(&Action::Ritual(RitualCmd::TabRename), &mut c);
    assert_eq!(i.focus_chain(), [Context::TextInput, Context::Ritual]);
    i.handle(&Action::Paste("login brute".into()), &mut c);
    i.handle(&Action::Confirm, &mut c);
    assert_eq!(tab(&i).title(), "login brute");
}

// ---- snapshots ------------------------------------------------------------------

/// A tab with two points, a list of payloads, a grep rule and some results.
pub(super) fn preloaded() -> Ritual {
    let (mut i, _) = with_positions(vec![span_of("al"), span_of("pw")]);
    {
        let t = tab_mut(&mut i);
        t.setup.attack_type = hexe_core::ritual::AttackType::Combinations;
        t.setup.ensure_sets(2);
        t.setup.sets[0].items = vec![b"admin".to_vec(), b"root".to_vec()];
        t.setup.sets[0].rules = vec![hexe_core::ritual::ProcessingRule::AddSuffix(b"!".to_vec())];
        t.setup.sets[1] = SetSetup {
            kind: SetKind::Numbers,
            numbers: NumberRange::new(1, 3),
            ..SetSetup::default()
        };
        t.setup.grep_match = vec![hexe_core::ritual::GrepMatch::literal("Welcome")];
        t.setup.options.delay = Delay::Fixed(Duration::from_millis(250));
    }
    let mut a = result(0, "admin!", Some(200));
    a.payloads.push(b"1".to_vec());
    let mut b = result(1, "root!", Some(302));
    b.payloads.push(b"1".to_vec());
    feed(&mut i, vec![a, b, result(2, "admin!", None)], 6);
    i
}

/// E6: [`preloaded`] in Results with the first result's request and
/// response shown.
pub(crate) fn results_with_response() -> Ritual {
    let mut i = preloaded();
    tab_mut(&mut i).view = RitualView::Results;
    i.handle(&Action::ScrollTop, &mut cx());
    let t = tab_mut(&mut i);
    t.shown = Some(hexe_core::history::HistoryId(7));
    t.request.set_message(&request());
    t.response.set_message(&HttpMessage::response(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nWelcome admin".to_vec(),
    ));
    i
}

fn snapshot_views(w: u16, h: u16) {
    let mut app = App::sized(w, h);
    app.install(Box::new(preloaded()));
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Positions)));
    assert_screen!(app, "ritual_positions");
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Payloads)));
    assert_screen!(app, "ritual_payloads");
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Options)));
    assert_screen!(app, "ritual_options");
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Results)));
    app.keys("down");
    assert_screen!(app, "ritual_results");
}

/// B7 (playtest 2026-12): `Fix Content-Length per payload` is ticked for a
/// new attack, and unticked and ticked again by mouse and by keyboard.
#[test]
fn the_content_length_fix_is_on_for_a_new_attack_and_switched_by_mouse_and_keys() {
    assert!(hexe_core::ritual::AttackOptions::default().update_content_length);
    let (i, _) = with_positions(vec![span_of("abc")]);
    assert!(tab(&i).setup.options.update_content_length);
    assert!(tab(&i).setup.options().update_content_length);
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Options)));
    let on = "[x] Fix Content-Length per payload";
    let off = "[ ] Fix Content-Length per payload";
    assert!(app.screen().contains(on), "{}", app.screen());
    // Mouse: the first click selects the row, the second acts.
    let (x, y) = app.find_text(on);
    app.click(x, y);
    assert!(app.screen().contains(on), "{}", app.screen());
    app.click(x, y);
    assert!(app.screen().contains(off), "{}", app.screen());
    // Keyboard: Enter on the selected row.
    app.keys("enter");
    assert!(app.screen().contains(on), "{}", app.screen());
    app.keys("enter");
    assert!(app.screen().contains(off), "{}", app.screen());
}

/// Review request 6 (§10.1): a tab without points teaches Add point and Auto points.
#[test]
fn positions_empty_state_names_auto() {
    for (w, h) in [(80, 24), (120, 40)] {
        let (i, _) = with_positions(vec![]);
        let mut app = App::sized(w, h);
        app.install(Box::new(i));
        app.act(Action::SelectTab(TabId(3)));
        let screen = app.screen();
        assert!(screen.contains("and press Alt+A"), "{screen}");
        assert!(screen.contains("Alt+U marks every"), "{screen}");
        assert_screen!(app, "ritual_positions_empty");
    }
}

#[test]
fn views_at_80x24() {
    snapshot_views(80, 24);
}

#[test]
fn views_at_120x40() {
    snapshot_views(120, 40);
}

// ---- the real engine --------------------------------------------------------------

fn echo_target(port: u16) -> Target {
    Target::new(Scheme::Http, "127.0.0.1", port)
}

/// Past the out-of-scope dialog's input grace, in driver milliseconds.
fn past_grace() -> u64 {
    u64::try_from(SCOPE_GRACE.as_millis()).unwrap_or(1_000) + 10
}

/// QA-130: a right press on an unselected result opens its menu before
/// its record loads; when it lands the rebuilt menu still has the app's
/// Create finding / Add as evidence rows, now enabled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_result_menu_opened_while_loading_keeps_the_finding_rows() {
    use crate::tools::findings::actions::FindingsCmd;
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.request(AppRequest::SendToRitual {
        request: request(),
        target: echo_target(origin.port()),
        positions: vec![span_of("abc")],
    });
    app.act(Action::SelectTab(TabId(3))).keys("alt+right");
    app.paste("one\ntwo\nthree");
    app.keys("f4");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    app.tick(past_grace());
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "3/3 finished").await;
    app.wait_for_screen(&mut rig, "1 POST /login?q=").await;
    app.pump(&mut rig, Duration::from_millis(100)).await;
    let (x, y) = app.find_text("three");
    app.right_click(x, y);
    let state = |app: &App, a: &Action| match &app.state.overlay {
        Some(crate::app::Overlay::Menu(m)) => m.item(a).map(|i| i.disabled),
        _ => None,
    };
    let create = Action::Findings(FindingsCmd::CreateFrom);
    let add = Action::Findings(FindingsCmd::AddEvidence);
    assert_eq!(state(&app, &create), Some(Some("loading")), "before");
    app.pump(&mut rig, Duration::from_millis(300)).await;
    for a in [create, add] {
        assert_eq!(state(&app, &a), Some(None), "{a:?} after the record");
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

/// SCOPE-MAN (unchanged path): with manual scope enforcement off, an
/// out-of-scope attack still asks `Attack a host out of scope?`, and Esc
/// sends nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ritual_still_asks_with_manual_enforcement_off() {
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.state.sync_manual_enforcement(false);
    app.request(AppRequest::SendToRitual {
        request: request(),
        target: echo_target(origin.port()),
        positions: vec![span_of("abc")],
    });
    app.act(Action::SelectTab(TabId(3))).keys("alt+right");
    app.paste("one");
    app.keys("f4");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    app.keys("esc");
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert!(!app.screen().contains("finished"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// F4 end to end: an out-of-scope attack asks first (Tab, Enter after the
/// input grace starts it), then results from a loopback echo origin
/// stream into the table and the selected row's request loads from
/// history. Starting again asks to replace the results before the scope
/// question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attack_against_a_local_echo_origin_streams_results() {
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.request(AppRequest::SendToRitual {
        request: request(),
        target: echo_target(origin.port()),
        positions: vec![span_of("abc")],
    });
    app.act(Action::SelectTab(TabId(3))).keys("alt+right");
    app.paste("one\ntwo\nthree");
    app.keys("f4");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    let screen = app.screen();
    assert!(screen.contains("http://127.0.0.1:"), "{screen}");
    assert!(
        screen.contains("Tab, Enter starts it · A adds to scope · Esc cancels"),
        "{screen}"
    );
    app.tick(past_grace());
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "3/3 finished").await;
    let screen = app.screen();
    for want in ["one", "two", "three", "200"] {
        assert!(screen.contains(want), "{want}: {screen}");
    }
    // The first row's request, as sent, is loaded from history.
    app.wait_for_screen(&mut rig, "1 POST /login?q=").await;
    app.pump(&mut rig, Duration::from_millis(100)).await;
    // Again: the replace question first, then the scope question.
    app.keys("f4");
    assert!(
        app.screen().contains("Replace 3 results?"),
        "{}",
        app.screen()
    );
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    app.tick(past_grace());
    app.keys("esc");
    assert_eq!(app.toast(), "Attack not started · nothing sent");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Review request 1 (safety): a double tap of the Start key never skips the
/// out-of-scope question. `F4 F4` 50 ms apart, then F4 / Ctrl+Enter / `y`
/// inside and after the grace: none of them answers it, Enter cancels,
/// and the origin sees no connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_double_start_never_skips_the_scope_question() {
    let mut rig = RealEngine::start().await;
    let (origin, connections) = counting_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.request(AppRequest::SendToRitual {
        request: request(),
        target: echo_target(origin.port()),
        positions: vec![span_of("abc")],
    });
    app.act(Action::SelectTab(TabId(3))).keys("alt+right");
    app.paste("one\ntwo");
    // The second F4 lands before the engine's question arrives.
    app.keys("f4");
    app.tick(50);
    app.keys("f4");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    // And once it is open: inside the grace, then after it.
    app.keys("f4 ctrl+enter y");
    app.tick(past_grace());
    app.keys("f4 ctrl+enter y shift+y");
    assert!(app.state.overlay.is_some(), "{}", app.screen());
    assert!(
        app.screen().contains("Attack a host out of scope?"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(app.state.overlay.is_none(), "Enter is Cancel");
    assert_eq!(app.toast(), "Attack not started · nothing sent");
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(rig.engine.handle().ritual_attacks(), 0);
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A click on `[ Start attack ]` inside the input grace is swallowed (press
/// and release); after the grace a click starts the attack.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_click_inside_the_scope_grace_is_ignored() {
    let mut rig = RealEngine::start().await;
    let (origin, connections) = counting_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.request(AppRequest::SendToRitual {
        request: request(),
        target: echo_target(origin.port()),
        positions: vec![span_of("abc")],
    });
    app.act(Action::SelectTab(TabId(3))).keys("alt+right");
    app.paste("one");
    app.keys("f4");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    let (x, y) = app.find_text("Start attack ]");
    // `click` moves the clock past the grace only after the release.
    app.click(x, y);
    assert!(app.state.overlay.is_some(), "swallowed: {}", app.screen());
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 0);
    app.click(x, y);
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    app.wait_for_screen(&mut rig, "1/1 finished").await;
    // The baseline (QC3) and the one payload request.
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 2);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Enter on the out-of-scope dialog is Cancel: nothing is sent and the
/// engine forgets the attack.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_scope_enter_cancels_and_sends_nothing() {
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.request(AppRequest::SendToRitual {
        request: request(),
        target: echo_target(origin.port()),
        positions: vec![span_of("abc")],
    });
    app.act(Action::SelectTab(TabId(3))).keys("alt+right");
    app.paste("one");
    app.keys("f4");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    // Inside the grace Enter is swallowed; after it, Enter is Cancel.
    app.keys("enter");
    assert!(app.state.overlay.is_some());
    app.tick(past_grace());
    app.keys("enter");
    assert_eq!(app.toast(), "Attack not started · nothing sent");
    assert_eq!(rig.engine.handle().ritual_attacks(), 0);
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert!(app.screen().contains("No results yet"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Pause, resume and cancel by key on an in-scope attack (no dialog).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_resume_and_cancel() {
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let rule = ScopeRule::host("127.0.0.1").unwrap_or_else(|e| panic!("{e}"));
    rig.engine.handle().scope().set(Scope::new().include(rule));
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    {
        let t = tab_mut(&mut i);
        t.target = Some(echo_target(origin.port()));
        t.setup.sets[0] = SetSetup {
            kind: SetKind::Numbers,
            numbers: NumberRange::new(1, 200),
            ..SetSetup::default()
        };
        t.setup.options.concurrency = 1;
        t.setup.options.delay = Delay::Fixed(Duration::from_millis(100));
    }
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3))).keys("f4");
    app.wait_for_screen(&mut rig, "· running").await;
    app.keys("alt+p");
    app.wait_for_screen(&mut rig, "· paused").await;
    assert!(app.screen().contains("▶ Resume"), "{}", app.screen());
    app.keys("alt+p");
    app.wait_for_screen(&mut rig, "· running").await;
    // Quitting now would stop it: the quit dialog says so.
    assert_eq!(
        app.state.held().first().map(String::as_str),
        Some("1 Ritual attack will stop")
    );
    app.keys("alt+k");
    app.wait_for_screen(&mut rig, "cancelled").await;
    assert!(app.state.held().is_empty());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// F4 review: dialog answers are routed by dialog id, not queue order.
/// The scope question arrives while the palette is open (deferred); the
/// palette then raises "Close tab?". Old code popped the scope question
/// for that answer, so `y` on "Close tab?" started the out-of-scope
/// attack. Now it closes the tab (cancelling the attack), and the scope
/// question, opening late for a closed tab, starts nothing either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_never_reaches_another_dialogs_question() {
    let mut rig = RealEngine::start().await;
    let (origin, connections) = counting_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.request(AppRequest::SendToRitual {
        request: request(),
        target: echo_target(origin.port()),
        positions: vec![span_of("abc")],
    });
    app.act(Action::SelectTab(TabId(3))).keys("alt+right");
    app.paste("one");
    app.keys("f4");
    // The palette opens before the engine's question arrives.
    app.act(Action::CommandPalette);
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Palette(_))),
        "{}",
        app.screen()
    );
    assert_eq!(app.state.deferred.len(), 1, "the scope question waits");
    app.type_text("Close Ritual tab");
    app.keys("enter");
    assert!(
        app.screen().contains("Close tab?"),
        "the close question is shown first: {}",
        app.screen()
    );
    app.keys("y");
    assert_eq!(app.toast(), "Closed Ritual #1");
    // The scope question opens now; Tab, Enter after the grace confirms
    // it, but its tab and attack are gone.
    assert!(
        app.screen().contains("Attack a host out of scope?"),
        "{}",
        app.screen()
    );
    app.tick(past_grace());
    app.keys("tab enter");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(rig.engine.handle().ritual_attacks(), 0);
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// F4 review: the out-of-scope dialog wraps a long host instead of
/// cutting it; the whole `scheme://host:port` stays visible.
#[test]
fn the_scope_dialog_shows_a_long_host_in_full() {
    let host = format!("{}.{}.example.test", "a".repeat(60), "b".repeat(46));
    assert_eq!(host.len(), 120);
    let label = target_label(&Target::new(Scheme::Https, &host, 65535));
    let mut app = App::sized(100, 30);
    app.request(AppRequest::ConfirmWhenFree(Box::new(scope_dialog(
        &label, 3,
    ))));
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    // The box's own text: what shows beside it is not the dialog's.
    let joined: String = screen
        .lines()
        .filter_map(|l| l.split('┃').nth(1))
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace() && !matches!(c, '│' | '┃'))
        .collect();
    assert!(
        joined.contains(&format!("{label}isnotinscope")),
        "{label} cut:\n{screen}"
    );
    assert!(!screen.contains('…'), "{screen}");
    assert_screen!(app, "ritual_scope_long_host");
}

/// QA-37: a click inside the out-of-scope dialog's grace (on Start or on
/// Cancel) leaves nothing behind: Esc right after the grace cancels at
/// once; Esc inside the grace cancels too; and a press made in the grace
/// whose release comes after it fires nothing.
#[test]
fn a_click_in_the_scope_grace_never_makes_esc_inert() {
    let open = || {
        let mut app = App::sized(140, 40);
        app.request(AppRequest::ConfirmWhenFree(Box::new(scope_dialog(
            "http://127.0.0.1:18001",
            3,
        ))));
        app.state.dirty = true;
        app.settle();
        assert!(app.state.overlay.is_some(), "{}", app.screen());
        app
    };
    for button in ["Start attack ]", "[ Cancel ]"] {
        let mut app = open();
        let (x, y) = app.find_text(button);
        // Press and release inside the grace; `release` then moves the
        // clock to the grace's end.
        app.press(x, y).release(x, y);
        assert!(app.state.overlay.is_some(), "{button}: swallowed");
        app.keys("esc");
        assert!(app.state.overlay.is_none(), "{button}: {}", app.screen());
    }
    // Esc inside the grace.
    let mut app = open();
    app.keys("esc");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    // A press in the grace, released after it on Start: nothing fires,
    // and Esc still cancels.
    let mut app = open();
    let (x, y) = app.find_text("Start attack ]");
    app.press(x, y);
    app.tick(past_grace());
    app.release(x, y);
    assert!(app.state.overlay.is_some(), "{}", app.screen());
    app.keys("esc");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
}

// ---- chaos findings: CQ-11, CQ-7, CQ-4 ----------------------------------------

/// The playtest's set: `Numbers`, `To` = i64::MAX.
fn huge_numbers(i: &mut Ritual) {
    tab_mut(i).setup.sets[0] = SetSetup {
        kind: SetKind::Numbers,
        numbers: NumberRange::new(1, i64::MAX),
        ..SetSetup::default()
    };
}

/// CQ-11: Start with a count above the request cap asks nothing, starts
/// nothing and names the real maximum; CQ-7: the user is left in the view
/// that needs fixing, not in Results.
#[test]
fn a_count_above_the_cap_is_refused_before_any_question() {
    let (mut i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    huge_numbers(&mut i);
    assert_eq!(
        tab(&i).setup.estimate(2).label(),
        "too many requests · max 100,000,000"
    );
    for from in [RitualView::Positions, RitualView::Payloads] {
        tab_mut(&mut i).view = from;
        let mut c = cx();
        i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
        let reqs = c.take_requests();
        assert!(
            !reqs
                .iter()
                .any(|r| matches!(r, AppRequest::Confirm(_) | AppRequest::ConfirmWhenFree(_))),
            "no question: {reqs:?}"
        );
        let texts: Vec<&str> = reqs
            .iter()
            .filter_map(|r| match r {
                AppRequest::Toast(t, _) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["Not started · max 100,000,000 requests"]);
        assert_eq!(tab(&i).attack, AttackState::Idle);
        assert_eq!(tab(&i).view, RitualView::Payloads, "from {from:?}");
    }
    // A count at the cap is not refused here (no engine in this test).
    tab_mut(&mut i).setup.sets[0].numbers = NumberRange::new(1, 50_000_000);
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
    assert_eq!(toasts(&mut c), ["The engine is still starting · try again"]);
}

/// CQ-7: a count only the engine can know (a wordlist counted at start)
/// that is too large comes back as a rejection: the same words, and the
/// Payloads view instead of an empty Results.
#[test]
fn the_engines_size_refusal_returns_to_payloads() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    let t = tab_mut(&mut i);
    t.attack = AttackState::Starting(7);
    t.view = RitualView::Results;
    let why = hexe_core::ritual::PlanError::TooLarge.to_string();
    assert_eq!(why, "the attack would send more than 100,000,000 requests");
    let mut c = cx();
    i.on_engine(
        &EngineNotice::ritual(7, RitualUpdate::Rejected(why)),
        &mut c,
    );
    assert_eq!(toasts(&mut c), ["Not started · max 100,000,000 requests"]);
    assert_eq!(tab(&i).view, RitualView::Payloads);
    // Any other rejection keeps Results and its own words.
    let t = tab_mut(&mut i);
    t.attack = AttackState::Starting(8);
    t.view = RitualView::Results;
    i.on_engine(
        &EngineNotice::ritual(8, RitualUpdate::Rejected("boom".into())),
        &mut c,
    );
    assert_eq!(toasts(&mut c), ["Not started · boom"]);
    assert_eq!(tab(&i).view, RitualView::Results);
}

/// CQ-7: a number too large for the field says so with the maximum, the
/// field stays open, and its error is taken away by the next valid value.
#[test]
fn a_too_large_number_names_the_maximum_and_a_valid_one_clears_it() {
    use crate::tools::recast::input::LineInput;
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    let t = tab_mut(&mut i);
    t.setup.sets[0].kind = SetKind::Numbers;
    t.view = RitualView::Payloads;
    t.forms[0].edit = Some((form::Field::To, LineInput::new("99999999999999999999999")));
    let mut c = cx();
    i.handle(&Action::Confirm, &mut c);
    const TOO_LARGE: &str = "Too large · max 9,223,372,036,854,775,807";
    assert_eq!(toasts(&mut c), [TOO_LARGE]);
    assert!(
        tab(&i).forms[0].edit.is_some(),
        "the field stays open on the value that needs fixing"
    );
    // QA-CQ1-T2: the rejected text is selected: typing replaces it.
    i.handle(
        &Action::Key(KeyChord::new(
            crate::keymap::Mods::NONE,
            crate::keymap::chord::Key::Char('5'),
        )),
        &mut c,
    );
    // A valid value: committed, and the stale error is dismissed.
    i.handle(&Action::Confirm, &mut c);
    let reqs = c.take_requests();
    assert!(
        reqs.iter()
            .any(|r| matches!(r, AppRequest::DismissToast(t) if t == TOO_LARGE)),
        "{reqs:?}"
    );
    assert_eq!(tab(&i).setup.sets[0].numbers.to, 5);
    assert!(tab(&i).forms[0].edit.is_none());
    // The app takes exactly that toast away, and no other.
    let mut app = App::sized(80, 24);
    app.request(AppRequest::Toast(TOO_LARGE.into(), ToastLevel::Warn));
    assert_eq!(app.toast(), TOO_LARGE);
    app.request(AppRequest::DismissToast("something else".into()));
    assert_eq!(app.toast(), TOO_LARGE);
    app.request(AppRequest::DismissToast(TOO_LARGE.into()));
    assert_eq!(app.toast(), "");
}

/// CQ-4: both out-of-scope questions say "add it to the scope", so both
/// offer the button. It drops the waiting attack, starts nothing, and
/// hands the host to Target's scope path.
#[test]
fn the_out_of_scope_questions_offer_add_to_scope_and_it_starts_nothing() {
    for cast in [None, Some("probe")] {
        let (mut i, _) = with_positions(vec![span_of("abc")]);
        let t = tab_mut(&mut i);
        t.attack = AttackState::Starting(7);
        t.started_from = RitualView::Payloads;
        t.view = RitualView::Results;
        t.quick_cast = cast.map(str::to_owned);
        let mut c = cx();
        i.on_engine(
            &EngineNotice::ritual(
                7,
                RitualUpdate::NeedsConfirmation {
                    target: target(),
                    total: 3,
                },
            ),
            &mut c,
        );
        let reqs = c.take_requests();
        let dialog = reqs
            .iter()
            .find_map(|r| match r {
                AppRequest::ConfirmWhenFree(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no dialog: {reqs:?}"));
        assert_eq!(dialog.extras.len(), 1, "{cast:?}");
        assert_eq!(dialog.extras[0].label, "Add to scope");
        assert!(
            dialog
                .message
                .iter()
                .any(|l| l == "Add to scope adds the host · then press Start again"),
            "{:?}",
            dialog.message
        );
        // Still Cancel by default; the letter presses the extra button.
        assert_eq!(dialog.selected, crate::dialog::Button::Cancel);
        let mut d = (*dialog).clone();
        assert_eq!(
            d.handle(&Action::Key(KeyChord::new(
                crate::keymap::Mods::NONE,
                crate::keymap::chord::Key::Char('a')
            ))),
            crate::dialog::Outcome::Extra(0)
        );
        let mut c = cx();
        i.on_dialog_extra(dialog.id, 0, &mut c);
        let reqs = c.take_requests();
        assert!(
            matches!(reqs.as_slice(), [AppRequest::IncludeHost(h)] if h == "a.test"),
            "{reqs:?}"
        );
        assert_eq!(tab(&i).attack, AttackState::Idle, "nothing started");
        assert_eq!(tab(&i).view, RitualView::Payloads, "back where Start was");
        // The dialog's id answers nothing any more.
        i.on_dialog(dialog.id, true, &mut c);
        assert_eq!(tab(&i).attack, AttackState::Idle);
        assert!(c.take_requests().is_empty());
    }
}

/// QA-TX9-T2: the `Saved recipe` list is the one read when the field
/// opened: a fresh read opens the menu with it (a new file listed); an
/// empty read opens the typed-name field, checked against that read.
#[test]
fn the_saved_recipe_field_uses_a_fresh_library_read() {
    use crate::engine::recipe_run::LibraryReply;
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Payloads;
    tab_mut(&mut i).rule_kind = super::setup::RuleKind::Recipe;
    let shelf = |stem: &str| hexe_core::recipe::ShelfRecipe {
        stem: stem.into(),
        recipe: {
            let mut r = hexe_core::recipe::Recipe::new(stem);
            r.operations
                .push(hexe_core::recipe::RecipeOp::new("upper-case"));
            r
        },
        stamp: hexe_core::recipe::FileStamp::of(b""),
    };
    tab_mut(&mut i).recipe_ask = Some(41);
    let mut c = cx();
    i.on_engine(
        &crate::engine::EngineNotice::RecipeLibrary {
            request: 41,
            reply: Box::new(LibraryReply::Shelf(Ok(vec![shelf("fresh")]))),
        },
        &mut c,
    );
    assert_eq!(tab(&i).recipe_rows, ["fresh"]);
    assert!(c
        .take_requests()
        .iter()
        .any(|r| matches!(r, AppRequest::OpenMenu(_))));
    // An empty read: the typed field opens, checked against it.
    tab_mut(&mut i).recipe_ask = Some(42);
    i.on_engine(
        &crate::engine::EngineNotice::RecipeLibrary {
            request: 42,
            reply: Box::new(LibraryReply::Shelf(Ok(Vec::new()))),
        },
        &mut c,
    );
    assert_eq!(tab(&i).recipe_list.as_ref().map(Vec::len), Some(0));
    assert!(tab_mut(&mut i)
        .form_state()
        .is_some_and(|s| s.edit.is_some()));
    // An answer nobody asked for changes nothing.
    tab_mut(&mut i).recipe_list = None;
    i.on_engine(
        &crate::engine::EngineNotice::RecipeLibrary {
            request: 99,
            reply: Box::new(LibraryReply::Shelf(Ok(vec![shelf("x")]))),
        },
        &mut c,
    );
    assert!(tab(&i).recipe_list.is_none());
}

/// F-KC-14 (ux-loop iter 2): the empty `+ Add item` field that reopens
/// after each item is not an item; Start with it open adds nothing, so
/// the header's count is what runs.
#[test]
fn start_with_the_empty_add_field_open_adds_no_item() {
    let (mut i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    tab_mut(&mut i).view = RitualView::Payloads;
    let mut c = cx();
    i.handle(&Action::Paste("aaa".into()), &mut c);
    assert_eq!(tab(&i).setup.sets[0].items.len(), 1);
    if let Some(f) = tab_mut(&mut i).forms.get_mut(0) {
        f.edit = Some((super::form::Field::ItemAdd, LineInput::new("")));
    }
    i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
    assert_eq!(tab(&i).setup.sets[0].items.len(), 1, "no empty item");
    assert_eq!(tab(&i).setup.estimate(2).label(), "2 requests");
}

/// Playtest A4: a wordlist pasted while `+ Add item` is open (it reopens
/// after every item) is one item per line, not one glued item. `\r\n`
/// and blank lines are handled; the field stays open, empty.
#[test]
fn a_pasted_wordlist_into_the_open_add_field_is_one_item_per_line() {
    use super::form::Field;
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Payloads;
    let mut c = cx();
    if let Some(f) = tab_mut(&mut i).forms.get_mut(0) {
        f.edit = Some((Field::ItemAdd, LineInput::new("pre-")));
    }
    i.handle(
        &Action::Paste("admin\r\nroot\n\n\r\nguest\n".into()),
        &mut c,
    );
    let items: Vec<&[u8]> = tab(&i).setup.sets[0]
        .items
        .iter()
        .map(Vec::as_slice)
        .collect();
    assert_eq!(items, [&b"pre-admin"[..], b"root", b"guest"]);
    let edit = tab(&i).forms[0].edit.as_ref().map(|(f, l)| (*f, l.text()));
    assert_eq!(edit, Some((Field::ItemAdd, "")), "keeps adding");
    assert!(toasts(&mut c).contains(&"Added 3 items".to_owned()));
}

/// Playtest A4: one line (a trailing line break included) still goes
/// into the open field, at the caret; nothing is committed.
#[test]
fn a_single_line_paste_stays_in_the_open_add_field() {
    use super::form::Field;
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Payloads;
    let mut c = cx();
    if let Some(f) = tab_mut(&mut i).forms.get_mut(0) {
        f.edit = Some((Field::ItemAdd, LineInput::new("ad")));
    }
    i.handle(&Action::Paste("min\r\n".into()), &mut c);
    assert!(tab(&i).setup.sets[0].items.is_empty());
    let edit = tab(&i).forms[0].edit.as_ref().map(|(f, l)| (*f, l.text()));
    assert_eq!(edit, Some((Field::ItemAdd, "admin")));
}

/// Playtest A4: lines pasted into an item being edited follow that item,
/// in order; the list's cap holds and the paste says what it left out.
#[test]
fn a_multi_line_paste_into_an_edited_item_follows_it_and_respects_the_cap() {
    use super::form::Field;
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Payloads;
    let mut c = cx();
    i.handle(&Action::Paste("a\nz".into()), &mut c);
    if let Some(f) = tab_mut(&mut i).forms.get_mut(0) {
        f.edit = Some((Field::Item(0), LineInput::new("a")));
    }
    i.handle(&Action::Paste("1\nb\nc".into()), &mut c);
    let items = |i: &Ritual| -> Vec<String> {
        tab(i).setup.sets[0]
            .items
            .iter()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .collect()
    };
    assert_eq!(items(&i), ["a1", "b", "c", "z"]);
    assert!(tab(&i).forms[0].edit.is_none(), "the edit closed");

    // Two free places: the first two lines go in, the third is named.
    let max = super::setup::MAX_LIST_ITEMS;
    tab_mut(&mut i).setup.sets[0].items = vec![b"x".to_vec(); max - 2];
    if let Some(f) = tab_mut(&mut i).forms.get_mut(0) {
        f.edit = Some((Field::ItemAdd, LineInput::new("")));
    }
    let mut c = cx();
    i.handle(&Action::Paste("p\nq\nr".into()), &mut c);
    assert_eq!(tab(&i).setup.sets[0].items.len(), max);
    assert!(
        toasts(&mut c)
            .iter()
            .any(|t| t.contains("Added 2 items") && t.contains("1 line left out")),
        "says what did not fit"
    );
}

/// F-KC-15 (ux-loop iter 2): an idle tab that keeps old rows says
/// `not started · N results kept`, never `0/0 · idle` over them.
#[test]
fn an_idle_tab_with_kept_results_says_so() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    feed(
        &mut i,
        vec![result(0, "a", Some(200)), result(1, "b", Some(404))],
        2,
    );
    tab_mut(&mut i).attack = AttackState::Idle;
    tab_mut(&mut i).view = RitualView::Results;
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    let screen = app.screen();
    assert!(screen.contains("not started · 2 results kept"), "{screen}");
    assert!(!screen.contains("0/0 · idle"), "{screen}");
}

/// UX-02-01 (ux-loop iter 2): a mouse user steps a payload Type both ways
/// with single clicks on `‹` / `›` (wrapping), with no key event.
#[test]
fn a_click_on_an_arrow_steps_the_value_both_ways() {
    let (mut i, _) = with_positions(vec![span_of("abc")]);
    tab_mut(&mut i).view = RitualView::Payloads;
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    let arrow = |app: &App, fwd: bool| -> (u16, u16) {
        app.hits()
            .lowered()
            .find_map(|(r, t)| match t {
                HitTarget::Button(a) => match **a {
                    Action::Ritual(RitualCmd::FormStep(_, f))
                        if f == fwd
                            && app
                                .screen()
                                .lines()
                                .nth(usize::from(r.y))
                                .is_some_and(|l| l.contains("Type")) =>
                    {
                        Some((r.x, r.y))
                    }
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or_else(|| panic!("no arrow target: {}", app.screen()))
    };
    let (x, y) = arrow(&app, true);
    let row_text = |app: &App| -> String {
        let s = app.screen();
        let line = s.lines().nth(usize::from(y)).unwrap_or_default();
        line.split('‹').nth(1).unwrap_or_default().to_owned()
    };
    let type_line = row_text;
    let first = type_line(&app);
    app.click(x, y);
    let second = type_line(&app);
    assert_ne!(first, second, "› steps forward");
    let (x, y) = arrow(&app, false);
    app.click(x, y);
    assert_eq!(type_line(&app), first, "‹ steps back");
    app.click(x, y);
    assert_ne!(type_line(&app), first, "‹ wraps from the first value");
}

/// UX-03-06 #3 (F-KC-08): editing the target from a view that does not
/// draw it switches to Positions, so the field is never invisible.
#[test]
fn the_target_edit_is_never_an_invisible_field() {
    for from in [
        RitualView::Payloads,
        RitualView::Options,
        RitualView::Results,
    ] {
        let mut app = App::sized(120, 40);
        app.install(Box::new(preloaded()));
        app.act(Action::SelectTab(TabId(3)));
        app.act(Action::Ritual(RitualCmd::Show(from)));
        app.act(Action::Ritual(RitualCmd::EditTarget));
        let screen = app.screen();
        assert!(screen.contains("Target"), "{from:?}\n{screen}");
        assert!(
            screen.contains("Enter"),
            "the field's own keys: {from:?}\n{screen}"
        );
    }
}

/// UX-03-05 #3 (F-MC-06): every `‹` / `›` step target sits on the arrow
/// drawn there, selected row or not, so the first click steps.
#[test]
fn every_step_target_is_on_its_drawn_arrow() {
    for view in [RitualView::Payloads, RitualView::Options] {
        let (mut i, _) = with_positions(vec![span_of("abc")]);
        tab_mut(&mut i).view = view;
        let mut app = App::sized(120, 40);
        app.install(Box::new(i));
        app.act(Action::SelectTab(TabId(3)));
        let screen = app.screen();
        let lines: Vec<&str> = screen.lines().collect();
        let mut seen = 0;
        for (r, t) in app.hits().lowered() {
            let HitTarget::Button(a) = t else { continue };
            let Action::Ritual(RitualCmd::FormStep(_, fwd)) = **a else {
                continue;
            };
            seen += 1;
            let glyph = lines
                .get(usize::from(r.y))
                .and_then(|l| l.chars().nth(usize::from(r.x)));
            let want = if fwd { '›' } else { '‹' };
            assert_eq!(glyph, Some(want), "{view:?} at {r:?}\n{screen}");
        }
        assert!(seen >= 2, "{view:?}: arrows drawn\n{screen}");
    }
}
// ---- K2: the payload encoding is a visible control ---------------------------

/// The Positions screen of a lens-shell app holding `ritual`, Positions
/// list focused.
fn k2_app(ritual: Ritual) -> App {
    let mut app = App::sized(120, 30);
    app.lens();
    app.install(Box::new(ritual));
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Positions)));
    app.settle();
    app
}

fn k2_encodings(i: &Ritual) -> Vec<Encoding> {
    tab(i).points.iter().map(|p| p.encoding.clone()).collect()
}

/// K2: every point row shows its encoding as a labelled control, and the
/// list has the whole-attack switch above the points.
#[test]
fn k2_point_rows_and_the_switch_show_the_encoding() {
    let (i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    let defaults: Vec<&str> = tab(&i)
        .points
        .iter()
        .map(|p| p.context.default_encoding().label())
        .collect();
    let app = k2_app(i);
    let screen = app.screen();
    assert!(screen.contains("Encode payloads ‹ default ›"), "{screen}");
    for d in defaults {
        assert!(screen.contains(&format!("encode ‹ {d} ›")), "{d}\n{screen}");
    }
}

/// K2, keyboard: on the switch row ←/→/Enter set every point to none and
/// back to its default; on a point row ←/→ step that point only, and the
/// switch then reads `mixed`.
#[test]
fn k2_the_switch_and_the_point_control_work_by_keyboard() {
    let (mut i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    i.views[0].set_focus(POINTS);
    let mut c = cx();
    let key = |k: Key| Action::Key(KeyChord::new(Mods::NONE, k));
    let defaults = k2_encodings(&i);
    assert!(
        defaults.iter().any(|e| *e != Encoding::None),
        "the fixture has an encoded point"
    );
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::Default);
    // Row 1 is the switch.
    i.handle(&Action::ScrollDown, &mut c);
    assert_eq!(tab(&i).point_row, ROW_ENCODE);
    i.handle(&key(Key::Right), &mut c);
    assert!(k2_encodings(&i).iter().all(|e| *e == Encoding::None));
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::None);
    assert_eq!(toasts(&mut c), ["Payloads go in raw at every point"]);
    i.handle(&key(Key::Enter), &mut c);
    assert_eq!(k2_encodings(&i), defaults);
    assert_eq!(
        toasts(&mut c),
        ["Payloads are encoded for each point's place"]
    );
    i.handle(&key(Key::Left), &mut c);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::None);
    i.handle(&Action::Confirm, &mut c);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::Default);
    // The first point's row steps that point only.
    i.handle(&Action::ScrollDown, &mut c);
    assert_eq!(tab(&i).point_row, FIRST_POINT);
    i.handle(&key(Key::Right), &mut c);
    let now = k2_encodings(&i);
    assert_ne!(now[0], defaults[0]);
    assert_eq!(now[1], defaults[1]);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::Mixed);
    // From mixed: forward is none, back is default.
    i.handle(&Action::ScrollUp, &mut c);
    i.handle(&key(Key::Left), &mut c);
    assert_eq!(k2_encodings(&i), defaults);
    // The palette actions do the same from anywhere.
    i.handle(&Action::Ritual(RitualCmd::EncodeNone), &mut c);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::None);
    i.handle(&Action::Ritual(RitualCmd::EncodeDefault), &mut c);
    assert_eq!(k2_encodings(&i), defaults);
    // With no points there is nothing to set, and it says so.
    i.handle(&Action::Ritual(RitualCmd::ClearPoints), &mut c);
    toasts(&mut c);
    i.handle(&Action::Ritual(RitualCmd::EncodeNone), &mut c);
    assert_eq!(toasts(&mut c), ["No positions yet · nothing to set"]);
}

/// K2, mouse: a click on a point's `‹` / `›` steps its encoding, a click
/// on the switch's marks sets every point, and the list's menu lists the
/// choices with `none` among them.
#[test]
fn k2_the_switch_and_the_point_control_work_by_mouse() {
    let (i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    let defaults = k2_encodings(&i);
    let mut app = k2_app(i);
    let encodings = |app: &App| {
        app.state
            .tools
            .get(ToolId::Ritual.index())
            .and_then(|t| t.as_any())
            .and_then(|a| a.downcast_ref::<Ritual>())
            .map(k2_encodings)
            .unwrap_or_default()
    };
    // The marks sit where they are drawn: `‹` right after the label.
    let (lx, ly) = app.find_text("encode ‹");
    let back = app.find(|t| {
        matches!(t, HitTarget::Button(a)
            if **a == Action::Ritual(RitualCmd::EncodingStep(0, false)))
    });
    assert_eq!(back, (lx + 7, ly), "{}", app.screen());
    let (sx, sy) = app.find_text("Encode payloads ‹");
    let all_back = app.find(|t| {
        matches!(t, HitTarget::Button(a)
            if **a == Action::Ritual(RitualCmd::EncodeAllStep(false)))
    });
    assert_eq!(all_back, (sx + 16, sy), "{}", app.screen());
    // The first point's forward mark.
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a)
            if **a == Action::Ritual(RitualCmd::EncodingStep(0, true)))
    });
    app.click(x, y);
    app.settle();
    let now = encodings(&app);
    assert_ne!(now[0], defaults[0], "{}", app.screen());
    assert_eq!(now[1], defaults[1]);
    assert!(app.screen().contains("‹ mixed ›"), "{}", app.screen());
    // Its back mark returns it.
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a)
            if **a == Action::Ritual(RitualCmd::EncodingStep(0, false)))
    });
    app.click(x, y);
    app.settle();
    assert_eq!(encodings(&app), defaults);
    // The switch's mark: every point raw.
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a)
            if **a == Action::Ritual(RitualCmd::EncodeAllStep(true)))
    });
    app.click(x, y);
    app.settle();
    assert!(encodings(&app).iter().all(|e| *e == Encoding::None));
    assert!(app.screen().contains("‹ none ›"), "{}", app.screen());
    // The point's menu: the choices, `none` and the default named.
    let (x, y) = app.find_text("encode ‹");
    app.click(x, y);
    app.right_click(x, y);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Encode payloads at"), "{screen}");
    assert!(screen.contains("(default)"), "{screen}");
    assert!(
        screen.contains("Every point: no encoding (raw)"),
        "{screen}"
    );
    let (mx, my) = app.find_text("(default)");
    app.hover(mx, my);
    app.click(mx, my);
    app.settle();
    let now = encodings(&app);
    assert_eq!(now[0], defaults[0], "the menu row set the point's default");
    assert_eq!(now[1], Encoding::None, "the other point is untouched");
}

/// QA-2915: where raw is every point's default (a header value here; a
/// JWT claim, a GraphQL field, a multipart name and raw JSON alike) the
/// switch read `default`, a step toasted "Payloads go in raw at every
/// point" and nothing changed. The row now says what is in effect, has
/// no step marks, and a step says why; once a point is set by hand the
/// switch steps again, and every step changes something.
#[test]
fn k2_the_switch_is_fixed_where_raw_is_every_points_default() {
    let (mut i, _) = with_positions(vec![span_of("a.test")]);
    assert_eq!(
        tab(&i).points.as_slice()[0].context.default_encoding(),
        Encoding::None,
        "the fixture's point is raw by default"
    );
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::Raw);
    i.views[0].set_focus(POINTS);
    let mut c = cx();
    let key = |k: Key| Action::Key(KeyChord::new(Mods::NONE, k));
    i.handle(&Action::ScrollDown, &mut c);
    assert_eq!(tab(&i).point_row, ROW_ENCODE);
    // Every way to step it: nothing changes, and it says why (never
    // "go in raw" as if that were news).
    for step in [
        key(Key::Right),
        key(Key::Left),
        key(Key::Enter),
        Action::Confirm,
        Action::Ritual(RitualCmd::EncodeAllStep(true)),
    ] {
        i.handle(&step, &mut c);
        assert_eq!(k2_encodings(&i), [Encoding::None], "{step:?}");
        assert_eq!(
            toasts(&mut c),
            [
                "Payloads go in raw at every point · it is each point's default here · \
              a point's own row sets another encoding"
            ],
            "{step:?}"
        );
    }
    // On screen: the word for what is in effect, no marks, no step
    // target; the hint under the list names the reason.
    let mut app = k2_app(i);
    let screen = app.screen();
    assert!(
        screen.contains("Encode payloads raw (the default here)"),
        "{screen}"
    );
    assert!(!screen.contains("Encode payloads ‹"), "{screen}");
    assert!(
        screen.contains("raw is every point's default here"),
        "{screen}"
    );
    assert!(!app.hits().lowered().any(|(_, t)| {
        matches!(t, HitTarget::Button(a)
            if matches!(**a, Action::Ritual(RitualCmd::EncodeAllStep(_))))
    }));
    // The menu's two rows are both what is on, greyed with the reason.
    let (x, y) = app.find_text("Encode payloads raw");
    app.right_click(x, y);
    app.settle();
    let screen = app.screen();
    for row in [
        "✓ Every point: its default encoding  raw by default",
        "✓ Every point: no encoding (raw)     raw by default",
    ] {
        assert!(screen.contains(row), "{row}\n{screen}");
    }
    app.keys("esc");
    // A point set by hand: the switch steps again, both ways change
    // something and the toasts are true.
    let mut c = cx();
    let i = app
        .state
        .tools
        .get_mut(ToolId::Ritual.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Ritual>())
        .unwrap_or_else(|| panic!("no Ritual"));
    i.handle(&Action::Ritual(RitualCmd::EncodingStep(0, true)), &mut c);
    assert_ne!(k2_encodings(i), [Encoding::None]);
    assert_eq!(encode_all(&tab(i).points), EncodeAll::Mixed);
    i.handle(&Action::Ritual(RitualCmd::EncodeAllStep(true)), &mut c);
    assert_eq!(k2_encodings(i), [Encoding::None]);
    assert_eq!(toasts(&mut c), ["Payloads go in raw at every point"]);
    assert_eq!(encode_all(&tab(i).points), EncodeAll::Raw);
    // The palette actions say why nothing changes.
    i.handle(&Action::Ritual(RitualCmd::EncodeNone), &mut c);
    assert_eq!(k2_encodings(i), [Encoding::None]);
    assert_eq!(toasts(&mut c).len(), 1);
    // A point whose default encodes beside it: `default`, and it steps.
    let (mut i, _) = with_positions(vec![span_of("a.test"), span_of("pw")]);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::Default);
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::EncodeAllStep(true)), &mut c);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::None);
    assert_eq!(toasts(&mut c), ["Payloads go in raw at every point"]);
    i.handle(&Action::Ritual(RitualCmd::EncodeNone), &mut c);
    assert_eq!(
        toasts(&mut c),
        ["Payloads already go in raw at every point"]
    );
    i.handle(&Action::Ritual(RitualCmd::EncodeAllStep(true)), &mut c);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::Default);
    assert_eq!(
        toasts(&mut c),
        ["Payloads are encoded for each point's place"]
    );
    i.handle(&Action::Ritual(RitualCmd::EncodeDefault), &mut c);
    assert_eq!(
        toasts(&mut c),
        ["Every point already has its default encoding"]
    );
    // No points: the same rule (a word, no marks, the reason).
    i.handle(&Action::Ritual(RitualCmd::ClearPoints), &mut c);
    toasts(&mut c);
    assert_eq!(encode_all(&tab(&i).points), EncodeAll::Empty);
    i.handle(&Action::Ritual(RitualCmd::EncodeAllStep(true)), &mut c);
    assert_eq!(toasts(&mut c), ["No positions yet · nothing to set"]);
    for state in [
        EncodeAll::Default,
        EncodeAll::None,
        EncodeAll::Mixed,
        EncodeAll::Empty,
        EncodeAll::Raw,
        EncodeAll::Layers,
    ] {
        assert_eq!(
            state.fixed_why().is_some(),
            state.fixed_menu_why().is_some(),
            "{state:?}"
        );
        assert_eq!(
            state.fixed_why().is_some(),
            state.fixed_hint().is_some(),
            "{state:?}"
        );
    }
}

/// K2 UX review: at 80x24 the point row keeps a label on its control.
/// The place (`body param ·`) gives way first; the label stays `encode`
/// while it fits and shortens to `enc` when it does not (a longer name,
/// a narrower pane); the marks are never alone while `enc` fits.
#[test]
fn k2_the_point_row_keeps_its_label_at_80x24() {
    let at = |first: &str| {
        let (i, _) = with_positions(vec![span_of(first), span_of("pw")]);
        let mut app = App::sized(80, 24);
        app.lens();
        app.install(Box::new(i));
        app.act(Action::SelectTab(TabId(3)));
        app.act(Action::Ritual(RitualCmd::Show(RitualView::Positions)));
        app.settle();
        app
    };
    let app = at("al");
    let screen = app.screen();
    assert!(screen.contains("1 user encode ‹ URL (form) ›"), "{screen}");
    assert!(!screen.contains("body param"), "{screen}");
    // A longer name (the path's): `enc`, never the bare marks.
    let app = at("login");
    let screen = app.screen();
    assert!(screen.contains(" enc ‹ URL (path) ›"), "{screen}");
    assert!(screen.contains("2 pass encode ‹ URL (form) ›"), "{screen}");
    // The step target is still on the drawn mark.
    let (lx, ly) = app.find_text("enc ‹");
    let back = app.find(|t| {
        matches!(t, HitTarget::Button(a)
            if **a == Action::Ritual(RitualCmd::EncodingStep(0, false)))
    });
    assert_eq!(back, (lx + 4, ly), "{screen}");
    // With room, the whole label and the place.
    let (i, _) = with_positions(vec![span_of("abc"), span_of("pw")]);
    let screen = k2_app(i).screen();
    assert!(screen.contains("· encode ‹ URL (form) ›"), "{screen}");
}

/// K2: the Payloads processing rule is worded apart from the points'
/// encoding, and a layered point's fixed layers are not a control.
#[test]
fn k2_the_processing_rule_is_worded_apart() {
    assert_eq!(
        super::setup::RuleKind::UrlEncode.label(),
        "URL-encode payload (rule)"
    );
    assert!(super::setup::RuleKind::ALL
        .iter()
        .all(|k| !k.label().eq_ignore_ascii_case("encode payloads")));
    for id in ["ritual.encode_default", "ritual.encode_none"] {
        let action = Action::all().into_iter().find(|a| a.id() == id);
        let Some(action) = action else {
            panic!("{id} is a palette action");
        };
        let keymap = crate::keymap::Keymap::defaults().unwrap();
        let chain = [crate::keymap::Context::Ritual];
        assert!(
            keymap.bindings_for(&action, &chain).is_empty(),
            "{id}: no default chord"
        );
    }
}
