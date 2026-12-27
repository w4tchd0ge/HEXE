//! AT9 fix round — the Tier-3 run panel driven **through the app** (keymap,
//! hit map, overlay dispatch), the way the live playtest drove the binary:
//! the real Start handler over a scripted model transport, the gates that
//! refuse it, the panel not trapping app-level keys, the typed line taking
//! every printable key, keyboard approve / deny, fail-closed deny on hide /
//! stop / halt / quit, and one disclosure across every surface.
//!
//! No real model and no network beyond loopback: the engine-backed tests
//! inject a scripted [`ModelTransport`] through the engine's test seam
//! (`set_tier3_starter`), which replaces only the building of the HTTP
//! transport; every gate before it and `start_tier3` itself are the real ones.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use hexe_core::apprentice::driver::endpoint::Endpoint;
use hexe_core::apprentice::driver::run::{ModelBody, ModelReply, ModelTransport, TransportError};
use hexe_core::apprentice::tier3::{
    ActivityKind, Answer, ApprovalRequest, EndpointPosture, RunBudget, UploadDisclosure,
};
use hexe_core::apprentice::tools::DetailLine;
use hexe_core::scope::{Scope, ScopeRule};

use crate::action::Action;
use crate::app::Overlay;
use crate::apprentice::{ApprenticeCmd as Cmd, ComposeKind, Tier3Panel, Tier3Tab};
use crate::engine::apprentice::{ApprenticeSnapshot, DriverConfig, Tier3Snapshot, Tier3Start};
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::testkit::engine::RealEngine;
use crate::testkit::App;
use crate::tools::ToolId;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// An idle snapshot whose configured endpoint is `posture`.
fn idle(posture: EndpointPosture) -> Tier3Snapshot {
    Tier3Snapshot {
        endpoint_configured: true,
        planned_disclosure: Some(UploadDisclosure::for_run(&posture)),
        ..Tier3Snapshot::default()
    }
}

fn local() -> EndpointPosture {
    EndpointPosture::local("127.0.0.1:11434")
}

/// A running snapshot with `approvals` parked.
fn running(approvals: Vec<ApprovalRequest>) -> Tier3Snapshot {
    Tier3Snapshot {
        running: true,
        endpoint_configured: true,
        upload_disclosure: Some(UploadDisclosure::for_run(&local())),
        approvals,
        ..Tier3Snapshot::default()
    }
}

/// The app with the run panel open over `snap` (no engine: the snapshot
/// stays what the test set).
fn open(w: u16, h: u16, snap: Tier3Snapshot) -> App {
    let mut app = App::sized(w, h);
    app.state.tier3_snapshot = snap;
    app.act(Action::Apprentice(Cmd::Tier3Show));
    assert!(panel_shown(&app), "the run panel opens");
    app
}

fn panel(app: &App) -> Tier3Panel {
    match &app.state.overlay {
        Some(Overlay::Apprentice(w)) => w.tier3.clone().expect("the run panel"),
        other => panic!("the run panel is not shown: {other:?}"),
    }
}

fn panel_shown(app: &App) -> bool {
    matches!(&app.state.overlay, Some(Overlay::Apprentice(w)) if w.tier3.is_some())
}

/// The text typed into the open line.
fn typed(app: &App) -> String {
    panel(app)
        .compose
        .expect("a line is being typed")
        .input
        .text()
        .to_owned()
}

/// The status line (the last screen row).
fn status(app: &App) -> String {
    app.screen().lines().last().unwrap_or_default().to_owned()
}

// ---------------------------------------------------------------------------
// The typed line (must-fix 5)
// ---------------------------------------------------------------------------

#[test]
fn the_typed_line_takes_every_printable_ascii_key() {
    let mut app = open(130, 40, idle(local()));
    app.keys("g");
    assert_eq!(app.chain(), vec![Context::TextInput], "a bare text field");
    let all: String = (0x20u8..0x7f).map(char::from).collect();
    app.type_text(&all);
    assert_eq!(typed(&app), all, "every printable key is text");
    // The letters alone, as the playtest typed them.
    let mut app = open(130, 40, running(Vec::new()));
    app.keys("m");
    app.type_text("abcdefghijklmnopqrstuvwxyz");
    assert_eq!(typed(&app), "abcdefghijklmnopqrstuvwxyz");
    assert!(panel_shown(&app), "no letter left the panel");
}

#[test]
fn a_pasted_block_is_one_line_joined_by_spaces() {
    let mut app = open(130, 40, idle(local()));
    app.keys("g");
    app.paste("find an IDOR\r\n  in the cart\n\nand report it\n");
    assert_eq!(typed(&app), "find an IDOR in the cart and report it");
}

#[test]
fn a_long_line_scrolls_and_keeps_the_caret_in_view() {
    use crate::apprentice::tier3::compose_window;
    let text = format!("{}TAIL", "b".repeat(300));
    // Caret at the end: the tail is shown, the head is cut with an ellipsis.
    let v = compose_window(&text, text.len(), 40);
    assert!(v.cut_left && !v.cut_right, "{v:?}");
    assert!(v.shown.ends_with("TAIL"), "{v:?}");
    assert!(v.caret < 40, "the caret is inside the field: {v:?}");
    // Caret at the start: the head is shown, the tail cut.
    let v = compose_window(&text, 0, 40);
    assert!(!v.cut_left && v.cut_right && v.caret == 0, "{v:?}");
    // A short line is shown whole.
    let v = compose_window("abc", 3, 40);
    assert_eq!(
        (v.shown.as_str(), v.caret, v.cut_left, v.cut_right),
        ("abc", 3, false, false)
    );
    // Hostile text never panics and never shows a raw control char.
    let v = compose_window("a\u{202e}b\u{1b}[31m\u{0}é漢", 4, 12);
    assert!(!v.shown.chars().any(char::is_control), "{v:?}");

    // On screen: the caret is drawn on the line and the tail is visible.
    let mut app = open(130, 40, idle(local()));
    app.keys("g");
    app.type_text(&text);
    let screen = app.screen();
    let row = screen
        .lines()
        .find(|l| l.contains("goal> "))
        .unwrap_or_else(|| panic!("no goal line:\n{screen}"));
    assert!(
        row.contains("TAIL"),
        "the end of the text is in view: {row}"
    );
    assert!(row.contains("goal> …"), "the cut is on the left: {row}");
}

#[test]
fn the_typed_line_shows_a_caret() {
    let mut app = open(130, 40, idle(local()));
    app.keys("g");
    app.type_text("abc");
    let screen = app.screen();
    let (y, row) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("goal> abc"))
        .unwrap_or_else(|| panic!("no goal line:\n{screen}"));
    // The caret sits just past the typed text.
    let before = row.split("goal> abc").next().unwrap_or_default();
    let col = unicode_width::UnicodeWidthStr::width(before) + "goal> abc".len();
    let caret = app.cursor().expect("the terminal caret is placed");
    assert_eq!((usize::from(caret.0), usize::from(caret.1)), (col, y));
    // Moving it left moves the caret, not the text.
    app.keys("left left");
    let caret = app.cursor().expect("caret");
    assert_eq!(usize::from(caret.0), col - 2);
}

// ---------------------------------------------------------------------------
// Not a trap (must-fix 2, 3), keys (must-fix 4), hints (must-fix 6)
// ---------------------------------------------------------------------------

#[test]
fn app_level_keys_reach_their_handlers_from_inside_the_panel() {
    // Help, the palette and the three quick menus open above the panel,
    // which comes back when they close.
    for (chord, what) in [
        ("f1", "help"),
        ("?", "help by its letter"),
        ("ctrl+shift+p", "palette"),
        ("ctrl+g", "navigation menu"),
        ("f8", "mode menu"),
        ("alt+;", "Space menu"),
    ] {
        let mut app = open(130, 40, idle(local()));
        app.keys(chord);
        assert!(
            matches!(
                app.state.overlay,
                Some(Overlay::Help(_) | Overlay::Palette(_) | Overlay::Quick(_))
            ),
            "{what} ({chord}) opens over the panel: {:?}",
            app.state.overlay
        );
        app.keys("esc");
        assert!(panel_shown(&app), "{what}: the panel comes back");
    }
    // The window toggle closes this panel too.
    let mut app = open(130, 40, idle(local()));
    app.keys("ctrl+shift+a");
    assert!(app.state.overlay.is_none(), "the toggle hides the panel");
    // `z` opens the lens.
    let mut app = open(130, 40, idle(local()));
    app.keys("z");
    assert!(app.state.overlay.is_none());
    assert_eq!(app.active(), ToolId::Apprentice, "the lens is shown");
    // Quit asks; cancelling it returns to the panel.
    let mut app = open(130, 40, idle(local()));
    app.keys("ctrl+q");
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    app.keys("esc");
    assert!(panel_shown(&app));
    assert!(!app.state.should_quit);
    app.keys("ctrl+q y");
    assert!(app.state.should_quit, "quit quits from the panel");
}

#[test]
fn help_over_the_panel_lists_the_panels_keys() {
    let mut app = open(130, 40, idle(local()));
    app.keys("f1");
    let screen = app.screen();
    assert!(screen.contains("Apprentice run panel"), "{screen}");
    assert!(screen.contains("Tier 3 run: start"), "{screen}");
}

#[test]
fn every_panel_control_has_a_key_and_the_palette_finds_the_family() {
    let app = App::sized(130, 40);
    let chain = [Context::ApprenticeRun];
    for cmd in [
        Cmd::Tier3SelNext,
        Cmd::Tier3SelPrev,
        Cmd::Tier3TabNext,
        Cmd::Tier3TabPrev,
        Cmd::Tier3Approve,
        Cmd::Tier3Deny,
        Cmd::Tier3DenyAll,
        Cmd::Tier3AllowAlways,
        Cmd::Tier3Start,
        Cmd::Tier3Pause,
        Cmd::Tier3Resume,
        Cmd::Tier3Stop,
        Cmd::Tier3Compose(ComposeKind::Message),
        Cmd::Tier3Compose(ComposeKind::Goal),
        Cmd::Tier3ClearGoals,
        Cmd::Tier3CancelItem,
        Cmd::Halt,
        Cmd::Toggle,
        Cmd::Zoom,
    ] {
        let action = Action::Apprentice(cmd);
        assert!(
            !app.state.keymap.bindings_for(&action, &chain).is_empty(),
            "{} has no key in the run panel",
            action.id()
        );
    }
    // Halt keeps its key while a line is typed.
    assert!(!app
        .state
        .keymap
        .bindings_for(&Action::Apprentice(Cmd::Halt), &[Context::TextInput])
        .is_empty());
    // Allow always is its own, deliberate key: never the approve key.
    let approve = app
        .state
        .keymap
        .bindings_for(&Action::Apprentice(Cmd::Tier3Approve), &chain);
    let always = app
        .state
        .keymap
        .bindings_for(&Action::Apprentice(Cmd::Tier3AllowAlways), &chain);
    assert!(approve.iter().all(|c| !always.contains(c)));
    // Every Tier-3 palette row says `Tier 3`, so `tier` finds the family.
    for cmd in Cmd::all().into_iter().filter(|c| c.is_tier3()) {
        assert!(
            Action::Apprentice(cmd).title().contains("Tier 3"),
            "{}",
            cmd.meta().0
        );
    }
}

#[test]
fn the_status_line_shows_the_panels_own_hints() {
    let app = open(130, 40, idle(local()));
    let line = status(&app);
    assert!(line.contains("s start"), "{line}");
    assert!(line.contains("g goal"), "{line}");
    assert!(line.contains("Esc hide"), "{line}");
    assert!(
        !line.contains("z open") && !line.contains("Enter start"),
        "{line}"
    );

    // Approvals: the keys the rows' `[y]` `[n]` show, and what hide means.
    let mut app = open(130, 40, running(vec![send_approval(7)]));
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Approvals)));
    let line = status(&app);
    assert!(
        line.contains("y approve") && line.contains("n deny"),
        "{line}"
    );
    assert!(line.contains("hide = deny"), "{line}");
    assert!(line.contains("halt"), "the panic button is named: {line}");

    // While typing: what Enter and Esc do.
    let mut app = open(130, 40, idle(local()));
    app.keys("g");
    let line = status(&app);
    assert!(
        line.contains("Enter queue goal") && line.contains("Esc cancel"),
        "{line}"
    );
}

#[test]
fn rows_and_views_move_by_keyboard() {
    let mut snap = running(vec![send_approval(7), send_approval(8), send_approval(9)]);
    snap.paused = false;
    let mut app = open(130, 40, snap);
    assert_eq!(panel(&app).tab, Tier3Tab::Run);
    app.keys("tab");
    assert_eq!(panel(&app).tab, Tier3Tab::Plan);
    app.keys("shift+tab left");
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals);
    app.keys("down down down down");
    assert_eq!(panel(&app).sel, 2, "clamped to the list");
    app.keys("up k");
    assert_eq!(panel(&app).sel, 0);
    app.keys("j");
    assert_eq!(panel(&app).sel, 1);
}

#[test]
fn the_view_and_the_queued_goals_survive_hide_and_the_other_window() {
    let mut app = open(130, 40, idle(local()));
    app.keys("g");
    app.type_text("find an IDOR");
    app.keys("enter");
    assert_eq!(panel(&app).goals, vec!["find an IDOR".to_owned()]);
    assert!(
        app.screen().contains("[queued] find an IDOR"),
        "{}",
        app.screen()
    );
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Coverage)));
    // Hide and show.
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    app.act(Action::Apprentice(Cmd::Tier3Show));
    assert_eq!(panel(&app).tab, Tier3Tab::Coverage);
    assert_eq!(panel(&app).goals.len(), 1);
    // The ordinary window in between.
    app.keys("esc ctrl+shift+a");
    assert!(matches!(&app.state.overlay, Some(Overlay::Apprentice(w)) if w.tier3.is_none()));
    app.keys("esc");
    app.act(Action::Apprentice(Cmd::Tier3Show));
    assert_eq!(panel(&app).tab, Tier3Tab::Coverage);
    assert_eq!(panel(&app).goals.len(), 1);
    // Clearing them is a key, and says so.
    app.keys("shift+g");
    assert!(panel(&app).goals.is_empty());
    assert_eq!(app.toast(), "Queued goals cleared");
}

// ---------------------------------------------------------------------------
// No false confirmations (must-fix 7)
// ---------------------------------------------------------------------------

#[test]
fn a_control_that_cannot_act_says_why() {
    // Nothing runs and there is no engine: nothing can be delivered or set.
    let mut app = open(130, 40, idle(local()));
    app.act(Action::Apprentice(Cmd::Tier3AllowAlways));
    assert_eq!(app.toast(), "Allow always not set · nothing is waiting");
    app.act(Action::Apprentice(Cmd::Tier3Compose(ComposeKind::Message)));
    assert_eq!(app.toast(), "No run is active · nothing to message");
    assert!(panel(&app).compose.is_none(), "no line opens for no run");
    for cmd in [Cmd::Tier3Pause, Cmd::Tier3Resume, Cmd::Tier3Stop] {
        app.act(Action::Apprentice(cmd));
        assert_eq!(app.toast(), "No run is active", "{cmd:?}");
    }
    // A goal typed before a run is kept and shown, never dropped.
    app.keys("g");
    app.type_text("map the admin API");
    app.keys("enter");
    assert_eq!(app.toast(), "Goal queued · Start seeds the run with it");
    assert!(app.screen().contains("[queued] map the admin API"));
    // An empty line submits nothing and stays open.
    app.keys("g enter");
    assert!(panel(&app).compose.is_some());
    app.keys("esc");
    // The list is bounded; the ninth says so and keeps its text.
    for i in 0..7 {
        app.keys("g");
        app.type_text(&format!("goal {i}"));
        app.keys("enter");
    }
    assert_eq!(panel(&app).goals.len(), 8);
    app.keys("g");
    app.type_text("one too many");
    app.keys("enter");
    assert!(
        app.toast().starts_with("Not queued · 8 goals at most"),
        "{}",
        app.toast()
    );
    assert_eq!(typed(&app), "one too many", "the text is kept");

    // A run that ended under the typed message: not delivered, text kept.
    let mut app = open(130, 40, running(Vec::new()));
    app.keys("m");
    app.type_text("look at the login form");
    app.keys("enter");
    assert_eq!(app.toast(), "Not delivered · no run is active");
    assert_eq!(typed(&app), "look at the login form");

    // Allow always with a request waiting but no run behind it (no engine).
    let mut app = open(130, 40, running(vec![send_approval(7)]));
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Approvals)));
    app.keys("shift+a");
    assert_eq!(app.toast(), "Allow always not set · no run is active");
    // And `y` on a request that is gone says so instead of `Approved`.
    app.tick(settle_ms());
    app.keys("y");
    assert_eq!(app.toast(), "That request is no longer waiting");
}

#[test]
fn y_from_another_view_only_shows_the_request() {
    let mut app = open(130, 40, running(vec![send_approval(7)]));
    assert_eq!(panel(&app).tab, Tier3Tab::Run);
    app.keys("y");
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals, "shown first");
    assert_eq!(app.toast(), "Read the request, then answer it");
    // From a hidden panel a palette approve / allow-always only opens it.
    app.keys("esc");
    for cmd in [
        Cmd::Tier3Approve,
        Cmd::Tier3ApproveAll,
        Cmd::Tier3AllowAlways,
    ] {
        app.state.toast = None;
        app.act(Action::Apprentice(cmd));
        assert!(panel_shown(&app));
        assert_eq!(app.toast(), "", "{cmd:?} acted on a request not yet seen");
        app.keys("esc");
    }
}

fn send_approval(id: u64) -> ApprovalRequest {
    ApprovalRequest {
        id,
        summary: "POST http://shop.example/cart".into(),
        method: Some("POST".into()),
        url: Some("http://shop.example/cart".into()),
        host: Some("shop.example".into()),
        target: Some("shop.example:80".into()),
        label: "POST shop.example:80 /cart".into(),
        detail: vec![
            DetailLine {
                label: "method".into(),
                value: "POST".into(),
            },
            DetailLine {
                label: "url".into(),
                value: "http://shop.example/cart".into(),
            },
        ],
        truncated: false,
        mutating: true,
        at: std::time::SystemTime::UNIX_EPOCH,
    }
}

// ---------------------------------------------------------------------------
// One disclosure across the surfaces (must-fix 8)
// ---------------------------------------------------------------------------

/// The engine snapshot of a **remote** configured endpoint with the MCP
/// server off (the playtest's `cap/29`).
fn remote_configured(plaintext: bool) -> ApprenticeSnapshot {
    let mut s = ApprenticeSnapshot::default();
    s.driver.remote = true;
    s.driver.plaintext = plaintext;
    s.driver.endpoint_label = Some("192.0.2.10:443".into());
    s.driver.model = Some("mock".into());
    s
}

#[test]
fn no_surface_claims_local_while_the_endpoint_is_remote() {
    let remote = EndpointPosture::remote("192.0.2.10:443");
    for size in [(130, 40), (200, 50), (90, 30)] {
        // The run panel.
        let mut app = App::sized(size.0, size.1);
        app.state.set_apprentice_snapshot(remote_configured(false));
        app.state.tier3_snapshot = idle(remote.clone());
        app.act(Action::Apprentice(Cmd::Tier3Show));
        let screen = app.screen();
        assert!(screen.contains("leaves this box"), "{screen}");
        assert!(!screen.contains("stays on this box"), "{screen}");
        assert!(
            screen.contains("Start is refused"),
            "allow_remote is off: {screen}"
        );
        // The ordinary window.
        app.keys("esc ctrl+shift+a");
        let screen = app.screen();
        let edge = screen
            .lines()
            .find(|l| l.contains(" Apprentice ") && l.contains('━'))
            .unwrap_or_else(|| panic!("no window edge:\n{screen}"));
        assert!(edge.contains("remote"), "{edge}");
        assert!(!edge.contains("local"), "{edge}");
        // The lens.
        app.keys("esc");
        app.act(Action::Apprentice(Cmd::Show));
        let screen = app.screen();
        assert!(!screen.contains("never leaves this box"), "{screen}");
        assert!(
            screen.contains("nothing sent yet · remote endpoint · 192.0.2.10:443"),
            "{screen}"
        );
    }
    // A local endpoint keeps the honest local words.
    let mut app = open(130, 40, idle(local()));
    assert!(app
        .screen()
        .contains("local · stays on this box · 127.0.0.1:11434"));
    app.keys("esc");
    app.act(Action::Apprentice(Cmd::Show));
    assert!(app
        .screen()
        .contains("your pentest data never leaves this box"));
}

#[test]
fn the_banner_says_not_configured_unencrypted_and_keeps_the_port() {
    // Unset endpoint: never `local`.
    let mut snap = Tier3Snapshot {
        planned_disclosure: Some(UploadDisclosure::for_run(&EndpointPosture::local(
            "not configured",
        ))),
        ..Tier3Snapshot::default()
    };
    let app = open(130, 40, snap.clone());
    let screen = app.screen();
    assert!(screen.contains("model endpoint not configured"), "{screen}");
    assert!(
        !screen.contains("stays on this box") && !screen.contains("local ·"),
        "{screen}"
    );
    assert!(screen.contains("Settings › Apprentice"), "{screen}");
    assert!(
        !screen.contains("Start seeds from Settings"),
        "the old copy is gone"
    );

    // Plain http to a remote host says so.
    snap = idle(EndpointPosture::remote("192.0.2.10:8000"));
    snap.endpoint_plaintext = true;
    snap.allow_remote = true;
    let app = open(130, 40, snap);
    let screen = app.screen();
    assert!(
        screen.contains("⚠ remote · leaves this box · unencrypted · 192.0.2.10:8000"),
        "{screen}"
    );
    assert!(!screen.contains("Start is refused"), "allow_remote is on");

    // A long host is cut in the middle: the verdict and the port stay.
    let long = "a-very-long-model-host-name.with-many-labels.internal.example.invalid:443";
    for size in [(130, 40), (90, 30), (60, 16)] {
        let app = open(size.0, size.1, idle(EndpointPosture::remote(long)));
        let screen = app.screen();
        let row = screen
            .lines()
            .find(|l| l.contains("leaves this box"))
            .unwrap_or_else(|| panic!("no banner at {size:?}:\n{screen}"));
        assert!(row.contains(":443"), "the port stays at {size:?}: {row}");
    }
}

#[test]
fn the_other_surfaces_point_at_the_run_panel() {
    // The ordinary window (off) and the empty lens both say where it is.
    let mut app = App::sized(130, 40);
    app.keys("ctrl+shift+a");
    assert!(
        app.screen().contains("Tier 3 run panel"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    app.act(Action::Apprentice(Cmd::Show));
    assert!(
        app.screen().contains("Tier 3 run panel"),
        "{}",
        app.screen()
    );
}

#[test]
fn the_frame_is_titled() {
    let app = open(130, 40, idle(local()));
    assert!(
        app.screen().contains("┏ Apprentice · Tier 3 run ━"),
        "{}",
        app.screen()
    );
    let app = open(90, 30, idle(local()));
    assert!(
        app.screen().contains("─ Apprentice · Tier 3 run ─"),
        "{}",
        app.screen()
    );
}

// ---------------------------------------------------------------------------
// Engine-backed: the real Start path and the fail-closed denials
// ---------------------------------------------------------------------------

/// One SSE tool-call body.
fn sse_call(name: &str, args: &str) -> Vec<u8> {
    let event = serde_json::json!({ "choices": [ { "index": 0, "delta": { "tool_calls": [
        { "index": 0, "id": "c0", "function": { "name": name, "arguments": args } }
    ] } } ] });
    format!("data: {event}\n\ndata: [DONE]\n\n").into_bytes()
}

/// One SSE clean finish.
fn sse_finish() -> Vec<u8> {
    let event = serde_json::json!({ "choices": [ { "index": 0, "delta": { "content": "done" }, "finish_reason": "stop" } ] });
    format!("data: {event}\n\ndata: [DONE]\n\n").into_bytes()
}

struct OnceSse(Option<Vec<u8>>);
impl ModelBody for OnceSse {
    async fn next(&mut self) -> Result<Option<Bytes>, TransportError> {
        Ok(self.0.take().map(Bytes::from))
    }
}

/// The scripted model: one body per POST, then it never answers again (so
/// the run stays up until the test ends it).
struct Scripted {
    steps: Mutex<VecDeque<Vec<u8>>>,
    posts: AtomicUsize,
}

impl Scripted {
    fn new(steps: Vec<Vec<u8>>) -> Arc<Self> {
        Arc::new(Self {
            steps: Mutex::new(steps.into()),
            posts: AtomicUsize::new(0),
        })
    }
}

impl ModelTransport for Scripted {
    type Body = OnceSse;
    async fn post(&self, _body: Vec<u8>) -> Result<ModelReply<OnceSse>, TransportError> {
        self.posts.fetch_add(1, Ordering::SeqCst);
        let next = self
            .steps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        match next {
            Some(body) => Ok(ModelReply {
                status: 200,
                content_type: Some("text/event-stream".into()),
                body: OnceSse(Some(body)),
            }),
            None => std::future::pending().await,
        }
    }
}

fn budget() -> RunBudget {
    RunBudget {
        max_workers: 1,
        worker_deadline: Duration::from_secs(30),
        planner_debounce: Duration::from_millis(0),
        // Slower than the test pump goes quiet (20 ms): the loop offers a
        // notice per sweep, and a pump that never goes quiet never returns.
        sweep_interval: Duration::from_millis(250),
        quiet_timeout: Duration::from_secs(30),
        wall_clock: Duration::from_secs(30),
        retry_backoff: Duration::from_millis(0),
        ..RunBudget::default()
    }
}

/// A loopback origin that counts the requests it gets.
async fn origin() -> (u16, Arc<AtomicUsize>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let h = h.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                h.fetch_add(1, Ordering::SeqCst);
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits)
}

/// A real engine and the app attached to it, the driver configured for
/// `endpoint`, the model replaced by `model` through the test seam. Returns
/// how many times the seam was reached (a refused Start never reaches it).
async fn rig(
    endpoint: Option<&str>,
    allow_remote: bool,
    model: Arc<Scripted>,
) -> (RealEngine, App, Arc<AtomicUsize>) {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").expect("rule")));
    let config = DriverConfig {
        endpoint: endpoint.map(|e| Endpoint::parse(e).expect("endpoint")),
        model: endpoint.map(|_| "scripted".to_owned()),
        allow_remote,
        ..DriverConfig::default()
    };
    let reached = Arc::new(AtomicUsize::new(0));
    let r = reached.clone();
    handle
        .apprentice()
        .set_tier3_starter(Arc::new(move |h, req| {
            r.fetch_add(1, Ordering::SeqCst);
            h.apprentice().start_tier3(
                Tier3Start {
                    budget: budget(),
                    ..req
                },
                model.clone(),
            )
        }));
    let mut app = App::sized(130, 40);
    app.state.driver_setup = config.clone();
    app.attach(&rig);
    handle.apprentice().set_driver_config(config);
    (rig, app, reached)
}

/// Pumps engine notices into the app until `f` holds.
async fn until(app: &mut App, rig: &mut RealEngine, what: &str, mut f: impl FnMut(&App) -> bool) {
    let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
    loop {
        app.pump(rig, Duration::from_millis(20)).await;
        app.settle();
        if f(app) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} never held; toast `{}`; activity {:#?}; handoffs {:#?}; screen:\n{}",
            app.toast(),
            app.state.tier3_snapshot.activity,
            app.state
                .apprentice_snapshot
                .handoffs
                .iter()
                .map(|h| format!("{:?}", h.payload))
                .collect::<Vec<_>>(),
            app.screen()
        );
    }
}

/// Opens the panel, queues one goal by keyboard and presses Start.
async fn start_by_keyboard(app: &mut App, rig: &mut RealEngine) {
    app.pump(rig, Duration::from_millis(50)).await;
    app.act(Action::Apprentice(Cmd::Tier3Show));
    assert!(panel_shown(app));
    app.keys("g");
    app.type_text("probe the cart");
    app.keys("enter s");
}

/// A run whose worker has parked one mutating `send_request`, the panel on
/// the approvals view. (A worker's `run_tool` cannot be parked through a
/// scripted run today, QA-2512; the tool-run test parks on the policy.)
async fn parked() -> (RealEngine, App, Arc<AtomicUsize>) {
    let (port, hits) = origin().await;
    let url = format!("http://127.0.0.1:{port}/cart");
    let call = sse_call(
        "send_request",
        &format!(r#"{{"url":"{url}","method":"POST"}}"#),
    );
    let model = Scripted::new(vec![
        sse_call("record_intent", &format!(r#"{{"text":"POST {url}"}}"#)),
        call,
        sse_finish(),
        sse_finish(),
    ]);
    let (mut rig, mut app, _) = rig(Some("http://127.0.0.1:9"), false, model).await;
    start_by_keyboard(&mut app, &mut rig).await;
    until(&mut app, &mut rig, "one parked request", |a| {
        a.state.tier3_snapshot.approvals.len() == 1
    })
    .await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "parked, not sent");
    // The badge shows it from the Run view; the approvals view lists it.
    assert!(app.screen().contains("Approvals 1"), "{}", app.screen());
    app.keys("shift+tab");
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals);
    // The row has been on screen long enough to be answered.
    app.tick(settle_ms());
    (rig, app, hits)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_from_the_panel_starts_a_run_and_halt_stops_it() {
    let model = Scripted::new(vec![sse_call(
        "record_intent",
        r#"{"text":"look at the cart API"}"#,
    )]);
    let (mut rig, mut app, reached) = rig(Some("http://127.0.0.1:9"), false, model.clone()).await;
    let handle = rig.engine.handle();
    app.pump(&mut rig, Duration::from_millis(50)).await;
    app.act(Action::Apprentice(Cmd::Tier3Show));
    // The banner is the configured endpoint's, before anything starts.
    assert!(
        app.screen()
            .contains("local · stays on this box · 127.0.0.1:9"),
        "{}",
        app.screen()
    );
    // Start with no goal asks for one and starts nothing.
    app.keys("s");
    assert_eq!(app.toast(), "Type a goal first · the run needs one");
    assert!(panel(&app).compose.is_some());
    assert!(!handle.apprentice().tier3_is_running());
    assert_eq!(reached.load(Ordering::SeqCst), 0);
    // The goal, then Start: the real handler path starts the run.
    app.type_text("probe the cart");
    app.keys("enter");
    assert_eq!(panel(&app).goals, vec!["probe the cart".to_owned()]);
    app.keys("s");
    until(&mut app, &mut rig, "the run is running", |a| {
        a.state.tier3_snapshot.running
    })
    .await;
    assert!(handle.apprentice().tier3_is_running());
    assert_eq!(reached.load(Ordering::SeqCst), 1);
    // The snapshot populates: the goal seeded the run, the model was asked,
    // and the planner's intent arrives.
    until(&mut app, &mut rig, "the plan fills", |a| {
        !a.state.tier3_snapshot.intents.is_empty()
    })
    .await;
    let snap = app.state.tier3_snapshot.clone();
    assert_eq!(snap.goals.len(), 1);
    assert_eq!(snap.goals[0].text, "probe the cart");
    assert!(snap.posture.is_some() && snap.upload_disclosure.is_some());
    assert!(
        model.posts.load(Ordering::SeqCst) >= 1,
        "the model was asked"
    );
    assert!(
        panel(&app).goals.is_empty(),
        "the queued goal is the run's now"
    );
    let screen = app.screen();
    assert!(screen.contains("Tier 3 · running"), "{screen}");
    assert!(screen.contains("[open] probe the cart"), "{screen}");
    assert!(
        screen.contains("[ Pause ]") && screen.contains("[ Stop ]"),
        "{screen}"
    );
    // A second Start does not start a second run.
    app.act(Action::Apprentice(Cmd::Tier3Start));
    assert_eq!(app.toast(), "A run is already active");
    assert_eq!(reached.load(Ordering::SeqCst), 1);
    // A message and a goal reach the run, and say what happened.
    app.keys("m");
    app.type_text("skip the admin area");
    app.keys("enter");
    assert_eq!(
        app.toast(),
        "Message queued · the planner reads it next round"
    );
    app.keys("g");
    app.type_text("find a stored XSS");
    app.keys("enter");
    assert_eq!(app.toast(), "Goal added to the run");
    until(&mut app, &mut rig, "the second goal shows", |a| {
        a.state.tier3_snapshot.goals.len() == 2
    })
    .await;
    // Pause and resume by keyboard.
    app.keys("p");
    assert!(app.state.tier3_snapshot.paused);
    app.keys("r");
    assert!(!app.state.tier3_snapshot.paused);
    // Halt (the panic button) works inside the panel and stops the run.
    app.keys("shift+f9");
    assert!(
        app.toast().contains("Apprentice halted · run stopped"),
        "{}",
        app.toast()
    );
    until(&mut app, &mut rig, "the run stopped", |a| {
        !a.state.tier3_snapshot.running
    })
    .await;
    assert!(!handle.apprentice().tier3_is_running());
    assert!(panel_shown(&app), "halting keeps the panel");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_is_refused_for_a_remote_endpoint_without_allow_remote() {
    let model = Scripted::new(Vec::new());
    let (mut rig, mut app, reached) =
        rig(Some("https://api.example.com"), false, model.clone()).await;
    let handle = rig.engine.handle();
    start_by_keyboard(&mut app, &mut rig).await;
    let toast = app.state.toast.clone().expect("a toast");
    assert!(toast.text.contains("allow_remote"), "{}", toast.text);
    assert!(toast.text.starts_with("Not started"), "{}", toast.text);
    assert_eq!(toast.level, crate::toast::ToastLevel::Warn);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert!(!handle.apprentice().tier3_is_running());
    assert!(!app.state.tier3_snapshot.running && !app.state.tier3_snapshot.starting);
    assert_eq!(reached.load(Ordering::SeqCst), 0, "nothing was built");
    assert_eq!(
        model.posts.load(Ordering::SeqCst),
        0,
        "the model was never asked"
    );
    assert_eq!(panel(&app).goals.len(), 1, "the goal stays queued");
    // The panel said so before Start was pressed.
    let screen = app.screen();
    assert!(screen.contains("leaves this box"), "{screen}");
    assert!(screen.contains("Start is refused"), "{screen}");
    rig.shutdown(Duration::from_secs(2)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_with_allow_remote_asks_for_consent_and_never_starts_by_itself() {
    let model = Scripted::new(Vec::new());
    let (mut rig, mut app, reached) =
        rig(Some("https://api.example.com"), true, model.clone()).await;
    let handle = rig.engine.handle();
    start_by_keyboard(&mut app, &mut rig).await;
    // The session consent, worded for a run; Cancel is the default.
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    let screen = app.screen().replace([' ', '\n', '│', '┃'], "");
    assert!(
        screen.contains("Anautonomousrunuploadstoapi.example.com:443"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(panel_shown(&app));
    assert_eq!(app.toast(), "Not started · you declined the endpoint");
    assert_eq!(reached.load(Ordering::SeqCst), 0);
    // Allowing it only records the consent: Start is pressed again.
    app.keys("s");
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    app.keys("tab enter");
    assert!(panel_shown(&app), "{:?}", app.state.overlay);
    assert_eq!(app.toast(), "Endpoint allowed this session · press Start");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert!(
        !handle.apprentice().tier3_is_running(),
        "nothing started by itself"
    );
    assert_eq!(reached.load(Ordering::SeqCst), 0);
    app.keys("s");
    until(&mut app, &mut rig, "the remote run is running", |a| {
        a.state.tier3_snapshot.running
    })
    .await;
    assert_eq!(reached.load(Ordering::SeqCst), 1);
    until(&mut app, &mut rig, "the start toast", |a| {
        a.toast().starts_with("Run started · uploads to remote")
    })
    .await;
    // Every surface now says the data leaves: the panel, and the lens after.
    assert!(
        app.screen().contains("⚠ remote · leaves this box"),
        "{}",
        app.screen()
    );
    app.keys("shift+s");
    until(&mut app, &mut rig, "the run stopped", |a| {
        !a.state.tier3_snapshot.running
    })
    .await;
    app.keys("z");
    let screen = app.screen();
    assert!(!screen.contains("never leaves this box"), "{screen}");
    assert!(screen.contains("api.example.com:443"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_without_an_endpoint_says_so_and_starts_nothing() {
    let model = Scripted::new(Vec::new());
    let (mut rig, mut app, reached) = rig(None, false, model).await;
    let handle = rig.engine.handle();
    app.pump(&mut rig, Duration::from_millis(50)).await;
    app.act(Action::Apprentice(Cmd::Tier3Show));
    let screen = app.screen();
    assert!(screen.contains("model endpoint not configured"), "{screen}");
    assert!(!screen.contains("stays on this box"), "{screen}");
    app.keys("g");
    app.type_text("probe the cart");
    app.keys("enter s");
    assert_eq!(app.toast(), "Not started · no model endpoint is configured");
    assert!(!handle.apprentice().tier3_is_running());
    assert_eq!(reached.load(Ordering::SeqCst), 0);
    rig.shutdown(Duration::from_secs(2)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn y_approves_a_parked_send_by_keyboard() {
    let (mut rig, mut app, hits) = parked().await;
    let screen = app.screen();
    assert!(
        screen.contains("[mutating]") && screen.contains("[y]"),
        "{screen}"
    );
    app.keys("y");
    assert_eq!(app.toast(), "Approved · sent if in scope");
    until(&mut app, &mut rig, "the send reached the origin", |_| {
        hits.load(Ordering::SeqCst) == 1
    })
    .await;
    assert!(app.state.tier3_snapshot.approvals.is_empty());
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 1, "sent exactly once");
    rig.engine.handle().apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn n_denies_a_parked_send_by_keyboard() {
    let (mut rig, mut app, hits) = parked().await;
    app.keys("n");
    assert_eq!(app.toast(), "Denied · not sent");
    assert!(app.state.tier3_snapshot.approvals.is_empty());
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a denied send never leaves");
    assert!(panel_shown(&app));
    rig.engine.handle().apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hiding_the_panel_denies_what_is_parked() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    // An overlay opened from the panel denies nothing.
    app.keys("f1");
    assert_eq!(handle.apprentice().tier3_approvals().len(), 1, "help waits");
    app.keys("esc");
    assert!(panel_shown(&app));
    // Esc hides, which denies.
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert_eq!(app.toast(), "Window hidden · 1 pending denied");
    assert!(handle.apprentice().tier3_approvals().is_empty());
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
    until(&mut app, &mut rig, "the worker logged it", |_| {
        let log = handle.apprentice().tier3_snapshot().activity;
        log.iter()
            .any(|a| a.summary.contains("the run window was hidden"))
    })
    .await;
    // The log does not call it an answer of the operator (QA-3082).
    let log = handle.apprentice().tier3_snapshot().activity;
    let has = |kind, text: &str| {
        log.iter()
            .any(|a| a.kind == kind && a.summary.contains(text))
    };
    assert!(has(ActivityKind::Note, "· window hidden"), "{log:?}");
    assert!(
        has(ActivityKind::Note, "the run window was hidden"),
        "{log:?}"
    );
    assert!(!log.iter().any(|a| a.summary.contains("operator denied")));
    assert!(!has(ActivityKind::Operator, "denied "), "{log:?}");
    // Hiding denies; it does not stop the run (should it end, then by
    // itself: its planner has nothing left, never as a cancel).
    let report = handle.apprentice().tier3_snapshot().last_report;
    assert!(
        report.is_none_or(|r| r.outcome != hexe_core::apprentice::tier3::RunOutcome::Cancelled),
        "hiding never cancels the run: {report:?}"
    );
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_toggle_and_the_lens_key_deny_what_is_parked() {
    for chord in ["ctrl+shift+a", "z"] {
        let (mut rig, mut app, hits) = parked().await;
        let handle = rig.engine.handle();
        app.keys(chord);
        assert!(app.state.overlay.is_none(), "{chord} leaves the panel");
        assert!(handle.apprentice().tier3_approvals().is_empty(), "{chord}");
        app.pump(&mut rig, Duration::from_millis(150)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "{chord}: nothing was sent");
        handle.apprentice().tier3_stop();
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_the_run_denies_what_is_parked() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    app.keys("shift+s");
    assert_eq!(app.toast(), "Run stopped · 1 pending denied");
    until(&mut app, &mut rig, "the run stopped", |a| {
        !a.state.tier3_snapshot.running
    })
    .await;
    assert!(handle.apprentice().tier3_approvals().is_empty());
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
    // A stop is named as a stop (QA-3082).
    until(&mut app, &mut rig, "the stop in the log", |_| {
        let log = handle.apprentice().tier3_snapshot().activity;
        log.iter()
            .any(|a| a.summary.contains("not approved before the run stopped"))
    })
    .await;
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn halting_from_the_panel_denies_what_is_parked() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    app.keys("shift+f9");
    assert_eq!(app.toast(), "Apprentice halted · run stopped · 1 denied");
    until(&mut app, &mut rig, "the run stopped", |a| {
        !a.state.tier3_snapshot.running
    })
    .await;
    assert!(handle.apprentice().tier3_approvals().is_empty());
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quitting_from_the_panel_denies_what_is_parked() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    app.keys("ctrl+q");
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    assert_eq!(
        handle.apprentice().tier3_approvals().len(),
        1,
        "the question denies nothing"
    );
    app.keys("y");
    assert!(app.state.should_quit, "quit quits");
    assert!(
        handle.apprentice().tier3_approvals().is_empty(),
        "denied on quit"
    );
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
    rig.shutdown(Duration::from_secs(3)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nor at shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deny_all_and_allow_always_by_keyboard() {
    let (rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    // Allow always is real while a request waits, and says its scope.
    app.keys("shift+a");
    assert_eq!(
        app.toast(),
        "Allow always on for new requests · 1 waiting still ask"
    );
    // Whatever still waits is denied in one key.
    if !handle.apprentice().tier3_approvals().is_empty() {
        app.keys("shift+n");
        assert_eq!(app.toast(), "1 denied · nothing was sent");
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }
    assert!(handle.apprentice().tier3_approvals().is_empty());
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA review: `y` from another view only shows the request; allow always and
/// approve all (which say yes to more than one request) must not be stronger
/// than `y` — from the Run view they only show the request, set no standing
/// rule and approve nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn allow_always_and_approve_all_from_another_view_only_show_the_request() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    app.keys("tab");
    assert_ne!(panel(&app).tab, Tier3Tab::Approvals);
    app.keys("shift+a");
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals, "shown first");
    assert_eq!(app.toast(), "Read the request, then answer it");
    app.keys("tab");
    app.act(Action::Apprentice(Cmd::Tier3ApproveAll));
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals, "shown first");
    assert_eq!(app.toast(), "Read the request, then answer it");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert_eq!(
        handle.apprentice().tier3_approvals().len(),
        1,
        "still waiting: nothing approved, no allow-always rule"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
    app.keys("shift+n");
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

/// A tool run (AT11 `run_tool`) parked on the **real run's policy**, exactly
/// as `PolicyFacade::run_tool` parks one, answered from the panel by
/// keyboard: `y` resolves it approved, `n` denied, and hiding denies it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tool_run_parked_on_the_policy_is_answered_by_keyboard() {
    use hexe_core::apprentice::tier3::ProbeDescriptor;
    use hexe_core::apprentice::RunToolArgs;
    let tool = |port: u16| {
        ProbeDescriptor::from_tool(&RunToolArgs {
            action: "smb.nxc".into(),
            host: "127.0.0.1".into(),
            port,
            proto: None,
            service: None,
        })
    };
    // The model never answers: the run stays up with nothing of its own.
    let (mut rig, mut app, _) = rig(Some("http://127.0.0.1:9"), false, Scripted::new(vec![])).await;
    let handle = rig.engine.handle();
    start_by_keyboard(&mut app, &mut rig).await;
    until(&mut app, &mut rig, "the run is running", |a| {
        a.state.tier3_snapshot.running
    })
    .await;
    let policy = handle
        .apprentice()
        .tier3_policy()
        .expect("the run's policy");

    // Approve by keyboard.
    let mut approved = policy.park(&tool(445));
    until(&mut app, &mut rig, "the tool run is listed", |a| {
        a.state.tier3_snapshot.approvals.len() == 1
    })
    .await;
    app.keys("shift+tab");
    let screen = app.screen();
    assert!(screen.contains("tool smb.nxc on 127.0.0.1:445"), "{screen}");
    assert!(
        screen.contains("[mutating]"),
        "a tool run always asks: {screen}"
    );
    assert!(approved.try_recv().is_err(), "still waiting");
    app.tick(settle_ms());
    app.keys("y");
    assert_eq!(app.toast(), "Approved · sent if in scope");
    assert_eq!(
        approved.await,
        Ok(Answer::Approved),
        "the run was told to go on"
    );

    // Deny by keyboard.
    let denied = policy.park(&tool(139));
    until(&mut app, &mut rig, "the second tool run is listed", |a| {
        a.state.tier3_snapshot.approvals.len() == 1
    })
    .await;
    app.keys("n");
    assert_eq!(app.toast(), "Denied · not sent");
    assert_ne!(
        denied.await,
        Ok(Answer::Approved),
        "a denied tool run never runs"
    );

    // Hiding denies a parked tool run too.
    let hidden = policy.park(&tool(22));
    until(&mut app, &mut rig, "the third tool run is listed", |a| {
        a.state.tier3_snapshot.approvals.len() == 1
    })
    .await;
    app.keys("esc");
    assert_eq!(app.toast(), "Window hidden · 1 pending denied");
    assert_ne!(hidden.await, Ok(Answer::Approved));
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---------------------------------------------------------------------------
// AT9 second fix round (the second live playtest)
// ---------------------------------------------------------------------------

/// The lens-shell app (rail at 170 columns) with a run snapshot and the
/// MCP server **off**, the lens synced to it.
fn lens_with_run(snap: Tier3Snapshot) -> App {
    let mut app = App::sized(170, 45);
    app.lens();
    app.state.tier3_snapshot = snap;
    app.state.apprentice_tier3_noticed();
    app.state
        .set_apprentice_snapshot(ApprenticeSnapshot::default());
    app.settle();
    app
}

/// Must-fix 2: with a run active and the MCP server off, no surface says
/// `off`: the lens's status left and cage view, and the rail, state the run
/// and what waits in it.
#[test]
fn the_lens_and_the_rail_state_an_active_run_never_off() {
    let mut app = lens_with_run(running(vec![send_approval(7), send_approval(8)]));
    app.state.toast = None;
    app.act(Action::Apprentice(Cmd::View(
        crate::apprentice::LensTab::Cage,
    )));
    let screen = app.screen();
    insta::assert_snapshot!("lens_cage_and_rail_during_a_run", screen);
    // The playtest's three false statements (cap 80).
    assert!(!screen.contains("no tier is in force"), "{screen}");
    assert!(
        !screen.contains("nothing is sent while it is off"),
        "{screen}"
    );
    assert!(!screen.contains("○ off"), "{screen}");
    assert!(!screen.contains("Apprentice off"), "{screen}");
    // What is true instead.
    assert!(screen.contains("Tier 3 autonomous run"), "{screen}");
    assert!(screen.contains("running · 2 waiting for you"), "{screen}");
    assert!(
        screen.contains("out of scope is dropped without asking"),
        "{screen}"
    );
    assert!(screen.contains("● run · 2 wait"), "the rail:\n{screen}");
    assert!(
        status(&app).contains("Tier 3 run · running · 2 waiting for you"),
        "{}",
        status(&app)
    );
    // A paused run with nothing waiting.
    let mut snap = running(Vec::new());
    snap.paused = true;
    let app = lens_with_run(snap);
    assert!(app.screen().contains("● run · paused"), "{}", app.screen());
    // No run: the old, true words are back.
    let mut app = lens_with_run(idle(local()));
    app.act(Action::Apprentice(Cmd::View(
        crate::apprentice::LensTab::Cage,
    )));
    assert!(
        app.screen().contains("no tier is in force"),
        "{}",
        app.screen()
    );
    assert!(app.screen().contains("○ off"), "{}", app.screen());
}

/// Must-fix 2 + 3: the status line states a run outside the panel, with the
/// waiting count, and never `Apprentice off` beside it.
#[test]
fn the_status_line_shows_the_run_and_what_waits_outside_the_panel() {
    // Wide enough for the lens line to keep the chips' long forms.
    let mut app = App::sized(200, 40);
    // The server ran and stopped: without a run the chip says `off`.
    app.state.apprentice.ran = true;
    app.state.dirty = true;
    app.settle();
    assert!(
        status(&app).contains("Apprentice ○ off"),
        "{}",
        status(&app)
    );

    // A run with nothing waiting.
    app.state.tier3_snapshot = running(Vec::new());
    app.state.dirty = true;
    app.settle();
    let row = status(&app);
    assert!(row.contains("Run ● running"), "{row}");
    assert!(
        !row.contains("Apprentice"),
        "never `Apprentice ○ off` during a run: {row}"
    );

    // Two requests wait: loud, with the count.
    app.state.tier3_snapshot = running(vec![send_approval(7), send_approval(8)]);
    app.state.dirty = true;
    app.settle();
    let row = status(&app);
    insta::assert_snapshot!("status_chip_two_waiting", row);
    assert!(row.contains("Run ● 2 waiting for you"), "{row}");
    // It gives way in width but never drops the count.
    let mut narrow = App::sized(80, 24);
    narrow.state.tier3_snapshot = running(vec![send_approval(7), send_approval(8)]);
    narrow.state.dirty = true;
    narrow.settle();
    assert!(
        status(&narrow).contains("● 2 waiting"),
        "{}",
        status(&narrow)
    );

    // A click on the chip opens the run panel (it never opens by itself),
    // and the panel then says it: the chip goes.
    assert!(!panel_shown(&app));
    let x = u16::try_from(row.find("Run").unwrap_or(0)).unwrap_or(0) + 1;
    app.click(x, 39);
    assert!(panel_shown(&app), "{}", app.screen());
    // With requests waiting the click lands on them; it answers none.
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals);
    assert_eq!(app.state.tier3_snapshot.approvals.len(), 2);
    assert!(
        !status(&app).contains("waiting for you"),
        "{}",
        status(&app)
    );

    // A paused run says so.
    let mut app = App::sized(130, 40);
    let mut snap = running(Vec::new());
    snap.paused = true;
    app.state.tier3_snapshot = snap;
    app.state.dirty = true;
    app.settle();
    assert!(status(&app).contains("Run ● paused"), "{}", status(&app));
}

/// Must-fix 3: the first request that parks while the panel is hidden is
/// announced once; nothing opens and nothing is approved.
#[test]
fn a_first_waiting_request_is_announced_when_the_panel_is_hidden() {
    let mut app = App::sized(130, 40);
    app.state.tier3_snapshot = running(Vec::new());
    app.state.apprentice_tier3_noticed();
    assert_eq!(app.toast(), "", "nothing waits yet");
    app.state.tier3_snapshot = running(vec![send_approval(7)]);
    app.state.apprentice_tier3_noticed();
    assert!(
        app.toast().starts_with("A run request waits for you"),
        "{}",
        app.toast()
    );
    assert!(!panel_shown(&app), "it never opens by itself");
    assert_eq!(app.state.tier3_snapshot.approvals.len(), 1, "nor approves");
    // A second one behind it is not a second toast (the chip counts).
    app.state.toast = None;
    app.state.tier3_snapshot = running(vec![send_approval(7), send_approval(8)]);
    app.state.apprentice_tier3_noticed();
    assert_eq!(app.toast(), "");
    // With the panel on screen there is nothing to announce.
    let mut app = open(130, 40, running(Vec::new()));
    app.state.tier3_snapshot = running(vec![send_approval(7)]);
    app.state.apprentice_tier3_noticed();
    assert_eq!(app.toast(), "");
    // A run that ends while the panel is hidden says so.
    let mut app = App::sized(130, 40);
    app.state.tier3_snapshot = running(Vec::new());
    app.state.apprentice_tier3_noticed();
    let mut ended = idle(local());
    ended.ended = true;
    ended.last_report = Some(hexe_core::apprentice::tier3::RunReport {
        outcome: hexe_core::apprentice::tier3::RunOutcome::IntentsExhausted,
        steps: 2,
        planner_rounds: 1,
        facts_written: 0,
        findings_reported: 0,
        reclaimed: 0,
    });
    app.state.tier3_snapshot = ended;
    app.state.apprentice_tier3_noticed();
    assert_eq!(app.toast(), "Autonomous run ended · no further intents");
}

/// Must-fix 4: `Enter` opens the selected request in full, `Esc` goes back
/// to the list without hiding the panel (so it never denies by surprise).
#[test]
fn enter_reads_the_request_in_full_and_esc_goes_back() {
    let mut app = open(200, 50, running(vec![send_approval(7)]));
    app.keys("shift+tab");
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals);
    // The row names host:port; the window is wider than 68 on a wide screen.
    let screen = app.screen();
    assert!(screen.contains("POST shop.example:80 /cart"), "{screen}");
    let edge = screen
        .lines()
        .find(|l| l.contains("Apprentice · Tier 3 run"))
        .unwrap_or_default();
    let w = edge.chars().skip_while(|c| *c != '┏').count();
    assert!(w >= 100, "the window grew with the terminal: {w}");
    app.keys("enter");
    assert_eq!(panel(&app).detail, Some(7));
    let screen = app.screen();
    assert!(screen.contains("Request 1 of 1"), "{screen}");
    assert!(screen.contains("http://shop.example/cart"), "{screen}");
    assert!(status(&app).contains("back to list"), "{}", status(&app));
    // `Esc` leaves the detail, not the panel.
    app.keys("esc");
    assert!(panel_shown(&app), "still shown");
    assert_eq!(panel(&app).detail, None);
    // The palette row opens it too, and `Enter` closes it again.
    app.act(Action::Apprentice(Cmd::Tier3Detail));
    assert_eq!(panel(&app).detail, Some(7));
    app.keys("enter");
    assert_eq!(panel(&app).detail, None);
    // Nothing waiting: nothing to read.
    let mut app = open(130, 40, running(Vec::new()));
    app.act(Action::Apprentice(Cmd::Tier3Detail));
    assert_eq!(app.toast(), "Nothing is waiting");
}

/// The keys the status line labels as denying: hide and the lens key.
#[test]
fn the_lens_key_is_labelled_as_denying_while_a_request_waits() {
    let mut app = open(200, 50, running(vec![send_approval(7)]));
    app.keys("shift+tab");
    let row = status(&app);
    assert!(row.contains("lens = deny"), "{row}");
    assert!(row.contains("hide = deny"), "{row}");
    assert!(
        app.screen()
            .contains("denied if you hide, open the lens, stop or quit"),
        "{}",
        app.screen()
    );
    // Nothing waits: plain words.
    let app = open(200, 50, running(Vec::new()));
    assert!(!status(&app).contains("= deny"), "{}", status(&app));
}

/// Should-fix: a paste cut at the line's limit says so.
#[test]
fn a_cut_paste_says_it_was_cut() {
    let mut app = open(130, 40, running(Vec::new()));
    app.keys("m");
    app.paste(&"word ".repeat(2000));
    assert!(
        app.toast().starts_with("Pasted text cut at"),
        "{}",
        app.toast()
    );
    assert!(typed(&app).len() <= crate::apprentice::prompt::MAX_PROMPT);
    // A paste that fits says nothing.
    let mut app = open(130, 40, running(Vec::new()));
    app.keys("m");
    app.paste("try the cart");
    assert_eq!(app.toast(), "");
}

/// Should-fix: the quit dialog names the run and what waits.
#[test]
fn the_quit_dialog_names_the_run_and_what_waits() {
    let mut app = App::sized(130, 40);
    app.state.tier3_snapshot = running(vec![send_approval(7), send_approval(8)]);
    app.act(Action::Quit);
    let screen = app.screen();
    assert!(
        screen.contains("Autonomous run stops · 2 waiting requests denied"),
        "{screen}"
    );
    let mut app = App::sized(130, 40);
    app.state.tier3_snapshot = running(Vec::new());
    app.act(Action::Quit);
    assert!(
        app.screen()
            .contains("The Apprentice's autonomous run will stop"),
        "{}",
        app.screen()
    );
}

/// Should-fix: a plain-http remote endpoint reads `unencrypted` on the lens
/// and the window title too, not only in the run panel.
#[test]
fn the_lens_and_the_window_title_say_unencrypted() {
    let remote = EndpointPosture::remote("192.0.2.10:80");
    let mut app = App::sized(170, 45);
    app.state.tier3_snapshot = idle(remote.clone());
    app.state.set_apprentice_snapshot(remote_configured(true));
    // The ordinary window's top edge.
    app.keys("ctrl+shift+a");
    let screen = app.screen();
    let edge = screen
        .lines()
        .find(|l| l.contains(" Apprentice ") && l.contains('━'))
        .unwrap_or_else(|| panic!("no window edge:\n{screen}"));
    assert!(edge.contains(" unencrypted "), "the whole word: {edge}");
    // The lens's trust line.
    app.keys("esc");
    app.act(Action::Apprentice(Cmd::Show));
    assert!(app.screen().contains("(unencrypted)"), "{}", app.screen());
    // During a run to it, the lens names it as in use, unencrypted.
    let mut snap = running(Vec::new());
    snap.upload_disclosure = Some(UploadDisclosure::for_run(&remote));
    snap.endpoint_plaintext = true;
    app.state.tier3_snapshot = snap;
    app.state.set_apprentice_snapshot(remote_configured(true));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("prompts and tool results go to 192.0.2.10:80 (unencrypted)"),
        "{screen}"
    );
    assert!(!screen.contains("not in use"), "{screen}");
}

/// Must-fix 5 (the toast half): the cancel toast says what really happens
/// to the item, by where it is.
#[test]
fn the_cancel_toast_is_truthful_for_a_finished_item() {
    use hexe_core::apprentice::tier3::{Intent, IntentStatus};
    let intent = |id: u64, status: IntentStatus| Intent {
        id,
        created_unix_ms: 0,
        goal_id: None,
        text: format!("item {id}"),
        status,
        claimed_by: None,
        claim_heartbeat_ms: None,
        result: None,
    };
    let mut snap = running(Vec::new());
    snap.intents = vec![intent(1, IntentStatus::Observed)];
    let mut app = open(130, 40, snap);
    app.act(Action::Apprentice(Cmd::Tier3CancelItemAt(1)));
    assert_eq!(app.toast(), "That work item already finished");
}

/// Must-fix 5, engine-backed: cancelling a **claimed** work item really
/// cancels it. Its waiting request is withdrawn (never sent), the item is
/// no longer claimed, the run goes on, and the toast says exactly that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_a_claimed_work_item_really_cancels_it() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    // The Plan view: the claimed item, selected.
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Plan)));
    let item = app.state.tier3_snapshot.intents[0].clone();
    assert_eq!(
        item.status,
        hexe_core::apprentice::tier3::IntentStatus::Claimed
    );
    app.keys("x");
    assert_eq!(
        app.toast(),
        "Stopping work item · its waiting request is denied · a sent one finishes"
    );
    until(&mut app, &mut rig, "the item is freed", |a| {
        a.state.tier3_snapshot.approvals.is_empty()
            && a.state.tier3_snapshot.intents[0].status
                == hexe_core::apprentice::tier3::IntentStatus::Failed
    })
    .await;
    let after = app.state.tier3_snapshot.intents[0].clone();
    assert_eq!(after.result.as_deref(), Some("cancelled by operator"));
    assert_eq!(hits.load(Ordering::SeqCst), 0, "its request was never sent");
    assert!(
        app.state.tier3_snapshot.running,
        "one item was cancelled, not the run"
    );
    assert!(handle.apprentice().tier3_approvals().is_empty());
    // The activity log has the cancel and the request that was not sent.
    let log: Vec<String> = app
        .state
        .tier3_snapshot
        .activity
        .iter()
        .map(|a| a.summary.clone())
        .collect();
    assert!(
        log.iter().any(|l| l.contains("cancelled by the operator")),
        "{log:#?}"
    );
    assert!(
        log.iter()
            .any(|l| l.starts_with("not sent POST 127.0.0.1:") && l.contains("work item")),
        "{log:#?}"
    );
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

/// Must-fix 1, engine-backed with the engine's real `ScopeCage`: an
/// out-of-scope **mutating** send is dropped without asking. No approval
/// request is created, nothing is sent, the drop is recorded (the cage
/// view's list and the run's activity).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_out_of_scope_mutation_is_dropped_and_never_asked_about() {
    let (port, hits) = origin().await;
    // The scope includes 127.0.0.1 on another port only: this one is out.
    let url = format!("http://127.0.0.1:{port}/out-of-scope-port");
    let model = Scripted::new(vec![
        sse_call("record_intent", &format!(r#"{{"text":"POST {url}"}}"#)),
        sse_call(
            "send_request",
            &format!(r#"{{"url":"{url}","method":"POST","body":"x=1"}}"#),
        ),
        sse_finish(),
        sse_finish(),
    ]);
    let (mut rig, mut app, _) = rig(Some("http://127.0.0.1:9"), false, model).await;
    let handle = rig.engine.handle();
    handle.scope().set(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .expect("rule")
                .with_ports("1")
                .expect("ports"),
        ),
    );
    start_by_keyboard(&mut app, &mut rig).await;
    let asked = Arc::new(AtomicUsize::new(0));
    let a2 = asked.clone();
    until(&mut app, &mut rig, "the drop is in the activity log", |a| {
        // Never, at any point of the run, is the operator asked.
        a2.fetch_add(a.state.tier3_snapshot.approvals.len(), Ordering::SeqCst);
        a.state
            .tier3_snapshot
            .activity
            .iter()
            .any(|r| r.summary.starts_with("not sent POST 127.0.0.1:"))
    })
    .await;
    assert_eq!(
        asked.load(Ordering::SeqCst),
        0,
        "no approval was ever created"
    );
    assert!(handle.apprentice().tier3_approvals().is_empty());
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
    let row = app
        .state
        .tier3_snapshot
        .activity
        .iter()
        .find(|r| r.summary.starts_with("not sent POST"))
        .map(|r| r.summary.clone())
        .unwrap_or_default();
    assert!(row.contains("/out-of-scope-port"), "{row}");
    assert!(row.contains("scope cage: out of scope"), "{row}");
    // The cage's own drop list has it too (the lens cage view reads it).
    let drops = handle.apprentice().snapshot().cage_drops;
    assert!(
        drops
            .iter()
            .any(|d| d.tool == "send_request" && d.what.contains("/out-of-scope-port")),
        "{drops:?}"
    );
    // And the panel never showed a waiting row for it.
    assert!(!app.screen().contains("Approvals 1"), "{}", app.screen());
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

/// Must-fix 7 and 9, engine-backed: an approved request is sent, and the
/// run records what happened: the approval, the request (method, host:port,
/// path, status; no query, no body) and a coverage row for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sent_request_is_in_the_activity_log_and_in_coverage() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    // The waiting row carries the request as the engine built it.
    let waiting = app.state.tier3_snapshot.approvals[0].clone();
    let port = waiting
        .target
        .as_deref()
        .and_then(|t| t.rsplit(':').next())
        .unwrap_or_default()
        .to_owned();
    assert_eq!(waiting.label, format!("POST 127.0.0.1:{port} /cart"));
    assert!(
        waiting
            .detail
            .iter()
            .any(|l| l.label == "header" && l.value == format!("Host: 127.0.0.1:{port}")),
        "the request as built: {:?}",
        waiting.detail
    );
    app.keys("y");
    until(&mut app, &mut rig, "the request went out", |_| {
        hits.load(Ordering::SeqCst) == 1
    })
    .await;
    let sent = format!("sent POST 127.0.0.1:{port} /cart → 200");
    until(&mut app, &mut rig, "it is in the activity log", |a| {
        a.state
            .tier3_snapshot
            .activity
            .iter()
            .any(|r| r.summary == sent)
    })
    .await;
    let snap = app.state.tier3_snapshot.clone();
    assert!(
        snap.activity
            .iter()
            .any(|r| r.summary == format!("approved POST 127.0.0.1:{port} /cart")),
        "{:#?}",
        snap.activity
    );
    // Coverage is recorded where the worker really sent something.
    assert_eq!(snap.coverage, 1, "{:?}", snap.coverage_markers);
    assert_eq!(
        snap.coverage_markers[0].key,
        format!("POST 127.0.0.1:{port} /cart")
    );
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Coverage)));
    assert!(
        app.screen()
            .contains(&format!("POST 127.0.0.1:{port} /cart")),
        "{}",
        app.screen()
    );
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Must-fix 8, engine-backed: allow always leaves a trace. The header
/// stops saying "mutations ask you", the rule is on screen, the row that
/// already waited still waits (the operator was told it covers new
/// requests), and the rule can be cleared.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn allow_always_is_shown_keeps_waiting_rows_and_can_be_cleared() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    app.keys("shift+a");
    assert_eq!(
        app.toast(),
        "Allow always on for new requests · 1 waiting still ask"
    );
    until(&mut app, &mut rig, "the rule is in the snapshot", |a| {
        !a.state.tier3_snapshot.rules.is_empty()
    })
    .await;
    assert_eq!(
        app.state.tier3_snapshot.rules,
        vec!["every send, check and tool run".to_owned()]
    );
    assert_eq!(
        handle.apprentice().tier3_approvals().len(),
        1,
        "the row that already waited still waits"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "and was not sent");
    let screen = app.screen();
    assert!(screen.contains("allow always ON"), "{screen}");
    assert!(!screen.contains("mutations ask you"), "{screen}");
    assert!(screen.contains("these rows still ask you"), "{screen}");
    assert!(screen.contains("[ Clear rule ]"), "{screen}");
    // A second press sets no second rule.
    app.keys("shift+a");
    assert_eq!(app.toast(), "Allow always is already on");
    // Clearing puts the posture back.
    app.act(Action::Apprentice(Cmd::Tier3ClearRules));
    assert_eq!(app.toast(), "Allow always cleared · requests ask again");
    until(&mut app, &mut rig, "the rule is gone", |a| {
        a.state.tier3_snapshot.rules.is_empty()
    })
    .await;
    assert!(
        app.screen().contains("mutations ask you"),
        "{}",
        app.screen()
    );
    app.act(Action::Apprentice(Cmd::Tier3ClearRules));
    assert_eq!(app.toast(), "No allow-always rule is set");
    // The log has both.
    let log: Vec<String> = app
        .state
        .tier3_snapshot
        .activity
        .iter()
        .map(|a| a.summary.clone())
        .collect();
    assert!(
        log.iter().any(|l| l.starts_with("allow always set")),
        "{log:#?}"
    );
    assert!(
        log.iter()
            .any(|l| l.starts_with("allow-always rules cleared")),
        "{log:#?}"
    );
    app.keys("shift+n");
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

/// Must-fix 6, engine-backed: a stopped run stays reviewable (its plan and
/// activity are still there, labelled ended), and the next run starts clean
/// (no previous outcome, no previous rows).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ended_run_stays_reviewable_until_the_next_one_starts() {
    let (mut rig, mut app, hits) = parked().await;
    let handle = rig.engine.handle();
    app.keys("shift+s");
    until(&mut app, &mut rig, "the run ended", |a| {
        a.state.tier3_snapshot.ended
    })
    .await;
    let snap = app.state.tier3_snapshot.clone();
    assert!(!snap.running);
    assert_eq!(snap.intents.len(), 1, "the plan is still there");
    assert!(!snap.activity.is_empty(), "so is the activity");
    assert_eq!(snap.goals.len(), 1);
    assert!(snap.last_report.is_some());
    assert!(
        snap.activity
            .iter()
            .any(|a| a.summary.starts_with("run stopped")),
        "{:#?}",
        snap.activity
    );
    assert!(
        snap.activity
            .iter()
            .any(|a| a.summary.starts_with("run ended · run cancelled")),
        "{:#?}",
        snap.activity
    );
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Run)));
    let screen = app.screen();
    assert!(
        screen.contains("last run ended · run cancelled"),
        "{screen}"
    );
    assert!(screen.contains("Last run"), "{screen}");
    assert!(screen.contains("probe the cart"), "its goal:\n{screen}");
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Plan)));
    assert!(
        app.screen().contains("POST http://127.0.0.1"),
        "{}",
        app.screen()
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // The next run: nothing of the previous one is shown as its own.
    app.keys("g");
    app.type_text("a second goal");
    app.keys("enter s");
    until(&mut app, &mut rig, "the second run is running", |a| {
        a.state.tier3_snapshot.running
    })
    .await;
    let snap = app.state.tier3_snapshot.clone();
    assert!(!snap.ended);
    assert!(snap.last_report.is_none(), "no previous outcome");
    assert!(snap.intents.is_empty(), "no previous plan");
    assert_eq!(snap.goals.len(), 1);
    assert_eq!(snap.goals[0].text, "a second goal");
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Run)));
    let screen = app.screen();
    assert!(!screen.contains("run cancelled"), "{screen}");
    assert!(!screen.contains("outcome"), "{screen}");
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Must-fix 3, engine-backed: a request that parks while the panel is
/// hidden waits behind the status chip and a toast; nothing opens, nothing
/// is approved, and opening the panel shows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_parked_while_the_panel_is_hidden_is_visible_outside_it() {
    use hexe_core::apprentice::tier3::ProbeDescriptor;
    use hexe_core::apprentice::tools::SendRequestArgs;
    let (mut rig, mut app, _) = rig(Some("http://127.0.0.1:9"), false, Scripted::new(vec![])).await;
    let handle = rig.engine.handle();
    start_by_keyboard(&mut app, &mut rig).await;
    until(&mut app, &mut rig, "the run is running", |a| {
        a.state.tier3_snapshot.running
    })
    .await;
    app.keys("esc");
    assert!(!panel_shown(&app));
    assert!(status(&app).contains("Run ● running"), "{}", status(&app));
    let policy = handle
        .apprentice()
        .tier3_policy()
        .expect("the run's policy");
    let mut rx = policy.park(&ProbeDescriptor::from_send(&SendRequestArgs {
        url: "http://127.0.0.1:18432/cart".into(),
        method: Some("POST".into()),
        headers: Vec::new(),
        body: None,
        body_base64: None,
    }));
    until(&mut app, &mut rig, "the chip counts it", |a| {
        a.state.tier3_snapshot.approvals.len() == 1
    })
    .await;
    assert!(
        app.toast().starts_with("A run request waits for you"),
        "{}",
        app.toast()
    );
    assert!(
        status(&app).contains("1 waiting"),
        "the chip: {}",
        status(&app)
    );
    assert!(!panel_shown(&app), "the panel never opens by itself");
    assert!(rx.try_recv().is_err(), "and nothing is approved by itself");
    // Opening the panel shows the row.
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Approvals)));
    assert!(panel_shown(&app));
    assert!(
        app.screen().contains("POST 127.0.0.1:18432 /cart"),
        "{}",
        app.screen()
    );
    handle.apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Should-fix: the panel's clock ticks once a second while it is shown,
/// and a pause counts as a pause.
#[test]
fn the_clock_ticks_each_second_and_counts_a_pause_as_a_pause() {
    let mut snap = running(Vec::new());
    snap.elapsed_secs = Some(5);
    let mut app = open(130, 40, snap);
    assert!(app.screen().contains("running · 5s"), "{}", app.screen());
    app.tick(1000);
    app.settle();
    assert!(app.screen().contains("running · 6s"), "{}", app.screen());
    for _ in 0..3 {
        app.tick(1000);
    }
    app.settle();
    assert!(app.screen().contains("running · 9s"), "{}", app.screen());
    // Paused: the working time stands still, the pause counts.
    let mut snap = running(Vec::new());
    snap.elapsed_secs = Some(5);
    snap.paused = true;
    snap.paused_secs = Some(0);
    let mut app = open(130, 40, snap);
    app.tick(1000);
    app.tick(1000);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("paused 2s · worked 5s"), "{screen}");
    // Hidden: no timer keeps the app awake.
    app.keys("esc");
    app.tick(1000);
    assert!(app.state.apprentice.tier3_tick_due.is_none());
}

// ---------------------------------------------------------------------------
// AT9 third fix round (the third live playtest): an approve only ever
// applies to a request the operator has had on screen
// ---------------------------------------------------------------------------

/// The settle time in the test clock's milliseconds.
fn settle_ms() -> u64 {
    u64::try_from(crate::apprentice::tier3::APPROVE_SETTLE.as_millis()).unwrap_or(u64::MAX)
}

/// A live run with `n` tool runs parked on its policy (exactly as
/// `PolicyFacade::run_tool` parks one), the panel on the Approvals view,
/// nothing settled yet. Returns each request's id and its answer channel.
async fn parked_many(
    n: u16,
) -> (
    RealEngine,
    App,
    Vec<(u64, tokio::sync::oneshot::Receiver<Answer>)>,
) {
    use hexe_core::apprentice::tier3::ProbeDescriptor;
    use hexe_core::apprentice::RunToolArgs;
    let (mut rig, mut app, _) = rig(Some("http://127.0.0.1:9"), false, Scripted::new(vec![])).await;
    let handle = rig.engine.handle();
    start_by_keyboard(&mut app, &mut rig).await;
    until(&mut app, &mut rig, "the run is running", |a| {
        a.state.tier3_snapshot.running
    })
    .await;
    let policy = handle
        .apprentice()
        .tier3_policy()
        .expect("the run's policy");
    let mut waits = Vec::new();
    for i in 0..n {
        waits.push(policy.park(&ProbeDescriptor::from_tool(&RunToolArgs {
            action: "smb.nxc".into(),
            host: "127.0.0.1".into(),
            port: 4000 + i,
            proto: None,
            service: None,
        })));
    }
    until(&mut app, &mut rig, "the requests are listed", |a| {
        a.state.tier3_snapshot.approvals.len() == usize::from(n)
    })
    .await;
    app.keys("shift+tab");
    assert_eq!(panel(&app).tab, Tier3Tab::Approvals);
    let ids: Vec<u64> = app
        .state
        .tier3_snapshot
        .approvals
        .iter()
        .map(|a| a.id)
        .collect();
    (rig, app, ids.into_iter().zip(waits).collect())
}

/// The answer the request behind `rx` got. Bounded: a request that is
/// never answered (an approve wrongly ignored) fails the test instead of
/// hanging the run.
async fn answered(
    rx: &mut tokio::sync::oneshot::Receiver<Answer>,
) -> Result<Answer, tokio::sync::oneshot::error::RecvError> {
    tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .expect("the request was answered within 10 s")
}

/// Whether the request behind `rx` is still waiting (not answered).
fn waiting(rx: &mut tokio::sync::oneshot::Receiver<Answer>) -> bool {
    matches!(
        rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    )
}

async fn end(rig: RealEngine) {
    rig.engine.handle().apprentice().tier3_stop();
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Must-fix 2, by keyboard: `y` before a row has been shown for the settle
/// time is ignored (and a muted line says so); four quick `y` on a two-row
/// list approve exactly one request; after the settle time the next `y`
/// works; approve-all obeys the same rule.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quick_repeated_y_approves_exactly_one_request() {
    let (mut rig, mut app, mut reqs) = parked_many(2).await;
    // The rows have only just come into view.
    app.keys("y");
    assert!(waiting(&mut reqs[0].1) && waiting(&mut reqs[1].1));
    let screen = app.screen();
    assert!(screen.contains("approve ignored"), "{screen}");
    assert_ne!(app.toast(), "Approved · sent if in scope");
    app.act(Action::Apprentice(Cmd::Tier3ApproveAll));
    assert!(waiting(&mut reqs[0].1) && waiting(&mut reqs[1].1));
    app.tick(settle_ms() - 1);
    app.keys("y");
    assert!(waiting(&mut reqs[0].1), "one millisecond short");

    app.tick(1);
    app.keys("y y y y");
    assert_eq!(app.toast(), "Approved · sent if in scope");
    assert_eq!(
        answered(&mut reqs[0].1).await,
        Ok(Answer::Approved),
        "the row that was read"
    );
    assert!(
        waiting(&mut reqs[1].1),
        "the request that slid under the selection was not approved"
    );
    app.pump(&mut rig, Duration::from_millis(100)).await;
    app.keys("y y");
    assert!(waiting(&mut reqs[1].1));
    assert_eq!(app.state.tier3_snapshot.approvals.len(), 1);
    assert_eq!(app.state.tier3_snapshot.approvals[0].id, reqs[1].0);
    assert!(app.screen().contains("approve ignored"), "{}", app.screen());

    // Once it has been shown for the settle time, it can be answered.
    app.tick(settle_ms());
    app.keys("y");
    assert_eq!(answered(&mut reqs[1].1).await, Ok(Answer::Approved));
    end(rig).await;
}

/// Approve all answers what has been on screen: it is ignored while a row
/// has only just arrived, and works once every row has settled.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approve_all_waits_for_every_row_to_settle() {
    let (rig, mut app, mut reqs) = parked_many(2).await;
    app.tick(settle_ms());
    app.act(Action::Apprentice(Cmd::Tier3ApproveAll));
    assert_eq!(app.toast(), "2 approved · each is still scope-caged");
    assert_eq!(answered(&mut reqs[0].1).await, Ok(Answer::Approved));
    assert_eq!(answered(&mut reqs[1].1).await, Ok(Answer::Approved));
    end(rig).await;
}

/// Must-fix 2, by mouse: two quick clicks on the first row's `[y]` approve
/// the first request only, although the second request's `[y]` is under
/// the pointer by then; a deny stays immediate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_quick_clicks_on_a_row_button_approve_one_request() {
    let (rig, mut app, mut reqs) = parked_many(3).await;
    let (first, second, third) = (reqs[0].0, reqs[1].0, reqs[2].0);
    app.tick(settle_ms());
    let approve_of = |id: u64| {
        move |t: &HitTarget| {
            matches!(t, HitTarget::Button(a)
                if **a == Action::Apprentice(Cmd::Tier3ApproveAt(id)))
        }
    };
    let (x, y) = app.find(approve_of(first));
    assert_eq!(
        app.screen()
            .lines()
            .nth(usize::from(y))
            .map(|l| l.contains("[y]")),
        Some(true)
    );
    app.dbl(x, y);
    assert_eq!(answered(&mut reqs[0].1).await, Ok(Answer::Approved));
    // The second request slid under the pointer: the same cell is now its
    // approve control (by its own id), and the second click did not take it.
    assert!(
        app.hits().hit(x, y).is_some_and(approve_of(second)),
        "{}",
        app.screen()
    );
    assert!(waiting(&mut reqs[1].1), "not approved by the second click");
    assert!(app.screen().contains("approve ignored"), "{}", app.screen());

    // Deny is immediate (fail-safe): the row under the pointer, by its id.
    let deny = app.find(|t| {
        matches!(t, HitTarget::ReleaseButton(a)
            if **a == Action::Apprentice(Cmd::Tier3DenyAt(second)))
    });
    app.click(deny.0, deny.1);
    assert_eq!(app.toast(), "Denied · not sent");
    assert_ne!(answered(&mut reqs[1].1).await, Ok(Answer::Approved));
    assert!(waiting(&mut reqs[2].1));

    // After the settle time a click approves the row it is on.
    app.tick(settle_ms());
    let (x, y) = app.find(approve_of(third));
    app.click(x, y);
    assert_eq!(answered(&mut reqs[2].1).await, Ok(Answer::Approved));
    end(rig).await;
}

/// Must-fix 1: an answer given from the open detail closes it and shows the
/// list; the other request is not "the request" of a second click or key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn answering_from_the_detail_closes_it_and_approves_nothing_else() {
    let (rig, mut app, mut reqs) = parked_many(3).await;
    let (first, second, third) = (reqs[0].0, reqs[1].0, reqs[2].0);
    app.tick(settle_ms());
    // Row 2, read in full.
    app.act(Action::Apprentice(Cmd::Tier3SelNext));
    app.keys("enter");
    assert_eq!(panel(&app).detail, Some(second));
    let screen = app.screen();
    assert!(screen.contains("Request 2 of 3"), "{screen}");
    assert!(screen.contains("127.0.0.1:4001"), "{screen}");
    // Its `[ Approve ]` carries its id.
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::ReleaseButton(a)
            if **a == Action::Apprentice(Cmd::Tier3ApproveAt(second)))
    });
    // The detail, too, is read for the settle time first (QA review).
    app.tick(settle_ms());
    // Two quick clicks (a millisecond apart), as in the playtest.
    app.dbl(x, y);
    assert_eq!(app.toast(), "Approved · sent if in scope");
    assert_eq!(answered(&mut reqs[1].1).await, Ok(Answer::Approved));
    // The detail is closed and the list is shown: it did not slide onto
    // another request, and the second click (on the list's own
    // `[ Approve ]`, drawn where the detail's was) approved nothing.
    assert_eq!(panel(&app).detail, None);
    let screen = app.screen();
    assert!(
        !screen.contains(" of 2") && !screen.contains(" of 3"),
        "{screen}"
    );
    assert!(screen.contains("[y] [n]"), "the list:\n{screen}");
    assert!(screen.contains("approve ignored"), "{screen}");
    assert!(
        waiting(&mut reqs[0].1) && waiting(&mut reqs[2].1),
        "the remaining requests still wait"
    );
    let left: Vec<u64> = app
        .state
        .tier3_snapshot
        .approvals
        .iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(left, vec![first, third]);

    // By key from the detail: the first `y` answers the request the detail
    // shows and closes it; the `y`s right behind it reach the list, whose
    // rows have only just come back, and approve nothing.
    app.keys("enter");
    let open = panel(&app).detail.expect("a request is open");
    let (mine, other) = if open == first { (0, 2) } else { (2, 0) };
    // `Enter y` at once is ignored (the detail has only just opened, QA
    // review); once it has been read, the first `y` answers it.
    app.keys("y");
    assert!(waiting(&mut reqs[mine].1), "read the detail first");
    assert_eq!(panel(&app).detail, Some(open));
    app.tick(settle_ms());
    app.keys("y y y");
    assert_eq!(answered(&mut reqs[mine].1).await, Ok(Answer::Approved));
    assert_eq!(panel(&app).detail, None);
    assert!(panel_shown(&app));
    assert!(waiting(&mut reqs[other].1), "the last request still waits");
    assert_eq!(app.state.tier3_snapshot.approvals.len(), 1);
    end(rig).await;
}

/// Must-fix 1: the detail is bound to one request. When that request goes
/// away under it (withdrawn here, as a cancelled work item does), the
/// detail closes and says why; it never re-points at the next request,
/// and a `y` meant for the one that was read approves nothing. A deny from
/// the detail closes it as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_detail_whose_request_goes_away_closes_and_never_repoints() {
    let (mut rig, mut app, mut reqs) = parked_many(3).await;
    let (first, second) = (reqs[0].0, reqs[1].0);
    let policy = rig
        .engine
        .handle()
        .apprentice()
        .tier3_policy()
        .expect("the run's policy");
    app.tick(settle_ms());
    app.keys("enter");
    assert_eq!(panel(&app).detail, Some(first));
    assert!(policy.withdraw(first));
    until(&mut app, &mut rig, "the detail closed", |a| {
        panel(a).detail.is_none()
    })
    .await;
    assert_eq!(
        app.toast(),
        "Detail closed · that request is no longer waiting"
    );
    let screen = app.screen();
    assert!(!screen.contains("Request 1 of"), "{screen}");
    assert!(
        screen.contains("request you were reading is gone"),
        "{screen}"
    );
    app.keys("y");
    assert!(waiting(&mut reqs[1].1) && waiting(&mut reqs[2].1));

    // Deny from the detail: immediate, and back to the list.
    app.keys("enter");
    assert_eq!(panel(&app).detail, Some(second));
    app.keys("n");
    assert_eq!(app.toast(), "Denied · not sent");
    assert_ne!(answered(&mut reqs[1].1).await, Ok(Answer::Approved));
    assert_eq!(panel(&app).detail, None);
    assert!(waiting(&mut reqs[2].1));

    // The run stopping under an open detail closes it with that reason.
    app.keys("enter");
    assert!(panel(&app).detail.is_some());
    rig.engine.handle().apprentice().tier3_stop();
    until(&mut app, &mut rig, "the detail closed with the run", |a| {
        panel(a).detail.is_none()
    })
    .await;
    // (Whether the run already reads as stopped when its queue empties
    // is a race; the panel test pins the two wordings.)
    assert!(
        app.toast().starts_with("Detail closed · "),
        "{}",
        app.toast()
    );
    assert_ne!(answered(&mut reqs[2].1).await, Ok(Answer::Approved));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA (AT9 round 3 review): every way a request comes onto the screen, or
/// moves on it, restarts the settle time — not only a list change. `Enter y`
/// on a row that just slid under the selection, `↓ y`, a palette closing over
/// rows that arrived beneath it, and a resize all reach a request the
/// operator has not had in place. (No engine here: an approve that is let
/// through reaches `decide`, which says the request is no longer waiting.)
#[test]
fn every_way_onto_the_screen_restarts_the_settle_time() {
    const LET_THROUGH: &str = "That request is no longer waiting";
    let approve = |app: &mut App| {
        app.state.toast = None;
        app.act(Action::Apprentice(Cmd::Tier3Approve));
    };
    let mut app = open(
        130,
        40,
        running(vec![send_approval(7), send_approval(8), send_approval(9)]),
    );
    app.act(Action::Apprentice(Cmd::Tier3Tab(Tier3Tab::Approvals)));
    app.tick(settle_ms());

    // `Enter y`: the detail has only just opened.
    app.act(Action::Confirm);
    assert_eq!(panel(&app).detail, Some(7));
    approve(&mut app);
    assert_eq!(app.toast(), "Approve ignored · read the request first");
    assert_eq!(panel(&app).detail, Some(7), "the detail stays open");
    // Approve all from the detail says why it did nothing.
    app.state.toast = None;
    app.act(Action::Apprentice(Cmd::Tier3ApproveAll));
    assert!(
        app.toast().starts_with("Approve all ignored"),
        "{}",
        app.toast()
    );
    app.tick(settle_ms());
    approve(&mut app);
    assert_eq!(app.toast(), LET_THROUGH, "read for the settle time");
    assert_eq!(panel(&app).detail, None, "an answer closes the detail");

    // `↓ y`: the selection moved, and the rows below it with it.
    app.tick(settle_ms());
    app.act(Action::Apprentice(Cmd::Tier3SelNext));
    approve(&mut app);
    assert!(app.screen().contains("approve ignored"), "{}", app.screen());
    app.tick(settle_ms());
    approve(&mut app);
    assert_eq!(app.toast(), LET_THROUGH);

    // A palette over the panel: rows were not on screen meanwhile.
    app.tick(settle_ms());
    app.act(Action::CommandPalette);
    assert!(!panel_shown(&app), "the palette is on top");
    app.act(Action::Cancel);
    assert!(panel_shown(&app), "the panel comes back");
    approve(&mut app);
    assert!(app.screen().contains("approve ignored"), "{}", app.screen());
    app.tick(settle_ms());
    approve(&mut app);
    assert_eq!(app.toast(), LET_THROUGH);

    // A resize: the panel (and every row in it) moved.
    app.tick(settle_ms());
    app.resize(120, 36);
    approve(&mut app);
    assert!(app.screen().contains("approve ignored"), "{}", app.screen());
    app.tick(settle_ms());
    approve(&mut app);
    assert_eq!(app.toast(), LET_THROUGH);
}
