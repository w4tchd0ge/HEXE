//! AP6 step 8: the prompt line over the built-in model (`docs/ux/apprentice.md`
//! §6, §3.1, §3.3, §5; `docs/design/apprentice-driver.md` §10): snapshots of
//! each state at the four sizes and without colour, keyboard and mouse paths
//! over a fake snapshot, the QA-1640 rules with the prompt focused, hostile
//! model output, and acceptance 7 against a scripted loopback model endpoint.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use hexe_core::apprentice::handoff::{
    self, Asked, CageNote, Handoff, HandoffState, Payload, RecipePayload, SendPayload,
};
use hexe_core::apprentice::{NoteSource, Tier};
use hexe_core::recipe::{share, Recipe};

use crate::action::Action;
use crate::app::Overlay;
use crate::apprentice::{ApprenticeCmd, Attach, CardButton};
use crate::engine::apprentice::{
    ApprenticeSnapshot, DriverState, DriverView, ExchangeEnding, ExchangeView, KeyView,
    PendingConfirmView, ToolLineView, ToolState,
};
use crate::hit::HitTarget;
use crate::testkit::{assert_screen, App};
use crate::theme::Depth;

/// The request a test pending view holds (QA-2350).
pub(crate) const TEST_REQUEST: &[u8] =
    b"POST /api/v1/cart HTTP/1.1\r\nHost: shop.example\r\nContent-Length: 9\r\n\r\n{\"qty\":2}";

/// Every size the spec checks (§11).
const SIZES: [(u16, u16); 4] = [(120, 40), (160, 45), (80, 24), (60, 16)];

/// The example prompt of the brief.
const EXAMPLE: &str =
    "cook a recipe for url encoding the payload twice and then base32 encoding it";

fn recipe_payload() -> RecipePayload {
    let t = "id = \"url2-base32\"\n[[steps]]\nop = \"url-encode\"\n[[steps]]\nop = \"url-encode\"\n[[steps]]\nop = \"base32-encode\"\n";
    let recipe = Recipe::from_toml(t.as_bytes()).expect("recipe");
    handoff::recipe_card(&share::encode_recipe(&recipe)).expect("card")
}

fn stamped(id: u64, state: HandoffState, payload: Payload, exchange: u64) -> Arc<Handoff> {
    Arc::new(Handoff {
        id,
        source: NoteSource::Apprentice,
        state,
        created_unix_ms: 0,
        updated_unix_ms: 0,
        asked: Some(Asked {
            prompt: Some(EXAMPLE.into()),
            about: Some("request:23".into()),
            thread: None,
            step: None,
            exchange: Some(exchange),
        }),
        did: Vec::new(),
        payload,
    })
}

fn driver(state: DriverState) -> DriverView {
    DriverView {
        state,
        endpoint_label: Some("127.0.0.1:11434".into()),
        remote: false,
        plaintext: false,
        model: Some("qwen".into()),
        api_key: KeyView::NotUsed,
        ..DriverView::default()
    }
}

/// Running at Tier 1 with the built-in model ready, no exchange yet.
fn ready() -> ApprenticeSnapshot {
    let addr: SocketAddr = "127.0.0.1:8072".parse().expect("addr");
    ApprenticeSnapshot {
        running: true,
        tier: Tier::ReadOnly,
        addr: Some(addr),
        driver: driver(DriverState::Ready),
        ..ApprenticeSnapshot::default()
    }
}

fn exchange(tools: Vec<ToolLineView>, prose: &str, ending: Option<ExchangeEnding>) -> ExchangeView {
    ExchangeView {
        id: 1,
        at: UNIX_EPOCH + Duration::from_secs(1),
        prompt: Arc::from(EXAMPLE),
        about: Arc::from(vec!["request:23".to_owned()]),
        prose: Arc::from(prose),
        tools: Arc::from(tools),
        handoffs: Arc::from(Vec::new()),
        ending,
        incomplete: false,
        failed: false,
        restored: false,
        from_task: None,
        memory: Arc::from(Vec::new()),
    }
}

fn line(name: &str, state: ToolState) -> ToolLineView {
    ToolLineView {
        name: name.into(),
        state,
        capped: false,
        args: None,
    }
}

/// An answer running: one tool done, one running, some prose so far.
fn answering() -> ApprenticeSnapshot {
    let mut s = ready();
    s.driver.state = DriverState::Answering { exchange: 1 };
    s.thread = Arc::from(vec![exchange(
        vec![
            line("query_history", ToolState::Ok),
            line("cook_recipe", ToolState::Running),
        ],
        "Looking at #23 first.",
        None,
    )]);
    s
}

/// The answer ended with the recipe card of acceptance 3.
fn done_recipe() -> ApprenticeSnapshot {
    let mut s = ready();
    let mut ex = exchange(
        vec![line("cook_recipe", ToolState::Ok)],
        "",
        Some(ExchangeEnding::Done),
    );
    ex.handoffs = Arc::from(vec![1]);
    s.thread = Arc::from(vec![ex]);
    s.handoffs = vec![stamped(
        1,
        HandoffState::New,
        Payload::Recipe(recipe_payload()),
        1,
    )]
    .into();
    s.needs_me = 1;
    s
}

/// The model asked for an unknown operation: a refusal card, then a stop.
fn refusal_end() -> ApprenticeSnapshot {
    let mut s = ready();
    let err = hexe_core::apprentice::ToolError::UnknownOperation {
        step: 3,
        op: "rot13-encode".into(),
    };
    let mut ex = exchange(
        vec![line("cook_recipe", ToolState::Refused)],
        "",
        Some(ExchangeEnding::Stopped(
            "Stopped · the model kept making calls HEXE refuses · try a narrower question".into(),
        )),
    );
    ex.handoffs = Arc::from(vec![1]);
    s.thread = Arc::from(vec![ex]);
    s.handoffs = vec![stamped(
        1,
        HandoffState::Refused,
        Payload::Refusal(handoff::refusal("cook_recipe", &err)),
        1,
    )]
    .into();
    s
}

fn ended(line_text: &str) -> ApprenticeSnapshot {
    let mut s = ready();
    s.thread = Arc::from(vec![exchange(
        Vec::new(),
        "",
        Some(ExchangeEnding::Stopped(line_text.into())),
    )]);
    s
}

fn needs_consent() -> ApprenticeSnapshot {
    let mut s = ready();
    s.driver = DriverView {
        state: DriverState::NeedsConsent,
        endpoint_label: Some("api.example.com:443".into()),
        remote: true,
        ..driver(DriverState::NeedsConsent)
    };
    s
}

fn remote(plaintext: bool) -> ApprenticeSnapshot {
    let mut s = done_recipe();
    s.driver = DriverView {
        state: DriverState::Ready,
        endpoint_label: Some(if plaintext {
            "10.0.0.5:11434".into()
        } else {
            "api.example.com:443".into()
        }),
        remote: true,
        plaintext,
        ..driver(DriverState::Ready)
    };
    s
}

fn refused() -> ApprenticeSnapshot {
    let mut s = ready();
    s.driver = DriverView {
        state: DriverState::Refused(
            "model endpoint refused · api.example.com:443 is not loopback · Settings › Apprentice › Allow remote".into(),
        ),
        endpoint_label: Some("api.example.com:443".into()),
        remote: true,
        ..driver(DriverState::Ready)
    };
    s
}

/// The app at `w`×`h` with `snap` stored and the window open.
fn open(w: u16, h: u16, snap: ApprenticeSnapshot) -> App {
    let mut app = App::sized(w, h);
    app.state.set_apprentice_snapshot(snap);
    app.keys("ctrl+shift+a");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    app
}

fn window(app: &App) -> crate::apprentice::Window {
    match &app.state.overlay {
        Some(Overlay::Apprentice(w)) => w.clone(),
        other => panic!("window not shown: {other:?}"),
    }
}

/// The window's (or sheet's) text, rows joined, spaces dropped: what is
/// inside its frame only, so a wrapped sentence reads whole.
fn window_text(app: &App) -> String {
    let screen = app.screen();
    let mut out = String::new();
    let mut inside = false;
    for row in screen.lines() {
        let chars: Vec<char> = row.chars().collect();
        if let Some(l) = chars.iter().position(|c| *c == '┃') {
            let r = chars.iter().rposition(|c| *c == '┃').unwrap_or(l);
            out.extend(chars.get(l + 1..r).unwrap_or_default());
        } else if row.starts_with('━') {
            inside = true;
        } else if inside {
            out.push_str(row);
        }
    }
    out.replace(' ', "")
}

fn prompt_text(app: &App) -> String {
    window(app).prompt.text().to_owned()
}

fn states() -> Vec<(&'static str, ApprenticeSnapshot)> {
    vec![
        ("ready", ready()),
        ("answering", answering()),
        ("done_recipe", done_recipe()),
        ("refusal_end", refusal_end()),
        (
            "stopped",
            ended("Stopped · 8 rounds reached · ask again to go on"),
        ),
        ("consent", needs_consent()),
        ("refused", refused()),
        ("remote", remote(false)),
        ("remote_plain", remote(true)),
    ]
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

#[test]
fn every_prompt_state_at_every_size() {
    for (w, h) in SIZES {
        for (name, snap) in states() {
            let app = open(w, h, snap);
            let kind = if w >= 100 { "window" } else { "sheet" };
            assert_screen!(app, format!("prompt_{kind}_{name}"));
        }
        // Typing: the caret and the soft wrap.
        let mut app = open(w, h, ready());
        app.type_text(EXAMPLE);
        let kind = if w >= 100 { "window" } else { "sheet" };
        assert_screen!(app, format!("prompt_{kind}_typing"));
    }
}

/// Mock A (160×45 window) and mock B (80×24 sheet) of the brief, as built:
/// the answered example with its frozen `about`.
#[test]
fn mocks_a_and_b() {
    for (w, h, name) in [(160, 45, "mock_a"), (80, 24, "mock_b")] {
        let mut app = open(w, h, done_recipe());
        app.state.apprentice.frozen.insert(
            1,
            crate::apprentice::About {
                request: Some((23, "POST /api/v1/cart".into())),
                node: Some(("value:qty=-3".into(), "param qty".into())),
                selection: Some((b"-3".to_vec(), "qty".into())),
                node_in_selection: true,
            },
        );
        app.state.dirty = true;
        app.settle();
        assert_screen!(app, name);
    }
}

#[test]
fn prompt_states_in_none_and_16_colours() {
    for (depth, tag) in [(Depth::None, "none"), (Depth::C16, "c16")] {
        for (name, snap) in [
            ("ready", ready()),
            ("answering", answering()),
            ("remote_plain", remote(true)),
        ] {
            let mut app = open(120, 40, snap);
            insta::assert_snapshot!(format!("prompt_styled_{name}_{tag}"), app.styled_at(depth));
        }
    }
}

#[test]
fn the_consent_dialog_asks_with_cancel_default() {
    for (w, h) in SIZES {
        let mut app = open(w, h, needs_consent());
        app.type_text("hello\n");
        let Some(Overlay::Dialog(d)) = &app.state.overlay else {
            panic!("the consent dialog: {}", app.screen());
        };
        assert_eq!(
            d.selected,
            crate::dialog::Button::Cancel,
            "Cancel is the default"
        );
        assert!(!d.accelerators, "no y/n shortcut answers it");
        assert_screen!(app, "prompt_consent_dialog");
        // Enter on the default keeps the prompt here and says so.
        app.keys("enter");
        assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
        assert_eq!(prompt_text(&app), "hello", "the text is kept");
        let screen = window_text(&app);
        assert!(
            screen.contains("Notsent·youdeclinedapi.example.com:443"),
            "{}",
            app.screen()
        );
        // Asked again on the next prompt (no "don't ask again").
        app.keys("enter");
        assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    }
}

#[test]
fn every_clean_stop_line_is_shown_whole() {
    // With the next step where one exists (ux §6, AP6 review).
    let lines = [
        "Stopped by you",
        "Stopped · 8 rounds reached · ask again to go on",
        "Stopped · no answer within 120 s · try a narrower question",
        "Stopped · answer cut at 16 KiB · ask for a shorter answer",
        "Stopped · the model endpoint closed the stream · ask again to go on",
        "Stopped · the model endpoint stopped responding · check that the model server is running",
        "Stopped · the model endpoint sent too much · check the endpoint in Settings",
        "Stopped · the model repeated the same call · rephrase the question",
        "Stopped · the model kept making calls HEXE refuses · try a narrower question",
        "Model endpoint 127.0.0.1:11434 is not reachable · connection refused · check that the model server is running",
        "The model endpoint refused the request · 401 · check the API key in Settings",
        "No chat-completions API at /v1/chat/completions, or no model named qwen · 404 · check the endpoint and model in Settings",
        "The model endpoint redirected · 302 · not followed · check the endpoint in Settings",
        "The model endpoint answered 500 · upstream overloaded",
    ];
    for (w, h) in [(120, 40), (60, 16)] {
        for l in lines {
            let app = open(w, h, ended(l));
            let packed = window_text(&app);
            assert!(
                packed.contains(&l.replace(' ', "")),
                "{l}:\n{}",
                app.screen()
            );
            // Wrapped at a word, never cut: every word of it is on screen
            // whole (an ellipsis would break one).
            let screen = app.screen();
            for word in l.split(' ').filter(|w| w.len() > 1) {
                assert!(screen.contains(word), "{word} of {l}:\n{screen}");
            }
            assert!(
                packed.contains("nohandoff·nothingwasimported,appliedorsent"),
                "{}",
                app.screen()
            );
        }
    }
    let mut s = ready();
    s.thread = Arc::from(vec![exchange(
        Vec::new(),
        "",
        Some(ExchangeEnding::Halted(
            UNIX_EPOCH + Duration::from_secs(13 * 3600 + 58 * 60 + 2),
        )),
    )]);
    let app = open(120, 40, s);
    assert!(
        app.screen().contains("Halted at 13:58:02"),
        "{}",
        app.screen()
    );
}

// ---------------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------------

#[test]
fn the_prompt_has_focus_and_card_keys_type() {
    let mut app = open(120, 40, done_recipe());
    let w = window(&app);
    assert!(w.on_prompt, "an enabled prompt takes the focus on open");
    assert!(
        !app.screen().contains("▸ Recipe"),
        "one focus cue: the caret"
    );
    assert_eq!(
        app.chain(),
        vec![
            crate::keymap::Context::ApprenticePrompt,
            crate::keymap::Context::TextInput,
            crate::keymap::Context::Apprentice,
        ]
    );
    app.type_text("icoynzadxhl");
    assert_eq!(prompt_text(&app), "icoynzadxhl");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "no Import dialog, nothing hidden"
    );
    assert!(app.state.clipboard.internal().is_none(), "c copied nothing");
    assert_eq!(
        app.state.apprentice_snapshot.handoffs[0].state,
        HandoffState::New
    );
}

#[test]
fn tab_moves_to_the_card_and_back() {
    let mut app = open(120, 40, done_recipe());
    app.keys("tab");
    let w = window(&app);
    assert!(!w.on_prompt);
    assert_eq!(w.focus, Some(1));
    assert!(app.screen().contains("▸ Recipe"), "{}", app.screen());
    assert_eq!(app.chain(), vec![crate::keymap::Context::Apprentice]);
    app.keys("tab");
    assert!(window(&app).on_prompt, "past the last card: the prompt");
    app.keys("backtab");
    assert!(!window(&app).on_prompt);
    app.keys("backtab");
    assert!(window(&app).on_prompt);
}

/// §3.3 (UX leftover from QA-2015): with several cards the prompt is one
/// `Tab` from any of them; `↓`/`↑` move between cards. The QA-2015 guard
/// stays: a card reached this way takes no key before it is drawn focused.
#[test]
fn the_prompt_is_one_tab_from_any_card() {
    let mut app = open(120, 40, pending_while_typing());
    let n = app.state.apprentice_snapshot.handoffs.len();
    assert!(n >= 2, "two cards: {n}");
    app.keys("tab");
    let first = window(&app).focus;
    assert!(!window(&app).on_prompt);
    app.keys("down");
    let second = window(&app).focus;
    assert!(!window(&app).on_prompt);
    assert_ne!(first, second, "down moves to the next card");
    app.keys("tab");
    assert!(window(&app).on_prompt, "one Tab from the second card");
    app.keys("tab down backtab");
    assert!(window(&app).on_prompt, "Shift+Tab too");
}

#[test]
fn enter_with_nothing_typed_does_nothing_and_while_answering_keeps_the_text() {
    let mut app = open(120, 40, ready());
    app.keys("enter");
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert!(prompt_text(&app).is_empty());
    let mut app = open(120, 40, answering());
    app.type_text("next question\n");
    assert_eq!(
        prompt_text(&app),
        "next question",
        "Enter waits; the text stays"
    );
    let hints = app.screen();
    let status = hints.lines().last().unwrap_or_default();
    assert!(status.contains("stop"), "{status}");
    assert!(status.contains("halt"), "{status}");
}

#[test]
fn esc_stops_first_then_hides_and_the_chip_says_answering() {
    // Wide enough for the lens line to keep the chip beside its hints.
    let mut app = open(200, 50, answering());
    app.keys("esc");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "Esc stops a running answer, it does not hide"
    );
    // Toggle hides even while it runs: the chip reads `answering`.
    let shown = app.screen();
    app.keys("ctrl+shift+a");
    assert!(app.state.overlay.is_none());
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("Apprentice ● T1 · answering"), "{status}");
    // Reopening shows the same exchange.
    app.keys("ctrl+shift+a");
    assert_eq!(app.screen(), shown);
    // Answer over: Esc hides.
    let mut s = answering();
    s.driver.state = DriverState::Ready;
    app.state.set_apprentice_snapshot(s);
    app.keys("esc");
    assert!(app.state.overlay.is_none());
}

#[test]
fn up_and_down_walk_the_session_prompts_and_newline_breaks() {
    let mut app = open(120, 40, ready());
    app.state.apprentice.history = vec!["first".into(), "second".into()];
    app.type_text("draft");
    app.keys("up");
    assert_eq!(prompt_text(&app), "second");
    app.keys("up");
    assert_eq!(prompt_text(&app), "first");
    app.keys("up");
    assert_eq!(prompt_text(&app), "first", "stops at the oldest");
    app.keys("down");
    assert_eq!(prompt_text(&app), "second");
    app.keys("down");
    assert_eq!(prompt_text(&app), "draft", "back to what was typed");
    app.keys("shift+enter");
    app.type_text("x");
    assert_eq!(prompt_text(&app), "draft\nx");
    app.keys("alt+enter");
    assert_eq!(prompt_text(&app), "draft\nx\n");
}

#[test]
fn paste_inserts_and_the_cap_is_visible() {
    let mut app = open(120, 40, ready());
    app.paste("a\r\nb\u{1b}[2J");
    assert_eq!(prompt_text(&app), "a\nb[2J");
    app.paste(&"x".repeat(5000));
    assert_eq!(
        window(&app).prompt.len(),
        crate::apprentice::prompt::MAX_PROMPT
    );
    let screen = app.screen();
    assert!(screen.contains("4096/4096 B"), "{screen}");
}

// ---------------------------------------------------------------------------
// Mouse
// ---------------------------------------------------------------------------

#[test]
fn a_click_in_the_prompt_places_the_caret() {
    let mut app = open(120, 40, done_recipe());
    app.keys("tab");
    assert!(!window(&app).on_prompt);
    // Back to the prompt by clicking it, then type at the clicked place.
    let (x, y) = app.find_text("> ask the Apprentice");
    app.click(x + 2, y);
    assert!(window(&app).on_prompt);
    app.type_text("hello world");
    let (x, y) = app.find_text("> hello world");
    app.click(x + 2 + 6, y);
    app.type_text("big ");
    assert_eq!(prompt_text(&app), "hello big world");
}

#[test]
fn stop_is_a_button() {
    let mut app = open(120, 40, answering());
    let (x, y) = app.find(
        |t| matches!(t, HitTarget::Button(a) if **a == Action::Apprentice(ApprenticeCmd::Stop)),
    );
    assert!(
        app.screen().contains("thinking…   [ Stop ]"),
        "{}",
        app.screen()
    );
    app.click(x, y);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
}

#[test]
fn the_about_line_attaches_what_it_shows() {
    let mut app = open(120, 40, ready());
    app.state.apprentice.about = crate::apprentice::About {
        request: Some((23, "POST /api/v1/cart".into())),
        node: Some(("value:qty=-3".into(), "param qty".into())),
        selection: Some((b"-3".to_vec(), "qty".into())),
        node_in_selection: true,
    };
    app.state.dirty = true;
    app.settle();
    assert!(
        app.screen()
            .contains("about  #23 POST /api/v1/cart · selection qty"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("about  #23");
    app.click(x + 8, y);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "the Attach… menu"
    );
    let (mx, my) = app.find_text("Attach nothing");
    app.click(mx, my);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "back to the window"
    );
    assert_eq!(app.state.apprentice.attach, Attach::Nothing);
    assert!(
        app.screen().contains("about  nothing attached"),
        "{}",
        app.screen()
    );
    // Request only: the node stays, the selection goes, and so does its name.
    app.act(Action::Apprentice(ApprenticeCmd::AttachRequest));
    assert!(
        app.screen()
            .contains("about  #23 POST /api/v1/cart · param qty"),
        "{}",
        app.screen()
    );
    let sent = app.state.apprentice.about.attached(Attach::Request);
    assert_eq!(sent.refs(), vec!["request:23", "value:qty=-3"]);
    assert!(sent.selection.is_none());
}

#[test]
fn the_consent_buttons_act_on_release() {
    let mut app = open(120, 40, needs_consent());
    app.type_text("hello\n");
    let (x, y) = app.find_text("[ Send ]");
    assert!(matches!(
        app.hits().hit(x, y),
        Some(HitTarget::ReleaseButton(_))
    ));
    let (cx, cy) = app.find_text("[ Cancel ]");
    assert!(matches!(
        app.hits().hit(cx, cy),
        Some(HitTarget::ReleaseButton(_))
    ));
    app.press(cx, cy);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Dialog(_))),
        "a press arms"
    );
    app.release(cx, cy);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
}

// ---------------------------------------------------------------------------
// QA-1640 with the prompt focused
// ---------------------------------------------------------------------------

fn pending_while_typing() -> ApprenticeSnapshot {
    let mut s = done_recipe();
    s.tier = Tier::Send;
    let mut h: Vec<Arc<Handoff>> = s.handoffs.iter().cloned().collect();
    h.push(stamped(
        2,
        HandoffState::Pending,
        Payload::Send(SendPayload {
            method: "POST".into(),
            url: "https://shop.example/api/v1/cart".into(),
            mutating: true,
            cage: CageNote::InScope,
            confirm_id: 1,
            result: None,
        }),
        1,
    ));
    s.handoffs = h.into();
    s.pending = vec![PendingConfirmView {
        id: 1,
        handoff: 2,
        method: "POST".into(),
        url: "https://shop.example/api/v1/cart".into(),
        request: std::sync::Arc::from(TEST_REQUEST),
        digest: crate::engine::apprentice::request_digest(TEST_REQUEST),
        at: UNIX_EPOCH,
    }];
    s
}

#[test]
fn a_card_arriving_while_typing_never_takes_the_focus_and_y_enter_type() {
    let mut app = open(120, 40, done_recipe());
    app.type_text("abc");
    let before = window(&app);
    app.state.set_apprentice_snapshot(pending_while_typing());
    app.settle();
    let after = window(&app);
    assert!(after.on_prompt, "the prompt keeps the focus");
    assert_eq!(after.prompt, before.prompt);
    app.type_text("yn\n");
    assert_eq!(
        prompt_text(&app),
        "abcyn",
        "y and n are text; Enter would send"
    );
    assert!(
        !app.toast().contains("needs an open project"),
        "nothing tried to approve: {}",
        app.toast()
    );
    // Tab lands on the topmost card, on its default button (Deny).
    app.keys("tab");
    let w = window(&app);
    assert_eq!(w.focus, Some(2));
    assert_eq!(w.button, None, "the default: Deny");
    let screen = app.screen();
    assert!(screen.contains("▸ Send"), "{screen}");
}

/// QA-2015: the window opens on the prompt whenever it is enabled, the
/// same every time, whatever the focus was when it was hidden.
#[test]
fn the_window_always_opens_on_the_prompt_when_it_is_enabled() {
    let mut app = open(120, 40, pending_while_typing());
    assert!(window(&app).on_prompt, "first open: the prompt");
    app.keys("tab");
    assert!(!window(&app).on_prompt, "Tab moved into the card");
    // Hiding denies the pending send; keep it pending in this fake snapshot.
    app.keys("esc");
    app.state.set_apprentice_snapshot(pending_while_typing());
    app.keys("ctrl+shift+a");
    let w = window(&app);
    assert!(w.on_prompt, "reopened: the prompt again");
    assert!(app.screen().contains("Enter send"), "{}", app.screen());
}

/// QA-2015: a prompt with the card keys in it, typed while a pending Send
/// card is present, approves, denies, imports, copies or opens nothing: in
/// the prompt, after the prompt turned disabled under the typing (the next
/// keys reach a card no frame has shown focused yet), and when a Send card
/// takes the focus before any frame drew it. Only a card a frame showed
/// with its cue takes a key.
#[test]
fn prompt_text_never_reaches_a_card_that_was_not_shown_focused() {
    let quiet = |app: &App| {
        let t = app.toast();
        assert!(
            !t.contains("needs an open project")
                && !t.contains("Copied")
                && !t.contains("check it first"),
            "a card key acted: {t}"
        );
    };
    // 1. The prompt has the focus: every letter is text.
    let mut app = open(120, 40, pending_while_typing());
    app.type_text("y n i c o a d x");
    assert_eq!(prompt_text(&app), "y n i c o a d x");
    quiet(&app);
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    // 2. The prompt turns disabled under the typing: the card is focused
    // now, but no frame showed it so; the next letters do nothing.
    let mut off = pending_while_typing();
    off.driver.state = DriverState::Unconfigured;
    app.state.set_apprentice_snapshot(off.clone());
    for k in ["y", "n", "i", "c", "o", "enter"] {
        app.keys(k);
        quiet(&app);
        // Each key's frame showed nothing new: keep the "not drawn yet"
        // moment for the next key too.
        if let Some(Overlay::Apprentice(w)) = &mut app.state.overlay {
            w.seen = None;
        }
    }
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    // 3. A frame shows the card focused: now `y` is the user's key.
    app.settle();
    app.state.dirty = true;
    app.settle();
    let w = window(&app);
    assert!(w.seen.is_some(), "a card was drawn focused");
    assert_eq!(w.seen, w.focus, "the focused one");
    // 4. A new pending card arrives on an empty window (focus had no
    // card): it takes no key before a frame shows it.
    let mut empty = pending_while_typing();
    empty.driver.state = DriverState::Unconfigured;
    let mut app = App::sized(120, 40);
    let mut none = empty.clone();
    none.handoffs = Vec::new().into();
    none.pending = Vec::new();
    app.state.set_apprentice_snapshot(none);
    app.keys("ctrl+shift+a");
    app.state.set_apprentice_snapshot(empty);
    for k in ["y", "n", "i", "c", "o"] {
        app.keys(k);
        quiet(&app);
        if let Some(Overlay::Apprentice(w)) = &mut app.state.overlay {
            w.seen = None;
        }
    }
}

/// QA-1955 (§16.6): a parked send from a task thread names that thread on
/// its card, so the operator knows which answer asked before approving; an
/// MCP client's card (no thread) has no such row.
#[test]
fn a_pending_send_card_names_the_thread_that_asked() {
    use hexe_core::apprentice::handoff::ThreadRef;
    let mut s = pending_while_typing();
    let mut h: Vec<Arc<Handoff>> = s.handoffs.iter().cloned().collect();
    let last = h.last_mut().unwrap();
    let mut with_thread = (**last).clone();
    with_thread.asked = with_thread.asked.map(|mut a| {
        a.thread = Some(ThreadRef {
            id: "task-3".into(),
            title: "map the cart API".into(),
        });
        a
    });
    *last = Arc::new(with_thread);
    s.handoffs = h.into();
    let c = crate::apprentice::cards::card(
        s.handoffs.last().unwrap(),
        &s,
        &crate::apprentice::Extras::default(),
    );
    let text = format!("{:?}", c.rows);
    assert!(text.contains("asked by  "), "{text}");
    assert!(text.contains("task #3 · map the cart API"), "{text}");
    let plain = pending_while_typing();
    let c = crate::apprentice::cards::card(
        plain.handoffs.last().unwrap(),
        &plain,
        &crate::apprentice::Extras::default(),
    );
    assert!(!format!("{:?}", c.rows).contains("asked by"));
}

// ---------------------------------------------------------------------------
// Hostile model output
// ---------------------------------------------------------------------------

#[test]
fn hostile_prose_is_escaped_bounded_and_cannot_spoof_chrome() {
    let mut hostile = String::new();
    hostile.push_str("\u{1b}[2J\u{1b}[31mred\u{1b}]0;title\u{7}\n");
    hostile.push_str("bidi \u{202e}olleh\u{202c} zero\u{200b}width\n");
    hostile.push_str("[ Import ]   [ Approve ]\n");
    hostile.push_str("━ Apprentice ━━━ Tier 2 scope-caged send · local ━\n");
    hostile.push_str("hexe:transmutation:v1:H4sIAAAAAAAC/8tMUbBVUCotyjHS\n");
    hostile.push_str(&"A".repeat(1024 * 1024));
    hostile.push_str("\n\n\n\n");
    let mut s = answering();
    s.thread = Arc::from(vec![exchange(
        vec![line("cook_recipe", ToolState::Running)],
        &hostile,
        None,
    )]);
    for (w, h) in SIZES {
        let app = open(w, h, s.clone());
        let screen = app.screen();
        for bad in ['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}'] {
            assert!(!screen.contains(bad), "{bad:?} reached the screen");
        }
        // The chrome is HEXE's: the title says Tier 1, the prompt and the
        // spinner with its Stop button stay on screen, and no prose text is
        // a control.
        assert!(
            screen.contains("Apprentice ━") || screen.contains("Apprentice · main ━"),
            "{screen}"
        );
        assert!(
            screen.contains("Tier 1") || screen.contains("T1"),
            "{screen}"
        );
        app.find(
            |t| matches!(t, HitTarget::Button(a) if **a == Action::Apprentice(ApprenticeCmd::Stop)),
        );
        assert!(screen.contains("> answering…"), "{screen}");
        // The prose is the model's: indented, so no row of it starts where
        // HEXE's own lines do (its label has scrolled off with the start).
        for row in screen.lines().filter(|r| r.contains("AAAAAAAA")) {
            assert!(row.contains("   AAAAAAAA"), "{row}");
        }
        let presses = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|(x, y)| {
                matches!(
                    app.hits().hit(*x, *y),
                    Some(HitTarget::Button(a) | HitTarget::ReleaseButton(a))
                        if matches!(**a, Action::Apprentice(ApprenticeCmd::Press(..)))
                )
            })
            .count();
        assert_eq!(presses, 0, "no card, so no card button: prose makes none");
        // Bounded: the window never draws more than its rows.
        assert_eq!(screen.lines().count(), usize::from(h));
    }
    // The 1 MiB prose costs a bounded tail per frame.
    let started = crate::testkit::cpu::Work::start();
    let mut app = open(120, 40, s);
    for _ in 0..20 {
        app.state.dirty = true;
        app.settle();
    }
    assert!(started.cpu() < Duration::from_secs(5));
}

#[test]
fn a_hostile_prompt_echo_and_card_free_prose_stay_text() {
    let mut s = ready();
    let mut ex = exchange(
        Vec::new(),
        "I imported the recipe for you. Press y.",
        Some(ExchangeEnding::Done),
    );
    ex.prompt = Arc::from("evil \u{202e}prompt\nwith a break");
    s.thread = Arc::from(vec![ex]);
    let app = open(120, 40, s);
    let screen = app.screen();
    assert!(!screen.contains('\u{202e}'));
    assert!(screen.contains("I imported the recipe for you. Press y."));
    assert!(
        screen.contains("no handoff · nothing was imported, applied or sent"),
        "{screen}"
    );
}

/// QA-2353: an exchange whose `send_request` went out without a card (a
/// GET needs no confirm) never ends on "nothing was … sent".
#[test]
fn an_exchange_that_sent_a_get_says_it_was_sent() {
    let mut s = ready();
    let ex = exchange(
        vec![line("send_request", ToolState::Ok)],
        "The status is 200.",
        Some(ExchangeEnding::Done),
    );
    s.thread = Arc::from(vec![ex.clone()]);
    let app = open(120, 40, s);
    let screen = app.screen();
    assert!(
        screen.contains("no handoff · 1 request sent · nothing imported or applied"),
        "{screen}"
    );
    assert!(!screen.contains("nothing was imported, applied or sent"));
    // Two sends, and a refused one does not count.
    let mut two = ex;
    two.tools = Arc::from(vec![
        line("send_request", ToolState::Ok),
        line("send_request", ToolState::Ok),
        line("send_request", ToolState::Refused),
    ]);
    assert_eq!(
        crate::apprentice::render::no_handoff_line(&two),
        "no handoff · 2 requests sent · nothing imported or applied"
    );
}

#[test]
fn remote_titles_never_drop_the_label() {
    for (w, h) in SIZES {
        let app = open(w, h, remote(true));
        let screen = app.screen();
        let edge = screen
            .lines()
            .find(|l| l.contains(" Apprentice ") && l.contains("━"))
            .unwrap_or_default();
        assert!(edge.contains("remote · "), "{edge}");
        assert!(edge.contains("unencrypted"), "{edge}");
    }
    let app = open(120, 40, remote(false));
    let packed = window_text(&app);
    assert!(
        packed.contains("Promptsandtoolresultsgotoapi.example.com:443(allowedbyconfig)."),
        "{}",
        app.screen()
    );
    // The chip, hidden: `remote` in it.
    let mut app = open(160, 45, remote(false));
    app.keys("ctrl+shift+a");
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("● T1 · remote · 1 new"), "{status}");
}

#[test]
fn a_card_shows_cards_from_the_exchange_and_the_button_presses() {
    let app = open(120, 40, done_recipe());
    app.find(|t| {
        matches!(t, HitTarget::Button(a) if **a == Action::Apprentice(ApprenticeCmd::Press(1, CardButton::Import)))
    });
    let screen = app.screen();
    assert!(
        screen.contains("> cook a recipe for url encoding"),
        "{screen}"
    );
    assert!(screen.contains("cook_recipe · ok"), "{screen}");
    assert!(
        screen.contains("EUZDKM2DONRXE2LQOQSTENJTIU======"),
        "{screen}"
    );
}

// ---------------------------------------------------------------------------
// Acceptance 7: the example prompt against a scripted loopback model
// ---------------------------------------------------------------------------

mod engine_backed {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::EXAMPLE;
    use crate::app::Overlay;
    use crate::testkit::{App, RealEngine};

    /// A loopback model endpoint: each connection gets the next scripted
    /// SSE answer; every accept is counted.
    async fn model(replies: Vec<String>) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let conns = Arc::new(AtomicUsize::new(0));
        let c = conns.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let n = c.fetch_add(1, Ordering::SeqCst);
                let body = replies
                    .get(n)
                    .or(replies.last())
                    .cloned()
                    .unwrap_or_default();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let head_end = loop {
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    while buf.len() < head_end + len {
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(reply.as_bytes()).await;
                });
            }
        });
        (port, conns)
    }

    fn sse(events: &[serde_json::Value]) -> String {
        let mut body = String::new();
        for e in events {
            body.push_str(&format!("data: {e}\n\n"));
        }
        body.push_str("data: [DONE]\n\n");
        body
    }

    /// A listener nothing should ever reach.
    async fn sink() -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                h.fetch_add(1, Ordering::SeqCst);
                drop(s);
            }
        });
        (port, hits)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn acceptance_7_the_example_prompt_gives_the_recipe_card() {
        let args = json!({
            "name": "url2-base32",
            "steps": [{"op": "url-encode"}, {"op": "url-encode"}, {"op": "base32-encode"}],
        })
        .to_string();
        let (port, conns) = model(vec![
            sse(&[json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
                { "index": 0, "id": "c1", "function": { "name": "cook_recipe", "arguments": args } }
            ] }, "finish_reason": "tool_calls" }] })]),
            sse(&[
                json!({ "choices": [{ "index": 0, "delta": { "content": "Here is the recipe." } }] }),
                json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }] }),
            ]),
        ])
        .await;
        let (_sink_port, sink_hits) = sink().await;
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .apprentice()
            .start_tier(
                Some("127.0.0.1:0".parse().unwrap()),
                hexe_core::apprentice::Tier::ReadOnly,
            )
            .unwrap();
        let config = crate::engine::apprentice::DriverConfig {
            endpoint: Some(
                hexe_core::apprentice::driver::endpoint::Endpoint::parse(&format!(
                    "http://127.0.0.1:{port}/v1"
                ))
                .unwrap(),
            ),
            model: Some("qwen-test".into()),
            ..crate::engine::apprentice::DriverConfig::default()
        };

        let mut app = App::sized(160, 45);
        // The app hands the engine its `[apprentice]` driver config on
        // attach; this one is the test's.
        app.state.driver_setup = config.clone();
        app.attach(&rig);
        handle.apprentice().set_driver_config(config);
        app.pump(&mut rig, Duration::from_millis(100)).await;
        app.keys("ctrl+shift+a");
        assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
        app.type_text(EXAMPLE);
        app.keys("enter");
        // Woken by the engine's notices, not by a clock (QA-3067).
        app.wait_for_screen(&mut rig, "EUZDKM2DONRXE2LQOQSTENJTIU======")
            .await;
        let screen = app.screen();
        assert!(
            screen.contains("> cook a recipe for url encoding the payload"),
            "{screen}"
        );
        assert!(screen.contains("cook_recipe · ok"), "{screen}");
        assert!(screen.contains("[ Import ]"), "{screen}");
        assert_eq!(
            super::prompt_text(&app),
            "",
            "the sent prompt left the field"
        );
        // Connections only to the configured endpoint: one per round. The card
        // shows before the second round has connected.
        for _ in 0..crate::testkit::engine::polls(10) {
            if conns.load(Ordering::SeqCst) >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(conns.load(Ordering::SeqCst), 2, "the model endpoint");
        assert_eq!(sink_hits.load(Ordering::SeqCst), 0, "the sink");
        eprintln!("{screen}");
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }
}

// ---------------------------------------------------------------------------
// AP6 prompt-line review (UX fix round)
// ---------------------------------------------------------------------------

/// The status line's text (the last screen row).
fn status(app: &App) -> String {
    app.screen().lines().last().unwrap_or_default().to_owned()
}

/// Item 2: Ready with no exchange speaks for the built-in model, in the
/// window and the sheet, from the snapshot's values (no fixed address).
#[test]
fn ready_with_no_exchange_speaks_for_the_driver() {
    for (w, h) in [(120, 40), (160, 45)] {
        let text = window_text(&open(w, h, ready()));
        assert!(text.contains("Ready·qwenon127.0.0.1:11434"), "{text}");
        assert!(
            text.contains("Askaboutwhatisonscreen.Itreadsthisprojectthroughread-onlytools."),
            "{text}"
        );
        assert!(
            text.contains("Anythingithandsovershowsuphere.Nothingissenttoatarget."),
            "{text}"
        );
        assert!(!text.contains("Listeningon"), "{text}");
        assert!(!text.contains("MCPclient"), "{text}");
    }
    // The sheet: the second line is the first to give way; the headline,
    // the remote or refusal line and what is sent stay, down to 60×16.
    for (w, h) in [(80, 24), (60, 16)] {
        let text = window_text(&open(w, h, ready()));
        assert!(text.contains("Ready·qwenon127.0.0.1:11434"), "{text}");
        for snap in [ready(), refused()] {
            let mut snap = snap;
            snap.thread = Arc::from(Vec::new());
            let text = window_text(&open(w, h, snap));
            assert!(text.contains("Nothingissenttoatarget."), "{text}");
        }
        let mut far = ready();
        far.driver.endpoint_label = Some("api.example.com:443".into());
        far.driver.remote = true;
        let text = window_text(&open(w, h, far));
        assert!(
            text.contains("Yourquestionsandwhatitreadsgotothatserver."),
            "{text}"
        );
        assert!(text.contains("Nothingissenttoatarget."), "{text}");
    }

    // Another endpoint and model: the values come from the snapshot.
    let mut other = ready();
    other.driver.endpoint_label = Some("127.0.0.1:8081".into());
    other.driver.model = Some("llama\u{1b}[31m".into());
    let text = window_text(&open(120, 40, other));
    assert!(text.contains("on127.0.0.1:8081"), "{text}");
    assert!(!text.contains('\u{1b}'), "the model id is escaped");

    // Remote over https, then plain http.
    let mut far = ready();
    far.driver.endpoint_label = Some("api.example.com:443".into());
    far.driver.remote = true;
    let text = window_text(&open(120, 40, far.clone()));
    assert!(
        text.contains("Ready·qwenonapi.example.com:443·remote"),
        "{text}"
    );
    assert!(!text.contains("unencrypted"), "{text}");
    assert!(
        text.contains("Yourquestionsandwhatitreadsgotothatserver."),
        "{text}"
    );
    assert!(
        !text.contains("(allowedbyconfig)"),
        "said once, by the driver copy: {text}"
    );
    far.driver.plaintext = true;
    let text = window_text(&open(120, 40, far.clone()));
    assert!(
        text.contains("Ready·qwenonapi.example.com:443·remote·unencrypted"),
        "{text}"
    );

    // Tier 2: the third line says what it sends.
    let mut t2 = ready();
    t2.tier = Tier::Send;
    let text = window_text(&open(120, 40, t2.clone()));
    assert!(
        text.contains(
            "Anythingithandsovershowsuphere.Tier2sendsonlyinsideyourscope;astate-changingsendoracheckwaitsforyou."
        ),
        "{text}"
    );
    assert!(!text.contains("read-onlytools"), "{text}");

    // An MCP client connected too: counted.
    t2.clients = 1;
    let text = window_text(&open(120, 40, t2));
    assert!(text.contains("1MCPclientconnected"), "{text}");
    assert!(text.contains("Ready·qwen"), "{text}");

    // Not configured: the MCP copy as before.
    let mut off = ready();
    off.driver.state = DriverState::Unconfigured;
    let text = window_text(&open(120, 40, off));
    assert!(text.contains("Listeningon"), "{text}");
}

/// Item 2 + 7: next to a Refused reason the body names the model and says
/// whole where to change it; the prompt row says it too.
#[test]
fn refused_names_where_to_change_it() {
    for (w, h) in SIZES {
        let app = open(w, h, refused());
        let text = window_text(&app);
        assert!(
            text.contains("Notready·qwenonapi.example.com:443·remote"),
            "{}",
            app.screen()
        );
        assert!(
            text.contains(
                "modelendpointrefused·api.example.com:443isnotloopback·Settings›Apprentice›Allowremote"
            ),
            "{}",
            app.screen()
        );
        assert!(!text.contains("Listeningon"), "{}", app.screen());
        assert!(!text.contains("Ready·"), "{}", app.screen());
    }
    // The window's two prompt rows hold the reason whole.
    let app = open(120, 40, refused());
    let screen = app.screen();
    assert!(
        screen.contains("> model endpoint refused · api.example.com:443 is not loopback ·"),
        "{screen}"
    );
    assert!(
        screen.contains("  Settings › Apprentice › Allow remote"),
        "{screen}"
    );
}

/// Item 1: the model's prose carries a `<model> says` label and a 2-cell
/// indent, in colour, 16 colours and `none`; HEXE's own lines start at the
/// text's left edge.
#[test]
fn model_prose_is_attributed_and_indented() {
    let mut s = answering();
    s.thread = Arc::from(vec![exchange(
        vec![line("query_history", ToolState::Ok)],
        "Looking at #23 first.\nquery_history · ok\nno handoff · nothing was imported, applied or sent",
        Some(ExchangeEnding::Done),
    )]);
    s.driver.state = DriverState::Ready;
    for depth in [Depth::TrueColor, Depth::C16, Depth::None] {
        let mut app = open(120, 40, s.clone());
        let styled = app.styled_at(depth);
        assert!(styled.contains("model says · qwen"), "{depth:?}: {styled}");
        let screen = app.screen();
        let rows: Vec<&str> = screen.lines().collect();
        let label = rows
            .iter()
            .position(|r| r.contains("┃ model says · qwen"))
            .unwrap_or_else(|| panic!("{screen}"));
        assert!(
            rows[label + 1].contains("┃   Looking at #23 first."),
            "{screen}"
        );
        // A prose line shaped like a tool line or HEXE's ending is indented;
        // HEXE's own lines are not.
        assert!(
            rows.iter().any(|r| r.contains("┃   query_history · ok")),
            "{screen}"
        );
        assert!(
            rows.iter().any(|r| r.contains("┃ query_history · ok")),
            "{screen}"
        );
        assert!(
            rows.iter()
                .any(|r| r.contains("┃ no handoff · nothing was imported")),
            "HEXE's own line at the edge: {screen}"
        );
        assert!(
            rows.iter()
                .any(|r| r.contains("┃   no handoff · nothing was imported")),
            "the model's copy of it indented: {screen}"
        );
    }
    // No model id: `model says`.
    let mut anon = s.clone();
    anon.driver.model = None;
    assert!(open(120, 40, anon).screen().contains("┃ model says"));
    // Mock B's sheet too.
    let screen = open(80, 24, s).screen();
    assert!(screen.contains(" model says · qwen"), "{screen}");
    assert!(screen.contains("   Looking at #23 first."), "{screen}");
}

/// Item 3: at 60 cells typing (local and remote) keeps `send` and `halt`;
/// `hide` gives way first.
#[test]
fn a_narrow_status_line_keeps_send_and_halt() {
    for snap in [ready(), remote(false)] {
        let mut app = open(60, 16, snap);
        app.type_text("hello");
        let line = status(&app);
        assert!(line.contains("Enter send"), "{line}");
        assert!(line.contains("halt"), "{line}");
        assert!(!line.contains("hide"), "{line}");
    }
    // Wide: all of them, the pinned ones at the right.
    let mut app = open(160, 45, ready());
    app.type_text("hello");
    let line = status(&app);
    // The lens line puts `M-Z open` after the primary action.
    assert!(line.contains("Enter send · "), "{line}");
    assert!(line.contains("Sh-F9 halt · Esc hide"), "{line}");
}

/// Item 4 + 5: the consent dialog says data leaves the machine and the
/// status line says how to answer it, with the live keys.
#[test]
fn the_consent_dialog_says_where_data_goes_and_how_to_answer() {
    for (w, h) in SIZES {
        let mut app = open(w, h, needs_consent());
        app.type_text("hello\n");
        assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
        let screen = app.screen().replace([' ', '\n', '│', '┃'], "");
        assert!(
            screen.contains("Yourpromptandwhatitreadsaresenttoapi.example.com:443."),
            "{}",
            app.screen()
        );
        let line = status(&app);
        assert!(line.contains("Enter choose"), "{line}");
        assert!(line.contains("Esc cancel"), "{line}");
        if w >= 80 {
            assert!(line.contains("Tab switch"), "{line}");
        }
    }
    let mut plain = needs_consent();
    plain.driver.endpoint_label = Some("10.0.0.5:11434".into());
    plain.driver.plaintext = true;
    let mut app = open(120, 40, plain);
    app.type_text("hello\n");
    let screen = app.screen().replace([' ', '\n', '│', '┃'], "");
    assert!(
        screen.contains(
            "Yourpromptandwhatitreadsaresentto10.0.0.5:11434,overanunencryptedconnection."
        ),
        "{}",
        app.screen()
    );
    // Not every dialog: the Import confirm keeps its own (none).
    app.keys("esc");
    assert!(!status(&app).contains("choose"), "{}", status(&app));
}

/// Item 8: while an answer runs the empty prompt says how to stop it; typed
/// text is kept and shown instead.
#[test]
fn the_prompt_says_how_to_stop_while_answering() {
    for (w, h) in SIZES {
        let mut app = open(w, h, answering());
        let screen = app.screen();
        assert!(screen.contains("> answering… · Esc stops"), "{screen}");
        assert!(!screen.contains("ask the Apprentice"), "{screen}");
        app.type_text("next");
        let screen = app.screen();
        assert!(screen.contains("> next"), "{screen}");
        assert!(!screen.contains("answering… ·"), "{screen}");
    }
}

/// Item 9: a prompt scrolled past its rows shows a leading `…`; the caret
/// stays in view.
#[test]
fn a_scrolled_prompt_shows_a_leading_ellipsis() {
    let long = "word ".repeat(60);
    for (w, h) in SIZES {
        let mut app = open(w, h, ready());
        app.type_text("short");
        assert!(!app.screen().contains(">…"), "{}", app.screen());
        app.paste(&long);
        app.type_text("end");
        let screen = app.screen();
        assert!(screen.contains(">…"), "{w}×{h}: {screen}");
        assert!(screen.contains("end"), "the caret row is shown: {screen}");
        let styled = app.styled_at(Depth::None);
        assert!(styled.contains("…"), "{styled}");
    }
}

#[path = "ap6_window_tests.rs"]
mod ap6_window;
