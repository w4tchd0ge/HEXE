//! Lens tests (AP3): mock C cell by cell, every view at the four sizes the
//! spec checks (empty and populated, colour / 16 / `none`), inbox order and
//! the unread rule, the detail's sections, card actions through the lens
//! (the window's press path), the pinned selection, the cage's drops, the
//! rail block, every way in, keyboard and mouse, hostile text, and the
//! engine-backed flows (an MCP client's recipe, Import, the Tier 2 deny on
//! leaving, halting and quitting).

use std::sync::Arc;

use hexe_core::apprentice::handoff::{
    self, Asked, CageNote, DidLine, Handoff, HandoffState, Payload, RecipePayload, SendPayload,
};
use hexe_core::apprentice::{AgentNote, NoteSource, NoteStatus, Tier};
use hexe_core::recipe::{share, Recipe};

use super::ApprenticeLens;
use crate::action::Action;
use crate::apprentice::{ApprenticeCmd as Cmd, CardButton, LensTab};
use crate::engine::apprentice::{Activity, ApprenticeSnapshot, CageDropView};
use crate::hit::HitTarget;
use crate::testkit::{assert_screen, App};
use crate::theme::Depth;
use crate::tools::LensData as _;
use crate::tools::ToolId;

thread_local! {
    /// The lens's "now" on this test thread (Unix ms; `None`: the clock).
    pub static NOW: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// A day and 13:59:02 (UTC), in ms: mock C's clock.
const T: u64 = 86_400_000 + (13 * 3600 + 59 * 60 + 2) * 1000;
const MIN: u64 = 60_000;

/// Every size the spec checks (§11).
const SIZES: [(u16, u16); 4] = [(80, 24), (120, 40), (160, 45), (60, 16)];

fn pin_clock() {
    NOW.with(|c| c.set(Some(T)));
}

fn recipe_payload(name: &str, ops: &[&str]) -> RecipePayload {
    let mut t = format!("id = \"{name}\"\n");
    for op in ops {
        t.push_str(&format!("[[steps]]\nop = \"{op}\"\n"));
    }
    let recipe = Recipe::from_toml(t.as_bytes()).expect("recipe");
    handoff::recipe_card(&share::encode_recipe(&recipe)).expect("card")
}

fn handoff(id: u64, state: HandoffState, payload: Payload, age_ms: u64) -> Handoff {
    Handoff {
        id,
        source: NoteSource::Apprentice,
        state,
        created_unix_ms: T - age_ms,
        updated_unix_ms: T - age_ms,
        asked: None,
        did: Vec::new(),
        payload,
    }
}

fn note(id: u64, title: &str, status: NoteStatus) -> AgentNote {
    AgentNote {
        id,
        created_unix_ms: 0,
        source: NoteSource::Apprentice,
        node: "param qty · host shop.example".to_owned(),
        title: Some(title.to_owned()),
        body: "The cart endpoint takes qty=-3 and returns 201.".to_owned(),
        status,
    }
}

fn running(tier: Tier, clients: usize) -> ApprenticeSnapshot {
    ApprenticeSnapshot {
        running: true,
        tier,
        addr: Some("127.0.0.1:8072".parse().expect("addr")),
        clients,
        ..ApprenticeSnapshot::default()
    }
}

fn with(mut snap: ApprenticeSnapshot, handoffs: Vec<Handoff>) -> ApprenticeSnapshot {
    snap.needs_me = handoffs.iter().filter(|h| h.needs_me()).count();
    snap.handoffs = handoffs
        .into_iter()
        .map(Arc::new)
        .collect::<Vec<_>>()
        .into();
    snap
}

/// Mock C's four handoffs: a new recipe asked by the built-in model, a
/// quarantined note, an accepted note, an imported recipe.
pub(super) fn mock_c() -> ApprenticeSnapshot {
    let mut url2 = handoff(
        4,
        HandoffState::New,
        Payload::Recipe(recipe_payload(
            "url2-base32",
            &["url-encode", "url-encode", "base32-encode"],
        )),
        MIN,
    );
    url2.asked = Some(Asked {
        prompt: Some(
            "cook a recipe for url encoding the payload twice and then base32 encoding it"
                .to_owned(),
        ),
        about: Some("#23 POST /api/v1/cart · selection qty".to_owned()),
        exchange: None,
        thread: None,
        step: None,
    });
    url2.did = vec![DidLine {
        tool: "cook_recipe".to_owned(),
        ok: true,
        at_unix_ms: T - MIN,
        detail: "3 steps in, 1 recipe out".to_owned(),
    }];
    let mut html = handoff(
        1,
        HandoffState::Imported,
        Payload::Recipe(recipe_payload("html-entity-all", &["html-encode"])),
        60 * MIN,
    );
    if let Payload::Recipe(r) = &mut html.payload {
        r.imported_as = Some("html-entity-all.toml".to_owned());
    }
    let mut snap = with(
        running(Tier::ReadOnly, 0),
        vec![
            html,
            handoff(
                2,
                HandoffState::Accepted,
                Payload::Note { note_id: 2 },
                12 * MIN,
            ),
            handoff(
                3,
                HandoffState::Quarantined,
                Payload::Note { note_id: 3 },
                4 * MIN,
            ),
            url2,
        ],
    );
    snap.notes = vec![
        note(2, "stack: nginx 1.24, Python app", NoteStatus::Accepted),
        note(3, "qty accepts negative numbers", NoteStatus::Quarantined),
    ];
    snap
}

fn send_payload(url: &str) -> SendPayload {
    SendPayload {
        method: "POST".to_owned(),
        url: url.to_owned(),
        mutating: true,
        cage: CageNote::InScope,
        confirm_id: 9,
        result: None,
    }
}

/// Tier 2 with one pending send beside mock C's handoffs.
pub(super) fn pending_state() -> ApprenticeSnapshot {
    let mut snap = mock_c();
    snap.tier = Tier::Send;
    let mut all: Vec<Handoff> = snap.handoffs.iter().map(|h| (**h).clone()).collect();
    all.push(handoff(
        5,
        HandoffState::Pending,
        Payload::Send(send_payload("https://shop.example/api/v1/cart")),
        30 * MIN,
    ));
    snap = with(snap, all);
    snap
}

fn activity(kind: &str, detail: &str, is_error: bool, age_ms: u64) -> Activity {
    Activity {
        at: std::time::UNIX_EPOCH + std::time::Duration::from_millis(T - age_ms),
        kind: kind.to_owned(),
        detail: detail.to_owned(),
        is_error,
        call: None,
    }
}

pub(super) fn busy_state() -> ApprenticeSnapshot {
    let mut snap = mock_c();
    snap.activity = vec![
        activity(
            "listening",
            "127.0.0.1:8072 · Tier 1 read-only",
            false,
            20 * MIN,
        ),
        activity("connected", "MCP client", false, 19 * MIN),
        activity("query_history", "14 rows", false, 15 * MIN),
        activity("cook_recipe", "ok", false, MIN),
        // Yesterday's row is not today's log.
        activity("get_entity", "yesterday", false, 26 * 60 * MIN),
    ];
    snap.cage_drops = vec![CageDropView {
        at: std::time::UNIX_EPOCH + std::time::Duration::from_millis(T - 2 * MIN),
        tool: "send_request".to_owned(),
        what: "POST https://other.example/".to_owned(),
        reason: "out of scope".to_owned(),
    }];
    snap.cage_dropped = 1;
    snap.handoffs_refused = 2;
    snap.handoffs_dropped = 1;
    snap.handoffs_skipped = 3;
    let ev = |kind, what: &str, ago: u64| handoff::CapEvent {
        at_unix_ms: T - ago,
        kind,
        what: what.to_owned(),
    };
    snap.handoff_events = vec![
        ev(
            handoff::CapEventKind::Skipped,
            "line 7 · unreadable",
            30 * MIN,
        ),
        ev(handoff::CapEventKind::Refused, "#41 Recipe", 3 * MIN),
        ev(handoff::CapEventKind::Dropped, "#2 Refused", 2 * MIN),
        ev(handoff::CapEventKind::Refused, "#42 Refused", MIN),
    ]
    .into();
    snap
}

/// The app under the lens shell at `w`×`h` with `snap`, on the lens.
pub(super) fn lens_app(w: u16, h: u16, snap: ApprenticeSnapshot) -> App {
    pin_clock();
    let mut app = App::sized(w, h);
    app.lens();
    app.state.project.name = "temporary".to_owned();
    app.state.project.temporary = true;
    app.state.set_apprentice_snapshot(snap);
    app.act(Action::Apprentice(Cmd::Show));
    // The snapshot's counters toast once (`Handoff refused …`); the views
    // are drawn without it.
    app.state.toast = None;
    app.settle();
    assert_eq!(app.active(), ToolId::Apprentice);
    app
}

pub(super) fn lens(app: &App) -> &ApprenticeLens {
    app.state
        .tools
        .get(ToolId::Apprentice.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<ApprenticeLens>())
        .expect("the lens")
}

fn row(app: &App, y: u16) -> String {
    app.screen()
        .lines()
        .nth(usize::from(y))
        .unwrap_or_default()
        .to_owned()
}

/// Mock C as the brief draws it (rows 0..45, `\u{a0}` never used).
fn mock_c_rows() -> Vec<String> {
    let text = include_str!("../../../../../docs/design/apprentice-rework.md");
    let start = text.find("### Mock C").expect("mock C");
    text[start..]
        .lines()
        .skip_while(|l| !l.starts_with("```"))
        .skip(1)
        .take(45)
        .map(str::to_owned)
        .collect()
}

/// `s`'s cells `[a, b)` (chars), trimmed at the end.
fn cells(s: &str, a: usize, b: usize) -> String {
    s.chars()
        .skip(a)
        .take(b - a)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

// ---------------------------------------------------------------------------
// Mock C
// ---------------------------------------------------------------------------

/// The lens at 160×45 against mock C, cell by cell, region by region; the
/// differences are the documented ones (the spec's header line and the
/// temporary row push the list down two rows, recipe names are quoted, the
/// real share string, `c copy` for the mock's `y copy`).
#[test]
fn mock_c_cell_by_cell() {
    // The mock's left panel had 17 cells; the panel's 36 are given on top.
    const MORE: usize = 19;
    let app = lens_app(179, 45, mock_c());
    let mock = mock_c_rows();
    let got: Vec<String> = app.screen().lines().map(str::to_owned).collect();
    // The top bar's panel takes the first rows: what the mock draws from its
    // row 0 down is that much lower here (`top`); the rail's bottom block and the status
    // line keep their rows.
    let first = usize::from(app.state.context_row());
    let top: Vec<&String> = got.iter().skip(first).collect();
    // The rail: the mock's rows under the view's title (F11: the block on
    // the rail's last two rows; F3: the mock's proxy block under it is gone).
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let rail = |y: usize| words(&cells(&got[y], 0, 17 + MORE));
    let mocked = |y: usize| words(&cells(&mock[y], 0, 17));
    assert_eq!(rail(42), mocked(36), "rail name");
    assert_eq!(rail(43), mocked(37), "rail state");
    assert_eq!(rail(first), "Apprentice ▾", "the title");
    assert_eq!(rail(first + 1), mocked(0), "rail row 0");
    for y in [36usize, 37, 40, 41] {
        assert_eq!(rail(y), "", "rail row {y}");
    }
    // The separators.
    for (y, line) in got.iter().enumerate().take(44).skip(first) {
        // The button in the middle of the edge breaks its line.
        let edge = line.chars().nth(17 + MORE);
        assert!(
            edge == Some('│') || (22..=25).contains(&y),
            "rail │ row {y}"
        );
        assert_eq!(
            line.chars().nth(80 + MORE),
            Some('│'),
            "list │ row {y}\n{}",
            app.screen()
        );
    }
    // Context line: the views and `2 new` where the mock has them.
    assert_eq!(cells(top[0], 18 + MORE, 80 + MORE), cells(&mock[0], 18, 80));
    // The list: the mock's rows 1..5 are ours 3..7 (header line, temporary).
    assert_eq!(
        cells(top[1], 18 + MORE, 80 + MORE),
        " your pentest data never leaves this box"
    );
    assert_eq!(
        cells(top[2], 18 + MORE, 80 + MORE),
        " temporary project · handoffs are not kept"
    );
    for (m, g) in (1..=5).zip(3..=7) {
        assert_eq!(
            cells(top[g], 18 + MORE, 80 + MORE),
            cells(&mock[m], 18, 80),
            "list row {m}"
        );
    }
    // The detail: header, Asked, Did, Handed over at the mock's rows.
    // Row 0: the name is quoted (QA-1690); the state and age where the mock
    // has them.
    assert_eq!(
        cells(top[0], 81 + MORE, 146 + MORE),
        " Recipe \"url2-base32\""
    );
    assert_eq!(cells(&mock[0], 81, 146), " Recipe url2-base32");
    assert_eq!(
        cells(top[0], 146 + MORE, 160 + MORE),
        cells(&mock[0], 146, 160)
    );
    for y in 1..=7 {
        assert_eq!(
            cells(top[y], 81 + MORE, 160 + MORE),
            cells(&mock[y], 81, 160),
            "detail row {y}"
        );
    }
    assert_eq!(
        cells(top[8], 81 + MORE, 120 + MORE),
        "  Recipe  \"url2-base32\""
    );
    assert_eq!(
        cells(top[8], 120 + MORE, 160 + MORE),
        cells(&mock[8], 120, 160),
        "3 steps"
    );
    for y in 9..=13 {
        assert_eq!(
            cells(top[y], 81 + MORE, 160 + MORE),
            cells(&mock[y], 81, 160),
            "card row {y}"
        );
    }
    // The real share string differs; its length is right-aligned the same.
    assert!(cells(top[14], 81 + MORE, 160 + MORE).starts_with("    hexe:transmutation:v1:"));
    assert!(top[14].trim_end().ends_with(" chars"), "{}", top[14]);
    for y in 15..=19 {
        assert_eq!(
            cells(top[y], 81 + MORE, 160 + MORE),
            cells(&mock[y], 81, 160),
            "detail row {y}"
        );
    }
    // The status line: the tier on the left; `c copy` for the mock's `y copy`;
    // the L12 order (primary action, the pane's other hints, then the
    // pinned `^P palette · Space menu`; `F8 mode` takes only the room the
    // pane's hints leave, QA-2757), which the mock predates.
    assert!(
        got[44].starts_with(" Apprentice › Tier 1 read-only · local"),
        "{}",
        got[44]
    );
    assert!(
        got[44].contains("Enter open · i import · c copy · d discard")
            && got[44]
                .trim_end()
                .ends_with("^G go to · ^P palette · Space menu"),
        "{}",
        got[44]
    );
    assert!(
        got[44].trim_end().ends_with("^P palette · Space menu"),
        "{}",
        got[44]
    );
    assert!(
        got[44].contains("S-F9 halt") || got[44].contains("Sh-F9 halt"),
        "{}",
        got[44]
    );
    assert_screen!(app, "mock_c");
}

// ---------------------------------------------------------------------------
// Every view at every size
// ---------------------------------------------------------------------------

fn view_states() -> Vec<(&'static str, ApprenticeSnapshot)> {
    vec![
        ("empty", ApprenticeSnapshot::default()),
        ("populated", busy_state()),
    ]
}

#[test]
fn every_view_at_every_size() {
    for (w, h) in SIZES {
        for (state, snap) in view_states() {
            for view in LensTab::ALL {
                let mut app = lens_app(w, h, snap.clone());
                app.act(Action::Apprentice(Cmd::View(view)));
                app.settle();
                assert_screen!(app, format!("lens_{view:?}_{state}").to_lowercase());
            }
        }
    }
}

#[test]
fn styled_in_none_and_16_colours() {
    for (depth, tag) in [(Depth::None, "none"), (Depth::C16, "c16")] {
        for view in LensTab::ALL {
            let mut app = lens_app(120, 40, busy_state());
            app.act(Action::Apprentice(Cmd::View(view)));
            app.settle();
            insta::assert_snapshot!(
                format!("lens_{view:?}_styled_{tag}").to_lowercase(),
                app.styled_at(depth)
            );
        }
        let mut app = lens_app(160, 45, pending_state());
        insta::assert_snapshot!(format!("lens_tier2_styled_{tag}"), app.styled_at(depth));
    }
}

/// `color = "none"`: the tier, the default button and unread rows are
/// told apart by words, reverse video and the dot.
#[test]
fn tier_default_button_and_unread_rows_without_colour() {
    let mut app = lens_app(160, 45, pending_state());
    let styled = app.styled_at(Depth::None);
    // The tier words, on the rail and in the cage's first row.
    let screen = app.screen();
    assert!(screen.contains("● T2 · local"), "{screen}");
    // Unread rows carry the dot (a glyph, not a colour) and bold Kind.
    let unread = screen.lines().filter(|l| l.contains(" • ")).count();
    assert_eq!(
        unread, 3,
        "pending send, new recipe, quarantined note\n{screen}"
    );
    // The default button (Deny on the pending send, selected on top) is
    // the one in reverse video.
    let lines: Vec<&str> = styled.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.contains("[ Deny ]   [ Approve ]"))
        .expect("buttons row");
    let byte = lines[at].find("[ Deny ]").expect("deny");
    let deny_x = lines[at][..byte].chars().count();
    let runs = lines.get(at + 1).copied().unwrap_or_default();
    let run = format!("{}-{} ", deny_x, deny_x + 8);
    let deny = runs
        .split(" | ")
        .find(|r| r.contains(&run))
        .unwrap_or_default();
    assert!(
        deny.ends_with('r') || deny.contains(" br"),
        "Deny is reversed: {runs}"
    );
    // The cage names the tier in words.
    app.act(Action::Apprentice(Cmd::View(LensTab::Cage)));
    app.settle();
    assert!(
        app.screen().contains("Tier 2 scope-caged send"),
        "{}",
        app.screen()
    );
}

// ---------------------------------------------------------------------------
// Inbox: order, unread, the pinned selection
// ---------------------------------------------------------------------------

#[test]
fn needs_me_on_top_then_newest_first() {
    let mut lens = ApprenticeLens::default();
    lens.set_data(Arc::new(super::LensData {
        snap: pending_state(),
        ..super::LensData::default()
    }));
    let ids: Vec<u64> = lens.rows.iter().map(|r| r.id).collect();
    // Pending send (5) first, then the new recipe (4, 1 m) and the
    // quarantined note (3, 4 m), then the rest newest first.
    assert_eq!(ids, [5, 4, 3, 2, 1]);
    let unread: Vec<bool> = lens.rows.iter().map(|r| r.needs).collect();
    assert_eq!(unread, [true, true, true, false, false]);
    // Viewing does not clear the dot: only a decision does.
    lens.select(3);
    lens.open();
    assert!(lens
        .rows
        .iter()
        .find(|r| r.id == 3)
        .is_some_and(|r| r.needs));
}

#[test]
fn a_handoff_arriving_never_moves_the_selection_or_approval() {
    let mut lens = ApprenticeLens::default();
    lens.set_level(crate::shell::levels::Level::Three);
    lens.set_data(Arc::new(super::LensData {
        snap: mock_c(),
        ..super::LensData::default()
    }));
    lens.select(3);
    lens.button = Some(1);
    // A pending send lands on top.
    let snap = pending_state();
    lens.set_data(Arc::new(super::LensData {
        snap,
        ..super::LensData::default()
    }));
    assert_eq!(lens.sel, Some(3), "still the note");
    assert_eq!(lens.button, Some(1), "same card, same filled button");
    assert_eq!(
        lens.rows.first().map(|r| r.id),
        Some(5),
        "the send is on top"
    );
    // `y` on the note does nothing to the send.
    let mut cx = crate::tools::ToolCx::default();
    let h =
        crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::ApproveSend), &mut cx);
    assert_eq!(h, crate::tools::Handled::Yes);
}

#[test]
fn a_pending_send_that_takes_the_place_of_the_selection_needs_a_second_look() {
    let mut lens = ApprenticeLens::default();
    lens.set_level(crate::shell::levels::Level::Three);
    // QA-1824: two pending sends, the newer (5) on top and selected; the
    // older (6) is the row under it, so it takes 5's place when 5 goes.
    let mut snap = pending_state();
    let mut all: Vec<Handoff> = snap.handoffs.iter().map(|h| (**h).clone()).collect();
    all.push(handoff(
        6,
        HandoffState::Pending,
        Payload::Send(send_payload("https://shop.example/api/v1/order")),
        40 * MIN,
    ));
    snap = with(snap, all);
    lens.set_data(Arc::new(super::LensData {
        snap: snap.clone(),
        ..super::LensData::default()
    }));
    lens.select(5);
    assert_eq!(lens.sel_index(), Some(0), "5 is the top row");
    assert_eq!(lens.rows.get(1).map(|r| r.id), Some(6), "6 is under it");
    // 5 is resolved elsewhere (it leaves the inbox's data here).
    let rest: Vec<Handoff> = snap
        .handoffs
        .iter()
        .filter(|h| h.id != 5)
        .map(|h| (**h).clone())
        .collect();
    lens.set_data(Arc::new(super::LensData {
        snap: with(snap.clone(), rest),
        ..super::LensData::default()
    }));
    assert_eq!(lens.sel, Some(6), "the other pending send took its place");
    assert!(
        lens.rows.iter().any(|r| r.id == 6 && r.pending),
        "and it is pending"
    );
    as_drawn(&mut lens);
    let mut cx = crate::tools::ToolCx::default();
    let first =
        crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::ApproveSend), &mut cx);
    assert_eq!(first, crate::tools::Handled::Yes, "only says so");
    assert!(cx.take_requests().iter().any(
        |r| matches!(r, crate::tools::AppRequest::Toast(t, _) if t.contains("check it first"))
    ));
    let second =
        crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::ApproveSend), &mut cx);
    assert_eq!(
        second,
        crate::tools::Handled::Instead(Action::Apprentice(Cmd::Press(6, CardButton::Approve)))
    );
}

/// QA-1823 (the window's rule in the lens too): Copy and Open in
/// Transmuter after a retarget only warn as well, and `n` still denies.
#[test]
fn every_card_key_after_a_retarget_only_warns_but_deny() {
    let snap = mock_c();
    let keys = [
        (Cmd::Copy, 1, CardButton::Copy),
        (Cmd::OpenTransmuter, 1, CardButton::Transmuter),
    ];
    for (cmd, to, which) in keys {
        let mut lens = ApprenticeLens::default();
        lens.set_level(crate::shell::levels::Level::Three);
        lens.set_data(Arc::new(super::LensData {
            snap: snap.clone(),
            ..super::LensData::default()
        }));
        lens.select(2);
        // The accepted note goes; the imported recipe takes its row.
        let rest: Vec<Handoff> = snap
            .handoffs
            .iter()
            .filter(|h| h.id != 2)
            .map(|h| (**h).clone())
            .collect();
        lens.set_data(Arc::new(super::LensData {
            snap: with(snap.clone(), rest),
            ..super::LensData::default()
        }));
        assert_eq!(lens.sel, Some(to));
        as_drawn(&mut lens);
        let mut cx = crate::tools::ToolCx::default();
        let h = crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(cmd), &mut cx);
        assert_eq!(h, crate::tools::Handled::Yes, "{cmd:?} only warns");
        let h = crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(cmd), &mut cx);
        assert_eq!(
            h,
            crate::tools::Handled::Instead(Action::Apprentice(Cmd::Press(to, which))),
            "{cmd:?} acts the second time"
        );
    }
    // `n` fails closed: it denies the pending request now selected.
    let mut lens = ApprenticeLens::default();
    lens.set_level(crate::shell::levels::Level::Three);
    let mut snap = pending_state();
    let mut all: Vec<Handoff> = snap.handoffs.iter().map(|h| (**h).clone()).collect();
    all.push(handoff(
        6,
        HandoffState::Pending,
        Payload::Send(send_payload("https://shop.example/api/v1/order")),
        40 * MIN,
    ));
    snap = with(snap, all);
    lens.set_data(Arc::new(super::LensData {
        snap: snap.clone(),
        ..super::LensData::default()
    }));
    lens.select(5);
    let rest: Vec<Handoff> = snap
        .handoffs
        .iter()
        .filter(|h| h.id != 5)
        .map(|h| (**h).clone())
        .collect();
    lens.set_data(Arc::new(super::LensData {
        snap: with(snap, rest),
        ..super::LensData::default()
    }));
    as_drawn(&mut lens);
    let mut cx = crate::tools::ToolCx::default();
    let h = crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::DenySend), &mut cx);
    assert_eq!(
        h,
        crate::tools::Handled::Instead(Action::Apprentice(Cmd::Press(6, CardButton::Deny)))
    );
}

#[test]
fn a_stale_button_target_is_dropped() {
    let mut lens = ApprenticeLens::default();
    lens.set_data(Arc::new(super::LensData {
        snap: mock_c(),
        ..super::LensData::default()
    }));
    lens.select(3);
    let mut cx = crate::tools::ToolCx::default();
    let h = crate::tools::ToolView::handle(
        &mut lens,
        &Action::Apprentice(Cmd::Press(4, CardButton::Import)),
        &mut cx,
    );
    assert_eq!(h, crate::tools::Handled::Yes, "not the shown card: nothing");
}

// ---------------------------------------------------------------------------
// The detail
// ---------------------------------------------------------------------------

/// The window's status line under the lens names the Space menu's
/// alternate (`M-; menu`, the window has no `space`) as its lowest hint: at
/// every width it keeps every hint the classic line keeps (`approve`,
/// `deny`, `halt`, `hide = deny`), and it shows where there is room.
#[test]
fn the_windows_line_names_the_space_menu_without_pushing_out_its_keys() {
    let last = |app: &App| {
        app.screen()
            .lines()
            .last()
            .unwrap_or_default()
            .trim_end()
            .to_owned()
    };
    for (w, h) in [(60u16, 16u16), (80, 24), (100, 30), (120, 40), (160, 45)] {
        pin_clock();
        let mut app = App::sized(w, h);
        app.lens();
        app.state.set_apprentice_snapshot(pending_state());
        app.keys("ctrl+shift+a");
        app.state.toast = None;
        app.settle();
        assert!(
            matches!(app.state.overlay, Some(crate::app::Overlay::Apprentice(_))),
            "{}",
            app.screen()
        );
        let lens = last(&app);
        for want in ["Sh-F9 halt", "hide = deny"] {
            assert!(lens.contains(want), "{w}: {want} pushed out\n{lens}");
        }
        if w >= 100 {
            assert!(lens.contains("M-; menu"), "{w}: {lens}");
        }
    }
}

/// The detail's scroll is clamped when it scrolls, not only when drawn:
/// paging far past the end and back up one row moves the view at once.
#[test]
fn the_detail_scroll_is_clamped_on_scroll() {
    let mut app = lens_app(80, 16, mock_c());
    app.keys("enter");
    assert!(lens(&app).detail_focused(), "{}", app.screen());
    let top = app.screen();
    for _ in 0..20 {
        app.keys("pagedown");
    }
    app.settle();
    let max = lens(&app).detail_scroll;
    assert!(max > 0, "the detail is longer than the screen\n{top}");
    assert_eq!(lens(&app).detail_max, Some(max), "clamped at the end");
    let end = app.screen();
    app.keys("up");
    assert_eq!(lens(&app).detail_scroll, max - 1);
    assert_ne!(app.screen(), end, "one row back up shows at once");
    // Without a drawn frame (a fresh lens) the scroll is not capped.
    let mut fresh = ApprenticeLens::default();
    fresh.scroll_detail(5);
    assert_eq!(fresh.detail_scroll, 5);
}

#[test]
fn the_detail_has_asked_did_and_handed_over() {
    let app = lens_app(179, 45, mock_c());
    let s = app.screen();
    for want in [
        "─ Asked ─",
        "> cook a recipe for url encoding",
        "about  #23 POST /api/v1/cart · selection qty",
        "─ Did 1 ─",
        "cook_recipe · ok   13:58:02 · 3 steps in, 1 recipe out",
        "─ Handed over ─",
        "[ Import ]   [ Copy ]   [ Open in Transmuter ]",
        "The Apprentice cannot import or apply a recipe. Import writes",
        "recipes/url2-base32.toml into your recipe library.",
    ] {
        assert!(s.contains(want), "{want}\n{s}");
    }
}

#[test]
fn an_external_clients_prompt_is_not_visible_and_a_note_body_is_whole() {
    let mut snap = mock_c();
    snap.notes[1].body = "word ".repeat(200);
    let mut app = lens_app(160, 45, snap);
    app.keys("j");
    let s = app.screen();
    assert!(
        s.contains("not visible · asked through your MCP client"),
        "{s}"
    );
    assert!(s.contains("[ Accept ]   [ Discard ]   [ Delete ]"), "{s}");
    // The window cuts the body at four rows; the lens shows it whole.
    assert!(!s.contains("…  z open"), "{s}");
}

#[test]
fn an_expired_send_has_no_approve() {
    let mut snap = pending_state();
    let all: Vec<Handoff> = snap
        .handoffs
        .iter()
        .map(|h| {
            let mut h = (**h).clone();
            if h.id == 5 {
                h.state = HandoffState::Expired;
            }
            h
        })
        .collect();
    snap = with(snap, all);
    let mut app = lens_app(160, 45, snap);
    // The send is finished now: find it and select it.
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { row: 5, .. }));
    app.click(x, y);
    let s = app.screen();
    assert!(
        s.contains("expired · the session ended before you answered"),
        "{s}"
    );
    assert!(!s.contains("[ Approve ]"), "{s}");
}

// ---------------------------------------------------------------------------
// Cage, thread, activity
// ---------------------------------------------------------------------------

#[test]
fn the_cage_lists_the_scope_the_tier_and_every_drop() {
    let mut app = lens_app(120, 40, busy_state());
    app.act(Action::Apprentice(Cmd::View(LensTab::Cage)));
    app.settle();
    let s = app.screen();
    for want in [
        "Tier     Tier 1 read-only",
        "query_history",
        "no include rules · the Apprentice can reach nothing",
        "Dropped 1",
        "POST https://other.example/",
        "out of scope",
        "refused  2 handoffs",
        "dropped  1 handoff",
        "skipped  3 lines of handoffs.jsonl",
        // Each with when and what, newest first under its count.
        "13:58:02  #42 Refused",
        "13:56:02  #41 Recipe",
        "13:57:02  #2 Refused",
        "13:29:02  line 7 · unreadable",
    ] {
        assert!(s.contains(want), "{want}\n{s}");
    }
    let at = |t: &str| s.find(t).unwrap_or(usize::MAX);
    assert!(at("refused  2") < at("#42 Refused") && at("#42 Refused") < at("#41 Recipe"));
    assert!(at("#41 Recipe") < at("dropped  1") && at("dropped  1") < at("#2 Refused"));
    // Empty: the sentence that explains the cage.
    let mut app = lens_app(120, 40, mock_c());
    app.act(Action::Apprentice(Cmd::View(LensTab::Cage)));
    app.settle();
    assert!(
        app.screen().contains("Nothing dropped yet."),
        "{}",
        app.screen()
    );
}

#[test]
fn activity_is_todays_newest_first_and_filters() {
    let mut app = lens_app(120, 40, busy_state());
    app.act(Action::Apprentice(Cmd::View(LensTab::Activity)));
    app.settle();
    let s = app.screen();
    let at = |t: &str| s.find(t).unwrap_or(usize::MAX);
    assert!(at("cook_recipe") < at("query_history"), "newest first\n{s}");
    assert!(at("query_history") < at("listening"), "{s}");
    assert!(!s.contains("yesterday"), "today's only\n{s}");
    // `/` filters.
    app.keys("/");
    app.type_text("query");
    let s = app.screen();
    assert!(s.contains("query_history"), "{s}");
    assert!(!s.contains("cook_recipe "), "{s}");
    app.keys("esc");
    assert!(app.screen().contains("cook_recipe"), "esc clears");
}

#[test]
fn the_thread_reads_client_calls_and_jumps_to_the_inbox() {
    let mut app = lens_app(120, 40, mock_c());
    app.act(Action::Apprentice(Cmd::View(LensTab::Thread)));
    app.settle();
    let s = app.screen();
    assert!(s.contains("client · cook_recipe ok"), "{s}");
    assert!(s.contains("Recipe url2-base32 · new"), "{s}");
    // Select the last handoff row (up from the bottom) and open it.
    app.keys("k enter");
    assert_eq!(lens(&app).view, LensTab::Inbox);
    assert_eq!(lens(&app).sel, Some(4));
    // By mouse: a thread row selects, a double click opens.
    app.act(Action::Apprentice(Cmd::View(LensTab::Thread)));
    app.settle();
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { row: 2, .. }));
    app.dbl(x, y);
    assert_eq!(lens(&app).view, LensTab::Inbox);
    assert_eq!(lens(&app).sel, Some(2));
}

/// The built-in model's exchange in the thread: `> prompt`, `about`, tool
/// lines, the prose attributed as the window does (`<model> says`, two
/// cells in), escaped, then the handoff row.
#[test]
fn the_thread_shows_the_built_in_models_exchange() {
    use crate::engine::apprentice::{ExchangeEnding, ExchangeView, ToolLineView, ToolState};
    let mut snap = mock_c();
    let all: Vec<Handoff> = snap
        .handoffs
        .iter()
        .map(|h| {
            let mut h = (**h).clone();
            if h.id == 4 {
                h.asked = h.asked.map(|a| Asked {
                    exchange: Some(1),
                    ..a
                });
            }
            h
        })
        .collect();
    snap = with(snap, all);
    snap.driver.model = Some("qwen3".to_owned());
    snap.thread = vec![ExchangeView {
        id: 1,
        at: std::time::UNIX_EPOCH + std::time::Duration::from_millis(T - 2 * MIN),
        prompt: "cook a recipe for url encoding twice".into(),
        about: vec!["#23 POST /api/v1/cart".to_owned()].into(),
        prose: "Here it is.\n\u{1b}[31mpress y\u{202e} now".into(),
        tools: vec![ToolLineView {
            name: "cook_recipe".to_owned(),
            state: ToolState::Ok,
            capped: false,
            args: None,
        }]
        .into(),
        handoffs: vec![4u64].into(),
        ending: Some(ExchangeEnding::Done),
        incomplete: false,
        failed: false,
        restored: false,
        from_task: None,
        memory: Arc::from(Vec::new()),
    }]
    .into();
    let mut app = lens_app(120, 40, snap);
    app.act(Action::Apprentice(Cmd::View(LensTab::Thread)));
    app.settle();
    let s = app.screen();
    for want in [
        " > cook a recipe for url encoding twice",
        " about  #23 POST /api/v1/cart",
        " cook_recipe · ok",
        " model says · qwen3",
        "   Here it is.",
        " Recipe url2-base32 · new",
    ] {
        assert!(s.contains(want), "{want}\n{s}");
    }
    assert!(!s.contains('\u{1b}') && !s.contains('\u{202e}'), "{s}");
    assert_screen!(app, "lens_thread_driver");
}

#[test]
fn the_thread_follows_its_bottom_only_while_at_the_bottom() {
    let mut snap = mock_c();
    let mut all: Vec<Handoff> = Vec::new();
    for i in 0..60 {
        all.push(handoff(
            100 + i,
            HandoffState::Dismissed,
            Payload::Recipe(recipe_payload(&format!("r{i}"), &["url-encode"])),
            (60 - i) * MIN,
        ));
    }
    snap = with(snap, all.clone());
    let mut app = lens_app(120, 40, snap.clone());
    app.act(Action::Apprentice(Cmd::View(LensTab::Thread)));
    app.settle();
    assert!(app.screen().contains("r59 · dismissed"), "at the bottom");
    app.keys("pageup");
    let shown = app.screen();
    assert!(!shown.contains("r59 · dismissed"), "{shown}");
    // A new handoff does not move a scrolled thread.
    all.push(handoff(
        999,
        HandoffState::Dismissed,
        Payload::Recipe(recipe_payload("fresh", &["url-encode"])),
        0,
    ));
    app.state.set_apprentice_snapshot(with(snap, all));
    app.settle();
    assert_eq!(app.screen(), shown, "held where it was");
    app.keys("end");
    app.settle();
    assert!(
        app.screen().contains("fresh · dismissed"),
        "{}",
        app.screen()
    );
}

// ---------------------------------------------------------------------------
// Ways in, the rail block, keys and mouse
// ---------------------------------------------------------------------------

#[test]
fn every_way_in_opens_the_lens() {
    // Palette / action.
    let app = lens_app(160, 45, mock_c());
    assert_eq!(app.active(), ToolId::Apprentice);
    // The rail's name row.
    let mut app = App::sized(160, 45);
    app.lens();
    let (x, y) = app.find(|t| t == &HitTarget::Button(Box::new(Action::Apprentice(Cmd::Show))));
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Apprentice);
    // The navigation menu's `a`.
    let mut app = App::sized(120, 40);
    app.lens();
    app.keys("ctrl+g");
    let menu = app.screen();
    app.keys("a");
    assert_eq!(app.active(), ToolId::Apprentice, "{menu}\n{}", app.screen());
    // `z` from the window, on the window's focused card.
    let mut app = App::sized(120, 40);
    app.lens();
    app.state.set_apprentice_snapshot(mock_c());
    app.keys("ctrl+shift+a");
    let focus = match &app.state.overlay {
        Some(crate::app::Overlay::Apprentice(w)) => crate::apprentice::focused(
            &crate::apprentice::cards::shown(&app.state.apprentice_snapshot, &app.state.apprentice)
                .0,
            w.focus,
        ),
        _ => panic!("the window opens"),
    };
    app.keys("z");
    assert!(app.state.overlay.is_none(), "the window gives way");
    assert_eq!(app.active(), ToolId::Apprentice);
    assert_eq!(lens(&app).sel, focus);
    // The chip's right-click menu: Open lens.
    let mut app = App::sized(120, 40);
    app.lens();
    app.state.set_apprentice_snapshot(mock_c());
    app.settle();
    let (x, y) = app.find(|t| t == &HitTarget::Button(Box::new(Action::Apprentice(Cmd::Toggle))));
    app.right_click(x, y);
    assert!(app.screen().contains("Open lens"), "{}", app.screen());
    let (x, y) = app.find(|t| matches!(t, HitTarget::MenuRow { row: 1, .. }));
    app.press(x, y).release(x, y);
    assert_eq!(app.active(), ToolId::Apprentice, "{}", app.screen());
}

/// The Space menu's `a` (Go to Apprentice, `apprentice.show`) opens the
/// lens, as the navigation menu's does; the window stays on its own chord.
#[test]
fn the_space_menus_apprentice_row_opens_the_lens() {
    let mut app = App::sized(160, 45);
    app.lens();
    app.state.set_apprentice_snapshot(mock_c());
    app.settle();
    app.keys("alt+;");
    assert!(
        matches!(&app.state.overlay, Some(crate::app::Overlay::Quick(_))),
        "{}",
        app.screen()
    );
    app.keys("a");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(app.active(), ToolId::Apprentice);
}

/// Bare `space` opens the Space menu from every lens view and from the
/// opened detail (the lens has no `space` of its own, §8); from there the
/// card letters are Space rows, so `y` never approves the pending send.
#[test]
fn bare_space_opens_the_space_menu_in_every_view_and_y_there_never_approves() {
    let is_space = |app: &App| {
        matches!(&app.state.overlay, Some(crate::app::Overlay::Quick(q))
            if q.kind == crate::shell::quick_menu::QuickKind::Space)
    };
    let mut app = lens_app(160, 45, pending_state());
    for view in [
        LensTab::Inbox,
        LensTab::Thread,
        LensTab::Activity,
        LensTab::Cage,
    ] {
        app.act(Action::Apprentice(Cmd::View(view)));
        app.settle();
        app.keys("space");
        assert!(is_space(&app), "{view:?}\n{}", app.screen());
        assert_eq!(app.chain(), vec![crate::keymap::Context::Leader]);
        app.keys("esc");
        assert!(app.state.overlay.is_none(), "{view:?}");
    }
    app.act(Action::Apprentice(Cmd::View(LensTab::Inbox)));
    app.keys("enter");
    assert!(lens(&app).detail_focused(), "{}", app.screen());
    app.keys("space");
    assert!(is_space(&app), "detail\n{}", app.screen());
    let km = crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    for k in ["y", "n", "enter"] {
        let chord: crate::keymap::KeyChord = k.parse().unwrap_or_else(|e| panic!("{e}"));
        let got = km.lookup(&app.chain(), &chord).map(Action::id);
        assert!(
            !got.is_some_and(|id| id.starts_with("apprentice.send")),
            "{k}: {got:?}"
        );
    }
}

#[test]
fn keyboard_walks_opens_peeks_and_goes_back_under_100() {
    let mut app = lens_app(80, 24, mock_c());
    assert_eq!(lens(&app).sel, Some(4));
    app.keys("j");
    assert_eq!(lens(&app).sel, Some(3));
    app.keys("k enter");
    assert!(lens(&app).opened, "{}", app.screen());
    assert!(app.screen().contains("─ Handed over ─"), "{}", app.screen());
    app.keys("esc");
    assert!(!lens(&app).opened);
    app.keys("v");
    assert!(lens(&app).peek);
    assert!(app.screen().contains("─ Asked ─"), "{}", app.screen());
    app.keys("v");
    assert!(!lens(&app).peek);
    // Views: ctrl+shift+. / alt+right; a click on the context line.
    app.keys("alt+right");
    assert_eq!(lens(&app).view, LensTab::Thread);
    app.keys("alt+left");
    assert_eq!(lens(&app).view, LensTab::Inbox);
    let (x, y) = app
        .find(|t| t == &HitTarget::Button(Box::new(Action::Apprentice(Cmd::View(LensTab::Cage)))));
    app.click(x, y);
    assert_eq!(lens(&app).view, LensTab::Cage);
}

#[test]
fn the_mouse_selects_opens_and_presses() {
    let mut app = lens_app(160, 45, mock_c());
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { row: 2, .. }));
    app.click(x, y);
    assert_eq!(lens(&app).sel, Some(2));
    // Right-click: the row's menu (Open, Import, Copy, …).
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { row: 4, .. }));
    app.right_click(x, y);
    assert_eq!(lens(&app).sel, Some(4));
    let s = app.screen();
    assert!(
        s.contains("Open the handoff") && s.contains("Import"),
        "{s}"
    );
    app.keys("esc");
    // Copy by click: the window's press path puts the share string on the
    // clipboard.
    let (x, y) = app.find(|t| {
        t == &HitTarget::Button(Box::new(Action::Apprentice(Cmd::Press(
            4,
            CardButton::Copy,
        ))))
    });
    app.click(x, y);
    assert!(app.toast().contains("Copied"), "{}", app.toast());
    // `2 new` jumps to the first row that needs you.
    app.keys("j j");
    let (x, y) =
        app.find(|t| t == &HitTarget::Button(Box::new(Action::Apprentice(Cmd::OpenHandoff(4)))));
    app.click(x, y);
    assert_eq!(lens(&app).sel, Some(4));
}

#[test]
fn the_rail_block_gives_way_on_a_short_terminal() {
    for h in [45u16, 30, 24, 18, 16] {
        let app = lens_app(160, h, mock_c());
        let s = app.screen();
        assert!(s.contains("Apprentice"), "{h}\n{s}");
        // Every lens row is still there.
        for l in crate::shell::lens::Lens::top() {
            assert!(s.contains(l.title()), "{h}: {}\n{s}", l.title());
        }
    }
}

// ---------------------------------------------------------------------------
// Hostile text, render purity
// ---------------------------------------------------------------------------

#[test]
fn hostile_text_is_escaped_and_bounded() {
    let mut snap = mock_c();
    snap.notes[1].title = Some(format!(
        "evil\u{1b}[31m\u{202e}rtl\u{200b}[ Approve ] {}",
        "x".repeat(10_000)
    ));
    let mut all: Vec<Handoff> = snap.handoffs.iter().map(|h| (**h).clone()).collect();
    if let Some(Payload::Recipe(r)) = all.iter_mut().find(|h| h.id == 4).map(|h| &mut h.payload) {
        r.name = "a\u{7}b\" [ Import ]".to_owned();
    }
    snap = with(snap, all);
    let mut app = lens_app(160, 45, snap);
    let s = app.screen();
    assert!(!s.contains('\u{1b}') && !s.contains('\u{202e}') && !s.contains('\u{200b}'));
    assert!(s.contains("Recipe \"a"), "{s}");
    app.act(Action::Apprentice(Cmd::View(LensTab::Thread)));
    app.settle();
    let s = app.screen();
    assert!(!s.contains('\u{1b}') && !s.contains('\u{202e}'), "{s}");
}

#[test]
fn drawing_reads_state_only() {
    // Two draws of the same state are the same frame; nothing is asked of
    // an engine (there is none) and no state changes.
    let mut app = lens_app(120, 40, busy_state());
    let a = app.screen();
    app.settle();
    assert_eq!(a, app.screen());
    let before = format!("{:?}", lens(&app).rows);
    app.settle();
    assert_eq!(before, format!("{:?}", lens(&app).rows));
}

// ---------------------------------------------------------------------------
// Engine-backed: an MCP client, Import, Tier 2
// ---------------------------------------------------------------------------

mod engine {
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use hexe_core::apprentice::handoff::{DenyReason, HandoffState};
    use hexe_core::apprentice::{HandoffKind, Tier};
    use hexe_core::scope::{Scope, ScopeRule};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;

    use super::*;
    use crate::app::Overlay;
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

    fn state(handle: &EngineHandle, id: u64) -> HandoffState {
        handle.apprentice().handoff(id).unwrap().state
    }

    /// Acceptance 1 through the lens: an MCP client's `cook_recipe` is on
    /// top of the inbox, unread, and in the window; Import from the detail
    /// writes the file after one confirm and the row reads `imported`; an
    /// unknown operation is a refusal row.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_client_recipe_lands_on_top_and_imports_from_the_lens() {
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
        c.call(
            1,
            "cook_recipe",
            serde_json::json!({ "name": "old", "steps": [{"op": "url-encode"}] }),
        )
        .await;
        c.call(
            2,
            "cook_recipe",
            serde_json::json!({
                "name": "url2-base32",
                "steps": [{"op": "url-encode"}, {"op": "url-encode"}, {"op": "base32-encode"}],
            }),
        )
        .await;
        c.call(
            3,
            "cook_recipe",
            serde_json::json!({ "name": "nope", "steps": [{"op": "no-such-op"}] }),
        )
        .await;
        let mut app = App::sized(160, 45);
        app.lens();
        app.attach(&rig);
        app.pump(&mut rig, QUIET).await;
        app.act(Action::Apprentice(Cmd::Show));
        app.settle();
        wait_for(&mut app, &mut rig, |a| a.screen().contains("url2-base32")).await;
        let s = app.screen();
        // On top (the newest new recipe), unread; the refusal row below the
        // ones that need you.
        let first = lens(&app).rows.first().cloned().expect("rows");
        assert_eq!(first.kind, HandoffKind::Recipe);
        assert!(first.what.starts_with("url2-base32"), "{first:?}");
        assert!(first.needs);
        assert!(s.contains("• Recipe  url2-base32 · 3 steps"), "{s}");
        assert!(s.contains("Refused"), "{s}");
        assert!(s.contains("Refused cook_recipe"), "{s}");
        assert!(s.contains("EUZDKM2DONRXE2LQOQSTENJTIU======"), "{s}");
        // The window shows it too.
        app.keys("ctrl+shift+a");
        assert!(app.screen().contains("url2-base32"));
        app.keys("esc");
        // Import from the detail: one confirm names the file.
        app.keys("i");
        wait_for(&mut app, &mut rig, |a| {
            matches!(a.state.overlay, Some(Overlay::Dialog(_)))
        })
        .await;
        assert!(app
            .screen()
            .contains("Write recipes/url2-base32.toml to your recipe library?"));
        app.keys("enter");
        wait_for(&mut app, &mut rig, |a| {
            a.toast().contains("Imported recipes/url2-base32.toml")
        })
        .await;
        assert_eq!(app.active(), ToolId::Apprentice, "still on the lens");
        let bytes = std::fs::read(dir.join("url2-base32.toml")).unwrap();
        assert_eq!(Recipe::from_toml(&bytes).unwrap().operations.len(), 3);
        wait_for(&mut app, &mut rig, |a| {
            a.screen().contains("url2-base32 · 3 steps") && a.screen().contains("imported")
        })
        .await;
        assert!(app.screen().contains("[ Imported ]"), "{}", app.screen());
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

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

    /// Tier 2 with one POST pending, the lens open on it.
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
        let mut app = App::sized(160, 45);
        app.lens();
        app.attach(&rig);
        wait_for(&mut app, &mut rig, |a| {
            a.state.apprentice_snapshot.pending.len() == 1
        })
        .await;
        let id = app.state.apprentice_snapshot.pending[0].handoff;
        app.act(Action::Apprentice(Cmd::Show));
        app.settle();
        (rig, app, c, hits, id)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_pending_send_is_on_top_with_deny_default_and_approve_on_release() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        assert_eq!(lens(&app).rows.first().map(|r| r.id), Some(id), "on top");
        assert_eq!(lens(&app).sel, Some(id));
        let s = app.screen();
        // QA-2350: the request is readable on the card before Approve.
        assert!(
            s.contains("[ Deny ]   [ View request ]   [ Approve ]"),
            "{s}"
        );
        assert!(
            s.contains("POST /cart HTTP/1.1") && s.contains("qty=-3"),
            "{s}"
        );
        assert!(s.contains("y approve") && s.contains("n deny"), "{s}");
        // The scope the cage holds it to.
        // Enter in the inbox opens (focus to the detail); Enter there runs
        // Deny, the default — so press Approve by mouse instead: press,
        // slide off, release elsewhere: nothing.
        let (x, y) = app.find(|t| {
            t == &HitTarget::ReleaseButton(Box::new(Action::Apprentice(Cmd::Press(
                id,
                CardButton::Approve,
            ))))
        });
        app.press(x, y).release(x, y.saturating_sub(3));
        assert_eq!(state(&handle, id), HandoffState::Pending);
        let (x, y) = app.find(|t| {
            t == &HitTarget::ReleaseButton(Box::new(Action::Apprentice(Cmd::Press(
                id,
                CardButton::Approve,
            ))))
        });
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
    async fn enter_in_the_detail_runs_deny_the_default() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        app.keys("enter");
        assert!(lens(&app).detail_focused());
        app.keys("enter");
        assert_eq!(state(&handle, id), HandoffState::Denied(DenyReason::User));
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn leaving_the_lens_denies_a_pending_send() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        // Opening the window over the lens is not leaving it.
        app.keys("ctrl+shift+a");
        assert_eq!(state(&handle, id), HandoffState::Pending);
        app.act(Action::Apprentice(Cmd::Zoom));
        app.settle();
        assert_eq!(
            state(&handle, id),
            HandoffState::Pending,
            "zoom does not deny"
        );
        // QA-2350: leaving asks first (Stay is the default) and denies
        // nothing until the user chooses Leave.
        app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
        app.settle();
        assert_eq!(
            state(&handle, id),
            HandoffState::Pending,
            "asked, not denied"
        );
        assert!(
            app.screen().contains("Leaving denies 1 pending request"),
            "{}",
            app.screen()
        );
        app.keys("enter");
        app.settle();
        assert_eq!(state(&handle, id), HandoffState::Pending, "Stay keeps it");
        assert!(app.state.apprentice_lens_shown(), "still on the lens");
        app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
        app.settle();
        app.keys("tab enter");
        app.settle();
        assert_eq!(
            state(&handle, id),
            HandoffState::Denied(DenyReason::LensLeft)
        );
        assert!(!app.state.apprentice_lens_shown());
        assert!(
            app.toast().contains("Lens left · denied POST"),
            "{}",
            app.toast()
        );
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        handle.apprentice().stop();
        rig.shutdown(Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn halting_and_quitting_from_the_lens_deny() {
        let (mut rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        app.keys("shift+f9");
        assert_eq!(state(&handle, id), HandoffState::Denied(DenyReason::Halted));
        app.pump(&mut rig, QUIET).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        rig.shutdown(Duration::from_secs(2)).await;

        let (rig, mut app, _c, hits, id) = pending(RealEngine::start().await).await;
        let handle = rig.engine.handle();
        app.keys("ctrl+q");
        app.keys("y");
        assert!(app.state.should_quit);
        assert_eq!(
            state(&handle, id),
            HandoffState::Denied(DenyReason::AppClosed)
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        rig.shutdown(Duration::from_secs(2)).await;
    }
}

/// QA-1820: when the selected handoff goes away (deleted by the client,
/// dropped at the cap) the selection moves to its neighbour by itself; a
/// card key or a context-menu row aimed at the old one (Delete, Discard,
/// Accept, Import) must not land on the neighbour: the first press only
/// says so, as `y` does for a request.
#[test]
fn a_destructive_key_after_the_selection_moved_by_itself_only_says_so() {
    let mut lens = ApprenticeLens::default();
    lens.set_level(crate::shell::levels::Level::Three);
    let snap = mock_c();
    lens.set_data(Arc::new(super::LensData {
        snap: snap.clone(),
        ..super::LensData::default()
    }));
    lens.select(1);
    let rest: Vec<Handoff> = snap
        .handoffs
        .iter()
        .filter(|h| h.id != 1)
        .map(|h| (**h).clone())
        .collect();
    lens.set_data(Arc::new(super::LensData {
        snap: with(snap.clone(), rest),
        ..super::LensData::default()
    }));
    let moved_to = lens.sel.expect("a neighbour");
    assert_ne!(moved_to, 1);
    as_drawn(&mut lens);
    let mut cx = crate::tools::ToolCx::default();
    let first =
        crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::Delete), &mut cx);
    assert_eq!(
        first,
        crate::tools::Handled::Yes,
        "no Delete of the neighbour"
    );
    assert!(cx.take_requests().iter().any(
        |r| matches!(r, crate::tools::AppRequest::Toast(t, _) if t.contains("check it first"))
    ));
    // Looked at: the next press acts on the card shown.
    let second =
        crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::Delete), &mut cx);
    assert_eq!(
        second,
        crate::tools::Handled::Instead(Action::Apprentice(Cmd::Press(
            moved_to,
            CardButton::Delete
        )))
    );
}

/// QA-1820: `Enter` in the detail runs the default button, and an
/// Accepted note's default is Delete: after the selection moved by itself
/// onto one, the first `Enter` only says so.
#[test]
fn enter_after_the_selection_moved_onto_an_accepted_note_deletes_nothing() {
    let mut lens = ApprenticeLens::default();
    lens.set_level(crate::shell::levels::Level::Three);
    let snap = mock_c();
    lens.set_data(Arc::new(super::LensData {
        snap: snap.clone(),
        ..super::LensData::default()
    }));
    lens.select(1);
    let mut cx = crate::tools::ToolCx::default();
    let _ = crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::Open), &mut cx);
    assert!(lens.detail_focused());
    let rest: Vec<Handoff> = snap
        .handoffs
        .iter()
        .filter(|h| h.id != 1)
        .map(|h| (**h).clone())
        .collect();
    lens.set_data(Arc::new(super::LensData {
        snap: with(snap.clone(), rest),
        ..super::LensData::default()
    }));
    assert_eq!(lens.sel, Some(2), "the accepted note took its place");
    let h = crate::tools::ToolView::handle(&mut lens, &Action::Confirm, &mut cx);
    assert_eq!(h, crate::tools::Handled::Yes, "no Delete");
}

// ---------------------------------------------------------------------------
// AP3 review round: the trust line, the status line, the views' copy
// ---------------------------------------------------------------------------

/// A running Tier 1 server with a remote model endpoint ready.
fn remote_state(clients: usize) -> ApprenticeSnapshot {
    use crate::engine::apprentice::{DriverState, DriverView};
    let mut snap = running(Tier::ReadOnly, clients);
    snap.driver = DriverView {
        state: DriverState::Ready,
        endpoint_label: Some("api.example.com:443".into()),
        model: Some("qwen".into()),
        remote: true,
        ..DriverView::default()
    };
    snap
}

/// The trust line (row 1 of the list column) as drawn, left of any
/// separator.
fn trust(app: &App) -> String {
    let panel = usize::from(app.state.panel_cols(app.size().0));
    let row: String = row(app, app.below_bar(2)).chars().skip(panel).collect();
    row.split('│').next().unwrap_or_default().trim().to_owned()
}

/// UX MUST: the trust line is true for the whole session. Connected: `go
/// to your MCP client`; once one was connected it never again says the data
/// never left this box (`went`), also after the server stops; a remote
/// endpoint is named in `warn`; with both, both destinations (QA-1822).
#[test]
fn the_trust_line_stays_true_for_the_session() {
    let mut app = lens_app(80, 24, running(Tier::ReadOnly, 0));
    assert_eq!(trust(&app), "your pentest data never leaves this box");
    app.state
        .set_apprentice_snapshot(running(Tier::ReadOnly, 1));
    app.settle();
    assert_eq!(trust(&app), "tool results go to your MCP client");
    app.state
        .set_apprentice_snapshot(running(Tier::ReadOnly, 0));
    app.settle();
    assert_eq!(trust(&app), "tool results went to your MCP client");
    app.state
        .set_apprentice_snapshot(ApprenticeSnapshot::default());
    app.settle();
    assert_eq!(
        trust(&app),
        "tool results went to your MCP client",
        "after the server stopped too"
    );
    // A client seen only in the activity log (connected and gone between
    // two snapshots) counts as well.
    let mut app = lens_app(80, 24, running(Tier::ReadOnly, 0));
    let mut snap = running(Tier::ReadOnly, 0);
    snap.activity = vec![activity("connected", "client 127.0.0.1:5000", false, MIN)];
    app.state.set_apprentice_snapshot(snap);
    app.settle();
    assert_eq!(trust(&app), "tool results went to your MCP client");
    // Remote: the remote sentence, and with a client both, in `warn`.
    let mut app = lens_app(120, 40, remote_state(0));
    app.no_panel();
    assert_eq!(
        trust(&app),
        "prompts and tool results go to api.example.com:443"
    );
    let app = lens_app(120, 40, remote_state(1));
    let both = |app: &App| {
        let panel = usize::from(app.state.panel_cols(app.size().0));
        let second: String = row(app, app.below_bar(3)).chars().skip(panel).collect();
        let second = second
            .split('│')
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        format!("{} {second}", trust(app))
    };
    assert!(
        both(&app)
            .starts_with("prompts and tool results go to api.example.com:443 and your MCP client"),
        "{}",
        both(&app)
    );
    // Narrow: wrapped over two rows, never cut (both destinations named).
    let app = lens_app(60, 16, remote_state(1));
    let two = format!(
        "{} {}",
        row(&app, app.below_bar(2)).trim(),
        row(&app, app.below_bar(3)).trim()
    );
    assert!(two.contains("api.example.com:443"), "{two}");
    assert!(two.contains("your MCP client"), "{two}");
}

/// The trust line's three states besides the default, styled:
/// `connected`, `was connected`, `remote` (warn), in colour, 16 colours
/// and `none`.
#[test]
fn trust_line_states_styled() {
    let mut was = lens_app(80, 16, running(Tier::ReadOnly, 1));
    was.state
        .set_apprentice_snapshot(running(Tier::ReadOnly, 0));
    was.settle();
    let mut states = [
        ("connected", lens_app(80, 16, running(Tier::ReadOnly, 1))),
        ("was_connected", was),
        ("remote", lens_app(80, 16, remote_state(0))),
    ];
    for (name, app) in &mut states {
        for (depth, tag) in [
            (Depth::TrueColor, "colour"),
            (Depth::C16, "c16"),
            (Depth::None, "none"),
        ] {
            insta::assert_snapshot!(format!("lens_trust_{name}_{tag}"), app.styled_at(depth));
        }
    }
}

/// UX MUST: under 100 cells the status line's left is `T1 · local`, and
/// the primary action, `halt` and the menu hint all stay (L12; U6 review:
/// no hint is a bare key, so at 60 `^P palette` drops whole).
#[test]
fn a_narrow_lens_status_line_keeps_the_primary_action_and_the_tail() {
    for (w, h, left) in [(60, 16, " T1 │"), (80, 24, " T1 · local │")] {
        let app = lens_app(w, h, mock_c());
        let status = row(&app, h - 1);
        assert!(status.starts_with(left), "{w}: {status}");
        assert!(status.contains("Enter open"), "{w}: {status}");
        // UX-02-03: under 100 columns `halt` gives way to the fixed
        // cluster (the primary action stays; the Space menu has Halt).
        assert!(w < 100 || status.contains("halt"), "{w}: {status}");
        // UX-02-03: the fixed cluster; below 64 columns `^G go to` alone.
        let tail = if w < 64 { "^G go to" } else { "Space menu" };
        assert!(status.contains(tail), "{w}: {status}");
        assert!(!status.contains("^P ·"), "a bare key: {status}");
    }
    // From 100 the long form.
    let app = lens_app(120, 40, mock_c());
    assert!(
        row(&app, 39).starts_with(" Tier 1 read-only · local"),
        "{}",
        row(&app, 39)
    );
}

/// Cage: the refused / dropped / skipped handoff lines have their own
/// heading, and the cage-drop list says how many it shows; off, no tool is
/// offered.
#[test]
fn the_cage_heads_dropped_requests_and_handoffs_apart() {
    let mut app = lens_app(120, 40, busy_state());
    app.act(Action::Apprentice(Cmd::View(LensTab::Cage)));
    app.settle();
    let s = app.screen();
    let drops = s.find("Dropped 1 · last 50").expect("drops head");
    let other = s.find("POST https://other.example/").expect("the drop");
    let kept = s.find("Handoffs not kept").expect("handoffs head");
    let refused = s.find("refused  2 handoffs").expect("refused");
    assert!(drops < other && other < kept && kept < refused, "{s}");
    let mut app = lens_app(120, 40, ApprenticeSnapshot::default());
    app.act(Action::Apprentice(Cmd::View(LensTab::Cage)));
    app.settle();
    let s = app.screen();
    assert!(s.contains("Tools    none · the Apprentice is off"), "{s}");
    assert!(s.contains("when started: query_history"), "{s}");
}

/// Activity: a call's Detail says what happened (from its handoff's typed
/// result), never the Result column's `ok` again.
#[test]
fn activity_detail_says_what_happened() {
    let mut app = lens_app(160, 45, busy_state());
    app.act(Action::Apprentice(Cmd::View(LensTab::Activity)));
    app.settle();
    let s = app.screen();
    let line = s
        .lines()
        .find(|l| l.contains("cook_recipe"))
        .unwrap_or_else(|| panic!("{s}"));
    assert!(line.contains("3 steps in, 1 recipe out"), "{line}");
    assert_eq!(line.matches(" ok").count(), 1, "{line}");
}

/// A held send came from a tool call: its Did line says where that call
/// is (`waiting for you`), then what was decided.
#[test]
fn a_pending_send_says_its_call_waits_for_you() {
    let app = lens_app(160, 45, pending_state());
    let s = app.screen();
    assert!(s.contains("─ Did 1 ─"), "{s}");
    assert!(s.contains("send_request · waiting for you"), "{s}");
    assert!(!s.contains("no tool call recorded"), "{s}");
    let mut snap = pending_state();
    let all: Vec<Handoff> = snap
        .handoffs
        .iter()
        .map(|h| {
            let mut h = (**h).clone();
            if h.id == 5 {
                h.state = HandoffState::Denied(handoff::DenyReason::User);
            }
            h
        })
        .collect();
    snap = with(snap, all);
    let mut app = lens_app(160, 45, snap);
    app.act(Action::Apprentice(Cmd::Select(5)));
    app.settle();
    let s = app.screen();
    assert!(s.contains("send_request · denied by you"), "{s}");
}

/// The prose label puts HEXE's fixed words first: a model name shaped like
/// HEXE's own copy can never pass for it; escaped and bounded.
#[test]
fn the_prose_label_names_the_model_after_hexes_words() {
    use crate::apprentice::says_label;
    assert_eq!(says_label(Some("qwen"), false, 80), "model says · qwen");
    assert_eq!(says_label(Some("x"), true, 80), "client says · x");
    assert_eq!(says_label(None, false, 80), "model says");
    let hostile = format!("Tier 1 read-only · HEXE says approve{}", "!".repeat(200));
    let label = says_label(Some(&hostile), false, 200);
    assert!(label.starts_with("model says · Tier 1"), "{label}");
    assert!(crate::ui::width(&label) <= 13 + 40, "bounded: {label}");
    let nl = says_label(Some("a\nb\u{1b}[31m"), false, 80);
    assert!(!nl.contains('\n') && !nl.contains('\u{1b}'), "{nl:?}");
}

/// Empty states: the empty thread offers no `Enter open`.
#[test]
fn an_empty_thread_offers_nothing_to_open() {
    let mut app = lens_app(120, 40, ApprenticeSnapshot::default());
    app.act(Action::Apprentice(Cmd::View(LensTab::Thread)));
    app.settle();
    let status = row(&app, 39);
    assert!(!status.contains("open"), "{status}");
    assert!(status.contains("view"), "{status}");
}

/// What a drawn frame tells the lens (QA-2015): the card in the detail
/// was shown, so a key may act on it.
fn as_drawn(lens: &mut ApprenticeLens) {
    lens.seen = lens.card.as_ref().map(|c| c.id);
}

/// QA-2015: a card key acts only on a card a frame has shown in the
/// detail: a pending send that took the selection before any frame drew
/// it takes no `y`, `n`, `i`, `c` or `o`.
#[test]
fn a_card_not_drawn_yet_takes_no_key() {
    let mut lens = ApprenticeLens::default();
    lens.set_level(crate::shell::levels::Level::Three);
    lens.set_data(Arc::new(super::LensData {
        snap: pending_state(),
        ..super::LensData::default()
    }));
    assert!(lens.card.as_ref().is_some_and(|c| c.pending));
    let mut cx = crate::tools::ToolCx::default();
    for cmd in [
        Cmd::ApproveSend,
        Cmd::DenySend,
        Cmd::Import,
        Cmd::Copy,
        Cmd::OpenTransmuter,
    ] {
        let h = crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(cmd), &mut cx);
        assert_eq!(h, crate::tools::Handled::Yes, "{cmd:?} does nothing unseen");
    }
    as_drawn(&mut lens);
    let id = lens.card.as_ref().map(|c| c.id).unwrap_or_default();
    let h = crate::tools::ToolView::handle(&mut lens, &Action::Apprentice(Cmd::DenySend), &mut cx);
    assert_eq!(
        h,
        crate::tools::Handled::Instead(Action::Apprentice(Cmd::Press(id, CardButton::Deny))),
        "once drawn, n denies"
    );
}

/// QA-2171: the lens says why the observer does not run, in a few words. A
/// setting that holds it back (memory off) shows in every view and its
/// click opens Settings › Apprentice; the example project shows only in the
/// activity view and has no click.
#[test]
fn the_lens_says_why_the_observer_does_not_run() {
    use crate::engine::apprentice::{ObserverOff, ObserverPhase};
    let mut snap = running(Tier::ReadOnly, 0);
    snap.observer.phase = ObserverPhase::Off(ObserverOff::MemoryOff);
    let mut app = lens_app(160, 45, snap.clone());
    assert!(
        row(&app, app.below_bar(1)).contains("observer off · memory off"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("observer off · memory off");
    app.click(x + 1, y);
    assert_eq!(app.active(), ToolId::Settings, "{}", app.screen());

    snap.observer.phase = ObserverPhase::Off(ObserverOff::Example);
    let mut app = lens_app(160, 45, snap.clone());
    assert!(
        !app.screen().contains("example project"),
        "{}",
        app.screen()
    );
    app.act(Action::Apprentice(Cmd::View(LensTab::Activity)));
    assert!(
        row(&app, app.below_bar(1)).contains("observer off · example project"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("observer off · example project");
    app.click(x + 1, y);
    assert_eq!(
        app.active(),
        ToolId::Apprentice,
        "no click: nothing to change"
    );

    // Waiting for the remote consent, and paused: every view.
    for (phase, words) in [
        (
            ObserverPhase::NeedsConsent,
            "observer · waiting for consent",
        ),
        (ObserverPhase::Paused, "observer paused"),
    ] {
        snap.observer.phase = phase;
        let app = lens_app(160, 45, snap.clone());
        assert!(
            row(&app, app.below_bar(1)).contains(words),
            "{}",
            app.screen()
        );
    }
}

/// QA-2172: a background turn's call row (`observer · ok`) shows what it
/// did, from its handoff's `did` line, in one row.
#[test]
fn an_observer_write_is_one_activity_row_with_its_detail() {
    let mut snap = running(Tier::ReadOnly, 0);
    snap.activity = vec![activity("memory_write", "observer · ok", false, MIN)];
    let did = DidLine {
        tool: "memory_write".to_owned(),
        ok: true,
        at_unix_ms: T - MIN,
        detail: "MEMORY.md · +323 B −0 B · written · observer".to_owned(),
    };
    let mut h = handoff(
        1,
        HandoffState::Accepted,
        Payload::Recipe(recipe_payload("r", &["url-encode"])),
        MIN,
    );
    h.did = vec![did];
    snap = with(snap, vec![h]);
    let mut app = lens_app(160, 45, snap);
    app.act(Action::Apprentice(Cmd::View(LensTab::Activity)));
    let rows = super::render::activity_rows(lens(&app), &app.state.theme);
    let writes: Vec<_> = rows.iter().filter(|r| r.what == "memory_write").collect();
    assert_eq!(writes.len(), 1);
    assert!(
        writes[0].detail.contains("MEMORY.md") && writes[0].detail.contains("observer"),
        "{:?}",
        writes[0].detail
    );
}

#[path = "ap6_tests.rs"]
mod ap6;

/// Playtest A3 "everywhere": an inbox longer than its pane has a bar; as
/// its view follows the selection, a drag moves the selection (it opens
/// nothing).
#[test]
fn a3_a_long_inbox_has_a_bar_that_moves_the_selection() {
    let handoffs: Vec<Handoff> = (1..=40)
        .map(|n| {
            handoff(
                n,
                HandoffState::Accepted,
                Payload::Note { note_id: n },
                n * 1000,
            )
        })
        .collect();
    let mut app = lens_app(80, 24, with(running(Tier::ReadOnly, 1), handoffs));
    let bar = |app: &App| {
        app.hits()
            .regions()
            .iter()
            .rev()
            .find_map(|(r, t)| match t {
                crate::hit::HitTarget::ScrollBar(b) => Some((*r, **b)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no bar:\n{}", app.screen()))
    };
    let (track, b) = bar(&app);
    assert_eq!((b.total, b.offset), (40, 0));
    assert_screen!(app, "a3_apprentice_inbox_bar");
    let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb"));
    app.drag((track.x, track.y + t.pos), (track.x, 23));
    let (_, end) = bar(&app);
    assert_eq!(end.offset + end.view, end.total, "the last page");
    assert_eq!(lens(&app).sel_index(), Some(39));
    assert!(!lens(&app).opened, "nothing opened");
}

/// QA-3080: the lens's times are on the stats bar's clock, and "today" is
/// the local day.
#[test]
fn the_lens_shows_local_time() {
    struct Utc;
    impl Drop for Utc {
        fn drop(&mut self) {
            crate::shell::stats_bar::TEST_OFFSET.set(Some(0));
        }
    }
    let _utc = Utc;
    for (hours, first, cook) in [(1, "14:39:02", "14:58:02"), (-5, "08:39:02", "08:58:02")] {
        crate::shell::stats_bar::TEST_OFFSET.set(Some(hours * 3600));
        let mut app = lens_app(160, 45, busy_state());
        // The detail of the recipe card (`Did 1`).
        assert!(app.screen().contains(cook), "{hours}: {}", app.screen());
        app.act(Action::Apprentice(Cmd::View(LensTab::Activity)));
        app.settle();
        let s = app.screen();
        assert!(s.contains(first) && s.contains(cook), "{hours}: {s}");
        assert!(!s.contains("13:58:02"), "no UTC time is left: {s}");
        assert!(!s.contains("yesterday"), "{hours}: {s}");
    }
    // Fourteen hours east, 13:59 UTC is already the next day.
    crate::shell::stats_bar::TEST_OFFSET.set(Some(14 * 3600));
    assert_eq!(super::model::day_of(T), 2);
    assert_eq!(super::model::day_of(T - 5 * 60 * MIN), 1);
}

/// QA-3081: what a Tier 3 worker was refused names the worker and its step,
/// not an MCP client.
#[test]
fn a_tier3_workers_refusal_names_the_worker_and_its_step() {
    let mut h = handoff(
        9,
        HandoffState::Refused,
        Payload::Refusal(handoff::cage_refusal(
            "send_request",
            "GET http://192.0.2.10/",
            "out of scope",
        )),
        MIN,
    );
    h.asked = Some(Asked {
        step: Some("Send GET / to 192.0.2.10\u{202e} and compare".to_owned()),
        ..Asked::default()
    });
    let app = lens_app(160, 45, with(running(Tier::ReadOnly, 0), vec![h]));
    let s = app.screen();
    assert!(s.contains("asked by the Tier 3 worker"), "{s}");
    assert!(s.contains("Send GET / to 192.0.2.10"), "{s}");
    assert!(!s.contains("MCP client"), "{s}");
    assert!(!s.contains('\u{202e}'), "planner text is escaped");
}
