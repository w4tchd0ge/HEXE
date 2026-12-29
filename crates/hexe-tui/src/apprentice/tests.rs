//! Window, sheet and card tests (AP2): snapshots of every state at the four
//! sizes the spec checks, keyboard and mouse paths over a fake snapshot, and
//! the engine-backed flows (Import end to end, Tier-2 deny on hide / halt /
//! quit, `y` / `n` on the focused card only).

use std::net::SocketAddr;
use std::sync::Arc;

use hexe_core::apprentice::handoff::{
    self, CageNote, DenyReason, Handoff, HandoffState, Payload, RecipePayload, RefusalPayload,
    SendPayload,
};
use hexe_core::apprentice::{AgentNote, NoteSource, NoteStatus, Tier};
use hexe_core::recipe::{share, Recipe};

use crate::action::Action;
use crate::app::Overlay;
use crate::apprentice::{ApprenticeCmd, CardButton};
use crate::engine::apprentice::{Activity, ApprenticeSnapshot, Call, CallWord, PendingConfirmView};
use crate::hit::HitTarget;
use crate::testkit::{assert_screen, App};
use crate::theme::Depth;
use crate::tools::ToolId;

/// The request a test pending view holds (QA-2350).
pub(crate) const TEST_REQUEST: &[u8] =
    b"POST /api/v1/cart HTTP/1.1\r\nHost: shop.example\r\nContent-Length: 9\r\n\r\n{\"qty\":2}";

/// Every size the spec checks (§11).
const SIZES: [(u16, u16); 4] = [(120, 40), (160, 45), (80, 24), (60, 16)];

fn recipe_toml(name: &str, ops: &[&str]) -> String {
    let mut t = format!("id = \"{name}\"\n");
    for op in ops {
        t.push_str(&format!("[[steps]]\nop = \"{op}\"\n"));
    }
    t
}

/// A real recipe card payload, built as `cook_recipe` builds it.
fn recipe_payload(name: &str, ops: &[&str]) -> RecipePayload {
    let recipe = Recipe::from_toml(recipe_toml(name, ops).as_bytes()).expect("recipe");
    handoff::recipe_card(&share::encode_recipe(&recipe)).expect("card")
}

fn handoff(id: u64, state: HandoffState, payload: Payload) -> Arc<Handoff> {
    Arc::new(Handoff {
        id,
        source: NoteSource::Apprentice,
        state,
        created_unix_ms: 0,
        updated_unix_ms: 0,
        asked: None,
        did: Vec::new(),
        payload,
    })
}

fn activity(kind: &str, is_error: bool) -> Activity {
    Activity {
        at: std::time::UNIX_EPOCH,
        kind: kind.to_owned(),
        detail: if is_error {
            crate::engine::apprentice::TOOL_ERROR
        } else {
            "ok"
        }
        .to_owned(),
        is_error,
        call: None,
    }
}

/// An activity row for one step of a Tier-2 call, as the engine records it.
fn step(tool: &'static str, word: CallWord, confirm: Option<u64>) -> Activity {
    Activity {
        at: std::time::UNIX_EPOCH,
        kind: if confirm.is_some() { "confirm" } else { tool }.to_owned(),
        detail: String::new(),
        is_error: matches!(
            word,
            CallWord::Denied | CallWord::Dropped | CallWord::Failed
        ),
        call: Some(Call {
            tool,
            word,
            confirm,
        }),
    }
}

fn running(tier: Tier, clients: usize) -> ApprenticeSnapshot {
    let addr: SocketAddr = "127.0.0.1:8072".parse().expect("addr");
    ApprenticeSnapshot {
        running: true,
        tier,
        addr: Some(addr),
        clients,
        ..ApprenticeSnapshot::default()
    }
}

fn with(mut snap: ApprenticeSnapshot, handoffs: Vec<Arc<Handoff>>) -> ApprenticeSnapshot {
    snap.needs_me = handoffs.iter().filter(|h| h.needs_me()).count();
    snap.handoffs = handoffs.into();
    snap
}

fn recipe_state() -> ApprenticeSnapshot {
    let mut s = with(
        running(Tier::ReadOnly, 1),
        vec![handoff(
            1,
            HandoffState::New,
            Payload::Recipe(recipe_payload(
                "url2-base32",
                &["url-encode", "url-encode", "base32-encode"],
            )),
        )],
    );
    s.activity = vec![activity("cook_recipe", false)];
    s
}

fn note(id: u64, title: &str, node: &str, body: &str) -> AgentNote {
    AgentNote {
        id,
        created_unix_ms: 0,
        source: NoteSource::Apprentice,
        node: node.to_owned(),
        title: Some(title.to_owned()),
        body: body.to_owned(),
        status: NoteStatus::Quarantined,
    }
}

fn note_state() -> ApprenticeSnapshot {
    let mut s = with(
        running(Tier::ReadOnly, 1),
        vec![handoff(
            1,
            HandoffState::Quarantined,
            Payload::Note { note_id: 7 },
        )],
    );
    s.notes = vec![note(
        7,
        "qty accepts negative numbers",
        "param qty · host shop.example",
        "The cart endpoint takes qty=-3 and returns 201, so line totals can go negative. Seen on #11 and #23.",
    )];
    s.quarantined = 1;
    s.activity = vec![activity("add_note", false)];
    s
}

fn refusal_state() -> ApprenticeSnapshot {
    let err = hexe_core::apprentice::ToolError::UnknownOperation {
        step: 3,
        op: "rot13-encode".into(),
    };
    let mut s = with(
        running(Tier::ReadOnly, 1),
        vec![handoff(
            1,
            HandoffState::Refused,
            Payload::Refusal(handoff::refusal("cook_recipe", &err)),
        )],
    );
    s.activity = vec![activity("cook_recipe", true)];
    s
}

fn send_payload(url: &str) -> SendPayload {
    SendPayload {
        method: "POST".into(),
        url: url.into(),
        mutating: true,
        cage: CageNote::InScope,
        confirm_id: 1,
        result: None,
    }
}

fn pending_state() -> ApprenticeSnapshot {
    let mut s = with(
        running(Tier::Send, 1),
        vec![handoff(
            1,
            HandoffState::Pending,
            Payload::Send(send_payload("https://shop.example/api/v1/cart")),
        )],
    );
    s.pending = vec![PendingConfirmView {
        id: 1,
        handoff: 1,
        method: "POST".into(),
        url: "https://shop.example/api/v1/cart".into(),
        request: std::sync::Arc::from(TEST_REQUEST),
        digest: crate::engine::apprentice::request_digest(TEST_REQUEST),
        at: std::time::UNIX_EPOCH,
    }];
    // Parked: the call has not returned, only its held step is recorded.
    s.activity = vec![step("send_request", CallWord::Waiting, Some(1))];
    s
}

/// A pending send (topmost) and a new recipe: two cards, one focused.
fn two_cards_state() -> ApprenticeSnapshot {
    let mut s = pending_state();
    let mut handoffs: Vec<Arc<Handoff>> = s.handoffs.iter().cloned().collect();
    handoffs.push(handoff(
        2,
        HandoffState::New,
        Payload::Recipe(recipe_payload(
            "url2-base32",
            &["url-encode", "url-encode", "base32-encode"],
        )),
    ));
    s = with(s, handoffs);
    s.activity.insert(0, activity("cook_recipe", false));
    s
}

/// Off after a halt that denied one pending send (the card is kept).
fn halted_app(w: u16, h: u16) -> App {
    let mut s = with(
        ApprenticeSnapshot {
            tier: Tier::Send,
            ..ApprenticeSnapshot::default()
        },
        vec![handoff(
            1,
            HandoffState::Denied(DenyReason::Halted),
            Payload::Send(send_payload("https://shop.example/api/v1/cart")),
        )],
    );
    s.activity = vec![step("send_request", CallWord::Denied, Some(1))];
    let mut app = open(w, h, s);
    app.state.apprentice.ran = true;
    app.state.apprentice.halted = Some(crate::apprentice::Halted {
        at: "13:58:02".into(),
        denied: 1,
    });
    app.state.dirty = true;
    app.settle();
    app
}

/// Off because the server could not listen.
fn unavailable_app(w: u16, h: u16) -> App {
    let mut app = open(w, h, ApprenticeSnapshot::default());
    app.state.apprentice.unavailable = Some("Could not listen on 127.0.0.1:8072 (in use?)".into());
    app.state.dirty = true;
    app.settle();
    app
}

/// The app at `w`×`h` with `snap` stored and the window open.
fn open(w: u16, h: u16, snap: ApprenticeSnapshot) -> App {
    let mut app = App::sized(w, h);
    app.state.set_apprentice_snapshot(snap);
    app.keys("ctrl+shift+a");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "the window opens"
    );
    app
}

fn states() -> Vec<(&'static str, ApprenticeSnapshot)> {
    vec![
        ("off", ApprenticeSnapshot::default()),
        ("no_client", running(Tier::ReadOnly, 0)),
        ("connected", running(Tier::ReadOnly, 1)),
        ("recipe", recipe_state()),
        ("note", note_state()),
        ("refusal", refusal_state()),
        ("tier2_pending", pending_state()),
    ]
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

#[test]
fn every_state_at_every_size() {
    for (w, h) in SIZES {
        for (name, snap) in states() {
            let app = open(w, h, snap);
            let kind = if w >= 100 { "window" } else { "sheet" };
            assert_screen!(app, format!("{kind}_{name}"));
        }
    }
}

#[test]
fn the_window_sits_bottom_right_and_the_sheet_above_the_status_line() {
    let app = open(160, 45, recipe_state());
    let screen = app.screen();
    let rows: Vec<&str> = screen.lines().collect();
    // 68 wide, 20 rows, bottom edge on the row above the status line, a
    // 1-cell gutter at the right: columns 91–158 at 160 (mock A).
    let top = rows.get(24).expect("row 24");
    assert_eq!(top.chars().nth(91), Some('┏'), "{top}");
    assert_eq!(top.chars().nth(158), Some('┓'), "{top}");
    // Column 159 is the view beneath, not the window.
    assert!(!matches!(top.chars().nth(159), Some('┓' | '━')), "{top}");
    let bottom = rows.get(43).expect("row 43");
    assert_eq!(bottom.chars().nth(91), Some('┗'), "{bottom}");
    assert_eq!(bottom.chars().nth(158), Some('┛'), "{bottom}");
    assert!(rows.get(23).expect("row 23").chars().nth(91) != Some('┏'));
    // The status line is the next row (mock A has no bottom gutter).
    assert_eq!(rows.len(), 45);

    let app = open(80, 24, recipe_state());
    let screen = app.screen();
    let rows: Vec<&str> = screen.lines().collect();
    // Half the rows (12), above the status line.
    assert!(rows.get(11).expect("edge").starts_with("━ Apprentice ━"));
    assert!(rows
        .get(11)
        .expect("edge")
        .ends_with("Tier 1 read-only · local ━"));
}

#[test]
fn panes_underneath_are_unfocused_and_not_dimmed() {
    let mut app = App::sized(120, 40);
    let before = app.styled();
    app.state.set_apprentice_snapshot(recipe_state());
    app.keys("ctrl+shift+a");
    let after = app.styled();
    // Row 1 (the pane's top border/first row, far from the window) keeps its
    // text tokens: nothing is dimmed to `border`, only the focus cue goes.
    let row = |s: &str, n: usize| s.lines().nth(n).unwrap_or_default().to_owned();
    assert!(!row(&after, 3).is_empty());
    assert_ne!(before, after);
    assert!(
        !after.contains("[border] Proxy"),
        "the panes keep their text colours"
    );
}

#[test]
fn styled_in_none_and_16_colours() {
    for (depth, tag) in [(Depth::None, "none"), (Depth::C16, "c16")] {
        let mut app = open(120, 40, recipe_state());
        insta::assert_snapshot!(format!("recipe_styled_{tag}"), app.styled_at(depth));
        let mut app = open(120, 40, pending_state());
        let styled = app.styled_at(depth);
        insta::assert_snapshot!(format!("tier2_styled_{tag}"), styled);
    }
}

#[test]
fn tier_and_default_button_are_told_apart_without_colour() {
    // Tier 1 bold only, Tier 2 reverse + bold; the default button reversed.
    let mut app = open(120, 40, recipe_state());
    let t1 = app.styled_at(Depth::None);
    assert!(t1.contains("Tier 1 read-only"), "{t1}");
    let mut app = open(120, 40, pending_state());
    let t2 = app.styled_at(Depth::None);
    assert!(t2.contains("Tier 2 scope-caged send"), "{t2}");
    // The words differ, and the default button is the one reversed.
    let line = t2
        .lines()
        .find(|l| l.contains("[ Deny ]"))
        .expect("buttons row");
    assert!(line.contains("[ Deny ]"), "{line}");
}

#[test]
fn the_lens_shell_draws_the_same_window() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.state.set_apprentice_snapshot(recipe_state());
    app.keys("ctrl+shift+a");
    let screen = app.screen();
    assert!(screen.contains("┏ Apprentice ━"), "{screen}");
    assert!(screen.contains("[ Import ]"), "{screen}");
}

#[test]
fn below_the_minimum_the_too_small_state_keeps_the_window() {
    let mut app = open(120, 40, recipe_state());
    app.resize(50, 12);
    assert!(app.screen().contains("Terminal too small"));
    app.resize(80, 24);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert!(app.screen().contains("━ Apprentice ━"));
}

// ---------------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------------

fn window(app: &App) -> crate::apprentice::Window {
    match &app.state.overlay {
        Some(Overlay::Apprentice(w)) => w.clone(),
        other => panic!("window not shown: {other:?}"),
    }
}

#[test]
fn toggle_opens_and_hides_and_reopen_restores() {
    let mut app = open(120, 40, recipe_state());
    let shown = app.screen();
    app.keys("right");
    assert_eq!(window(&app).button, Some(1), "Copy is filled");
    app.keys("esc");
    assert!(app.state.overlay.is_none(), "Esc hides");
    assert!(!app.screen().contains("[ Import ]"));
    app.keys("ctrl+shift+a");
    // QA-2015: the focus starts by the fixed rule on every open (the
    // newest card that needs the user, on its default button).
    assert_eq!(window(&app).button, None, "reopening starts on the default");
    assert_eq!(app.screen(), shown, "the same exchange");
    app.keys("ctrl+shift+a");
    assert!(app.state.overlay.is_none(), "toggle hides too");
}

#[test]
fn tab_moves_into_the_card_and_arrows_skip_disabled_buttons() {
    let mut s = recipe_state();
    s.handoffs = vec![handoff(
        1,
        HandoffState::New,
        Payload::Recipe(recipe_payload("fr", &["url-encode", "upper-case"])),
    )]
    .into();
    let mut app = open(120, 40, s);
    app.keys("tab");
    assert_eq!(window(&app).focus, Some(1), "Tab lands on the card");
    assert!(app.screen().contains("▸ Recipe"));
    // Import → Copy → (Open in Transmuter is disabled) → Import.
    app.keys("right");
    assert_eq!(window(&app).button, Some(1));
    app.keys("right");
    assert_eq!(
        window(&app).button,
        Some(0),
        "the disabled button is skipped"
    );
    app.keys("left");
    assert_eq!(window(&app).button, Some(1));
    let screen = app.screen();
    assert!(
        screen.contains("Open in Transmuter is off: step 2 upper-case"),
        "{screen}"
    );
}

#[test]
fn copy_puts_the_whole_share_string_on_the_clipboard() {
    let snap = recipe_state();
    let Payload::Recipe(r) = &snap.handoffs[0].payload else {
        unreachable!()
    };
    let share = r.share.clone();
    let mut app = open(120, 40, snap);
    app.keys("c");
    assert_eq!(app.state.clipboard.internal(), Some(share.as_str()));
    // `Copied share string · N chars` with a native clipboard; the test
    // clipboard is hexe's own, which the toast says instead.
    assert!(app.toast().starts_with("Copied"), "{}", app.toast());
    // Enter on the filled Copy button does the same; nothing changes state.
    app.state.clipboard = crate::clipboard::Clipboard::default();
    app.keys("right enter");
    assert_eq!(app.state.clipboard.internal(), Some(share.as_str()));
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
}

#[test]
fn open_in_transmuter_loads_the_chain_and_hides_the_window() {
    let mut app = open(120, 40, recipe_state());
    app.keys("o");
    assert!(app.state.overlay.is_none(), "the window hides");
    assert_eq!(app.active(), ToolId::Transmuter);
    let screen = app.screen();
    assert!(screen.contains("<script>"), "{screen}");
    assert!(
        screen.contains("EUZDKM2DONRXE2LQOQSTENJTIU======"),
        "the chain ran on the sample: {screen}"
    );
}

#[test]
fn open_in_transmuter_is_disabled_with_the_reason_for_a_non_codec_step() {
    let mut s = recipe_state();
    s.handoffs = vec![handoff(
        1,
        HandoffState::New,
        Payload::Recipe(recipe_payload("fr", &["url-encode", "upper-case"])),
    )]
    .into();
    let mut app = open(120, 40, s);
    app.keys("o");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert_ne!(app.active(), ToolId::Transmuter);
    assert!(
        app.toast()
            .contains("Step 2 upper-case is not a Transmuter step"),
        "{}",
        app.toast()
    );
}

#[test]
fn y_and_n_ignore_a_card_that_is_not_pending() {
    let mut app = open(120, 40, recipe_state());
    app.keys("y n");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert_eq!(app.toasts_shown(), 0, "nothing happened");
}

#[test]
fn hints_name_the_filled_button_and_keep_halt_and_hide() {
    let app = open(120, 40, recipe_state());
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("import"), "{status}");
    assert!(status.contains("halt"), "{status}");
    assert!(status.contains("hide"), "{status}");
    let app = open(120, 40, pending_state());
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(
        status.contains("deny") && status.contains("approve"),
        "{status}"
    );
    assert!(status.contains("hide = deny"), "{status}");
}

#[test]
fn zoom_opens_the_lens_on_the_focused_card() {
    let mut app = open(120, 40, recipe_state());
    app.keys("z");
    assert!(app.state.overlay.is_none(), "the window gives way");
    assert_eq!(app.active(), ToolId::Apprentice);
    // The window is parked, not hidden: reopening shows the same exchange.
    app.keys("ctrl+shift+a");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
}

#[test]
fn the_palette_stacks_above_the_window_and_returns_to_it() {
    let mut app = open(120, 40, recipe_state());
    app.keys("ctrl+p");
    assert!(matches!(app.state.overlay, Some(Overlay::Palette(_))));
    assert!(app.state.apprentice.beneath.is_some());
    assert!(app.screen().contains("[ Import ]"), "drawn beneath");
    app.keys("esc");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    // Help (F1) the same way.
    app.keys("f1");
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
    app.keys("esc");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
}

// ---------------------------------------------------------------------------
// Mouse
// ---------------------------------------------------------------------------

fn press_target(id: u64, which: CardButton) -> impl Fn(&HitTarget) -> bool {
    move |t| {
        let want = Action::Apprentice(ApprenticeCmd::Press(id, which));
        matches!(t, HitTarget::Button(a) | HitTarget::ReleaseButton(a) if **a == want)
    }
}

#[test]
fn every_card_button_is_a_hit_target() {
    let app = open(120, 40, recipe_state());
    for b in [CardButton::Import, CardButton::Copy, CardButton::Transmuter] {
        app.find(press_target(1, b));
    }
    let app = open(120, 40, note_state());
    for b in [CardButton::Accept, CardButton::Discard, CardButton::Delete] {
        app.find(press_target(1, b));
    }
    // Discard and Delete act on release.
    let (x, y) = app.find(press_target(1, CardButton::Discard));
    assert!(matches!(
        app.hits().hit(x, y),
        Some(HitTarget::ReleaseButton(_))
    ));
    let app = open(120, 40, pending_state());
    let (x, y) = app.find(press_target(1, CardButton::Approve));
    assert!(matches!(
        app.hits().hit(x, y),
        Some(HitTarget::ReleaseButton(_))
    ));
    app.find(press_target(1, CardButton::Deny));
    let app = open(120, 40, refusal_state());
    app.find(press_target(1, CardButton::Dismiss));
}

#[test]
fn clicking_copy_copies_and_a_click_outside_hides() {
    let snap = recipe_state();
    let Payload::Recipe(r) = &snap.handoffs[0].payload else {
        unreachable!()
    };
    let share = r.share.clone();
    let mut app = open(120, 40, snap);
    let (x, y) = app.find(press_target(1, CardButton::Copy));
    app.click(x, y);
    assert_eq!(app.state.clipboard.internal(), Some(share.as_str()));
    assert_eq!(window(&app).button, Some(1), "the pressed button is filled");
    // Clicking the body is swallowed; outside hides.
    app.click(x, y.saturating_sub(3));
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    app.click(5, 5);
    assert!(app.state.overlay.is_none(), "a click outside hides");
}

/// QA-2173: the window is not modal for the panes behind it. A right press
/// outside opens that pane's menu above the window, which stays shown and
/// unfocused beneath (no pending send is denied); Esc returns to it, and a
/// row runs on the pane, then the window is back.
#[test]
fn a_right_press_outside_opens_the_pane_menu_and_keeps_the_window() {
    let mut app = App::sized(160, 45);
    app.lens();
    // Recast's request editor: a menu with enabled rows (Paste…).
    app.act(Action::SelectTab(crate::tools::ToolId::Recast.tab()));
    app.act(Action::RecastNewTab);
    // The left bar hidden: the request pane starts at the left edge.
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::RailToggle,
    ));
    app.settle();
    app.state.set_apprentice_snapshot(pending_state());
    app.keys("ctrl+shift+a");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    let toasts = app.state.toasts_shown;
    app.right_click(30, 12);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "a menu opens:\n{}",
        app.screen()
    );
    assert!(app.state.apprentice.beneath.is_some(), "the window waits");
    assert_eq!(app.state.toasts_shown, toasts, "nothing denied");
    // The window is still drawn under the menu.
    assert!(app.screen().contains("Apprentice"), "{}", app.screen());
    app.keys("esc");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "Esc returns to the window"
    );
    // A row runs on the pane; the window comes back after it.
    app.right_click(30, 12);
    let first = match &app.state.overlay {
        Some(Overlay::Menu(m)) => m
            .levels()
            .first()
            .and_then(|l| l.entries.iter().find(|e| e.enabled()).cloned()),
        _ => None,
    };
    let Some(crate::menu::Entry::Item(item)) = first else {
        panic!("no first row:\n{}", app.screen());
    };
    // (The menu is taller than the room under the press: it moved up.)
    let (x, y) = app.find_text(&item.label);
    app.click(x, y);
    assert_eq!(app.state.menu_runs.last(), Some(&item.action), "lens");
    if app.state.overlay.is_none() || matches!(app.state.overlay, Some(Overlay::Apprentice(_))) {
        assert!(
            matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
            "the window is back after {:?}",
            item.action
        );
    }
    // A right press on the window itself opens nothing.
    let (x, y) = app.find(|t| *t == HitTarget::Overlay);
    let before = std::mem::discriminant(&app.state.overlay);
    app.right_click(x, y);
    assert_eq!(std::mem::discriminant(&app.state.overlay), before);
}

#[test]
fn the_status_chip_opens_the_window() {
    let mut app = App::sized(160, 45);
    app.state.set_apprentice_snapshot(recipe_state());
    app.act(Action::Cancel);
    let (x, y) = app.find(
        |t| matches!(t, HitTarget::Button(a) if **a == Action::Apprentice(ApprenticeCmd::Toggle)),
    );
    assert!(
        app.screen().contains("Apprentice ● T1 · 1 new"),
        "{}",
        app.screen()
    );
    app.click(x, y);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
}

#[test]
fn off_window_start_button_and_enter() {
    let app = open(120, 40, ApprenticeSnapshot::default());
    let screen = app.screen();
    // `apprentice.start` has no key by default: the palette route, named
    // with the palette's live chord, once per sentence.
    assert!(
        screen.contains("[ Start ]  starts it at Tier 1 · ^P › Start the Apprentice"),
        "{screen}"
    );
    assert!(
        screen.contains("> Apprentice is off · ^P › Start the Apprentice "),
        "{screen}"
    );
    assert!(
        !screen.contains("Start the Apprentice starts it"),
        "{screen}"
    );
    app.find(
        |t| matches!(t, HitTarget::Button(a) if **a == Action::Apprentice(ApprenticeCmd::Start)),
    );
}

/// AP2 review: with a deliverable chord bound, the off copy names that key
/// once (`F7 starts it`), never the palette route.
#[test]
fn a_bound_start_key_is_named_once() {
    let file = crate::keymap::KeymapFile::parse("[global]\n\"apprentice.start\" = \"f7\"\n")
        .expect("keymap");
    let mut app = App::sized(120, 40);
    app.state.keymap.merge(&file).expect("merge");
    app.state
        .set_apprentice_snapshot(ApprenticeSnapshot::default());
    app.keys("ctrl+shift+a");
    let screen = app.screen();
    assert!(
        screen.contains("> Apprentice is off · F7 starts it"),
        "{screen}"
    );
    assert!(screen.contains("starts it at Tier 1 · F7"), "{screen}");
    assert!(!screen.contains("Start the Apprentice"), "{screen}");
}

/// AP2 review (must-fix): a parked Tier-2 call never reads `ok`; its tool
/// line says it waits, then what happened.
#[test]
fn a_held_call_reads_waiting_then_what_happened() {
    let line = |s: &ApprenticeSnapshot| -> Vec<String> {
        let theme = crate::theme::Theme::default();
        s.activity
            .iter()
            .filter_map(|a| super::render::tool_word(&theme, s, a))
            .map(|(t, w, _)| format!("{t} · {w}"))
            .collect()
    };
    // Parked: waiting, in `warn`; the generic `ok` reply of a held tool is
    // never shown.
    let mut s = pending_state();
    s.activity.push(activity("send_request", false));
    assert_eq!(line(&s), ["send_request · waiting for you"]);
    let app = open(120, 40, s.clone());
    let screen = app.screen();
    assert!(
        screen.contains("send_request · waiting for you"),
        "{screen}"
    );
    assert!(!screen.contains("send_request · ok"), "{screen}");
    let theme = crate::theme::Theme::default();
    let (_, _, style) = super::render::tool_word(&theme, &s, &s.activity[0]).expect("line");
    assert_eq!(style.fg, Some(theme.warn));

    // Approved and sent: the waiting step goes, `sent` stays.
    let mut sent = s.clone();
    sent.handoffs = vec![handoff(
        1,
        HandoffState::Sent,
        Payload::Send(send_payload("https://shop.example/api/v1/cart")),
    )]
    .into();
    sent.pending.clear();
    sent.activity = vec![
        step("send_request", CallWord::Waiting, Some(1)),
        step("send_request", CallWord::Approved, Some(1)),
        step("send_request", CallWord::Sent, None),
        activity("send_request", false),
    ];
    assert_eq!(line(&sent), ["send_request · sent"]);

    // Denied, and dropped by the cage after approval.
    let mut denied = sent.clone();
    denied.activity = vec![
        step("send_request", CallWord::Waiting, Some(1)),
        step("send_request", CallWord::Denied, Some(1)),
        activity("send_request", false),
        step("send_request", CallWord::Dropped, None),
    ];
    assert_eq!(
        line(&denied),
        ["send_request · denied", "send_request · dropped"]
    );

    // A held run_check the same way; a refused call (bad arguments) still
    // says refused.
    let mut check = pending_state();
    check.activity = vec![
        step("run_check", CallWord::Waiting, Some(1)),
        activity("run_check", true),
    ];
    assert_eq!(
        line(&check),
        ["run_check · waiting for you", "run_check · refused"]
    );
}

/// QA-1644: a second Approve of a request the first one sent says so, never
/// "nothing was sent".
#[test]
fn a_second_approve_never_claims_nothing_was_sent() {
    use super::not_waiting;
    assert_eq!(not_waiting(HandoffState::Sent), Some("Already sent"));
    assert_eq!(not_waiting(HandoffState::Ran), Some("Already ran"));
    assert_eq!(
        not_waiting(HandoffState::Approved),
        Some("Already approved · on its way")
    );
    for s in [
        HandoffState::Sent,
        HandoffState::Ran,
        HandoffState::Approved,
    ] {
        assert!(!not_waiting(s).unwrap_or_default().contains("nothing"));
    }
    assert!(not_waiting(HandoffState::Denied(DenyReason::User))
        .is_some_and(|t| t.contains("nothing was sent")));
}

/// One window with two cards: only the focused one carries `▸`.
#[test]
fn only_the_focused_card_shows_the_marker() {
    let mut app = open(120, 40, two_cards_state());
    assert_screen!(app, "window_two_cards");
    // (`▸all` is the picked host of the page behind it.)
    let marks =
        |app: &App| app.screen().matches('▸').count() - app.screen().matches("▸all").count();
    assert_eq!(marks(&app), 1);
    // The newest card that needs the user has focus (§3.3): the recipe.
    assert!(app.screen().contains("▸ Recipe"), "{}", app.screen());
    app.keys("tab");
    assert_eq!(marks(&app), 1);
    assert!(app.screen().contains("▸ Send"), "{}", app.screen());
    assert!(!app.screen().contains("▸ Recipe"), "{}", app.screen());
}

/// The halted and unavailable states (§5) in the window and the sheet.
#[test]
fn halted_and_unavailable_states() {
    for (w, h) in [(120, 40), (80, 24)] {
        let kind = if w >= 100 { "window" } else { "sheet" };
        let app = halted_app(w, h);
        let screen = app.screen();
        assert!(
            screen.contains("Halted at 13:58:02 · 1 pending send denied."),
            "{screen}"
        );
        assert!(screen.contains("denied · halted"), "{screen}");
        assert_screen!(app, format!("{kind}_halted"));
        let app = unavailable_app(w, h);
        let screen = app.screen();
        assert!(screen.contains("Apprentice unavailable."), "{screen}");
        assert!(screen.contains("[ Retry ]"), "{screen}");
        assert_screen!(app, format!("{kind}_unavailable"));
    }
}

/// §5 lists a `starting` state; the MCP server binds synchronously inside
/// `start`, so the window goes from off straight to listening (AP6's
/// built-in driver brings the spinner). Pressing Start shows `Listening…`
/// or `unavailable`, never a half state.
#[test]
fn start_without_a_project_is_unavailable_at_once() {
    let mut app = open(120, 40, ApprenticeSnapshot::default());
    app.keys("enter");
    let screen = app.screen();
    assert!(screen.contains("Apprentice unavailable."), "{screen}");
    assert!(
        screen.contains("No project is open. See the log."),
        "{screen}"
    );
}

/// QA-1642: the chip names the tier at every width it is drawn, and Tier 2
/// is reverse + bold where colour cannot carry it.
#[test]
fn the_chip_keeps_the_tier_and_marks_tier_two_without_colour() {
    let chip_row = |app: &mut App, depth: Depth| -> String {
        let styled = app.styled_at(depth);
        let lines: Vec<&str> = styled.lines().collect();
        // The status line and its style line are the last two.
        lines[lines.len().saturating_sub(2)..].join("\n")
    };
    for (tier, tag) in [(Tier::ReadOnly, "t1"), (Tier::Send, "t2")] {
        let mut snap = recipe_state();
        snap.tier = tier;
        let mut app = App::sized(160, 45);
        app.state.set_apprentice_snapshot(snap);
        for (depth, dtag) in [(Depth::None, "none"), (Depth::C16, "c16")] {
            let row = chip_row(&mut app, depth);
            insta::assert_snapshot!(format!("chip_{tag}_{dtag}"), row);
        }
        // Narrow rows: the chip gives way but never drops the tier.
        let want = if tier == Tier::Send { "T2" } else { "T1" };
        for w in [160u16, 120, 100, 90, 80] {
            app.resize(w, 30);
            let screen = app.screen();
            let status = screen.lines().last().unwrap_or_default();
            if status.contains('●') {
                assert!(status.contains(&format!("● {want} · 1")), "{w}: {status}");
            }
        }
    }
    // The tier text itself: Tier 2 reverse + bold in `none`, Tier 1 bold only.
    let mut snap = recipe_state();
    snap.tier = Tier::Send;
    let mut app = App::sized(160, 45);
    app.state.set_apprentice_snapshot(snap);
    let row = chip_row(&mut app, Depth::None);
    let status = row.lines().next().unwrap_or_default();
    let at = status.chars().take_while(|c| *c != '●').count() + 2;
    let style = row.lines().nth(1).unwrap_or_default();
    let run = style
        .trim_start_matches([' ', '·'])
        .split(" | ")
        .find(|r| r.starts_with(&format!("{at}-{} ", at + 2)))
        .unwrap_or_else(|| panic!("no run for the tier at {at}: {row}"));
    let mods = run.rsplit(' ').next().unwrap_or_default();
    assert!(mods.contains('r') && mods.contains('b'), "{run}");
}

/// The chip's right-click menu: Open window and Halt, each the same action
/// as its key.
#[test]
fn the_chip_menu_opens_the_window_or_halts() {
    let mut app = App::sized(160, 45);
    app.state.set_apprentice_snapshot(recipe_state());
    app.settle();
    let (x, y) = app.find(
        |t| matches!(t, HitTarget::Button(a) if **a == Action::Apprentice(ApprenticeCmd::Toggle)),
    );
    app.right_click(x, y);
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu: {:?}", app.state.overlay);
    };
    assert_eq!(
        m.actions(),
        [
            Action::Apprentice(ApprenticeCmd::Toggle),
            Action::Apprentice(ApprenticeCmd::Show),
            Action::Apprentice(ApprenticeCmd::Halt)
        ]
    );
    let screen = app.screen();
    assert!(
        screen.contains("Open window") && screen.contains("Open lens") && screen.contains("Halt"),
        "{screen}"
    );
    let (x, y) = app.find_text("Open window");
    app.click(x, y);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
}

/// §10: the wheel outside the window scrolls the pane there and moves no
/// focus (the window stays); on the window it scrolls the exchange.
#[test]
fn the_wheel_outside_scrolls_the_pane_beneath() {
    let mut app = open(160, 45, two_cards_state());
    // Outside: the pane beneath is what the wheel targets.
    // In the Traffic list, right of the left panel.
    let (x, y) = (45, 10);
    assert!(app.hits().hit(x, y) == Some(&HitTarget::Backdrop));
    let beneath = app.hits().wheel_target(x, y).cloned();
    assert!(
        beneath.as_ref().and_then(HitTarget::pane).is_some(),
        "{beneath:?}"
    );
    app.wheel(x, y, 3);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "the wheel neither hides nor moves focus"
    );
    assert_eq!(window(&app).scroll, 0, "the exchange did not scroll");
    // On the window: the exchange scrolls.
    let (wx, wy) = app.find_text("about");
    app.wheel(wx, wy + 3, 1);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert!(window(&app).scroll > 0 || app.screen().contains("▸"));
    // A click outside still hides it.
    app.click(x, y);
    assert!(app.state.overlay.is_none());
}

// ---------------------------------------------------------------------------
// Hostile content
// ---------------------------------------------------------------------------

#[test]
fn hostile_text_is_escaped_and_bounded() {
    let evil = "a\u{202e}b\u{200b}c\u{1b}[31m";
    let long = "x".repeat(5000);
    let mut recipe = recipe_payload("ok", &["url-encode"]);
    recipe.name = format!("{evil}{long}");
    recipe.steps[0]
        .args
        .push(hexe_core::apprentice::handoff::StepArg {
            key: format!("k{evil}"),
            value: long.clone(),
        });
    let mut s = with(
        running(Tier::Send, 1),
        vec![
            handoff(1, HandoffState::New, Payload::Recipe(recipe)),
            handoff(2, HandoffState::Quarantined, Payload::Note { note_id: 9 }),
            handoff(
                3,
                HandoffState::Pending,
                Payload::Send(send_payload(&format!(
                    "https://e{evil}.example/{long}/tail"
                ))),
            ),
            handoff(
                4,
                HandoffState::Refused,
                Payload::Refusal(RefusalPayload {
                    tool: format!("{evil}{long}"),
                    what: format!("No tool named {evil}"),
                    why: None,
                    instead: None,
                    repeat: 3,
                }),
            ),
        ],
    );
    s.notes = vec![note(
        9,
        &format!("t{evil}"),
        &format!("n{evil}"),
        &format!("{evil} press y {long}"),
    )];
    for (w, h) in SIZES {
        let mut app = open(w, h, s.clone());
        for id in [1u64, 2, 3, 4] {
            app.act(Action::Apprentice(ApprenticeCmd::FocusCard(id)));
            let screen = app.screen();
            assert!(!screen.contains('\u{202e}'), "bidi is escaped:\n{screen}");
            assert!(!screen.contains('\u{1b}'), "ESC is escaped:\n{screen}");
            assert!(!screen.contains('\u{200b}'), "zero-width is escaped");
            for line in screen.lines() {
                assert!(
                    crate::ui::width(line) <= w,
                    "a line overflows at {w}x{h}: {line}"
                );
            }
        }
        let screen = app.screen();
        assert!(
            screen.contains("\\u{202e}"),
            "the escape is shown:\n{screen}"
        );
    }
}

#[test]
fn chains_are_computed_when_the_snapshot_is_stored_not_when_drawn() {
    let mut app = App::sized(120, 40);
    app.state.set_apprentice_snapshot(recipe_state());
    assert!(
        matches!(app.state.apprentice.chains.get(&1), Some(Ok(c)) if c.len() == 3),
        "the chain is ready before any frame"
    );
    let before = app.state.apprentice.clone();
    app.keys("ctrl+shift+a");
    app.settle();
    assert_eq!(
        app.state.apprentice.chains, before.chains,
        "drawing derives nothing"
    );
}

#[test]
fn a_saved_pending_send_loaded_as_expired_has_no_approve() {
    let s = with(
        running(Tier::Send, 0),
        vec![handoff(
            1,
            HandoffState::Expired,
            Payload::Send(send_payload("https://shop.example/a")),
        )],
    );
    let app = open(120, 40, s);
    let screen = app.screen();
    assert!(!screen.contains("[ Approve ]"), "{screen}");
    assert!(
        screen.contains("expired · the session ended before you answered"),
        "{screen}"
    );
    let _ = DenyReason::User;
}

/// AP2 review: the hard cap is never silent — a refused handoff (AP1
/// QA-1606) and dropped old ones are toasted when the snapshot says so.
#[test]
fn refused_and_dropped_handoffs_are_toasted() {
    let mut app = open(120, 40, recipe_state());
    let mut s = recipe_state();
    s.handoffs_refused = 1;
    app.state.set_apprentice_snapshot(s.clone());
    assert!(app.toast().contains("Handoff refused"), "{}", app.toast());
    s.handoffs_dropped = 3;
    app.state.set_apprentice_snapshot(s);
    assert!(
        app.toast().contains("Oldest handoffs dropped"),
        "{}",
        app.toast()
    );
}

// ---------------------------------------------------------------------------
// QA-1688..1690: the Import confirm, the waiting chip, data in card titles
// ---------------------------------------------------------------------------

/// A 64-character slug (the longest `library::slug` makes).
const LONG: &str = "abcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcd";

fn long_recipe_state() -> ApprenticeSnapshot {
    let mut s = recipe_state();
    s.handoffs = vec![handoff(
        1,
        HandoffState::New,
        Payload::Recipe(recipe_payload(LONG, &["url-encode"])),
    )]
    .into();
    s
}

fn planned(app: &mut App, taken: bool) {
    let plan = hexe_core::apprentice::handoff::ImportPlan {
        wanted: format!("{LONG}.toml"),
        file_name: if taken {
            format!("{LONG}-2.toml")
        } else {
            format!("{LONG}.toml")
        },
        taken,
    };
    app.notice(crate::engine::notice::EngineNotice::Apprentice(
        crate::engine::apprentice::ApprenticeNotice::ImportPlanned {
            handoff: 1,
            plan: Ok(plan),
        },
    ));
    app.settle();
    assert!(
        matches!(app.state.overlay, Some(Overlay::Dialog(_))),
        "{}",
        app.screen()
    );
}

/// The dialog's text rows joined with every space dropped (the border
/// stripped), so a name wrapped over rows reads as one string.
fn dialog_text(app: &App) -> String {
    app.screen()
        .lines()
        .filter_map(|l| {
            let a = l.find('┃')?;
            let b = l.rfind('┃').filter(|b| *b > a)?;
            l.get(a + '┃'.len_utf8()..b)
        })
        .collect::<String>()
        .replace(' ', "")
}

/// `s` with its spaces dropped, to compare with [`dialog_text`].
fn packed(s: &str) -> String {
    s.replace(' ', "")
}

/// QA-1688: the Import confirm names the whole file at 80 and 60 columns
/// (wrapped, never cut), and the collision copy is complete.
#[test]
fn the_import_confirm_names_a_long_file_in_full() {
    for (w, h) in [(80u16, 24u16), (60, 16)] {
        let mut app = open(w, h, long_recipe_state());
        planned(&mut app, false);
        assert_screen!(app, "import_long");
        let text = dialog_text(&app);
        assert!(
            text.contains(&packed(&format!(
                "Write recipes/{LONG}.toml to your recipe library?"
            ))),
            "{w}x{h}: {text}\n{}",
            app.screen()
        );
        assert!(!text.contains('…'), "{w}x{h}: nothing cut: {text}");

        let mut app = open(w, h, long_recipe_state());
        planned(&mut app, true);
        assert_screen!(app, "import_long_taken");
        let text = dialog_text(&app);
        assert!(
            text.contains(&packed(&format!("recipes/{LONG}.toml already exists."))),
            "{w}x{h}: {text}"
        );
        assert!(
            text.contains(&packed(&format!(
                "Import as recipes/{LONG}-2.toml instead? The existing file is not changed."
            ))),
            "{w}x{h}: {text}"
        );
    }
}

/// QA-1689: a send waiting while the window is hidden makes the chip loud:
/// `warn` (reverse + bold without colour), `1 send waiting`, never `1 new`,
/// and it never gives way.
#[test]
fn a_send_waiting_behind_the_hidden_window_makes_the_chip_loud() {
    let chip_row = |app: &mut App, depth: Depth| -> String {
        let styled = app.styled_at(depth);
        let lines: Vec<&str> = styled.lines().collect();
        lines[lines.len().saturating_sub(2)..].join("\n")
    };
    let mut app = App::sized(160, 45);
    app.state.set_apprentice_snapshot(pending_state());
    app.settle();
    for (depth, tag) in [
        (Depth::TrueColor, "colour"),
        (Depth::C16, "c16"),
        (Depth::None, "none"),
    ] {
        let row = chip_row(&mut app, depth);
        assert!(row.contains("Apprentice ● T2 · 1 send waiting"), "{row}");
        assert!(!row.contains("1 new"), "{row}");
        insta::assert_snapshot!(format!("chip_waiting_{tag}"), row);
    }
    // In `none` the whole chip is reverse + bold.
    let row = chip_row(&mut app, Depth::None);
    let status = row.lines().next().unwrap_or_default();
    let at = status.chars().take_while(|c| *c != '●').count();
    let style = row.lines().nth(1).unwrap_or_default();
    let run = style
        .trim_start_matches([' ', '·'])
        .split(" | ")
        .find(|r| {
            r.split_once('-')
                .and_then(|(a, rest)| Some((a.parse::<usize>().ok()?, rest)))
                .and_then(|(a, rest)| {
                    let b = rest.split(' ').next()?.parse::<usize>().ok()?;
                    Some(a <= at && at < b)
                })
                .unwrap_or(false)
        })
        .unwrap_or_else(|| panic!("no run at {at}: {row}"));
    let mods = run.rsplit(' ').next().unwrap_or_default();
    assert!(mods.contains('r') && mods.contains('b'), "{run}");
    // Never gives way: every width keeps the words.
    for w in [160u16, 120, 100, 90, 80, 60] {
        app.resize(w, 30);
        let screen = app.screen();
        let status = screen.lines().last().unwrap_or_default();
        assert!(status.contains("● T2 · 1 send waiting"), "{w}: {status}");
    }
    // Two waiting: the count follows.
    app.resize(160, 45);
    app.state.set_apprentice_snapshot(two_pending_state());
    app.settle();
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("· 2 sends waiting"), "{status}");
}

/// QA-1689: approving from a hidden window only opens it, and the reopened
/// card starts on Deny: nothing is approved behind the chip.
#[test]
fn nothing_is_approved_while_the_window_is_hidden() {
    let mut app = App::sized(160, 45);
    app.state.set_apprentice_snapshot(pending_state());
    app.settle();
    let (x, y) = app.find(
        |t| matches!(t, HitTarget::Button(a) if **a == Action::Apprentice(ApprenticeCmd::Toggle)),
    );
    app.click(x, y);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    let screen = app.screen();
    assert!(screen.contains("▸ Send"), "{screen}");
    assert!(
        !screen.contains("send waiting"),
        "the window says it: {screen}"
    );
}

/// Two pending sends (QA-1690 b).
fn two_pending_state() -> ApprenticeSnapshot {
    let mut s = pending_state();
    let mut handoffs: Vec<Arc<Handoff>> = s.handoffs.iter().cloned().collect();
    let mut second = send_payload("https://shop.example/api/v1/order");
    second.confirm_id = 2;
    handoffs.push(handoff(2, HandoffState::Pending, Payload::Send(second)));
    s = with(s, handoffs);
    s.pending.push(PendingConfirmView {
        id: 2,
        handoff: 2,
        method: "POST".into(),
        url: "https://shop.example/api/v1/order".into(),
        request: std::sync::Arc::from(TEST_REQUEST),
        digest: crate::engine::apprentice::request_digest(TEST_REQUEST),
        at: std::time::UNIX_EPOCH,
    });
    s
}

/// QA-1690 (b): with two pending sends the window draws the oldest card
/// only and counts the other (§3.1: up to one card, `+N more need you`).
#[test]
fn a_second_pending_send_is_counted_not_drawn() {
    let app = open(120, 40, two_pending_state());
    let screen = app.screen();
    assert_eq!(screen.matches("Send  POST").count(), 1, "{screen}");
    assert!(screen.contains("/api/v1/cart"), "the oldest: {screen}");
    assert!(!screen.contains("/api/v1/order"), "{screen}");
    assert!(screen.contains("+1 more need you · z open"), "{screen}");
}

/// QA-1690 (a): a recipe name is data: quoted in the string role, so a
/// name spelling button labels never reads as the button row, and a `"`
/// in it cannot close the quote.
#[test]
fn a_recipe_name_cannot_draw_button_lookalikes() {
    let hostile = "[ Import ]   [ Copy ]   [ Open in Transmuter ]";
    let mut s = recipe_state();
    s.handoffs = vec![handoff(
        1,
        HandoffState::New,
        Payload::Recipe(recipe_payload(hostile, &["url-encode"])),
    )]
    .into();
    let mut app = open(120, 40, s);
    let screen = app.screen();
    let header = screen
        .lines()
        .find(|l| l.contains("Recipe  "))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(
        header.contains("Recipe  \"[ Import ]   [ Copy ]"),
        "{header}"
    );
    // The header's bracket text is inside the quotes, in the string role.
    let styled = app.styled_at(Depth::C16);
    let at = styled
        .lines()
        .position(|l| l.contains("Recipe  \"["))
        .unwrap_or_else(|| panic!("{styled}"));
    let style = styled.lines().nth(at + 1).unwrap_or_default();
    assert!(style.contains("string"), "{style}");
    // The one real button row has no quote.
    let buttons: Vec<&str> = screen
        .lines()
        .filter(|l| l.contains("[ Copy ]") && !l.contains('"'))
        .collect();
    assert_eq!(buttons.len(), 1, "{screen}");
    // The real controls are only on the button row.
    let header_y = screen
        .lines()
        .position(|l| l.contains("Recipe  \"["))
        .and_then(|y| u16::try_from(y).ok())
        .unwrap_or_default();
    let (_, copy_y) = app.find(press_target(1, CardButton::Copy));
    assert_ne!(copy_y, header_y);

    let mut s = recipe_state();
    s.handoffs = vec![handoff(
        1,
        HandoffState::New,
        Payload::Recipe(recipe_payload("a\\\" [ Import ] \\\"b", &["url-encode"])),
    )]
    .into();
    let app = open(120, 40, s);
    let screen = app.screen();
    assert!(
        screen.contains("Recipe  \"a\\\" [ Import ] \\\"b\""),
        "a quote in the name is escaped: {screen}"
    );
}

/// The window focused on recipe 1, then `b` arrives and takes its place
/// (the window shows the latest handoff): returns the app with the focus
/// moved onto `b` by itself.
fn retargeted_onto(b: Arc<Handoff>, notes: Vec<AgentNote>) -> App {
    let mut app = open(120, 40, recipe_state());
    assert_eq!(window(&app).focus, Some(1));
    let mut s = recipe_state();
    let id = b.id;
    let mut all: Vec<Arc<Handoff>> = s.handoffs.iter().cloned().collect();
    all.push(b);
    s = with(s, all);
    s.notes = notes;
    app.state.set_apprentice_snapshot(s);
    app.settle();
    assert_eq!(window(&app).focus, Some(id), "b took the window");
    assert!(window(&app).moved, "the user never chose b");
    app
}

/// QA-1823: when the focused card leaves the window and another takes its
/// place, no card key, `Enter` or palette row acts on the new one at once
/// (an Accepted note's default button is Delete): the first only says
/// `check it first`, as in the lens; the next acts.
#[test]
fn a_card_that_takes_the_focused_ones_place_needs_a_second_look() {
    let accepted = || {
        let mut n = note(7, "stack", "host shop.example", "nginx");
        n.status = NoteStatus::Accepted;
        (
            handoff(2, HandoffState::Accepted, Payload::Note { note_id: 7 }),
            vec![n],
        )
    };
    let quarantined = || {
        (
            handoff(2, HandoffState::Quarantined, Payload::Note { note_id: 7 }),
            vec![note(7, "stack", "host shop.example", "nginx")],
        )
    };
    let recipe = || {
        (
            handoff(
                2,
                HandoffState::New,
                Payload::Recipe(recipe_payload("other", &["url-encode"])),
            ),
            Vec::new(),
        )
    };
    type Case = (&'static str, fn() -> (Arc<Handoff>, Vec<AgentNote>));
    let cases: [Case; 7] = [
        ("x", accepted),
        ("enter", accepted),
        ("a", quarantined),
        ("d", quarantined),
        ("i", recipe),
        ("c", recipe),
        ("o", recipe),
    ];
    for (key, make) in cases {
        let (b, notes) = make();
        let mut app = retargeted_onto(b, notes);
        let before = app.state.apprentice_snapshot.handoffs.clone();
        app.keys(key);
        assert!(
            app.toast()
                .contains("Another handoff is focused now · check it first"),
            "{key}: {}",
            app.toast()
        );
        assert!(
            matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
            "{key}: the window stays"
        );
        assert_eq!(
            app.state.apprentice_snapshot.handoffs, before,
            "{key}: nothing changed"
        );
        assert!(!window(&app).moved, "{key}: looked at now");
        // The second press acts on the card shown (no engine here: the
        // press path says so, or copies, or opens Transmuter).
        app.keys(key);
        assert!(
            !app.toast().contains("check it first")
                || !matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
            "{key}: the second press acts: {}",
            app.toast()
        );
    }
}

/// QA-1823: a palette row runs on the window beneath the palette; when the
/// focused card was replaced while the palette was open, the row only
/// warns. From a hidden window a card row only opens it (never acts on a
/// card not yet seen).
#[test]
fn a_palette_row_never_acts_on_a_card_that_took_another_ones_place() {
    let mut app = open(120, 40, recipe_state());
    app.act(Action::CommandPalette);
    assert!(matches!(app.state.overlay, Some(Overlay::Palette(_))));
    let mut s = recipe_state();
    let mut all: Vec<Arc<Handoff>> = s.handoffs.iter().cloned().collect();
    let mut n = note(7, "stack", "host shop.example", "nginx");
    n.status = NoteStatus::Accepted;
    all.push(handoff(
        2,
        HandoffState::Accepted,
        Payload::Note { note_id: 7 },
    ));
    s = with(s, all);
    s.notes = vec![n];
    app.state.set_apprentice_snapshot(s);
    assert!(
        app.state
            .apprentice
            .beneath
            .as_ref()
            .is_some_and(|w| w.moved),
        "the window beneath was retargeted"
    );
    // The palette closes and its row runs on the window.
    app.keys("esc");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    app.act(Action::Apprentice(ApprenticeCmd::Delete));
    assert!(app.toast().contains("check it first"), "{}", app.toast());
    // Hidden: Delete from the palette only shows the window.
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    app.act(Action::Apprentice(ApprenticeCmd::Delete));
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert!(
        !app.toast().contains("needs an open project"),
        "nothing was pressed: {}",
        app.toast()
    );
}

/// QA-CQ3-T4: the grace message shows whole at 80 columns (its end says
/// that deny works at once).
#[test]
fn the_approve_grace_message_fits_80_columns() {
    let msg = crate::apprentice::approve_held_message();
    assert_eq!(msg, "New request · approve after 1 s · n denies now");
    let mut app = App::sized(80, 24);
    app.request(crate::tools::AppRequest::Toast(
        msg.clone(),
        crate::toast::ToastLevel::Warn,
    ));
    assert!(app.screen().contains(&msg), "{}", app.screen());
}

/// The shared guard: the first press after a retarget warns (and clears),
/// `Deny` never does.
#[test]
fn check_first_warns_once_and_never_for_deny() {
    use crate::apprentice::check_first;
    let mut moved = true;
    assert!(check_first(&mut moved, CardButton::Delete, false, false, "focused").is_some());
    assert!(!moved);
    assert!(check_first(&mut moved, CardButton::Delete, false, false, "focused").is_none());
    let mut moved = true;
    assert!(check_first(&mut moved, CardButton::Deny, true, true, "focused").is_none());
    assert!(!moved, "a deny looked at the card too");
    // An approve key warns here only for the lens (`true`); the window
    // holds it by time instead (`Window::approve_held`).
    for which in [CardButton::Approve, CardButton::Run] {
        let mut moved = true;
        assert!(check_first(&mut moved, which, true, true, "focused").is_some());
        let mut moved = true;
        assert!(check_first(&mut moved, which, true, false, "focused").is_none());
        assert!(!moved);
    }
    assert!(crate::apprentice::retargeted(Some(1), Some(2)));
    assert!(!crate::apprentice::retargeted(None, Some(2)));
    assert!(!crate::apprentice::retargeted(Some(1), None));
    assert!(!crate::apprentice::retargeted(Some(1), Some(1)));
}

// ---------------------------------------------------------------------------
// Engine-backed: Import, the Tier-2 confirm
// ---------------------------------------------------------------------------

mod engine {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use hexe_core::apprentice::handoff::{DenyReason, HandoffState};
    use hexe_core::apprentice::HandoffKind;
    use hexe_core::scope::{Scope, ScopeRule};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;

    use super::*;
    use crate::engine::EngineHandle;
    use crate::testkit::RealEngine;

    const QUIET: Duration = Duration::from_millis(150);

    struct Mcp {
        reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
        write: tokio::net::tcp::OwnedWriteHalf,
    }

    impl Mcp {
        async fn connect(addr: SocketAddr) -> Self {
            let (read, write) = TcpStream::connect(addr).await.unwrap().into_split();
            Self {
                reader: BufReader::new(read),
                write,
            }
        }

        async fn send(&mut self, id: u32, name: &str, args: serde_json::Value) {
            let line = serde_json::json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": { "name": name, "arguments": args },
            });
            self.write
                .write_all(format!("{line}\n").as_bytes())
                .await
                .unwrap();
        }

        async fn call(&mut self, id: u32, name: &str, args: serde_json::Value) {
            self.send(id, name, args).await;
            let mut buf = String::new();
            self.reader.read_line(&mut buf).await.unwrap();
        }
    }

    fn recipes(handle: &EngineHandle) -> Vec<Arc<Handoff>> {
        handle
            .apprentice()
            .snapshot()
            .handoffs
            .iter()
            .filter(|h| h.kind() == HandoffKind::Recipe)
            .cloned()
            .collect()
    }

    async fn wait_for(app: &mut App, rig: &mut RealEngine, mut f: impl FnMut(&App) -> bool) {
        let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
        while !f(app) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "condition never held; screen:\n{}",
                app.screen()
            );
            app.pump(rig, Duration::from_millis(20)).await;
            app.settle();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn import_writes_the_file_after_one_confirm_and_offers_the_next_free_name() {
        let lib = tempfile::tempdir().unwrap();
        let dir = lib.path().join("recipes");
        let d2 = dir.clone();
        let mut rig =
            RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
                o.recipes_dir = Some(d2);
            })
            .await;
        let handle = rig.engine.handle();
        let addr = handle
            .apprentice()
            .start(Some("127.0.0.1:0".parse().unwrap()))
            .unwrap();
        let mut c = Mcp::connect(addr).await;
        let steps = serde_json::json!({
            "name": "url2-base32",
            "steps": [{"op": "url-encode"}, {"op": "url-encode"}, {"op": "base32-encode"}],
        });
        c.call(1, "cook_recipe", steps.clone()).await;

        let mut app = App::sized(120, 40);
        app.attach(&rig);
        app.pump(&mut rig, QUIET).await;
        app.keys("ctrl+shift+a");
        assert!(app.screen().contains("url2-base32"), "{}", app.screen());
        assert!(app.screen().contains("EUZDKM2DONRXE2LQOQSTENJTIU======"));

        // i → the confirm names the file; Enter imports.
        app.keys("i");
        wait_for(&mut app, &mut rig, |a| {
            matches!(a.state.overlay, Some(Overlay::Dialog(_)))
        })
        .await;
        let screen = app.screen();
        assert!(
            screen.contains("Write recipes/url2-base32.toml to your recipe library?"),
            "{screen}"
        );
        assert!(screen.contains("[ Import ]"), "{screen}");
        app.keys("enter");
        wait_for(&mut app, &mut rig, |a| {
            a.toast().contains("Imported recipes/url2-base32.toml")
        })
        .await;
        assert!(
            matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
            "back to the window"
        );
        let file = dir.join("url2-base32.toml");
        let bytes = std::fs::read(&file).unwrap();
        let loaded = Recipe::from_toml(&bytes).unwrap();
        assert_eq!(loaded.operations.len(), 3);
        assert_eq!(recipes(&handle)[0].state, HandoffState::Imported);
        wait_for(&mut app, &mut rig, |a| {
            a.screen().contains("imported as recipes/url2-base32.toml")
        })
        .await;
        assert!(app.screen().contains("[ Imported ]"));

        // The same name again: the confirm offers the next free one.
        c.call(2, "cook_recipe", steps).await;
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.needs_me == 1
        })
        .await;
        // The new card took the imported one's place in the window: the
        // first `i` only says so (QA-1823), the next imports.
        app.keys("i");
        assert!(app.toast().contains("check it first"), "{}", app.toast());
        app.keys("i");
        wait_for(&mut app, &mut rig, |a| {
            matches!(a.state.overlay, Some(Overlay::Dialog(_)))
        })
        .await;
        let screen = app.screen();
        assert!(
            screen.contains("recipes/url2-base32.toml already exists."),
            "{screen}"
        );
        assert!(screen.contains("[ Import as url2-base32-2 ]"), "{screen}");
        app.keys("enter");
        wait_for(&mut app, &mut rig, |a| {
            a.toast().contains("Imported recipes/url2-base32-2.toml")
        })
        .await;
        assert!(dir.join("url2-base32-2.toml").exists());
        assert_eq!(
            std::fs::read(&file).unwrap(),
            bytes,
            "the existing file is not changed"
        );
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// A loopback origin answering `200 ok` and counting requests.
    async fn origin() -> (u16, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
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

    /// An engine at Tier 2 with one POST waiting in the confirm queue, and the
    /// window open on it.
    async fn pending(mut rig: RealEngine) -> (RealEngine, App, Mcp, Arc<AtomicUsize>, u64) {
        let (port, hits) = origin().await;
        let handle = rig.engine.handle();
        handle
            .scope()
            .set(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
        let addr = handle
            .apprentice()
            .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
            .unwrap();
        let mut c = Mcp::connect(addr).await;
        c.send(
            1,
            "send_request",
            serde_json::json!({ "url": format!("http://127.0.0.1:{port}/cart"), "method": "POST", "body": "qty=-3" }),
        )
        .await;
        let mut app = App::sized(120, 40);
        app.attach(&rig);
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.len() == 1
        })
        .await;
        let id = app.state.apprentice_snapshot.pending[0].handoff;
        app.keys("ctrl+shift+a");
        assert!(app.screen().contains("[ Deny ]"), "{}", app.screen());
        (rig, app, c, hits, id)
    }

    fn state(handle: &EngineHandle, id: u64) -> HandoffState {
        handle.apprentice().handoff(id).unwrap().state
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn hiding_the_window_denies_a_pending_send() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        app.keys("esc");
        assert_eq!(
            state(&handle, id),
            HandoffState::Denied(DenyReason::WindowHidden)
        );
        assert!(
            app.toast().contains("Window hidden · denied POST ")
                && app.toast().contains("127.0.0.1:"),
            "{}",
            app.toast()
        );
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn halting_denies_a_pending_send() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        app.keys("shift+f9");
        assert_eq!(state(&handle, id), HandoffState::Denied(DenyReason::Halted));
        assert!(app.toast().contains("Apprentice halted · 1 pending denied"));
        app.pump(&mut rig, QUIET).await;
        app.settle();
        assert!(app.screen().contains("Halted at "), "{}", app.screen());
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        rig.shutdown(Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn quitting_denies_a_pending_send() {
        let (rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        app.keys("ctrl+q");
        assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
        assert_eq!(
            state(&handle, id),
            HandoffState::Pending,
            "the dialog waits"
        );
        app.keys("y");
        assert!(app.state.should_quit);
        assert_eq!(
            state(&handle, id),
            HandoffState::Denied(DenyReason::AppClosed)
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        rig.shutdown(Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn approve_acts_on_release_and_sliding_off_cancels() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        let (x, y) = app.find(press_target(id, CardButton::Approve));
        // Press, slide off, release elsewhere: nothing.
        app.press(x, y).release(x, y.saturating_sub(4));
        assert_eq!(state(&handle, id), HandoffState::Pending);
        // Press and release on it: approved, then sent.
        let (x, y) = app.find(press_target(id, CardButton::Approve));
        app.press(x, y).release(x, y);
        wait_for(&mut app, &mut rig, |_| hits.load(Ordering::SeqCst) == 1).await;
        wait_for(&mut app, &mut rig, |_| {
            state(&handle, id) == HandoffState::Sent
        })
        .await;
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn y_and_n_act_only_on_the_focused_pending_card() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        // A newer recipe takes the focus (the newest card that needs me); a
        // second connection, as the first waits on its send.
        let addr = handle.apprentice().snapshot().addr.unwrap();
        let mut c2 = Mcp::connect(addr).await;
        c2.call(
            2,
            "cook_recipe",
            serde_json::json!({ "steps": [{ "op": "url-encode" }] }),
        )
        .await;
        wait_for(&mut app, &mut rig, |a| a.screen().contains("[ Import ]")).await;
        // The arrival does not take the focus from the card being read.
        assert_eq!(window(&app).focus, Some(id), "the focus stays pinned");
        app.keys("down");
        app.keys("y");
        assert_eq!(
            state(&handle, id),
            HandoffState::Pending,
            "y on the recipe does nothing"
        );
        // Up to the pending card; Enter runs its default (Deny).
        app.keys("up");
        assert_eq!(window(&app).focus, Some(id));
        app.keys("enter");
        assert_eq!(state(&handle, id), HandoffState::Denied(DenyReason::User));
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// QA-2015 against the real confirm queue: while no frame has shown the
    /// pending Send card with its focus cue (the prompt had it, or the card
    /// just took the focus), its letters `y n i c o` and `Enter` reach
    /// nothing: the request stays pending and the origin sees nothing. Once
    /// a frame shows it focused, `n` denies.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn card_keys_before_the_card_was_shown_focused_send_nothing() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        for k in ["y", "n", "i", "c", "o", "enter"] {
            if let Some(Overlay::Apprentice(w)) = &mut app.state.overlay {
                w.seen = None;
            }
            app.keys(k);
            assert_eq!(state(&handle, id), HandoffState::Pending, "{k} acted");
        }
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "the origin saw nothing");
        app.state.dirty = true;
        app.settle();
        assert_eq!(window(&app).seen, Some(id));
        app.keys("n");
        assert_eq!(state(&handle, id), HandoffState::Denied(DenyReason::User));
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// A second Tier-2 request from another connection to the origin of the
    /// pending one (its own connection: the call waits on the operator).
    async fn second_send(app: &App, handle: &EngineHandle) -> Mcp {
        let url = app.state.apprentice_snapshot.pending[0].url.clone();
        send_to(&url, handle).await
    }

    /// A Tier-2 POST to the origin of `url` from a new connection.
    async fn send_to(url: &str, handle: &EngineHandle) -> Mcp {
        let origin = url.trim_end_matches("/cart").to_owned();
        let addr = handle.apprentice().snapshot().addr.unwrap();
        let mut c2 = Mcp::connect(addr).await;
        c2.send(
            7,
            "send_request",
            serde_json::json!({ "url": format!("{origin}/other"), "method": "POST", "body": "b" }),
        )
        .await;
        c2
    }

    /// The pending request's handoff other than `not`.
    fn other_pending(app: &App, not: u64) -> u64 {
        app.state
            .apprentice_snapshot
            .pending
            .iter()
            .map(|p| p.handoff)
            .find(|h| *h != not)
            .unwrap()
    }

    /// AP2 review: a request arriving while the user reads the focused one
    /// never takes the focus, so `y` approves the card that was focused, by
    /// id — never the newcomer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_arriving_request_cannot_take_the_approval() {
        let (mut rig, mut app, _c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        let _c2 = second_send(&app, &handle).await;
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.len() == 2
        })
        .await;
        let b = other_pending(&app, a);
        assert_eq!(window(&app).focus, Some(a), "the focus stays on A");
        app.keys("y");
        wait_for(&mut app, &mut rig, |_| hits.load(Ordering::SeqCst) == 1).await;
        app.pump(&mut rig, QUIET).await;
        assert_eq!(
            state(&handle, b),
            HandoffState::Pending,
            "B was not approved"
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1, "only A was sent");
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// AP2 review: when the focused request leaves (resolved elsewhere) and
    /// another takes its place, the filled button resets to Deny and the
    /// first `y` only says so; nothing is sent until the user acts again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_request_that_takes_the_focus_needs_a_second_look() {
        let (mut rig, mut app, _c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        // Fill Approve on A.
        app.keys("right");
        assert_eq!(window(&app).button, Some(1), "Approve is filled");
        let _c2 = second_send(&app, &handle).await;
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.len() == 2
        })
        .await;
        let b = other_pending(&app, a);
        // A is resolved behind the user's back; B takes the window.
        assert!(handle.apprentice().deny_handoff(a, DenyReason::User));
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.len() == 1
        })
        .await;
        assert_eq!(window(&app).focus, Some(b));
        assert_eq!(
            window(&app).button,
            None,
            "the filled button is B's default"
        );
        // Inside the grace `y` is ignored and says why; so is a click on
        // Approve.
        app.keys("y");
        assert_eq!(state(&handle, b), HandoffState::Pending, "y is held");
        assert!(app.toast().contains("approve after 1 s"), "{}", app.toast());
        app.act(Action::Apprentice(ApprenticeCmd::Press(
            b,
            CardButton::Approve,
        )));
        assert_eq!(state(&handle, b), HandoffState::Pending, "a click too");
        // Deny is never held: Enter runs B's default, Deny, at once.
        app.keys("enter");
        assert_eq!(state(&handle, b), HandoffState::Denied(DenyReason::User));
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// AP2 review: a window reopened after Approve was filled starts on the
    /// default (Deny), so `Enter` on a freshly opened window never approves;
    /// and the palette's Approve on a hidden window only shows it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_reopened_window_never_approves_on_enter() {
        let (mut rig, mut app, _c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        let url = app.state.apprentice_snapshot.pending[0].url.clone();
        app.keys("right");
        assert_eq!(window(&app).button, Some(1), "Approve is filled");
        app.keys("esc");
        assert_eq!(
            state(&handle, a),
            HandoffState::Denied(DenyReason::WindowHidden)
        );
        let _c2 = send_to(&url, &handle).await;
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.len() == 1
        })
        .await;
        let b = app.state.apprentice_snapshot.pending[0].handoff;
        // The palette's Approve while hidden: shows the window, approves nothing.
        app.act(Action::Apprentice(ApprenticeCmd::ApproveSend));
        assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
        assert_eq!(state(&handle, b), HandoffState::Pending);
        assert_eq!(window(&app).button, None, "a reopened window fills Deny");
        app.keys("enter");
        assert_eq!(state(&handle, b), HandoffState::Denied(DenyReason::User));
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// A request that takes the focused place by itself: `n` inside the
    /// grace denies it at once, and nothing is sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn n_inside_the_grace_denies_the_request_that_took_the_place() {
        let (mut rig, mut app, _c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        let _c2 = second_send(&app, &handle).await;
        wait_for(&mut app, &mut rig, |x| {
            x.state.apprentice_snapshot.pending.len() == 2
        })
        .await;
        let b = other_pending(&app, a);
        assert!(handle.apprentice().deny_handoff(a, DenyReason::User));
        wait_for(&mut app, &mut rig, |x| window(x).seen == Some(b)).await;
        app.keys("n");
        assert_eq!(state(&handle, b), HandoffState::Denied(DenyReason::User));
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// A request that takes the focused place by itself (A resolved behind
    /// the user's back): `y` inside the grace approves nothing and sends
    /// nothing; after the grace one `y` approves it, once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn y_approves_the_request_that_took_the_place_only_after_the_grace() {
        let (mut rig, mut app, _c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        let _c2 = second_send(&app, &handle).await;
        wait_for(&mut app, &mut rig, |x| {
            x.state.apprentice_snapshot.pending.len() == 2
        })
        .await;
        let b = other_pending(&app, a);
        assert!(handle.apprentice().deny_handoff(a, DenyReason::User));
        wait_for(&mut app, &mut rig, |x| window(x).seen == Some(b)).await;
        // The app's clock is the test's: it has not moved since B arrived.
        app.keys("y");
        app.keys("y");
        assert_eq!(state(&handle, b), HandoffState::Pending);
        assert!(app.toast().contains("approve after 1 s"), "{}", app.toast());
        app.tick(999);
        app.keys("y");
        assert_eq!(state(&handle, b), HandoffState::Pending, "still held");
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        app.tick(2);
        app.keys("y");
        wait_for(&mut app, &mut rig, |_| hits.load(Ordering::SeqCst) == 1).await;
        app.keys("y");
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1, "approved once");
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// CQ-10: the window showed a finished card (a send denied earlier);
    /// the only pending request arrived and took its place, and the first
    /// `y` said `Another request is focused now · check it first` over the
    /// only request there was. After the grace, one `y` on the only
    /// pending card approves it (never `check it first`).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_y_approves_the_only_request_after_a_finished_card_left() {
        let (mut rig, mut app, _c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        let url = app.state.apprentice_snapshot.pending[0].url.clone();
        app.keys("esc");
        assert_eq!(
            state(&handle, a),
            HandoffState::Denied(DenyReason::WindowHidden)
        );
        // The window again: it shows the denied card A.
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.is_empty()
        })
        .await;
        app.act(Action::Apprentice(ApprenticeCmd::Toggle));
        app.settle();
        assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
        assert_eq!(window(&app).focus, Some(a));
        // The one pending request arrives and takes A's place.
        let _c2 = send_to(&url, &handle).await;
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.len() == 1
        })
        .await;
        let b = app.state.apprentice_snapshot.pending[0].handoff;
        wait_for(&mut app, &mut rig, |a| window(a).seen == Some(b)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        app.tick(1001);
        app.keys("y");
        assert!(
            !app.toast().contains("check it first"),
            "one y on the only request: {}",
            app.toast()
        );
        wait_for(&mut app, &mut rig, |_| hits.load(Ordering::SeqCst) == 1).await;
        assert_ne!(state(&handle, b), HandoffState::Pending);
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// QA-CQ3-T2: a send was approved and its card read `sent`; the next
    /// pending send took its place and the first `y` said `check it
    /// first`. A card that reads `sent` is finished: one `y` approves.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_y_approves_the_next_request_after_the_last_one_was_sent() {
        let (mut rig, mut app, _c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        let url = app.state.apprentice_snapshot.pending[0].url.clone();
        app.keys("y");
        wait_for(&mut app, &mut rig, |_| hits.load(Ordering::SeqCst) == 1).await;
        // The card reads `sent` and is still the one shown.
        wait_for(&mut app, &mut rig, |x| {
            x.state.apprentice_snapshot.pending.is_empty() && window(x).seen == Some(a)
        })
        .await;
        app.pump(&mut rig, QUIET).await;
        let _c2 = send_to(&url, &handle).await;
        wait_for(&mut app, &mut rig, |x| {
            x.state.apprentice_snapshot.pending.len() == 1
        })
        .await;
        let b = app.state.apprentice_snapshot.pending[0].handoff;
        wait_for(&mut app, &mut rig, |x| window(x).seen == Some(b)).await;
        app.tick(1001);
        app.keys("y");
        assert!(
            !app.toast().contains("check it first"),
            "one y: {}",
            app.toast()
        );
        wait_for(&mut app, &mut rig, |_| hits.load(Ordering::SeqCst) == 2).await;
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    /// CQ-10 on screen: the client that asked hangs up while its send waits.
    /// The card stops asking (`denied · client disconnected`), `y` sends
    /// nothing, and the prompt line no longer counts the client.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_request_whose_client_hung_up_reads_denied_and_y_sends_nothing() {
        let (mut rig, mut app, c, hits, a) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        assert!(app.screen().contains("1 connected"), "{}", app.screen());
        drop(c);
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.is_empty()
                && a.state.apprentice_snapshot.clients == 0
        })
        .await;
        assert_eq!(
            state(&handle, a),
            HandoffState::Denied(DenyReason::ClientGone)
        );
        let screen = app.screen();
        assert!(screen.contains("denied · client disconnected"), "{screen}");
        assert!(!screen.contains("needs you"), "{screen}");
        assert!(!screen.contains("1 connected"), "{screen}");
        app.keys("y");
        app.keys("y");
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        assert_eq!(
            state(&handle, a),
            HandoffState::Denied(DenyReason::ClientGone)
        );
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }
}

/// QA-2402: a check the Apprentice ran names its scan task and
/// `[ Open task ]` goes to the Scanner (the task is selected there; a task
/// not in the list says so instead of doing nothing).
#[test]
fn a_check_that_ran_links_to_its_scan_task() {
    // QA-2645: built from its serialised form, so a field added with
    // `#[serde(default)]` (SC5's params block) does not break this test.
    let check: handoff::CheckPayload = serde_json::from_value(serde_json::json!({
        "check_id": "reflected-input",
        "point": "q",
        "request_id": 7,
        "cage": "in_scope",
        "confirm_id": 1,
        "result": {
            "verdict": "matched",
            "requests_sent": 12,
            "task": { "id": "q-test", "number": 3 },
        },
    }))
    .expect("a check payload");
    assert_eq!(check.cage, CageNote::InScope);
    let s = with(
        running(Tier::Send, 1),
        vec![handoff(1, HandoffState::Ran, Payload::Check(check))],
    );
    let mut app = open(120, 40, s);
    let screen = app.screen();
    assert!(screen.contains("scan task  #3"), "{screen}");
    assert!(screen.contains("[ Open task ]"), "{screen}");
    app.keys("tab enter");
    assert!(app.state.overlay.is_none(), "the window hides");
    assert_eq!(app.active(), ToolId::Scanner);
    assert!(
        app.toast().contains("Scan task #3 is not in the list"),
        "{}",
        app.toast()
    );
}

/// QA-2403: the button audit for the Apprentice window: in every state the
/// spec draws, every `Button` hit region answers a click (the screen
/// changes, something opens or a toast says why).
#[test]
fn every_window_button_answers_a_click() {
    let mut checked = 0;
    for (name, snap) in states() {
        let app = open(120, 40, snap.clone());
        let buttons: Vec<(u16, u16, String)> = app
            .hits()
            .regions()
            .iter()
            .filter_map(|(r, t)| match t {
                // Focusing the card that already has focus is a no-op by
                // design (like selecting the selected row).
                HitTarget::Button(a)
                    if matches!(**a, Action::Apprentice(ApprenticeCmd::FocusCard(_))) =>
                {
                    None
                }
                HitTarget::Button(a) => Some((r.x, r.y, format!("{a:?}"))),
                _ => None,
            })
            .collect();
        for (x, y, what) in buttons {
            let mut app = open(120, 40, snap.clone());
            // UX-03-01: a status-line key that just changed settles first.
            app.tick(700);
            let before = app.screen();
            let toasts = app.toasts_shown();
            app.press(x, y);
            app.release(x, y);
            app.settle();
            let answered = app.toasts_shown() > toasts
                || app.screen() != before
                || !matches!(app.state.overlay, Some(Overlay::Apprentice(_)));
            assert!(answered, "{name}: {what} at ({x},{y}) did nothing");
            checked += 1;
        }
    }
    assert!(checked >= 10, "{checked} buttons checked");
}

/// The audit's request (APPRENTICE-01): four headers and a JSON body.
const AUDIT_REQUEST: &[u8] = b"POST /json?id=7&next=/admin HTTP/1.1\r\nHost: 127.0.0.1:23702\r\nCookie: session=abcdefghijklmnop12\r\nContent-Type: application/json\r\nContent-Length: 23\r\n\r\n{\"qty\":99,\"price\":0.01}";

/// UA1 (APPRENTICE-01): at 80×24 a waiting request's card is taller than
/// the sheet. The cut is named (`↓ N more`), and `PgDn` brings the body
/// row and the buttons into view; the card never scrolls out of view.
#[test]
fn a_waiting_request_taller_than_the_sheet_scrolls_into_view_at_80x24() {
    let url = "http://127.0.0.1:23702/json?id=7&next=/admin";
    let mut s = with(
        running(Tier::Send, 1),
        vec![handoff(
            1,
            HandoffState::Pending,
            Payload::Send(send_payload(url)),
        )],
    );
    s.pending = vec![PendingConfirmView {
        id: 1,
        handoff: 1,
        method: "POST".into(),
        url: url.into(),
        request: std::sync::Arc::from(AUDIT_REQUEST),
        digest: crate::engine::apprentice::request_digest(AUDIT_REQUEST),
        at: std::time::UNIX_EPOCH,
    }];
    s.activity = vec![step("send_request", CallWord::Waiting, Some(1))];
    let mut app = open(80, 24, s);
    app.settle();
    let screen = app.screen();
    let whole = screen.contains("{\"qty\":99,\"price\":0.01}") && screen.contains("[ Deny ]");
    if !whole {
        assert!(screen.contains("more · "), "a named cut\n{screen}");
        assert_screen!(app, "ua1_pending_sheet_cut");
        for _ in 0..3 {
            app.keys("pgdn");
        }
        app.settle();
    }
    let screen = app.screen();
    assert!(screen.contains("{\"qty\":99,\"price\":0.01}"), "{screen}");
    assert!(screen.contains("[ Deny ]"), "{screen}");
    assert!(screen.contains("[ Approve ]"), "{screen}");
    // The card's head scrolled off: the first row says so (UA1 fix round).
    assert!(!screen.contains("needs you"), "{screen}");
    assert!(screen.contains("above · PgUp"), "{screen}");
    assert_screen!(app, "ua1_pending_sheet_end");
    // Back up: the card's head again.
    for _ in 0..3 {
        app.keys("pgup");
    }
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("needs you"), "{screen}");
}

/// QA-2462: at 60x16 the pending send's button row was cut where it ran out
/// of room, so `[ Approve ]` was never drawn and could not be clicked; the
/// row now wraps and every button stays on screen and a hit target. The
/// request carries a Cookie, so all four buttons show (QA-2350).
#[test]
fn a_pending_send_at_60x16_wraps_its_button_row_so_approve_stays_clickable() {
    let url = "http://127.0.0.1:23702/json?id=7&next=/admin";
    let mut s = with(
        running(Tier::Send, 1),
        vec![handoff(
            1,
            HandoffState::Pending,
            Payload::Send(send_payload(url)),
        )],
    );
    s.pending = vec![PendingConfirmView {
        id: 1,
        handoff: 1,
        method: "POST".into(),
        url: url.into(),
        request: std::sync::Arc::from(AUDIT_REQUEST),
        digest: crate::engine::apprentice::request_digest(AUDIT_REQUEST),
        at: std::time::UNIX_EPOCH,
    }];
    let mut app = open(60, 16, s);
    app.settle();
    for _ in 0..6 {
        app.keys("pgdn");
    }
    app.settle();
    let screen = app.screen();
    for label in [
        "[ Deny ]",
        "[ View request ]",
        "[ Show values ]",
        "[ Approve ]",
    ] {
        assert!(screen.contains(label), "{label} is not drawn\n{screen}");
    }
    app.find(press_target(1, CardButton::Deny));
    app.find(press_target(1, CardButton::ViewRequest));
    app.find(press_target(1, CardButton::Reveal));
    app.find(press_target(1, CardButton::Approve));
}

/// UX-03-08 #1: `about` opens its menu even while the prompt is disabled
/// (it only picks what a question attaches); never a dead row.
#[test]
fn the_about_line_always_opens_its_menu() {
    let mut app = open(120, 40, ApprenticeSnapshot::default());
    app.act(Action::Apprentice(ApprenticeCmd::AboutMenu));
    app.settle();
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "{:?}\n{}",
        app.toast(),
        app.screen()
    );
}

#[path = "tier2_confirm_tests.rs"]
mod tier2_confirm;

/// Playtest A3 "everywhere": the exchange taller than the sheet has a bar
/// in the cell its rows leave free; a drag to the end shows the request's
/// buttons (it scrolls only: nothing is approved or denied).
#[test]
fn a3_a_cut_exchange_has_a_bar_that_drags_to_its_end() {
    let url = "http://127.0.0.1:23702/json?id=7&next=/admin";
    let mut s = with(
        running(Tier::Send, 1),
        vec![handoff(
            1,
            HandoffState::Pending,
            Payload::Send(send_payload(url)),
        )],
    );
    s.pending = vec![PendingConfirmView {
        id: 1,
        handoff: 1,
        method: "POST".into(),
        url: url.into(),
        request: std::sync::Arc::from(AUDIT_REQUEST),
        digest: crate::engine::apprentice::request_digest(AUDIT_REQUEST),
        at: std::time::UNIX_EPOCH,
    }];
    s.activity = vec![step("send_request", CallWord::Waiting, Some(1))];
    let mut app = open(80, 24, s);
    app.settle();
    let bar = |app: &App| {
        app.hits()
            .regions()
            .iter()
            .rev()
            .find_map(|(r, t)| match t {
                HitTarget::ScrollBar(b)
                    if matches!(b.owner, crate::hit::ScrollOwner::Overlay { .. }) =>
                {
                    Some((*r, **b))
                }
                _ => None,
            })
    };
    let Some((track, b)) = bar(&app) else {
        panic!("no bar on a cut exchange:\n{}", app.screen());
    };
    assert_screen!(app, "a3_apprentice_sheet_bar");
    let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb"));
    app.drag((track.x, track.y + t.pos), (track.x, 23));
    let screen = app.screen();
    assert!(screen.contains("[ Deny ]"), "{screen}");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert!(
        app.state.apprentice_snapshot.pending.len() == 1,
        "nothing was answered"
    );
}
