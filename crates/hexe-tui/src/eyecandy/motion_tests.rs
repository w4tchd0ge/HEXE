//! Things that open and close: the motion never delays or changes what the
//! app does, ends on the plain frame, turns round without a jump, and stays
//! away where it must.

use std::time::{Duration, Instant};

use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

use super::super::{EyeCandy, FAST_FRAME, FRAME as SLOW_STEP, SLOW_FRAME};
use super::*;
use crate::action::Action;
use crate::shell::quick_menu::ShellCmd;
use crate::testkit::capture::shell as cap;
use crate::testkit::recorder::FRAME_MS;
use crate::testkit::App;
use crate::theme::palette::PaletteId;

const THINGS: [(Thing, ShellCmd); 4] = [
    (Thing::Panel, ShellCmd::RailToggle),
    (Thing::Menu(QuickKind::Go), ShellCmd::GoMenu),
    (Thing::Menu(QuickKind::Mode), ShellCmd::ModeMenu),
    (Thing::Menu(QuickKind::Space), ShellCmd::SpaceMenu),
];

/// Traffic at `w`×`h`, eye candy `on`, at rest.
fn app(w: u16, h: u16, on: bool) -> App {
    let mut app = App::sized(w, h);
    app.state.eyecandy.configure(on, false);
    cap::traffic(&mut app);
    rest(&mut app);
    app
}

/// Two seconds: every motion is over.
fn rest(app: &mut App) {
    for _ in 0..60 {
        app.tick(FRAME_MS);
    }
}

/// Runs `cmd`, without the toast a toggled panel shows: it goes by the real
/// clock, so two apps would not lose it with the same frame.
fn press(app: &mut App, cmd: ShellCmd) {
    app.act(Action::Shell(cmd));
    if app.state.toast.take().is_some() {
        app.state.dirty = true;
        app.settle();
    }
}

/// `on` shows the frame `off` does.
fn same(on: &App, off: &App, what: &str) {
    let (a, b) = (on.buffer(), off.buffer());
    assert_eq!(a.area, b.area, "{what}");
    let odd = a.area.positions().find(|at| a[*at] != b[*at]);
    if let Some(at) = odd {
        panic!("{what}: at {at}: {:?} for {:?}", a[at], b[at]);
    }
}

/// The column of the panel's edge in the frame shown.
fn edge(app: &App) -> u16 {
    let buf = app.buffer();
    // A row under the list, where nothing else is drawn left of the list's
    // own separator.
    let y = 34;
    (0..60)
        .find(|x| buf[(*x, y)].symbol() == SEPARATOR)
        .unwrap_or_else(|| panic!("no edge\n{}", app.screen()))
}

/// The row of the go menu's lower edge in the frame shown.
fn lower_edge(app: &App) -> Option<u16> {
    let buf = app.buffer();
    let corner = |y: &u16| (0..buf.area.width).any(|x| buf[(x, *y)].symbol() == "┗");
    (0..buf.area.height).find(corner)
}

/// The new state is there with the first frame: every frame of a motion has
/// the hit map, the layout and the tree of the app without eye candy.
#[test]
fn the_new_state_applies_at_once() {
    for (thing, cmd) in THINGS {
        let (mut off, mut on) = (app(150, 42, false), app(150, 42, true));
        for _ in 0..2 {
            press(&mut off, cmd);
            press(&mut on, cmd);
            assert_eq!(on.state.eyecandy.moving().len(), 1, "{thing:?}");
            assert_ne!(on.buffer(), off.buffer(), "{thing:?}: it moves");
            for _ in 0..12 {
                assert_eq!(on.hits(), off.hits(), "{thing:?}: the hit map");
                assert_eq!(
                    on.state.rail.hidden, off.state.rail.hidden,
                    "{thing:?}: the state"
                );
                on.tick(FRAME_MS);
                off.tick(FRAME_MS);
            }
            rest(&mut on);
            rest(&mut off);
            same(&on, &off, &format!("{thing:?}: the plain frame"));
        }
    }
}

/// A click during a motion lands on what the new layout has there.
#[test]
fn a_click_during_a_motion_hits_the_new_layout() {
    let (mut off, mut on) = (app(150, 42, false), app(150, 42, true));
    for app in [&mut off, &mut on] {
        press(app, ShellCmd::RailToggle);
        app.click(20, 8);
        rest(app);
    }
    same(&on, &off, "the plain frame");
    // And a key: a row of the go menu runs while the menu rolls out.
    for app in [&mut off, &mut on] {
        press(app, ShellCmd::GoMenu);
        app.act(Action::Confirm);
        assert!(app.state.overlay.is_none());
        rest(app);
    }
    same(&on, &off, "the plain frame");
}

/// At most 320 ms, and nothing wakes the loop afterwards.
#[test]
fn a_motion_is_short_and_leaves_nothing_running() {
    for (thing, cmd) in THINGS {
        assert!(thing.duration() <= Duration::from_millis(320));
        let mut app = app(150, 42, true);
        app.state.toast = None;
        press(&mut app, cmd);
        app.state.toast = None;
        assert!(app.state.eyecandy.deadline().is_some());
        app.tick(320);
        assert!(app.state.eyecandy.moving().is_empty(), "{thing:?}");
        rest(&mut app);
        assert_eq!(app.state.eyecandy.deadline(), None, "{thing:?}");
        let draws = app.draws();
        rest(&mut app);
        assert_eq!(app.draws(), draws, "{thing:?}: idle");
    }
}

/// The positions of a motion from `from`, a frame apart, until it is over.
fn run(thing: Thing, open: bool, turned: Option<&Moving>) -> Vec<f32> {
    let t0 = turned.map_or_else(Instant::now, |m| m.start + Duration::from_millis(110));
    let m = Moving::new(thing, open, &Shown::default(), turned, t0);
    let mut at = vec![m.from];
    let mut now = t0;
    while now < m.end() {
        at.push(m.at(now));
        now += FRAME;
    }
    at.push(m.at(now));
    at
}

/// The curve: it starts and ends exactly, never goes back, starts softly,
/// is quickest in between and lands in ever smaller steps.
#[test]
fn a_motion_starts_softly_and_lands_gently() {
    for thing in Thing::ALL {
        for open in [true, false] {
            let at = run(thing, open, None);
            let (start, end) = if open { (0.0, 1.0) } else { (1.0, 0.0) };
            assert_eq!((at[0], at[at.len() - 1]), (start, end), "{thing:?}");
            let steps: Vec<f32> = at
                .windows(2)
                .map(|w| if open { w[1] - w[0] } else { w[0] - w[1] })
                .collect();
            assert!(steps.iter().all(|s| *s >= 0.0), "never back: {at:?}");
            let most = steps.iter().copied().fold(0.0, f32::max);
            let peak = steps.iter().position(|s| *s == most).unwrap_or(0);
            assert!(steps[0] < most / 2.0, "a soft start: {steps:?}");
            assert!((2..steps.len() / 2).contains(&peak), "{steps:?}");
            assert!(
                steps[peak..].windows(2).all(|w| w[1] <= w[0] + 1e-4),
                "it lands: {steps:?}"
            );
            let last: f32 = steps[steps.len() * 2 / 3..].iter().sum();
            assert!(last < most, "a long landing: {steps:?}");
        }
    }
}

/// Turned round on its way it goes on from where it is, moving at once, and
/// no step is bigger than the biggest of a whole way.
#[test]
fn a_turn_goes_on_from_where_it_is() {
    for thing in Thing::ALL {
        let whole = run(thing, true, None);
        let most = |at: &[f32]| {
            let step = |w: &[f32]| (w[1] - w[0]).abs();
            at.windows(2).map(step).fold(0.0, f32::max)
        };
        let first = Moving::new(thing, true, &Shown::default(), None, Instant::now());
        let at = run(thing, false, Some(&first));
        let here = first.at(first.start + Duration::from_millis(110));
        assert_eq!(at[0], here, "{thing:?}");
        assert!((0.2..0.98).contains(&here), "{thing:?}: {here}");
        assert!(at[1] < at[0], "no stop");
        assert!(at.windows(2).all(|w| w[1] <= w[0]), "never back: {at:?}");
        assert!(most(&at) <= most(&whole) * 1.05, "{at:?} against {whole:?}");
        assert_eq!(at[at.len() - 1], 0.0);
    }
}

/// On screen the panel's edge runs one way, and back from where it is.
#[test]
fn the_panel_slides_and_turns_round_where_it_is() {
    let step_ms = 16;
    let mut app = app(150, 42, true);
    let open = edge(&app);
    let mut at = vec![open];
    press(&mut app, ShellCmd::RailToggle);
    at.push(edge(&app));
    for _ in 0..6 {
        app.tick(step_ms);
        at.push(edge(&app));
    }
    assert!(at.windows(2).all(|w| w[1] <= w[0]), "closing: {at:?}");
    let turned = at[at.len() - 1];
    assert!((1..open - 5).contains(&turned), "half way: {at:?}");
    press(&mut app, ShellCmd::RailToggle);
    let mut last = edge(&app);
    assert!(
        last >= turned && last - turned <= 7,
        "no jump: {turned} then {last}"
    );
    for _ in 0..24 {
        app.tick(step_ms);
        let now = edge(&app);
        assert!(now >= last && now - last <= 7, "opening: {last} then {now}");
        last = now;
    }
    assert_eq!(last, open);
}

/// 60 frames a second while a thing moves, 30 for the other effects, and
/// 30 for a while once the terminal is too slow for more.
#[test]
fn a_motion_runs_at_sixty_frames_where_the_terminal_keeps_up() {
    let mut app = app(150, 42, true);
    let next = |app: &App| {
        let due = app.state.eyecandy.deadline().expect("it runs");
        due - app.now()
    };
    press(&mut app, ShellCmd::GoMenu);
    assert_eq!(next(&app), FRAME);
    rest(&mut app);
    app.state.toast("hello", crate::toast::ToastLevel::Info);
    app.settle();
    assert_eq!(next(&app), SLOW_STEP, "a toast");
    rest(&mut app);
    press(&mut app, ShellCmd::GoMenu);
    let now = app.now();
    app.state.eyecandy.drew(FAST_FRAME * 2, now);
    assert_eq!(next(&app), FRAME, "one late frame is no slow terminal");
    app.state.eyecandy.drew(FAST_FRAME * 2, now);
    assert_eq!(next(&app), SLOW_STEP);
    assert_eq!(app.state.eyecandy.moving().len(), 1, "it still moves");
}

/// The go menu rolls down from its top edge and turns round where it is.
#[test]
fn the_go_menu_rolls_and_turns_round_where_it_is() {
    let mut app = app(150, 42, true);
    press(&mut app, ShellCmd::GoMenu);
    let first = lower_edge(&app).expect("it shows with the first frame");
    app.tick(70);
    let turned = lower_edge(&app).expect("open");
    assert!(turned > first, "{first} then {turned}");
    press(&mut app, ShellCmd::GoMenu);
    let back = lower_edge(&app).expect("still closing");
    assert!(back <= turned && turned - back < 8, "{turned} then {back}");
    rest(&mut app);
    assert_eq!(lower_edge(&app), None);
}

/// However often and fast things are toggled, the end is the plain frame
/// and never more than one motion per thing is alive.
#[test]
fn toggling_like_mad_ends_plain() {
    let (mut off, mut on) = (app(150, 42, false), app(150, 42, true));
    let gaps = [0, 7, 33, 50, 90, 16, 120, 1, 200, 33];
    for round in 0..40usize {
        // Mostly the panel; the menus in between.
        let (_, cmd) = THINGS[if round % 3 == 0 { (round / 3) % 4 } else { 0 }];
        for app in [&mut off, &mut on] {
            press(app, cmd);
            app.tick(gaps[round % gaps.len()]);
        }
        let moving = on.state.eyecandy.moving();
        for (thing, _) in THINGS {
            assert!(moving.iter().filter(|m| m.thing == thing).count() <= 1);
        }
        assert_eq!(on.hits(), off.hits(), "round {round}");
    }
    rest(&mut on);
    rest(&mut off);
    same(&on, &off, "the plain frame");
}

/// Eye candy off, reduced motion (the setting or a variable), a small
/// screen, few colours, a slow terminal: it opens and closes at once.
#[test]
fn no_motion_where_there_must_be_none() {
    type Set = fn(&mut App);
    let theme = |app: &mut App, depth| {
        app.state.theme =
            Theme::builtin(PaletteId::Graphite, depth).with_shell(crate::shell::Shell::Lens);
    };
    let cases: [(&str, Set); 5] = [
        ("off", |a| a.state.eyecandy.configure(false, false)),
        ("reduced", |a| a.state.eyecandy.configure(true, true)),
        ("variable", |a| a.state.eyecandy.set_env_reduced(true)),
        ("toggled off", |a| {
            a.act(Action::EyecandyToggle);
        }),
        ("slow terminal", |a| {
            let now = a.now();
            a.state.eyecandy.rest_until = Some(now + Duration::from_secs(20));
        }),
    ];
    let none = |app: &mut App, what: &str| {
        for (thing, cmd) in THINGS {
            for _ in 0..2 {
                press(app, cmd);
                assert!(app.state.eyecandy.moving().is_empty(), "{what}: {thing:?}");
            }
        }
    };
    for (what, set) in cases {
        let mut app = app(150, 42, true);
        set(&mut app);
        rest(&mut app);
        none(&mut app, what);
    }
    for depth in [Depth::C16, Depth::None] {
        let mut app = app(150, 42, true);
        theme(&mut app, depth);
        app.state.dirty = true;
        app.settle();
        rest(&mut app);
        none(&mut app, &format!("{depth:?}"));
    }
    let mut app = app(59, 15, true);
    none(&mut app, "small");
}

/// A terminal that turns out slow drops a motion under way.
#[test]
fn slow_frames_drop_the_motion() {
    let mut app = app(150, 42, true);
    press(&mut app, ShellCmd::RailToggle);
    let now = app.now();
    app.state.eyecandy.drew(SLOW_FRAME * 2, now);
    assert_eq!(app.state.eyecandy.moving().len(), 1);
    app.state.eyecandy.drew(SLOW_FRAME * 2, now);
    assert!(app.state.eyecandy.moving().is_empty());
}

/// 256 colours: a motion writes indexed colours only.
#[test]
fn in_256_colours_every_colour_is_an_index() {
    let mut app = app(150, 42, true);
    app.state.theme =
        Theme::builtin(PaletteId::Graphite, Depth::C256).with_shell(crate::shell::Shell::Lens);
    app.state.dirty = true;
    app.settle();
    rest(&mut app);
    for (thing, cmd) in THINGS {
        for _ in 0..2 {
            press(&mut app, cmd);
            assert_eq!(app.state.eyecandy.moving().len(), 1, "{thing:?}");
            for _ in 0..8 {
                let buf = app.buffer();
                let rgb = |c: Color| matches!(c, Color::Rgb(..));
                assert!(
                    buf.content.iter().all(|c| !rgb(c.fg) && !rgb(c.bg)),
                    "{thing:?}"
                );
                app.tick(FRAME_MS);
            }
            rest(&mut app);
        }
    }
}

/// Dragging the edge is direct: closing or opening the panel with a drag
/// starts nothing, and a drag ends a motion under way.
#[test]
fn a_dragged_edge_never_animates() {
    let mut app = app(150, 42, true);
    let open = edge(&app);
    press(&mut app, ShellCmd::RailToggle);
    rest(&mut app);
    // Pull the collapsed panel open.
    app.drag((0, 34), (open, 34));
    assert!(app.state.rail_shown(), "the drag opened it");
    assert!(app.state.eyecandy.moving().is_empty());
    press(&mut app, ShellCmd::RailToggle);
    press(&mut app, ShellCmd::RailToggle);
    assert_eq!(app.state.eyecandy.moving().len(), 1);
    let x = app.state.panel_cols(150) - 1;
    app.drag((x, 34), (x + 4, 34));
    assert!(app.state.eyecandy.moving().is_empty(), "the drag took over");
}

/// Something else over the screen: the motion under it ends at once, a menu
/// that gives way to another one too, and dialogs do not move.
#[test]
fn what_opens_over_a_motion_ends_it() {
    let mut app = app(150, 42, true);
    press(&mut app, ShellCmd::RailToggle);
    press(&mut app, ShellCmd::GoMenu);
    let moving = |app: &App| -> Vec<(Thing, bool)> {
        let all = app.state.eyecandy.moving().iter();
        all.map(|m| (m.thing, m.open)).collect()
    };
    assert_eq!(moving(&app), [(Thing::Menu(QuickKind::Go), true)]);
    press(&mut app, ShellCmd::ModeMenu);
    assert_eq!(moving(&app), [(Thing::Menu(QuickKind::Mode), true)]);
    press(&mut app, ShellCmd::ModeMenu);
    assert_eq!(moving(&app), [(Thing::Menu(QuickKind::Mode), false)]);
    app.act(Action::CommandPalette);
    assert!(app.state.overlay.is_some());
    assert_eq!(moving(&app), [], "the palette opens at once");
}

/// A resize ends on the plain frame of the new size at once.
#[test]
fn a_resize_during_a_motion_shows_the_plain_frame() {
    let (mut off, mut on) = (app(150, 42, false), app(150, 42, true));
    for app in [&mut off, &mut on] {
        press(app, ShellCmd::RailToggle);
        app.tick(FRAME_MS);
        app.state.toast = None;
        app.resize(140, 40);
    }
    // The toast's own effects are over the status line only.
    let h = 39;
    for y in 0..h {
        for x in 0..140 {
            assert_eq!(on.buffer()[(x, y)], off.buffer()[(x, y)], "{x},{y}");
        }
    }
}

fn truecolor() -> Theme {
    Theme::builtin(PaletteId::Graphite, Depth::TrueColor)
}

const PIECE: &str = "\u{10EEEE}\u{305}\u{305}";

/// A screen 80×20 with the panel 20 cells wide or shut (its edge in column
/// 0), a list of wide characters, and a kitty picture in the view.
fn screen(theme: &Theme, open: bool) -> (Buffer, HitMap) {
    let mut buf = Buffer::empty(Rect::new(0, 0, 80, 20));
    let mut hits = HitMap::new();
    let base = Style::default().fg(theme.text).bg(theme.bg);
    buf.set_style(buf.area, base);
    let edge = if open { 19 } else { 0 };
    for y in 0..20 {
        if open {
            buf.set_string(0, y, "場所場所場所", base);
            hits.opens(Thing::Panel, Rect::new(0, 0, 20, 20));
        }
        buf.set_string(edge, y, SEPARATOR, base);
        buf.set_string(edge + 1, y, "漢字 list 漢字漢字", base);
    }
    let picture = picture(open);
    for at in picture.positions() {
        buf[at].set_symbol(PIECE);
    }
    // Nothing half under it in the plain frame.
    tidy(&mut buf, Rect::new(0, 0, 80, 20));
    hits.push_image(crate::render_view::image::tests::sample(picture));
    (buf, hits)
}

fn picture(open: bool) -> Rect {
    Rect::new(if open { 45 } else { 35 }, 4, 12, 6)
}

/// Pictures: every frame has the picture whole in its new place and not a
/// piece of it elsewhere, and no wide character is cut in half.
#[test]
fn pictures_and_wide_characters_leave_no_debris() {
    let theme = truecolor();
    for open in [false, true] {
        let t0 = Instant::now();
        let (old, old_hits) = screen(&theme, !open);
        let (new, hits) = screen(&theme, open);
        let mut fx = EyeCandy::default();
        fx.configure(true, false);
        fx.stamp(t0);
        fx.keep_base(&theme, &old_hits, &old);
        fx.post_pass(&theme, &old_hits, &mut old.clone());
        fx.go(Thing::Panel, open, &theme, t0);
        let mut moved = 0;
        for ms in (0..=330).step_by(10) {
            fx.stamp(t0 + Duration::from_millis(ms));
            let mut buf = new.clone();
            fx.post_pass(&theme, &hits, &mut buf);
            moved += usize::from(buf != new);
            for at in buf.area.positions() {
                let inside = picture(open).contains(at);
                assert_eq!(buf[at].symbol() == PIECE, inside, "{ms} ms at {at}");
                // The second half of a wide character is never drawn.
                let half = at.x > 0 && buf[(at.x - 1, at.y)].symbol().width() == 2;
                assert!(half || buf[at].bg != Color::Reset, "{ms} ms at {at}");
                if inside {
                    assert_eq!(buf[at], new[at]);
                } else if buf[at].symbol().width() == 2 {
                    let next = buf.cell((at.x + 1, at.y)).map(Cell::symbol);
                    assert!(matches!(next, Some(" " | "")), "{ms} ms at {at}");
                }
            }
        }
        assert!(moved > 15, "{moved} frames moved");
    }
}

/// Budget: a frame of the widest motion at 200×60 with the frame kept for
/// the next one stays under 1 ms (release build; debug builds get a looser
/// cap).
#[test]
fn a_frame_of_a_motion_is_cheap() {
    let mut app = app(200, 60, true);
    press(&mut app, ShellCmd::RailToggle);
    app.tick(100);
    let plain = {
        let mut off = self::app(200, 60, false);
        press(&mut off, ShellCmd::RailToggle);
        off.buffer().clone()
    };
    let (state, hits) = (&app.state, app.hits());
    let cost = |f: &mut dyn FnMut(&mut Buffer)| {
        let mut buf = plain.clone();
        let mut best = Duration::MAX;
        for _ in 0..20 {
            buf.content.clone_from(&plain.content);
            let t = Instant::now();
            f(&mut buf);
            best = best.min(t.elapsed());
        }
        best
    };
    let keep = cost(&mut |b| state.eyecandy.keep_base(&state.theme, hits, b));
    let pass = cost(&mut |b| state.eyecandy.post_pass(&state.theme, hits, b));
    eprintln!("motion at 200x60: {pass:?} a frame, {keep:?} to keep a frame");
    let cap = Duration::from_millis(if cfg!(debug_assertions) { 25 } else { 1 });
    assert!(keep + pass < cap, "{keep:?} + {pass:?}");
}
