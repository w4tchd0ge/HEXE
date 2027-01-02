//! Eye-candy scenes: each effect's trigger in the real app (the testkit
//! driver, the clock stepped at 30 fps). The tests run every scene with
//! eye candy off and on: on, the effect starts and the last frame equals
//! the frame drawn off; off, nothing starts and the loop never wakes for
//! it. With `HEXE_EYECANDY_FRAMES=<dir>`, the ignored
//! `record_eyecandy_frames` writes each scene's frames as JSON for
//! `scripts/eyecandy-gif.py`.

use std::time::Duration;

use ratatui::layout::Rect;

use super::motion::Thing;
use super::Kind;
use crate::action::Action;
use crate::shell::lens::Lens;
use crate::shell::quick_menu::{QuickKind, ShellCmd};
use crate::testkit::capture::fake::{self, History};
use crate::testkit::capture::shell as cap;
use crate::testkit::recorder::{Recorder, FRAME_MS};
use crate::testkit::{notices, App};
use crate::toast::ToastLevel;
use crate::tools::ToolId;

/// One scene: how to set it up, what triggers the effect, where to look.
pub struct Scene {
    /// File name stem (`NN-<effect>`).
    pub name: &'static str,
    /// One line for `INDEX.md`.
    pub about: &'static str,
    /// The effect it shows (`None`: several).
    pub kind: Option<Kind>,
    /// The thing whose motion it shows.
    pub thing: Option<Thing>,
    /// Terminal size.
    pub size: (u16, u16),
    /// The region the GIF shows (`None`: the whole screen).
    pub crop: Option<Rect>,
    /// Sets the app up (eye candy already configured).
    pub setup: fn(&mut App),
    /// The trigger, run after a short pre-roll; may record frames itself.
    pub trigger: fn(&mut App, &mut Recorder),
    /// Milliseconds recorded after the trigger.
    pub after_ms: u64,
}

/// The app at `size`, eye candy `on`, set up by `setup`, its effects run
/// out.
pub fn app(scene: &Scene, on: bool) -> App {
    let (w, h) = scene.size;
    let mut app = App::sized(w, h);
    app.state.eyecandy.configure(on, false);
    (scene.setup)(&mut app);
    settle(&mut app);
    app
}

/// Lets every live effect run out (2 s of frames).
pub fn settle(app: &mut App) {
    for _ in 0..60 {
        app.tick(FRAME_MS);
    }
}

/// Traffic over the shop session less its newest `less` rows.
fn traffic_less(app: &mut App, less: usize) {
    let mut rows = fake::shop_rows();
    rows.truncate(rows.len().saturating_sub(less));
    let h = History::new(rows);
    cap::show(app, &h, |h| cap::selected(h, 3));
    app.notice(notices::running("127.0.0.1:8080"));
}

fn traffic(app: &mut App) {
    traffic_less(app, 0);
}

fn traffic_but_newest(app: &mut App) {
    traffic_less(app, 2);
}

/// Two proxied requests arrive, one after the other.
fn new_row_trigger(app: &mut App, rec: &mut Recorder) {
    let all = fake::shop_rows();
    for less in [1, 0] {
        let mut rows = all.clone();
        rows.truncate(rows.len() - less);
        let h = History::new(rows);
        app.state.proxy.history = Some(h.len());
        app.install(Box::new(cap::selected(&h, 3)));
        app.settle();
        rec.frame(app);
        if less == 1 {
            rec.run_ms(app, 600);
        }
    }
}

/// Signals over its sample hits.
fn oracle(app: &mut App) {
    let view = crate::tools::signals::tests::eyecandy(false);
    app.state.oast = view.oracle.health.clone();
    app.install(Box::new(view));
    app.act(Lens::Signals.opens());
    app.state.active = ToolId::Oast.tab();
    app.state.dirty = true;
    app.settle();
}

/// A new interaction reaches Oracle.
fn oracle_trigger(app: &mut App, _: &mut Recorder) {
    app.state.oast_unseen += 1;
    app.install(Box::new(crate::tools::signals::tests::eyecandy(true)));
    app.settle();
}

/// A toast that lasts 1.5 s.
fn toast_trigger(app: &mut App, _: &mut Recorder) {
    app.state
        .toast("Saved the project · shop", ToastLevel::Success);
    let until = app.now() + Duration::from_millis(1_500);
    if let Some(t) = app.state.toast.as_mut() {
        t.expires = until;
    }
    app.state.dirty = true;
    app.settle();
}

/// Focus moves to the next pane, then back.
fn focus_trigger(app: &mut App, rec: &mut Recorder) {
    app.act(Action::FocusNext);
    rec.frame(app);
    rec.run_ms(app, 700);
    app.act(Action::FocusPrev);
}

/// Traffic → Map, then back.
fn lens_trigger(app: &mut App, rec: &mut Recorder) {
    app.act(Action::GoLens(Lens::Map));
    rec.frame(app);
    rec.run_ms(app, 700);
    app.act(Action::GoLens(Lens::Traffic));
}

/// Intercept holds a request, then a second one.
fn held_trigger(app: &mut App, rec: &mut Recorder) {
    app.notice(notices::intercept(true, 1));
    rec.frame(app);
    rec.run_ms(app, 700);
    app.notice(notices::intercept(true, 2));
}

/// A finding comes in, and 200 ms later two more at once (no second light:
/// [`super::GLINT_GAP`]).
fn finding_trigger(app: &mut App, rec: &mut Recorder) {
    finding(app, 1);
    rec.frame(app);
    rec.run_ms(app, 200);
    finding(app, 2);
}

/// `n` more findings are booked, all unseen.
fn finding(app: &mut App, n: usize) {
    let (all, new, seq) = {
        let s = &app.state.stats.shown;
        (s.findings + n, s.unseen + n, s.newest_seq + n as u64)
    };
    app.state.stats.set_findings(all, new, seq);
    app.state.dirty = true;
    app.settle();
}

/// The side-by-side sequence: a new row, a toast, a focus change and a
/// lens switch.
fn sequence_trigger(app: &mut App, rec: &mut Recorder) {
    new_row_trigger(app, rec);
    rec.run_ms(app, 500);
    toast_trigger(app, rec);
    rec.frame(app);
    rec.run_ms(app, 600);
    focus_trigger(app, rec);
    rec.frame(app);
    rec.run_ms(app, 500);
    lens_trigger(app, rec);
}

/// `cmd`, then again 900 ms later: something opens and closes, or the
/// other way round.
fn twice(app: &mut App, rec: &mut Recorder, cmd: ShellCmd) {
    let press = |app: &mut App| {
        app.act(Action::Shell(cmd));
        // The panel's toast has a scene of its own.
        app.state.toast = None;
        app.state.dirty = true;
        app.settle();
    };
    press(app);
    rec.frame(app);
    rec.run_ms(app, 900);
    press(app);
}

fn panel_trigger(app: &mut App, rec: &mut Recorder) {
    twice(app, rec, ShellCmd::RailToggle);
}

fn go_menu_trigger(app: &mut App, rec: &mut Recorder) {
    twice(app, rec, ShellCmd::GoMenu);
}

fn mode_menu_trigger(app: &mut App, rec: &mut Recorder) {
    twice(app, rec, ShellCmd::ModeMenu);
}

fn space_menu_trigger(app: &mut App, rec: &mut Recorder) {
    twice(app, rec, ShellCmd::SpaceMenu);
}

/// Traffic with three requests tagged, `less` of them not yet.
fn tagged_rows(less: usize) -> History {
    let mut rows = fake::shop_rows();
    for i in [11, 8, 4].into_iter().skip(less) {
        rows[i].tags = vec!["pdf generator".to_owned()];
    }
    History::new(rows)
}

fn show_tagged(app: &mut App, less: usize) {
    cap::show(app, &tagged_rows(less), |h| cap::selected(h, 11));
    app.notice(notices::running("127.0.0.1:8080"));
}

fn tag_setup(app: &mut App) {
    show_tagged(app, 1);
}

fn tags_setup(app: &mut App) {
    show_tagged(app, 3);
}

/// Requests `rows` get the tag.
fn tag(app: &mut App, rows: &[usize], less: usize) {
    let all = fake::shop_rows();
    let ids = rows.iter().map(|i| all[*i].id).collect();
    let now = app.now();
    app.state.eyecandy.tagged = Some((ids, "pdf generator".to_owned(), now));
    cap::show(app, &tagged_rows(less), |h| cap::selected(h, 11));
}

fn tag_trigger(app: &mut App, _: &mut Recorder) {
    tag(app, &[11], 0);
}

fn tag_many_trigger(app: &mut App, _: &mut Recorder) {
    tag(app, &[11, 8, 4], 0);
}

/// The tag is clicked in the left panel.
fn tag_found_trigger(app: &mut App, _: &mut Recorder) {
    cap::show(app, &tagged_rows(0), |h| {
        let mut p = cap::selected(h, 11);
        let pick = crate::tags::TagCmd::Pick("pdf generator".into());
        h.act(&mut p, Action::Tag(pick));
        p
    });
}

/// The tags window opens, and closes 900 ms later.
fn tags_window_trigger(app: &mut App, rec: &mut Recorder) {
    let id = fake::shop_rows()[11].id;
    let target = crate::tags::TagTarget::rows(vec![id]);
    let mut d = crate::entity_edit::EditDialog::for_rows(target);
    d.rows_landed(&[(id, Vec::new())]);
    app.state.overlay = Some(crate::app::Overlay::EntityEdit(Box::new(d)));
    app.state.dirty = true;
    app.settle();
    rec.frame(app);
    rec.run_ms(app, 900);
    app.state.overlay = None;
    app.state.dirty = true;
    app.settle();
}

/// The bottom `rows` rows of a `w`×`h` screen.
const fn bottom(w: u16, h: u16, rows: u16) -> Option<Rect> {
    Some(Rect::new(0, h - rows, w, rows))
}

/// The top `rows` rows of a `w`-wide screen.
const fn top(w: u16, rows: u16) -> Option<Rect> {
    Some(Rect::new(0, 0, w, rows))
}

/// Every scene, in GIF order.
pub const SCENES: [Scene; 16] = [
    Scene {
        name: "02-new-row",
        about: "New Traffic row: fades from the accent to its normal colours (400 ms), twice",
        kind: Some(Kind::NewRow),
        thing: None,
        size: (120, 40),
        crop: Some(Rect::new(0, 0, 120, 16)),
        setup: traffic_but_newest,
        trigger: new_row_trigger,
        after_ms: 900,
    },
    Scene {
        name: "03-oracle-hit",
        about: "New Oracle hit: the row and the rail's Signals badge pulse (400 ms)",
        kind: Some(Kind::Signal),
        thing: None,
        size: (160, 40),
        crop: Some(Rect::new(0, 0, 160, 14)),
        setup: oracle,
        trigger: oracle_trigger,
        after_ms: 1_000,
    },
    Scene {
        name: "04-toast",
        about: "Toast: sweeps in from the right (250 ms), fades out before it expires (300 ms)",
        kind: Some(Kind::ToastIn),
        thing: None,
        size: (120, 40),
        crop: bottom(120, 40, 4),
        setup: traffic,
        trigger: toast_trigger,
        after_ms: 2_000,
    },
    Scene {
        name: "05-focus",
        about: "Focus change: the newly focused pane's rule sweeps in (300 ms), there and back",
        kind: Some(Kind::Focus),
        thing: None,
        size: (120, 40),
        crop: Some(Rect::new(0, 0, 120, 20)),
        setup: traffic,
        trigger: focus_trigger,
        after_ms: 900,
    },
    Scene {
        name: "06-lens-switch",
        about:
            "Lens switch: the new view sweeps in from the left (250 ms), Traffic to Map and back",
        kind: Some(Kind::LensSwitch),
        thing: None,
        size: (120, 40),
        crop: None,
        setup: traffic,
        trigger: lens_trigger,
        after_ms: 900,
    },
    Scene {
        name: "07-held",
        about: "Intercept held a request: the Held badges pulse (400 ms), twice",
        kind: Some(Kind::Held),
        thing: None,
        size: (160, 40),
        crop: top(160, 12),
        setup: traffic,
        trigger: held_trigger,
        after_ms: 900,
    },
    Scene {
        name: "08-off-vs-on",
        about: "Off (left) and on (right): a new row, a toast, a focus change and a lens switch",
        kind: None,
        thing: None,
        size: (120, 40),
        crop: None,
        setup: traffic_but_newest,
        trigger: sequence_trigger,
        after_ms: 900,
    },
    Scene {
        name: "09-glint",
        about: "New finding: a light runs along the top bar's lower edge to the count (400 ms)",
        kind: Some(Kind::Glint),
        thing: None,
        size: (160, 40),
        crop: top(160, 8),
        setup: traffic,
        trigger: finding_trigger,
        after_ms: 1_200,
    },
    Scene {
        name: "10-panel",
        about: "The left panel collapses and comes back: it slides, the view beside it gives way (320 ms)",
        kind: None,
        thing: Some(Thing::Panel),
        size: (150, 42),
        crop: None,
        setup: cap::traffic,
        trigger: panel_trigger,
        after_ms: 900,
    },
    Scene {
        name: "11-go-menu",
        about: "The go menu opens and closes: it rolls down from its top edge (220 ms)",
        kind: None,
        thing: Some(Thing::Menu(QuickKind::Go)),
        size: (150, 42),
        crop: None,
        setup: cap::traffic,
        trigger: go_menu_trigger,
        after_ms: 900,
    },
    Scene {
        name: "12-mode-menu",
        about: "The mode menu opens and closes: it rolls down from its top edge (220 ms)",
        kind: None,
        thing: Some(Thing::Menu(QuickKind::Mode)),
        size: (150, 42),
        crop: None,
        setup: cap::traffic,
        trigger: mode_menu_trigger,
        after_ms: 900,
    },
    Scene {
        name: "13-space-menu",
        about: "The Space menu opens and closes: it rolls up from the status line (220 ms)",
        kind: None,
        thing: Some(Thing::Menu(QuickKind::Space)),
        size: (150, 42),
        crop: None,
        setup: cap::traffic,
        trigger: space_menu_trigger,
        after_ms: 900,
    },
    Scene {
        name: "14-tag",
        about: "A tag is added: it is stamped on the row and the exchange's line, its entry on the left pulses (300 ms)",
        kind: Some(Kind::TagStamp),
        thing: None,
        size: (160, 42),
        crop: top(160, 24),
        setup: tag_setup,
        trigger: tag_trigger,
        after_ms: 900,
    },
    Scene {
        name: "15-tag-many",
        about: "Three requests are tagged at once: their tags glow together (300 ms)",
        kind: Some(Kind::TagFound),
        thing: None,
        size: (160, 42),
        crop: top(160, 24),
        setup: tags_setup,
        trigger: tag_many_trigger,
        after_ms: 900,
    },
    Scene {
        name: "16-tag-found",
        about: "A tag is clicked in the left panel: the rows it finds glow (300 ms)",
        kind: Some(Kind::TagFound),
        thing: None,
        size: (160, 42),
        crop: top(160, 24),
        setup: tag_setup,
        trigger: tag_found_trigger,
        after_ms: 900,
    },
    Scene {
        name: "17-tags-window",
        about: "The tags window opens and closes: it rolls down from its top edge (220 ms)",
        kind: None,
        thing: Some(Thing::Entry),
        size: (160, 42),
        crop: top(160, 24),
        setup: cap::traffic,
        trigger: tags_window_trigger,
        after_ms: 900,
    },
];

/// Plays `scene` with eye candy `on`: 400 ms of pre-roll, the trigger,
/// then `after_ms`, every frame recorded.
pub fn play(scene: &Scene, on: bool) -> (App, Recorder) {
    let mut app = app(scene, on);
    let (w, h) = scene.size;
    let crop = scene.crop.unwrap_or(Rect::new(0, 0, w, h));
    let step = if scene.thing.is_some() { 20 } else { FRAME_MS };
    let mut rec = Recorder::new(&app, crop).every(step);
    rec.frame(&app);
    rec.run_ms(&mut app, 400);
    (scene.trigger)(&mut app, &mut rec);
    rec.frame(&app);
    rec.run_ms(&mut app, scene.after_ms);
    (app, rec)
}

/// Every scene, off and on: on, its effect started and the last frame is
/// the frame drawn off; off, no effect started and none is alive.
#[test]
fn scenes_end_on_the_plain_frame_and_fire_only_when_on() {
    for scene in &SCENES {
        let (off, rec_off) = play(scene, false);
        assert!(off.state.eyecandy.live().is_empty(), "{}", scene.name);
        assert_eq!(off.state.eyecandy.deadline(), None, "{}", scene.name);
        let (on, rec_on) = play(scene, true);
        assert_eq!(rec_off.len(), rec_on.len(), "{}", scene.name);
        assert_eq!(on.state.eyecandy.live(), [], "{}: all over", scene.name);
        assert!(on.state.eyecandy.moving().is_empty(), "{}", scene.name);
        assert_eq!(on.state.eyecandy.deadline(), None, "{}", scene.name);
        assert_eq!(off.buffer(), on.buffer(), "{}: the plain frame", scene.name);
    }
}

/// Each scene's trigger starts its effect (eye candy on) and nothing
/// (off).
#[test]
fn each_trigger_starts_its_effect() {
    for scene in SCENES.iter().filter(|s| s.kind.is_some()) {
        let kind = scene.kind;
        for on in [false, true] {
            let mut app = app(scene, on);
            let mut rec = Recorder::new(&app, Rect::new(0, 0, 1, 1));
            let mut seen = Vec::new();
            // Watch every frame the trigger draws.
            (scene.trigger)(&mut app, &mut rec);
            seen.extend(app.state.eyecandy.live().iter().map(|l| l.kind));
            for _ in 0..3 {
                app.tick(FRAME_MS);
                seen.extend(app.state.eyecandy.live().iter().map(|l| l.kind));
            }
            let fired = seen.iter().any(|k| Some(*k) == kind);
            assert_eq!(fired, on, "{} (on: {on}): {seen:?}", scene.name);
            if on {
                assert!(
                    app.state.eyecandy.deadline().is_some(),
                    "{}: the loop wakes for frames",
                    scene.name
                );
            } else {
                assert!(seen.is_empty(), "{}", scene.name);
            }
        }
    }
}

/// Each scene of a motion moves its thing, both ways (eye candy on), and
/// nothing with it off.
#[test]
fn each_motion_scene_moves_its_thing_both_ways() {
    for thing in Thing::ALL {
        let scene = SCENES.iter().find(|s| s.thing == Some(thing));
        let Some(scene) = scene else {
            panic!("no scene for {thing:?}");
        };
        for on in [false, true] {
            let mut app = app(scene, on);
            let mut rec = Recorder::new(&app, Rect::new(0, 0, 1, 1));
            let moves = |app: &App| -> Vec<(Thing, bool)> {
                let moving = app.state.eyecandy.moving();
                moving.iter().map(|m| (m.thing, m.open)).collect()
            };
            let first_opens = thing != Thing::Panel;
            // The first half, by hand; then the whole trigger.
            (scene.trigger)(&mut app, &mut rec);
            let want: Vec<_> = on.then_some((thing, !first_opens)).into_iter().collect();
            assert_eq!(moves(&app), want, "{} (on: {on})", scene.name);
            settle(&mut app);
            assert!(moves(&app).is_empty(), "{}", scene.name);
            assert_eq!(app.state.eyecandy.deadline(), None, "{}", scene.name);
        }
    }
}

/// Idle cost in the app: with eye candy on and nothing new, the loop is
/// never woken for a frame.
#[test]
fn an_idle_app_with_eye_candy_on_schedules_nothing() {
    let mut app = app(&SCENES[0], true);
    assert_eq!(app.state.eyecandy.deadline(), None);
    let draws = app.draws();
    for _ in 0..30 {
        app.tick(FRAME_MS);
    }
    assert_eq!(app.draws(), draws, "no frames drawn while idle");
}

/// A flood of proxied traffic: rows arriving every frame start at most
/// one fade per [`super::ROW_GAP`].
#[test]
fn a_flood_of_rows_is_coalesced() {
    let mut app = app(&SCENES[0], true);
    let all = fake::shop_rows();
    let mut fades = 0;
    for n in 5..all.len() {
        let mut rows = all.clone();
        rows.truncate(n);
        let h = History::new(rows);
        app.state.proxy.history = Some(h.len());
        app.install(Box::new(cap::selected(&h, 0)));
        fades += app
            .state
            .eyecandy
            .live()
            .iter()
            .filter(|l| l.kind == Kind::NewRow && l.start == app.now())
            .count();
        app.tick(10);
    }
    let rows = all.len() - 5;
    assert!(fades >= 1, "the newest row fades");
    assert!(fades * 2 < rows + 1, "{fades} fades for {rows} rows");
}

/// F15: findings that pour in light the bar once per [`super::GLINT_GAP`],
/// and a book that was only loaded (nothing unseen) not at all.
#[test]
fn findings_glint_at_most_once_in_two_seconds() {
    let mut app = app(&SCENES[0], true);
    app.state.stats.set_findings(12, 0, 12);
    app.state.dirty = true;
    app.settle();
    assert_eq!(app.state.eyecandy.live(), [], "a loaded book is no news");
    let mut starts = Vec::new();
    for _ in 0..500 {
        finding(&mut app, 3);
        for l in app.state.eyecandy.live() {
            if l.kind == Kind::Glint && starts.last() != Some(&l.start) {
                starts.push(l.start);
            }
        }
        app.tick(10);
    }
    assert_eq!(starts.len(), 3, "at 0, 2 and 4 seconds");
    assert!(starts.windows(2).all(|w| w[1] - w[0] >= super::GLINT_GAP));
}

fn scene(name: &str) -> &'static Scene {
    let found = SCENES.iter().find(|s| s.name == name);
    found.unwrap_or_else(|| panic!("no scene {name}"))
}

fn kinds(app: &App) -> Vec<Kind> {
    app.state.eyecandy.live().iter().map(|l| l.kind).collect()
}

/// What plays from now on, in order (the panel's counts may land a frame or
/// two after the rows).
fn played(app: &mut App) -> Vec<Kind> {
    let mut seen = kinds(app);
    for _ in 0..60 {
        app.tick(FRAME_MS);
        for k in kinds(app) {
            if !seen.contains(&k) {
                seen.push(k);
            }
        }
    }
    seen
}

/// TAGS: one request is stamped and its entry on the left pulses; several
/// share one effect; traffic that comes in later plays none of it again.
#[test]
fn a_new_tag_plays_once_and_traffic_never_replays_it() {
    let mut rec = Recorder::new(&app(scene("14-tag"), true), Rect::new(0, 0, 1, 1));
    let mut one = app(scene("14-tag"), true);
    tag_trigger(&mut one, &mut rec);
    assert_eq!(
        played(&mut one),
        [Kind::TagStamp, Kind::TagEntry],
        "{}",
        one.screen()
    );
    let mut many = app(scene("15-tag-many"), true);
    tag_many_trigger(&mut many, &mut rec);
    assert_eq!(played(&mut many), [Kind::TagFound, Kind::TagEntry]);
    let mut found = app(scene("16-tag-found"), true);
    tag_found_trigger(&mut found, &mut rec);
    assert_eq!(kinds(&found), [Kind::TagFound]);
    assert_eq!(found.state.eyecandy.live()[0].targets.len(), 3);
    for app in [&mut one, &mut many, &mut found] {
        settle(app);
        app.state.proxy.history = Some(app.state.proxy.history.unwrap_or(0) + 1);
        app.state.dirty = true;
        app.settle();
        assert!(!kinds(app)
            .iter()
            .any(|k| k.duration() == Kind::TagStamp.duration()));
    }
}

/// The tags window closes and its tag lands: the list's column headings stand
/// as they are in every frame (they used to sweep in, as after any overlay).
#[test]
fn adding_a_tag_leaves_the_column_headings_alone() {
    // The heading row in every frame from the moment `overlay` is gone.
    let headings = |on: bool, entry: bool| {
        let mut app = app(scene("14-tag"), on);
        let id = fake::shop_rows()[11].id;
        let target = crate::tags::TagTarget::rows(vec![id]);
        app.state.overlay = Some(if entry {
            let mut d = crate::entity_edit::EditDialog::for_rows(target);
            d.rows_landed(&[(id, Vec::new())]);
            crate::app::Overlay::EntityEdit(Box::new(d))
        } else {
            crate::app::Overlay::Dialog(crate::dialog::Dialog::confirm(
                ToolId::Proxy,
                "Delete history item?",
                vec!["#6 GET /echo".to_owned()],
                String::new(),
                "Delete",
                true,
            ))
        });
        app.state.dirty = true;
        settle(&mut app);
        app.state.overlay = None;
        tag(&mut app, &[11], 0);
        let screen = app.screen();
        let y = screen.lines().position(|l| l.contains("Status│"));
        let y = u16::try_from(y.expect("a heading row")).expect("on screen");
        let mut frames = Vec::new();
        for _ in 0..40 {
            let buf = app.buffer();
            let row: Vec<_> = (0..buf.area.width).map(|x| buf[(x, y)].clone()).collect();
            frames.push(row);
            app.tick(FRAME_MS);
        }
        frames
    };
    let plain = headings(false, true);
    assert_eq!(headings(true, true), plain);
    // The control: another overlay still hands the focus back with a sweep.
    assert_ne!(headings(true, false), plain);
}

/// The note and rename windows move as the tags window does; the delete step
/// of a tag, a note's two questions and a confirm dialog stand still, coming
/// and going (user decision 2026-12-30).
#[test]
fn only_windows_to_type_in_move() {
    use crate::app::Overlay;
    use crate::entity_edit::EditDialog;
    let moves = |make: &dyn Fn() -> Overlay, turn: bool| {
        let mut app = app(scene("17-tags-window"), true);
        let mut seen = Vec::new();
        let mut show = |app: &mut App, o: Option<Overlay>| {
            app.state.overlay = o;
            app.state.dirty = true;
            app.settle();
            let moving = app.state.eyecandy.moving();
            seen.push(moving.iter().any(|m| m.thing == Thing::Entry));
            settle(app);
        };
        show(&mut app, Some(make()));
        if turn {
            // The question opens in the window and is answered with Cancel.
            for asks in [true, false] {
                let mut o = app.state.overlay.take();
                if let Some(Overlay::EntityEdit(d)) = &mut o {
                    if d.kind == crate::entity_edit::EditKind::Note {
                        d.confirm_discard = asks;
                    } else {
                        d.confirm_clear = asks;
                    }
                }
                show(&mut app, o);
            }
        }
        show(&mut app, None);
        seen
    };
    let name = |delete| {
        move || Overlay::EntityEdit(Box::new(EditDialog::for_name("pdf generator", delete)))
    };
    assert_eq!(moves(&name(false), false), [true, true], "rename");
    assert_eq!(moves(&name(false), true), [true, false, false, true]);
    assert_eq!(moves(&name(true), false), [false, false], "delete");
    let note = || {
        let target = crate::tags::TagTarget::rows(vec![fake::shop_rows()[11].id]);
        Overlay::EntityEdit(Box::new(EditDialog::for_row_note(target, "a")))
    };
    assert_eq!(moves(&note, false), [true, true], "note");
    assert_eq!(moves(&note, true), [true, false, false, true]);
    let confirm = || {
        Overlay::Dialog(crate::dialog::Dialog::confirm(
            ToolId::Proxy,
            "Delete history item?",
            vec!["#6 GET /echo".to_owned()],
            String::new(),
            "Delete",
            true,
        ))
    };
    assert_eq!(moves(&confirm, false), [false, false], "a confirm dialog");
}

/// The terminal draws its caret itself, over everything: it waits until the
/// window has rolled down to the field.
#[test]
fn the_caret_waits_for_the_window() {
    let id = fake::shop_rows()[11].id;
    let mut d = crate::entity_edit::EditDialog::for_rows(crate::tags::TagTarget::rows(vec![id]));
    d.rows_landed(&[(id, Vec::new())]);
    let mut app = app(scene("17-tags-window"), true);
    app.state.overlay = Some(crate::app::Overlay::EntityEdit(Box::new(d)));
    app.state.dirty = true;
    app.settle();
    let mut seen = Vec::new();
    for _ in 0..30 {
        seen.push((app.cursor(), app.screen().contains("Add:")));
        app.tick(FRAME_MS);
    }
    let field = app.cursor();
    assert!(!seen[0].1, "it rolls down");
    for (n, (at, shows)) in seen.iter().enumerate() {
        assert_eq!(*at == field, *shows, "frame {n}");
    }
}

/// Opened and closed at once: it turns round where it is and typing is taken
/// from the first frame.
#[test]
fn a_quick_open_and_close_of_the_tags_window_turns_round() {
    let mut app = app(scene("17-tags-window"), true);
    let id = fake::shop_rows()[11].id;
    let target = crate::tags::TagTarget::rows(vec![id]);
    let mut d = crate::entity_edit::EditDialog::for_rows(target);
    d.rows_landed(&[(id, Vec::new())]);
    app.state.overlay = Some(crate::app::Overlay::EntityEdit(Box::new(d)));
    app.state.dirty = true;
    app.settle();
    app.type_text("pdf");
    match &app.state.overlay {
        Some(crate::app::Overlay::EntityEdit(d)) => assert_eq!(d.add.text(), "pdf"),
        _ => panic!("closed"),
    }
    app.tick(60);
    app.state.overlay = None;
    app.state.dirty = true;
    app.settle();
    let moving = app.state.eyecandy.moving();
    assert_eq!(moving.len(), 1);
    assert!(!moving[0].open);
    let left = moving[0].end() - app.now();
    assert!(
        left < Thing::Entry.duration(),
        "{left:?}: from where it was"
    );
}

/// A tag that never shows (its row is filtered out) is dropped, not played
/// later, and wakes nothing.
#[test]
fn a_tag_that_does_not_show_is_dropped() {
    let mut app = app(scene("14-tag"), true);
    let ids = vec![hexe_core::history::HistoryId(9_999)];
    app.state.eyecandy.tagged = Some((ids, "gone".to_owned(), app.now()));
    app.state.dirty = true;
    app.settle();
    assert_eq!(app.state.eyecandy.deadline(), None);
    app.tick(1_500);
    app.state.dirty = true;
    app.settle();
    assert!(app.state.eyecandy.tagged.is_none());
    assert_eq!(kinds(&app), []);
}

/// Writes every scene's frames (off and on) as JSON under
/// `HEXE_EYECANDY_FRAMES` (`scripts/eyecandy-gif.py` renders them).
#[test]
#[ignore = "records GIF frames; run with HEXE_EYECANDY_FRAMES=<dir>"]
fn record_eyecandy_frames() {
    let Some(dir) = std::env::var_os("HEXE_EYECANDY_FRAMES") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        panic!("{}: {e}", dir.display());
    }
    for scene in &SCENES {
        for on in [false, true] {
            let (_, rec) = play(scene, on);
            let config = format!("[ui] eyecandy = {on}");
            let json = rec.json(scene.name, &config);
            let file = dir.join(format!(
                "{}-{}.json",
                scene.name,
                if on { "on" } else { "off" }
            ));
            if let Err(e) = std::fs::write(&file, json.to_string()) {
                panic!("{}: {e}", file.display());
            }
        }
    }
    let index: Vec<String> = SCENES
        .iter()
        .map(|s| format!("{}\t{}", s.name, s.about))
        .collect();
    if let Err(e) = std::fs::write(dir.join("scenes.tsv"), index.join("\n")) {
        panic!("{e}");
    }
}

/// Rows arriving every 10 ms for as long as the fake session lasts, with
/// eye candy `on`: the app after it, and the fades that started.
fn flood(on: bool) -> (App, usize) {
    let mut app = app(&SCENES[0], on);
    let all = fake::shop_rows();
    let mut fades = 0;
    for round in 0..6 {
        for n in 5..all.len() {
            let mut rows = all.clone();
            rows.truncate(n);
            let h = History::new(rows);
            app.state.proxy.history = Some(h.len() + (round * all.len()) as u64);
            app.install(Box::new(cap::selected(&h, 0)));
            fades += app
                .state
                .eyecandy
                .live()
                .iter()
                .filter(|l| l.kind == Kind::NewRow && l.start == app.now())
                .count();
            app.tick(10);
        }
    }
    (app, fades)
}

/// Eye candy is on by default, so a flood of proxied traffic must cost
/// what it costs without it: after the first few rows nothing fades, the
/// loop is not woken for frames, and the app draws as often as with eye
/// candy off (plus the frames of those first fades).
#[test]
fn a_lasting_flood_fades_nothing_and_draws_as_often_as_without_effects() {
    let (off, none) = flood(false);
    let (on, fades) = flood(true);
    assert_eq!(none, 0);
    assert!(
        (1..=usize::from(super::FLOOD_ROWS)).contains(&fades),
        "{fades} fades in a flood"
    );
    assert_eq!(on.state.eyecandy.live(), [], "nothing fades at its end");
    assert_eq!(on.state.eyecandy.deadline(), None);
    // 400 ms at 30 fps for each of the first fades, and no frame more. Either
    // run may draw once more than the other: a few timers use the real clock.
    let extra = on.draws().saturating_sub(off.draws());
    let cap = usize::from(super::FLOOD_ROWS) * 14;
    eprintln!(
        "flood: {} draws with eye candy, {} without ({fades} fades)",
        on.draws(),
        off.draws()
    );
    assert!(extra <= cap, "{extra} more frames drawn in a flood");
    assert_eq!(off.buffer(), on.buffer(), "the plain frame");
}

/// After a pause the next row fades again.
#[test]
fn a_pause_ends_the_flood() {
    let (mut app, _) = flood(true);
    app.tick(1200);
    let all = fake::shop_rows();
    let h = History::new(all.clone());
    app.state.proxy.history = Some(h.len() + 7 * all.len() as u64);
    app.state.eyecandy.newest_row = None;
    app.install(Box::new(cap::selected(&h, 0)));
    assert!(
        app.state
            .eyecandy
            .live()
            .iter()
            .any(|l| l.kind == Kind::NewRow),
        "the row after the pause fades"
    );
}
