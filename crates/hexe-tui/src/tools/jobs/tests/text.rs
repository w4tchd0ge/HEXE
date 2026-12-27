//! Playtest A5 + F1: the lower pane's text is selectable and copyable
//! (mouse and keyboard), results are rows with a cursor and a menu, and a
//! row that names a URL opens in Recast without sending.

use hexe_core::tools::Discovery;

use super::*;
use crate::tools::recast::Recast;

fn url(u: &str, status: u16, length: u64) -> Discovery {
    Discovery::Url {
        url: u.to_owned(),
        status: Some(status),
        length: Some(length),
        words: None,
        lines: None,
        content_type: None,
        redirect: None,
    }
}

/// The hits of the ffuf job of [`ffuf_app`].
fn hits() -> Vec<Discovery> {
    vec![
        url("https://app.test/admin", 200, 1234),
        url("https://app.test/login?next=%2F", 302, 0),
        Discovery::Note {
            text: "calibrated".into(),
        },
        url("http://app.test:8080/api/v1/users", 401, 77),
    ]
}

/// A finished ffuf job (as run from Run a tool: no service) with
/// `parsed` results, its Results (`results`) or Output shown, at `w`×`h`.
fn ffuf_app(w: u16, h: u16, results: bool, parsed: Vec<Discovery>) -> App {
    let mut r = row(9, JobState::Done, "ffuf", "https://app.test/FUZZ");
    r.display_command = "ffuf -u https://app.test/FUZZ -w /lists/common.txt".into();
    r.results = parsed.len();
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs {
        clock: at(1_700_000_000 + 900),
        ..Jobs::default()
    };
    notice(&mut j, changed(r.clone()), Some(&port));
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(9),
            lines: vec![
                line(0, Stream::Stdout, "admin [Status: 200, Size: 1234]"),
                line(1, Stream::Stdout, "login [Status: 302, Size: 0]"),
                line(2, Stream::Stderr, "warn \u{1b}[31mred\u{1b}[0m"),
                line(3, Stream::Info, "Exited with code 0"),
            ],
        },
        Some(&port),
    );
    if results {
        act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
        let rec = JobRecord {
            summary: r,
            argv_redacted: vec!["ffuf".into()],
            output: Vec::new(),
            parsed,
            fresh: Vec::new(),
            transcript: Vec::new(),
            spec: None,
        };
        let reply = EngineNotice::Jobs {
            request: u64::try_from(port.calls().len()).unwrap_or(0),
            result: Ok(JobsReply::Record(Box::new(rec))),
        };
        notice(&mut j, reply, Some(&port));
    } else {
        act(&mut j, Action::Jobs(JobsCmd::Output), Some(&port));
    }
    let mut app = App::sized(w, h);
    app.install(Box::new(j));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.settle();
    app
}

fn jobs_mut(app: &mut App) -> &mut Jobs {
    match app
        .state
        .tools
        .get_mut(ToolId::Tools.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Jobs>())
    {
        Some(j) => j,
        None => panic!("no Jobs"),
    }
}

fn recast_mut(app: &mut App) -> &mut Recast {
    match app
        .state
        .tools
        .get_mut(ToolId::Recast.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

/// The requests of Recast's tabs, as text.
fn recast_requests(app: &mut App) -> Vec<String> {
    recast_mut(app)
        .set()
        .tabs()
        .iter()
        .map(|t| {
            assert!(!t.is_sending(), "Send to Recast never sends");
            assert!(t.history().is_empty(), "nothing was cast");
            String::from_utf8_lossy(t.request().as_bytes()).into_owned()
        })
        .collect()
}

const ADMIN_GET: &str =
    "GET /admin HTTP/1.1\r\nHost: app.test\r\nAccept: */*\r\nConnection: close\r\n\r\n";

#[test]
fn a_click_moves_the_result_cursor_and_focuses_the_pane() {
    let mut app = ffuf_app(80, 24, true, hits());
    assert_eq!(jobs_mut(&mut app).result_cursor, 0);
    let (x, y) = app.find_text("/api/v1/users");
    app.click(x, y);
    let j = jobs_mut(&mut app);
    assert_eq!(j.result_cursor, 3);
    assert_eq!(j.panes().focus(), OUTPUT);
    assert_eq!(
        j.cursor_url().as_deref(),
        Some("http://app.test:8080/api/v1/users")
    );
    // The row is a click target of the lower pane, by result index.
    let tool = app.active_tab();
    assert_eq!(
        app.hits().hit(x, y),
        Some(&HitTarget::Row {
            tool,
            pane: OUTPUT,
            row: 3
        })
    );
}

#[test]
fn the_keyboard_walks_the_result_rows() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/admin");
    app.click(x, y);
    app.keys("down down");
    assert_eq!(jobs_mut(&mut app).result_cursor, 2);
    assert_eq!(jobs_mut(&mut app).cursor_url(), None, "a note has no URL");
    app.keys("end");
    assert_eq!(jobs_mut(&mut app).result_cursor, 3);
    app.keys("down");
    assert_eq!(jobs_mut(&mut app).result_cursor, 3, "stops at the last");
    app.keys("home up");
    assert_eq!(jobs_mut(&mut app).result_cursor, 0);
}

#[test]
fn the_menu_sends_a_url_row_to_recast_without_sending() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/admin");
    app.right_click(x, y);
    let screen = app.screen();
    for label in [
        "Send to Recast",
        "Send to Ritual",
        "Copy row",
        "Copy URL",
        "Select all",
    ] {
        assert!(screen.contains(label), "{label}: {screen}");
    }
    let (mx, my) = app.find_text("Send to Recast");
    app.click(mx, my);
    assert_eq!(recast_requests(&mut app), [ADMIN_GET]);
    let tab = recast_mut(&mut app).set().tabs()[0].clone();
    let target = tab.target().expect("a target");
    assert_eq!(target.to_string(), "https://app.test");
}

#[test]
fn the_menu_key_opens_the_same_menu_and_the_output_menu_has_no_url_rows() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/admin");
    app.click(x, y);
    app.keys("shift+f10");
    let screen = app.screen();
    assert!(screen.contains("Send to Recast"), "{screen}");
    assert!(screen.contains("Copy row"), "{screen}");
    // Enter runs the first row: Send to Recast.
    app.keys("enter");
    assert_eq!(recast_requests(&mut app), [ADMIN_GET]);
    // The section's menu is the job's own, as before.
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.keys("esc");
    app.settle();
    let (tx, ty) = app.find_text("✓ ffuf");
    app.right_click(tx + 2, ty);
    let screen = app.screen();
    assert!(!screen.contains("Send to Recast"), "{screen}");
    assert!(screen.contains("Copy job command"), "{screen}");
    // Output: Copy selection and Select all, no URL rows.
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let (x, y) = app.find_text("admin [");
    app.right_click(x, y);
    let screen = app.screen();
    assert!(screen.contains("Copy selection"), "{screen}");
    assert!(screen.contains("select text first"), "{screen}");
    assert!(screen.contains("Select all"), "{screen}");
    assert!(!screen.contains("Send to Recast"), "{screen}");
    let (mx, my) = app.find_text("Select all");
    app.click(mx, my);
    assert!(jobs_mut(&mut app)
        .selected_text()
        .is_some_and(|t| t.starts_with("admin [") && t.ends_with("code 0")));
}

#[test]
fn enter_a_double_click_and_the_send_key_open_the_url_in_recast() {
    // Enter on the cursor row.
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/admin");
    app.click(x, y);
    app.keys("enter");
    assert_eq!(recast_requests(&mut app), [ADMIN_GET]);
    // A double click on another row; the port and the query are kept.
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/api/v1/users");
    app.dbl(x, y);
    assert_eq!(
        recast_requests(&mut app),
        ["GET /api/v1/users HTTP/1.1\r\nHost: app.test:8080\r\nAccept: */*\r\nConnection: close\r\n\r\n"]
    );
    // The Send to Recast action (its global key), from the keyboard.
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/login");
    app.click(x, y);
    app.act(Action::SendToRecast);
    assert_eq!(
        recast_requests(&mut app),
        ["GET /login?next=%2F HTTP/1.1\r\nHost: app.test\r\nAccept: */*\r\nConnection: close\r\n\r\n"]
    );
}

#[test]
fn a_row_without_a_url_is_not_sent_and_says_so() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("calibrated");
    app.click(x, y);
    app.act(Action::SendToRecast);
    assert!(recast_requests(&mut app).is_empty());
    assert!(
        app.toast().contains("select a result with a URL"),
        "{}",
        app.toast()
    );
    // Its menu rows say why.
    app.right_click(x, y);
    assert!(app.screen().contains("Send to Recast"), "{}", app.screen());
    app.keys("esc");
    // Only rows that name a URL have one.
    let note = Discovery::Note { text: "x".into() };
    assert_eq!(super::super::text::row_url(&note), None);
    assert_eq!(
        super::super::text::row_url(&url("https://a.test/x", 200, 1)).as_deref(),
        Some("https://a.test/x")
    );
}

#[test]
fn copy_takes_the_cursor_row_and_copy_url_the_url() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/admin");
    app.click(x, y);
    app.state.clipboard = crate::clipboard::Clipboard::default();
    app.keys("ctrl+c");
    let row = app.state.clipboard.internal().map(str::to_owned);
    assert_eq!(
        row.as_deref(),
        Some("url    200   1234 B  https://app.test/admin")
    );
    app.act(Action::CopyUrl);
    assert_eq!(
        app.state.clipboard.internal(),
        Some("https://app.test/admin")
    );
}

#[test]
fn a_drag_selects_result_text_and_copies_it_as_shown() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("https://app.test/admin");
    // From the `h` of the first row's URL to the `0` of the second row's
    // status, one row down.
    let (x2, y2) = app.find_text("302");
    assert_eq!(y2, y + 1);
    let copied = app.drag_copy((x, y), (x2 + 2, y2));
    assert_eq!(copied.as_deref(), Some("https://app.test/admin\nurl    30"));
    assert!(jobs_mut(&mut app).sel.range().is_some());
    // Esc drops the selection; Copy is the row again.
    app.keys("esc");
    assert!(jobs_mut(&mut app).sel.range().is_none());
}

#[test]
fn a_drag_selects_output_text_and_copies_it_as_shown() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let (x, y) = app.find_text("login [Status");
    let (x2, y2) = app.find_text("warn ");
    assert_eq!(y2, y + 1);
    // Through the escape model: the copy is what the pane shows.
    let end = app.find_text("\\x1b[31mred");
    let copied = app.drag_copy((x, y), (end.0 + 8, y2));
    assert_eq!(
        copied.as_deref(),
        Some("login [Status: 302, Size: 0]\nwarn \\x1b[31m")
    );
    assert_eq!(x2, x);
    // A double click takes the word, a triple click the line.
    let (wx, wy) = app.find_text("admin [");
    app.dbl(wx + 1, wy);
    assert_eq!(jobs_mut(&mut app).selected_text().as_deref(), Some("admin"));
    app.triple(wx + 1, wy);
    assert_eq!(
        jobs_mut(&mut app).selected_text().as_deref(),
        Some("admin [Status: 200, Size: 1234]")
    );
}

#[test]
fn the_keyboard_selects_all_and_extends_by_shift_arrows() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let (x, y) = app.find_text("admin [");
    app.click(x, y);
    app.state.clipboard = crate::clipboard::Clipboard::default();
    // Nothing selected yet: Copy says so and copies nothing.
    app.keys("ctrl+c");
    assert_eq!(app.state.clipboard.internal(), None);
    assert!(app.toast().contains("Nothing selected"), "{}", app.toast());
    app.keys("ctrl+a ctrl+c");
    assert_eq!(
        app.state.clipboard.internal(),
        Some(
            "admin [Status: 200, Size: 1234]\nlogin [Status: 302, Size: 0]\n\
             warn \\x1b[31mred\\x1b[0m\nExited with code 0"
        )
    );
    // Shift+arrows from the caret the click placed.
    app.keys("esc");
    app.click(x, y);
    app.keys("shift+right shift+right shift+down");
    assert_eq!(
        jobs_mut(&mut app).selected_text().as_deref(),
        Some("admin [Status: 200, Size: 1234]\nlo")
    );
    app.keys("shift+end");
    assert_eq!(
        jobs_mut(&mut app).selected_text().as_deref(),
        Some("admin [Status: 200, Size: 1234]\nlogin [Status: 302, Size: 0]")
    );
    // In Results, walking the cursor drops the caret a click placed: the
    // selection then starts at the cursor row.
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/admin");
    app.click(x, y);
    app.keys("down shift+down");
    let text = jobs_mut(&mut app).selected_text().unwrap_or_default();
    assert!(text.starts_with("url    302"), "{text:?}");
    assert!(text.ends_with("next=%2F\n"), "{text:?}");
}

#[test]
fn the_selection_follows_the_text_when_the_scrollback_drops_lines() {
    use crate::render_view::select::TextPos;
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(1, JobState::Running, "nmap", "h")),
        None,
    );
    let many = |from: u64, n: u64| -> Vec<OutputLine> {
        (from..from + n)
            .map(|i| line(i, Stream::Stdout, &format!("line {i}")))
            .collect()
    };
    let full = u64::try_from(UI_SCROLLBACK).unwrap_or(0);
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(1),
            lines: many(0, full),
        },
        None,
    );
    j.sel
        .select(TextPos { line: 100, ch: 0 }, TextPos { line: 101, ch: 4 });
    assert_eq!(j.selected_text().as_deref(), Some("line 100\nline"));
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(1),
            lines: many(full, 40),
        },
        None,
    );
    assert_eq!(j.selected_text().as_deref(), Some("line 100\nline"));
}

/// A drag held past the pane's bottom edge keeps scrolling on the tick, and
/// any other input stops it (a lost release never leaves it scrolling).
#[test]
fn a_drag_held_past_the_edge_scrolls_and_other_input_stops_it() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let lines: Vec<OutputLine> = (4..200)
        .map(|i| line(i, Stream::Stdout, &format!("row {i}")))
        .collect();
    app.notice(EngineNotice::JobOutput {
        id: JobId(9),
        lines,
    });
    app.settle();
    // Scroll to the top, then press in the text and drag below the screen
    // without releasing.
    let (x, y) = app.pane(OUTPUT);
    app.click(x, y + 3);
    app.keys("home");
    assert!(!jobs_mut(&mut app).shown.follow);
    let (_, h) = app.size();
    app.press(x, y + 3);
    app.raw_event(crossterm::event::Event::Mouse(
        crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
            column: x,
            row: h - 1,
            modifiers: crossterm::event::KeyModifiers::NONE,
        },
    ));
    let after_drag = jobs_mut(&mut app).shown.top;
    assert!(
        jobs_mut(&mut app).sel.deadline().is_some(),
        "held: a tick is due"
    );
    app.tick(400);
    let held = jobs_mut(&mut app).shown.top;
    assert!(
        held > after_drag,
        "the held drag scrolled: {after_drag} -> {held}"
    );
    // Another input: no more auto-scroll.
    app.keys("up");
    assert!(jobs_mut(&mut app).sel.deadline().is_none());
}

/// (d): a gesture and a frame lay out the rows on screen, not the whole
/// scrollback (a drag over a full scrollback stays cheap).
#[test]
fn a_drag_over_a_full_scrollback_only_reads_the_visible_rows() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let lines: Vec<OutputLine> = (4..u64::try_from(UI_SCROLLBACK).unwrap_or(0))
        .map(|i| line(i, Stream::Stdout, &format!("row {i} {}", "x".repeat(200))))
        .collect();
    app.notice(EngineNotice::JobOutput {
        id: JobId(9),
        lines,
    });
    app.settle();
    let (x, y) = app.pane(OUTPUT);
    // Counted, not timed (a CPU budget failed under load): every text the
    // escape model lays out on this thread, for the gestures and their
    // frames. 20 drags of 34 events (press, 32 moves, release).
    let before = crate::ui::escape::laid_out();
    for _ in 0..20 {
        app.drag((x, y + 3), (x + 30, y + 5));
    }
    let laid = crate::ui::escape::laid_out() - before;
    let events = 20 * 34;
    // Laying the whole output out once per event would be ~5000 texts an
    // event; a gesture and its frame lay out the rows on screen a few
    // times over (61 an event when written), far under a twentieth of it.
    let whole = UI_SCROLLBACK - 4;
    assert!(
        laid <= events * (whole / 20),
        "{laid} texts laid out for {events} events ({} each; the output has {whole})",
        laid / events
    );
}

#[test]
fn snapshot_results_rows_80x24() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/login");
    app.click(x, y);
    assert_screen!(app, "jobs_results_rows");
}

#[test]
fn snapshot_results_rows_200x60() {
    let mut app = ffuf_app(200, 60, true, hits());
    let (x, y) = app.find_text("/login");
    app.click(x, y);
    assert_screen!(app, "jobs_results_rows");
}

#[test]
fn snapshot_results_menu_80x24() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("/admin");
    app.right_click(x, y);
    assert_screen!(app, "jobs_results_menu");
}

#[test]
fn the_cursor_row_and_the_selection_are_styled() {
    let mut app = ffuf_app(80, 24, true, hits());
    let (x, y) = app.find_text("https://app.test/admin");
    let (x2, y2) = app.find_text("302");
    app.drag((x, y), (x2 + 2, y2));
    insta::assert_snapshot!("jobs_results_selection_styled_80x24", app.styled());
}
// ---- Playtest F2: find in the output and the results ----------------------

fn count(app: &mut App) -> String {
    jobs_mut(app)
        .find()
        .map(|f| f.count_text())
        .unwrap_or_default()
}

/// Output, by keyboard: `/` opens the field, the text is matched as
/// typed without regard to case, Enter and the arrows walk the matches
/// (wrapping), the current match is the selection, Esc closes.
#[test]
fn find_walks_the_output_matches_by_keyboard() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let (x, y) = app.find_text("admin [Status");
    app.click(x, y);
    app.keys("/");
    assert!(app.screen().contains("Find ›"), "{}", app.screen());
    assert_eq!(count(&mut app), "");
    app.type_text("STATUS");
    assert_eq!(count(&mut app), "1 of 2");
    assert_eq!(
        jobs_mut(&mut app).selected_text().as_deref(),
        Some("Status")
    );
    assert!(app.screen().contains("1 of 2"), "{}", app.screen());
    app.keys("enter");
    assert_eq!(count(&mut app), "2 of 2");
    app.keys("enter");
    assert_eq!(count(&mut app), "1 of 2", "the walk wraps");
    app.keys("up");
    assert_eq!(count(&mut app), "2 of 2");
    app.keys("down");
    assert_eq!(count(&mut app), "1 of 2");
    // The escaped text is what is searched (as shown).
    app.keys("ctrl+a");
    app.type_text("\\x1b[31m");
    assert_eq!(count(&mut app), "1 of 1");
    app.type_text("zz");
    assert_eq!(count(&mut app), "no match");
    assert!(jobs_mut(&mut app).sel.range().is_none());
    assert!(app.screen().contains("no match"), "{}", app.screen());
    app.keys("esc");
    assert!(jobs_mut(&mut app).find().is_none());
    assert!(!app.screen().contains("Find ›"));
}

/// Results: the rows are searched as shown and the cursor goes to the
/// row of the match; new output lines are counted as they arrive.
#[test]
fn find_walks_the_result_rows_and_counts_new_lines() {
    let mut app = ffuf_app(80, 24, true, hits());
    app.act(Action::Search);
    app.type_text("App.Test");
    assert_eq!(count(&mut app), "1 of 3");
    assert_eq!(jobs_mut(&mut app).result_cursor, 0);
    app.act(Action::Jobs(JobsCmd::FindNext));
    assert_eq!(jobs_mut(&mut app).result_cursor, 1);
    app.act(Action::Jobs(JobsCmd::FindNext));
    assert_eq!(jobs_mut(&mut app).result_cursor, 3, "the note has no match");
    app.act(Action::Jobs(JobsCmd::FindPrev));
    assert_eq!(jobs_mut(&mut app).result_cursor, 1);
    // The other view is searched with the same text.
    app.act(Action::Jobs(JobsCmd::Output));
    app.act(Action::Search);
    app.keys("ctrl+a");
    app.type_text("status");
    assert_eq!(count(&mut app), "1 of 2");
    app.notice(EngineNotice::JobOutput {
        id: JobId(9),
        lines: vec![line(4, Stream::Stdout, "late [Status: 500]")],
    });
    app.settle();
    assert_eq!(count(&mut app), "1 of 3");
}

/// QA F2: with the field open on a growing output, each notice reads the
/// new lines only (not the whole scrollback), drops the matches of lines
/// that left it, and the matches equal a fresh scan.
#[test]
fn find_on_a_growing_output_reads_only_the_new_lines() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let long = |i: u64| {
        line(
            i,
            Stream::Stdout,
            &format!("row {i} hit {}", "x".repeat(100)),
        )
    };
    let lines: Vec<OutputLine> = (4..u64::try_from(UI_SCROLLBACK).unwrap_or(0))
        .map(long)
        .collect();
    app.notice(EngineNotice::JobOutput {
        id: JobId(9),
        lines,
    });
    app.settle();
    app.act(Action::Search);
    app.type_text("hit");
    let before = jobs_mut(&mut app).find().map_or(0, |f| f.chars_read());
    assert!(
        before > 100 * 4000,
        "the first scan reads everything: {before}"
    );
    // 200 notices of one line each, past the scrollback's end (the oldest
    // lines drop out).
    let first = u64::try_from(UI_SCROLLBACK).unwrap_or(0);
    for seq in first..first + 200 {
        app.notice(EngineNotice::JobOutput {
            id: JobId(9),
            lines: vec![long(seq)],
        });
    }
    app.settle();
    let after = jobs_mut(&mut app).find().map_or(0, |f| f.chars_read());
    let per_line = 120;
    assert!(
        after - before <= 200 * per_line,
        "200 one-line notices read {} characters",
        after - before
    );
    // The same matches a fresh scan finds, on the same lines.
    let j = jobs_mut(&mut app);
    let fresh = super::super::find::scan(&j.lower_text(), &['h', 'i', 't']);
    let kept = j.find().map(|f| f.hits().to_vec()).unwrap_or_default();
    assert_eq!(kept, fresh.0);
    assert_eq!(kept.len(), UI_SCROLLBACK);
    assert!(count(&mut app).ends_with("5,000") || count(&mut app) == "5,000 matches");
}

/// Mouse: the menu opens the field, `›` `‹` step, `×` closes; a click in
/// the text gives the keys back and keeps the matches.
#[test]
fn find_by_mouse() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let (x, y) = app.find_text("admin [Status");
    app.right_click(x, y);
    let (mx, my) = app.find_text("Find…");
    app.click(mx, my);
    assert!(jobs_mut(&mut app).find_editing(), "{}", app.screen());
    app.type_text("size");
    assert_eq!(count(&mut app), "1 of 2");
    // (`Find › ` has the glyph too: the button is the one before `×`.)
    let (bx, by) = app.find_text("›  ×");
    app.click(bx, by);
    assert_eq!(count(&mut app), "2 of 2");
    let (bx, by) = app.find_text("‹");
    app.click(bx, by);
    assert_eq!(count(&mut app), "1 of 2");
    // A click in the text: the field keeps its text, the pane has the keys.
    let (x, y) = app.find_text("login [");
    app.click(x, y);
    assert!(!jobs_mut(&mut app).find_editing());
    assert!(app.screen().contains("Find › size"), "{}", app.screen());
    // A click on the field takes the keys again.
    let (fx, fy) = app.find_text("Find ›");
    app.click(fx + 8, fy);
    assert!(jobs_mut(&mut app).find_editing());
    let (bx, by) = app.find_text("×");
    app.click(bx, by);
    assert!(jobs_mut(&mut app).find().is_none());
}

/// A full scrollback of long lines: every keystroke scans within the
/// bounds, the far match is scrolled to, and nothing takes seconds.
#[test]
fn find_over_a_full_scrollback_is_bounded() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let last = u64::try_from(UI_SCROLLBACK).unwrap_or(0) - 1;
    let lines: Vec<OutputLine> = (4..=last)
        .map(|i| line(i, Stream::Stdout, &format!("row {i} {}", "x".repeat(200))))
        .collect();
    app.notice(EngineNotice::JobOutput {
        id: JobId(9),
        lines,
    });
    app.settle();
    app.act(Action::Search);
    let watch = crate::testkit::cpu::Work::start();
    app.type_text("x");
    // Every x of every line: capped, said with a plus.
    assert!(count(&mut app).ends_with("10,000+"), "{}", count(&mut app));
    app.keys("ctrl+a");
    app.type_text("row 77 ");
    assert_eq!(count(&mut app), "1 of 1");
    assert!(app.screen().contains("row 77 "), "{}", app.screen());
    app.keys("ctrl+a");
    app.type_text(&format!("row {last} "));
    assert_eq!(count(&mut app), "1 of 1");
    assert!(
        app.screen().contains(&format!("row {last} ")),
        "{}",
        app.screen()
    );
    assert!(
        watch.cpu() < Duration::from_secs(5),
        "typing took {:?}",
        watch.cpu()
    );
}

#[test]
fn snapshot_find_80x24_and_200x60() {
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = ffuf_app(w, h, false, Vec::new());
        app.act(Action::Search);
        app.type_text("status");
        app.keys("enter");
        assert_screen!(app, "jobs_find");
    }
}

/// The matches are drawn: the one that is not current carries the
/// theme's search-hit colours, the text beside it does not.
#[test]
fn find_draws_every_match_on_screen() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    app.act(Action::Search);
    app.type_text("status");
    let theme = app.state.theme;
    let (x2, y2) = app.find_text("login [Status");
    let buf = app.buffer();
    let bg = |x: u16, y: u16| {
        buf.cell(ratatui::layout::Position::new(x, y))
            .and_then(|c| c.style().bg)
    };
    assert_eq!(bg(x2 + 7, y2), Some(theme.match_bg), "the other match");
    assert_eq!(bg(x2 + 12, y2), Some(theme.match_bg));
    assert_ne!(bg(x2, y2), Some(theme.match_bg));
    assert_ne!(bg(x2 + 13, y2), Some(theme.match_bg));
}

/// The three actions are in the palette and carry no default chord.
#[test]
fn the_find_actions_have_no_default_chord() {
    let app = ffuf_app(80, 24, false, Vec::new());
    for cmd in [JobsCmd::FindNext, JobsCmd::FindPrev, JobsCmd::FindClose] {
        let action = Action::Jobs(cmd);
        assert!(Action::all().contains(&action), "{cmd:?}");
        assert!(
            app.state
                .keymap
                .bindings_for(&action, &app.state.chain())
                .is_empty(),
            "{cmd:?}"
        );
    }
}

/// Playtest A3: the scroll bar of the lower pane (its owner's pane).
fn lower_bar(app: &App) -> Option<(Rect, crate::hit::ScrollBar)> {
    app.hits()
        .regions()
        .iter()
        .rev()
        .find_map(|(r, t)| match t {
            HitTarget::ScrollBar(b)
                if matches!(b.owner, crate::hit::ScrollOwner::Pane { pane: OUTPUT, .. }) =>
            {
                Some((*r, **b))
            }
            _ => None,
        })
}

fn bar_thumb(track: Rect, b: &crate::hit::ScrollBar) -> (u16, u16) {
    let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb for {b:?}"));
    (track.x, track.y + t.pos)
}

/// Playtest A3 "everywhere": the wrapped output has a bar in a column of
/// its own (a wrapped line never rewraps under the thumb); a drag to the
/// top shows the first line and stops following, back down follows again.
#[test]
fn the_wrapped_output_has_a_bar_of_its_own_and_drags_by_line() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    let lines: Vec<OutputLine> = (4..120)
        .map(|i| line(i, Stream::Stdout, &format!("row {i} {}", "y".repeat(90))))
        .collect();
    app.notice(EngineNotice::JobOutput {
        id: JobId(9),
        lines,
    });
    app.settle();
    assert!(jobs_mut(&mut app).wrap, "wrap is on by default");
    let (track, b) = lower_bar(&app).unwrap_or_else(|| panic!("no bar:\n{}", app.screen()));
    assert_eq!(b.offset + b.view, b.total, "following: at the end");
    // The text stops one cell short of the bar.
    let text = jobs_mut(&mut app).text_area;
    assert_eq!(text.right(), track.x, "{text:?} {track:?}");
    assert_screen!(app, "a3_jobs_wrapped_output_bar");
    app.drag(bar_thumb(track, &b), (track.x, 0));
    let (track, top) = lower_bar(&app).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(top.offset, 0);
    assert!(!jobs_mut(&mut app).shown.follow);
    assert!(
        app.screen().contains("admin [Status: 200"),
        "{}",
        app.screen()
    );
    app.drag(bar_thumb(track, &top), (track.x, 23));
    assert!(jobs_mut(&mut app).shown.follow, "the end follows again");
}

/// Playtest A3 "everywhere": Results scroll by result; the bar is in
/// results and a press on the track pages.
#[test]
fn the_results_view_has_a_bar_that_pages_and_drags() {
    let many: Vec<Discovery> = (0..60)
        .map(|i| url(&format!("https://app.test/p{i}"), 200, i))
        .collect();
    let mut app = ffuf_app(80, 24, true, many);
    let (track, b) = lower_bar(&app).unwrap_or_else(|| panic!("no bar:\n{}", app.screen()));
    assert_eq!((b.total, b.offset), (60, 0));
    app.click(track.x, track.bottom() - 1);
    let (_, paged) = lower_bar(&app).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(paged.offset, b.view, "one page down");
    app.drag(bar_thumb(track, &paged), (track.x, 23));
    let (_, end) = lower_bar(&app).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(end.offset + end.view, end.total, "the last page");
    assert!(app.screen().contains("/p59"), "{}", app.screen());
    let mut wide = ffuf_app(
        200,
        60,
        true,
        (0..90)
            .map(|i| url(&format!("https://app.test/p{i}"), 200, i))
            .collect(),
    );
    wide.settle();
    assert!(lower_bar(&wide).is_some(), "{}", wide.screen());
    assert_screen!(wide, "a3_jobs_results_bar");
}

/// JB: a click on a result in a section may come before the job's record:
/// when that arrives, the result it was about is on screen.
#[test]
fn a_clicked_result_is_scrolled_to_when_the_record_arrives() {
    let many: Vec<Discovery> = (0..100)
        .map(|i| url(&format!("https://app.test/p{i}"), 200, i))
        .collect();
    let mut r = row(9, JobState::Done, "ffuf", "https://app.test/FUZZ");
    r.results = many.len();
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(changed(r.clone()));
    app.settle();
    app.act(Action::Jobs(JobsCmd::GoResult(JobId(9), 99)));
    app.settle();
    assert!(!app.screen().contains("/p99"), "{}", app.screen());
    // No engine here: the read it asked for, by hand.
    let rec = JobRecord {
        summary: r,
        argv_redacted: vec!["ffuf".into()],
        output: Vec::new(),
        parsed: many,
        fresh: Vec::new(),
        transcript: Vec::new(),
        spec: None,
    };
    let arrives = |app: &mut App, request| {
        jobs_mut(app).waits.record = Some((request, JobId(9)));
        app.notice(EngineNotice::Jobs {
            request,
            result: Ok(JobsReply::Record(Box::new(rec.clone()))),
        });
        app.settle();
    };
    arrives(&mut app, 77);
    assert_eq!(jobs_mut(&mut app).result_cursor, 99);
    assert!(app.screen().contains("/p99"), "{}", app.screen());
    // R2-JOBS-1: read again (the job ended), it leaves the list where the
    // user scrolled it.
    jobs_mut(&mut app).scroll_results(-50);
    let top = jobs_mut(&mut app).result_top;
    arrives(&mut app, 78);
    let j = jobs_mut(&mut app);
    assert_eq!((j.result_top, j.result_cursor), (top, 99));
    assert!(!app.screen().contains("/p99"), "{}", app.screen());
}

/// A short output that fits keeps its whole width and draws no bar.
#[test]
fn a_wrapped_output_that_fits_has_no_bar() {
    let mut app = ffuf_app(80, 24, false, Vec::new());
    assert!(lower_bar(&app).is_none(), "{}", app.screen());
    let (text, cols) = {
        let j = jobs_mut(&mut app);
        (j.text_area, j.text_cols)
    };
    assert_eq!(text.width, cols);
    assert!(text.right() >= 79, "the whole width: {text:?}");
}
