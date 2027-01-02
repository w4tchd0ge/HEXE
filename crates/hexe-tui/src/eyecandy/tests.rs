//! Eye candy: each effect at its start, middle and end over a drawn frame
//! (the end is the plain frame), the loop's idle cost, the degrade rules,
//! and the post-pass budget.

use std::time::{Duration, Instant};

use hexe_core::tree::NodeId;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use super::*;
use crate::theme::{Depth, Theme};
use crate::ui::roles::Part;

/// A plain frame of `w`×`h`: text over the theme's background, a rule
/// row, a stats bar and a status line, like the app's.
fn frame(theme: &Theme, w: u16, h: u16) -> Buffer {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    let base = Style::default().fg(theme.text).bg(theme.bg);
    for y in 0..h {
        let text: String = (0..w)
            .map(|x| char::from(b'a' + u8::try_from((x + y) % 26).unwrap_or(0)))
            .collect();
        buf.set_string(0, y, &text, base);
    }
    let bar = Style::default().fg(theme.text).bg(theme.surface);
    let mut spare = HitMap::new();
    top_panel::paint(Rect::new(0, 0, w, 1), &mut buf, &mut spare, theme);
    buf.set_string(1, 0, "Held 1", Style::default());
    buf.set_string(w - 12, 0, "findings 1", Style::default());
    buf.set_string(0, h - 1, " ".repeat(usize::from(w)), bar);
    buf.set_string(w - 20, h - 1, "✓ Saved the project", bar);
    buf.set_string(
        0,
        3,
        "━".repeat(usize::from(w)),
        base.fg(theme.border_focus),
    );
    buf
}

/// The findings entry of [`hits`].
const FINDINGS: NodeId = NodeId(41);

/// The rects the targets of every kind resolve to in [`frame`].
fn hits() -> HitMap {
    let mut hits = HitMap::new();
    hits.note(
        crate::ui::SCREEN_NOTE,
        top_panel::PANEL_SLOT,
        LayoutNote::Area(Rect::new(0, 0, 80, 1)),
    );
    hits.place(Rect::new(68, 0, 10, 1), FINDINGS, Part::Body);
    hits.place(Rect::new(0, 5, 80, 1), NodeId(5), Part::Body);
    hits.tags_at(Rect::new(40, 5, 14, 1), NodeId(5));
    hits.place(Rect::new(0, 3, 80, 1), NodeId(9), Part::Header);
    hits.place(Rect::new(0, 4, 80, 10), NodeId(9), Part::Body);
    hits.push(
        Rect::new(1, 0, 6, 1),
        HitTarget::Button(Box::new(Action::Intercept(
            crate::action::InterceptCmd::ShowIntercept,
        ))),
    );
    hits.note(
        crate::ui::SCREEN_NOTE,
        TOAST_SLOT,
        LayoutNote::Area(Rect::new(60, 23, 20, 1)),
    );
    hits
}

/// Where `kind` draws in the tests.
fn targets(kind: Kind) -> Vec<Target> {
    match kind {
        Kind::LensSwitch => vec![Target::Body],
        Kind::NewRow | Kind::Signal | Kind::TabShift => vec![Target::Node(NodeId(5))],
        Kind::Held => vec![Target::Button {
            action: Action::Intercept(crate::action::InterceptCmd::ShowIntercept),
            bar: true,
        }],
        Kind::ToastIn | Kind::ToastOut => vec![Target::Toast],
        Kind::Glint => vec![Target::BarEdge(FINDINGS)],
        Kind::TagStamp => vec![Target::Tags(NodeId(5))],
        Kind::TagEntry | Kind::TagFound => vec![Target::Node(NodeId(5))],
        Kind::Focus => vec![Target::PaneTop(vec![NodeId(77), NodeId(9)])],
    }
}

fn on() -> EyeCandy {
    let mut fx = EyeCandy::default();
    fx.configure(true, false);
    fx
}

/// `kind` started at `t0`, drawn at `t0 + at` over a plain frame.
fn drawn(theme: &Theme, kind: Kind, at: Duration) -> (Buffer, Buffer) {
    let t0 = Instant::now();
    let mut fx = on();
    fx.start(kind, targets(kind), t0);
    fx.stamp(t0 + at);
    let plain = frame(theme, 80, 24);
    let mut buf = plain.clone();
    fx.post_pass(theme, &hits(), &mut buf);
    (plain, buf)
}

fn truecolor() -> Theme {
    Theme::builtin(crate::theme::palette::PaletteId::Graphite, Depth::TrueColor)
}

/// Every effect: drawn at its start and its middle, plain at its end.
#[test]
fn each_effect_changes_the_frame_then_ends_plain() {
    let theme = truecolor();
    for kind in Kind::ALL {
        let d = kind.duration();
        let (plain, start) = drawn(&theme, kind, Duration::ZERO);
        let (_, mid) = drawn(&theme, kind, d / 2);
        let (_, end) = drawn(&theme, kind, d);
        // A pulse is at rest at its start (it goes out and back).
        if !matches!(
            kind,
            Kind::Signal | Kind::Held | Kind::TagEntry | Kind::ToastOut
        ) {
            assert_ne!(plain, start, "{kind:?} at its start");
        }
        assert_ne!(plain, mid, "{kind:?} in its middle");
        assert_eq!(plain, end, "{kind:?} at its end");
    }
}

/// Only the target's cells change.
#[test]
fn an_effect_stays_in_its_target() {
    let theme = truecolor();
    let (plain, mid) = drawn(&theme, Kind::NewRow, Kind::NewRow.duration() / 2);
    for p in plain.area.positions() {
        if p.y != 5 {
            assert_eq!(plain[p], mid[p], "{p:?}");
        }
    }
    let (plain, mid) = drawn(&theme, Kind::Focus, Kind::Focus.duration() / 2);
    for p in plain.area.positions() {
        if p.y != 3 {
            assert_eq!(plain[p], mid[p], "{p:?} (the pane's rule row only)");
        }
    }
}

/// Every effect is short: 400 ms at most.
#[test]
fn effects_are_short() {
    for kind in Kind::ALL {
        assert!(kind.duration() <= Duration::from_millis(400), "{kind:?}");
    }
}

/// Off (or reduced motion): nothing starts, nothing is drawn, the loop
/// never wakes for it.
#[test]
fn off_draws_nothing_and_never_wakes_the_loop() {
    let theme = truecolor();
    let t0 = Instant::now();
    for (on, reduced, env) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        let mut fx = EyeCandy::default();
        fx.configure(on, reduced);
        fx.set_env_reduced(env);
        for kind in Kind::ALL {
            fx.start(kind, targets(kind), t0);
        }
        assert!(fx.live().is_empty());
        fx.stamp(t0 + Duration::from_millis(10));
        assert_eq!(fx.deadline(), None);
        assert!(!fx.tick(t0 + Duration::from_millis(10)));
        let plain = frame(&theme, 80, 24);
        let mut buf = plain.clone();
        fx.post_pass(&theme, &hits(), &mut buf);
        assert_eq!(plain, buf);
    }
}

/// Turning it off drops what is in flight.
#[test]
fn turning_off_drops_live_effects() {
    let mut fx = on();
    fx.start(Kind::NewRow, targets(Kind::NewRow), Instant::now());
    assert_eq!(fx.live().len(), 1);
    fx.configure(false, false);
    assert!(fx.live().is_empty());
}

/// Idle cost: frames at 30 fps only while an effect runs, one more to
/// draw the plain frame, then none.
#[test]
fn frames_are_scheduled_only_while_an_effect_lives() {
    let t0 = Instant::now();
    let mut fx = on();
    fx.stamp(t0);
    assert_eq!(fx.deadline(), None, "nothing alive");
    fx.start(Kind::NewRow, targets(Kind::NewRow), t0);
    assert_eq!(fx.deadline(), Some(t0 + FRAME));
    let mut t = t0;
    let mut frames = 0;
    while let Some(d) = fx.deadline() {
        t = d;
        if fx.tick(t) {
            frames += 1;
        }
        fx.stamp(t);
        assert!(frames < 100, "runaway");
    }
    assert!(t >= t0 + Kind::NewRow.duration());
    // ~400 ms at 33 ms a frame, and the closing plain frame.
    assert!((11..=14).contains(&frames), "{frames}");
    assert!(fx.live().is_empty());
}

/// A future effect (a toast's fade-out) wakes the loop at its start.
#[test]
fn a_pending_effect_wakes_the_loop_at_its_start() {
    let t0 = Instant::now();
    let mut fx = on();
    fx.stamp(t0);
    let later = t0 + Duration::from_secs(3);
    fx.start(Kind::ToastOut, vec![Target::Toast], later);
    assert_eq!(fx.deadline(), Some(later));
    assert!(!fx.tick(t0 + Duration::from_secs(1)));
}

/// 16 colours and none: one step (bold for the first half), no colour.
#[test]
fn low_colour_is_a_single_step() {
    for depth in [Depth::C16, Depth::None] {
        let theme = Theme::builtin(crate::theme::palette::PaletteId::Graphite, depth);
        let (plain, early) = drawn(&theme, Kind::NewRow, Duration::from_millis(50));
        let (_, late) = drawn(&theme, Kind::NewRow, Duration::from_millis(300));
        for p in plain.area.positions() {
            assert_eq!(plain[p].fg, early[p].fg, "{depth:?}: no colour change");
            assert_eq!(plain[p].bg, early[p].bg, "{depth:?}");
            if p.y == 5 {
                assert!(early[p].modifier.contains(Modifier::BOLD), "{depth:?}");
            }
        }
        assert_eq!(plain, late, "{depth:?}: plain after the step");
    }
}

/// 256 colours: the effect's colours are xterm-256 indexes, never RGB.
#[test]
fn colours_256_are_quantised() {
    let theme = Theme::builtin(crate::theme::palette::PaletteId::Graphite, Depth::C256);
    let (plain, mid) = drawn(&theme, Kind::NewRow, Duration::from_millis(100));
    assert_ne!(plain, mid);
    for p in mid.area.positions() {
        assert!(!matches!(mid[p].fg, Color::Rgb(..)), "{p:?}");
        assert!(!matches!(mid[p].bg, Color::Rgb(..)), "{p:?}");
    }
}

/// Under 60×16 nothing is drawn.
#[test]
fn small_screens_get_no_effects() {
    let theme = truecolor();
    let t0 = Instant::now();
    let mut fx = on();
    fx.start(Kind::LensSwitch, vec![Target::Body], t0);
    fx.stamp(t0 + Duration::from_millis(100));
    let plain = frame(&theme, 59, 20);
    let mut buf = plain.clone();
    fx.post_pass(&theme, &HitMap::new(), &mut buf);
    assert_eq!(plain, buf);
}

/// Pictures keep their cells.
#[test]
fn picture_cells_are_kept() {
    let theme = truecolor();
    let t0 = Instant::now();
    let mut fx = on();
    fx.start(Kind::LensSwitch, vec![Target::Body], t0);
    fx.stamp(t0 + Duration::from_millis(60));
    let plain = frame(&theme, 80, 24);
    let mut buf = plain.clone();
    let rect = Rect::new(10, 6, 8, 4);
    fx.draw_keeping(&theme, &hits(), &[rect], &mut buf);
    assert_ne!(plain, buf);
    for p in rect.positions() {
        assert_eq!(plain[p], buf[p], "{p:?}");
    }
}

/// A flood: at most [`MAX_LIVE`] effects, the newest kept.
#[test]
fn effects_are_capped() {
    let t0 = Instant::now();
    let mut fx = on();
    for i in 0..50 {
        fx.start(
            Kind::NewRow,
            vec![Target::Node(NodeId(i))],
            t0 + Duration::from_millis(i),
        );
    }
    assert_eq!(fx.live().len(), MAX_LIVE);
    assert_eq!(
        fx.live().last().map(|l| l.targets.clone()),
        Some(vec![Target::Node(NodeId(49))])
    );
}

/// Budget: the post-pass with every kind alive at 200×60 stays under
/// 1 ms a frame (release build; debug builds get a looser cap).
#[test]
fn post_pass_budget_at_200_by_60() {
    let theme = truecolor();
    let t0 = Instant::now();
    let mut fx = on();
    // The worst case the app reaches: a lens switch over the body, a row
    // fade, a pulse, a toast and the focus sweep at once.
    for kind in [
        Kind::LensSwitch,
        Kind::NewRow,
        Kind::Signal,
        Kind::ToastIn,
        Kind::Focus,
    ] {
        fx.start(kind, targets(kind), t0);
    }
    let plain = frame(&theme, 200, 60);
    let hits = hits();
    let frames = 60u32;
    let started = Instant::now();
    for i in 0..frames {
        fx.stamp(t0 + Duration::from_millis(u64::from(i) * 4));
        let mut buf = plain.clone();
        fx.post_pass(&theme, &hits, &mut buf);
    }
    let per = started.elapsed() / frames;
    let cap = if cfg!(debug_assertions) {
        Duration::from_millis(15)
    } else {
        Duration::from_millis(1)
    };
    eprintln!("eyecandy post-pass at 200x60: {per:?} a frame");
    assert!(per < cap, "{per:?} a frame");
}

fn config(text: &str) -> crate::config::Config {
    let sources = crate::config::Sources {
        config: Some(text.to_owned()),
        ..crate::config::Sources::default()
    };
    match crate::config::from_sources(std::path::Path::new(""), &sources) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

/// `[ui] eyecandy` is on by default; `false` in a user's file, reduced
/// motion (the key or a variable) and a terminal without colour each
/// turn the effects off.
#[test]
fn on_by_default_and_everything_that_turns_it_off_still_does() {
    use crate::app::AppState;
    assert!(config("").settings.ui.eyecandy, "the default");
    with_config_effects(|| {
        let state = AppState::from_config(&config(""));
        assert!(state.eyecandy.configured() && state.eyecandy.effective());
        let state = AppState::from_config(&config("[ui]\neyecandy = false\n"));
        assert!(!state.eyecandy.configured() && !state.eyecandy.effective());
        let state = AppState::from_config(&config("[ui]\nreduced_motion = true\n"));
        assert!(!state.eyecandy.effective());
        let mut state = AppState::from_config(&config(""));
        state.eyecandy.set_env_reduced(true);
        assert!(!state.eyecandy.effective());
        // Without colour nothing starts.
        let mut state = AppState::from_config(&config("[ui]\ncolor = \"none\"\n"));
        assert_eq!(state.theme.depth(), Depth::None);
        state.eyecandy_before_draw();
        state.toast("hello", crate::toast::ToastLevel::Info);
        state.eyecandy_before_draw();
        assert!(state.eyecandy.live().is_empty());
        assert_eq!(state.eyecandy.deadline(), None);
    });
}

/// Tests and captures draw plain frames: the default does not reach a
/// test that did not ask for effects.
#[test]
fn tests_get_plain_frames_unless_they_ask() {
    let state = crate::app::AppState::from_config(&config(""));
    assert!(!state.eyecandy.effective());
}

/// A terminal that is slow to take frames gets no effects: two slow
/// frames with an effect in them drop it, and nothing starts for a while.
#[test]
fn a_slow_terminal_gets_no_effects() {
    let t0 = Instant::now();
    let mut fx = on();
    fx.start(Kind::Focus, targets(Kind::Focus), t0);
    fx.stamp(t0);
    // A slow frame without an effect in it says nothing.
    fx.drew(SLOW_FRAME * 2, t0 + Duration::from_secs(5));
    fx.drew(SLOW_FRAME * 2, t0 + Duration::from_secs(5));
    assert!(!fx.resting(t0));
    fx.drew(SLOW_FRAME * 2, t0);
    assert_eq!(fx.live().len(), 1, "one slow frame is not a slow terminal");
    fx.drew(SLOW_FRAME / 2, t0 + Duration::from_millis(33));
    fx.drew(SLOW_FRAME * 2, t0 + Duration::from_millis(66));
    assert_eq!(fx.live().len(), 1, "not in a row");
    fx.drew(SLOW_FRAME * 2, t0 + Duration::from_millis(99));
    assert!(fx.live().is_empty(), "dropped");
    assert_eq!(fx.deadline(), None);
    let later = t0 + Duration::from_secs(1);
    fx.start(Kind::Focus, targets(Kind::Focus), later);
    assert!(fx.live().is_empty(), "resting");
    let after = t0 + SLOW_REST + Duration::from_secs(1);
    fx.start(Kind::Focus, targets(Kind::Focus), after);
    assert_eq!(fx.live().len(), 1, "and back");
}

/// The startup screen fades into the shell: the first frame is the old
/// screen, the last the plain new one, within 400 ms, whatever
/// `[ui] eyecandy` says; not with reduced motion.
#[test]
fn the_startup_screen_fades_out_within_400_ms() {
    let theme = truecolor();
    let t0 = Instant::now();
    let new = frame(&theme, 80, 24);
    let mut old = new.clone();
    for at in old.area.positions() {
        old[at].set_char('#').set_fg(Color::Rgb(255, 140, 66));
    }
    let mut fx = EyeCandy::default();
    fx.set_outro(old.clone());
    assert!(fx.leaving());
    let at = |fx: &mut EyeCandy, ms: u64| {
        fx.stamp(t0 + Duration::from_millis(ms));
        let mut buf = new.clone();
        fx.post_pass(&theme, &hits(), &mut buf);
        buf
    };
    let first = at(&mut fx, 0);
    assert_eq!(first[(3, 3)].symbol(), "#", "it starts as the old screen");
    assert_eq!(first[(3, 3)].fg, Color::Rgb(255, 140, 66));
    assert!(fx.deadline().is_some() && fx.tick(t0));
    let mid = at(&mut fx, 250);
    assert_eq!(mid[(3, 3)].symbol(), new[(3, 3)].symbol());
    assert_ne!(mid, new, "still rising");
    assert!(outro::OUTRO <= Duration::from_millis(400));
    assert_eq!(at(&mut fx, 400), new, "the plain frame");
    assert!(!fx.leaving());
    assert_eq!(fx.deadline(), None);
    // Reduced motion: no fade.
    let mut fx = EyeCandy::default();
    fx.configure(true, true);
    fx.set_outro(old.clone());
    assert!(!fx.leaving());
    let mut fx = EyeCandy::default();
    fx.set_outro(old);
    fx.set_env_reduced(true);
    assert!(!fx.leaving());
}

/// A panel `rows` rows high on an 80 cell screen, the glint `at` into its
/// run to an entry at `entry` (left edge, width): the plain and the lit
/// frame.
fn glint_at(theme: &Theme, rows: u16, entry: (u16, u16), at: Duration) -> (Buffer, Buffer) {
    let mut plain = Buffer::empty(Rect::new(0, 0, 80, 24));
    let mut hits = HitMap::new();
    let panel = Rect::new(0, 0, 80, rows);
    top_panel::paint(panel, &mut plain, &mut hits, theme);
    hits.place(Rect::new(entry.0, 0, entry.1, rows), FINDINGS, Part::Body);
    let t0 = Instant::now();
    let mut fx = on();
    fx.start(Kind::Glint, targets(Kind::Glint), t0);
    fx.stamp(t0 + at);
    let mut buf = plain.clone();
    fx.post_pass(theme, &hits, &mut buf);
    (plain, buf)
}

/// The changed cells of a frame, as `(row, first, last)`.
fn lit(plain: &Buffer, buf: &Buffer) -> Option<(u16, u16, u16)> {
    let cells: Vec<_> = plain
        .area
        .positions()
        .filter(|p| plain[*p] != buf[*p])
        .collect();
    let row = cells.first()?.y;
    assert!(cells.iter().all(|p| p.y == row), "one row only");
    let xs = || cells.iter().map(|p| p.x);
    Some((row, xs().min()?, xs().max()?))
}

/// F15: the glint runs on the panel's lower edge at every height, from the
/// far side to the findings entry, and stops there.
#[test]
fn the_glint_runs_along_the_lower_edge_to_the_findings() {
    let theme = truecolor();
    let ms = Duration::from_millis;
    for rows in 1..=3 {
        // The entry at the right, as by default.
        let at = |t| {
            let (plain, buf) = glint_at(&theme, rows, (60, 10), ms(t));
            for p in plain.area.positions() {
                assert_eq!(plain[p].symbol(), buf[p].symbol(), "no text changes");
            }
            lit(&plain, &buf)
        };
        let (row, first, _) = at(20).expect("it starts");
        assert_eq!((row, first), (rows - 1, 0), "at the far side");
        let (_, early, _) = at(150).expect("running");
        let (_, late, last) = at(330).expect("arriving");
        assert!(early < late, "{rows}: it moves on");
        assert!(
            late >= 56 && (60..70).contains(&last),
            "{rows}: it rests at the entry: {late}..{last}"
        );
        assert_eq!(at(400), None, "{rows}: and is gone");
        // `[ui.bars]` moved the entry to the left: it comes from the right.
        let (plain, buf) = glint_at(&theme, rows, (1, 10), ms(20));
        assert_eq!(lit(&plain, &buf).map(|l| l.2), Some(79));
        let (plain, buf) = glint_at(&theme, rows, (1, 10), ms(330));
        assert!(lit(&plain, &buf).is_some_and(|l| l.1 >= 1 && l.2 < 16));
    }
}

/// The glint in few or no colours is one still step at the entry; with the
/// entry hidden there is none.
#[test]
fn the_glint_degrades_and_needs_its_entry() {
    for depth in [Depth::C16, Depth::None] {
        let theme = Theme::builtin(crate::theme::palette::PaletteId::Graphite, depth);
        for rows in 1..=3 {
            let d = Kind::Glint.duration();
            let (plain, start) = glint_at(&theme, rows, (60, 10), Duration::ZERO);
            let (_, later) = glint_at(&theme, rows, (60, 10), d / 4);
            let (_, half) = glint_at(&theme, rows, (60, 10), d / 2);
            assert_eq!(lit(&plain, &start), Some((rows - 1, 58, 69)), "{depth:?}");
            assert_eq!(start, later, "{depth:?}: it does not move");
            assert_eq!(plain, half, "{depth:?}");
        }
    }
    let theme = truecolor();
    let (plain, buf) = glint_at(&theme, 3, (60, 0), Duration::from_millis(100));
    assert_eq!(plain, buf);
}

/// TAGS: a stamp comes up left to right in its own cells, never in others.
#[test]
fn a_stamp_runs_left_to_right_over_the_tag_only() {
    let theme = truecolor();
    let (plain, buf) = drawn(&theme, Kind::TagStamp, Duration::from_millis(60));
    let sunk = |x: u16| buf[(x, 5)].fg == buf[(x, 5)].bg;
    assert!(!sunk(40) && sunk(53), "the left end first");
    assert_ne!(buf[(40, 5)].bg, plain[(40, 5)].bg, "lit as it lands");
    for p in plain.area.positions() {
        if p.y != 5 || !(40..54).contains(&p.x) {
            assert_eq!(plain[p], buf[p], "{p:?}");
        }
    }
}

/// The stamp's front runs on the shared curve (user decision 2026-12-30: no
/// linear movement), every cell is lit when it is through, and it ends plain.
#[test]
fn a_stamps_front_follows_the_shared_curve() {
    let theme = truecolor();
    let run = Kind::TagStamp.duration().mul_f32(STAMP_RUN);
    let mut fronts = Vec::new();
    for ms in (0..run.as_millis() as u64).step_by(10) {
        let t = Duration::from_millis(ms);
        let (_, buf) = drawn(&theme, Kind::TagStamp, t);
        let here = (40..54).filter(|x| buf[(*x, 5)].fg != buf[(*x, 5)].bg);
        let want = motion::ease(t.as_secs_f32() / run.as_secs_f32()) * 14.0;
        let here = here.count();
        assert!(
            (here as f32 - want.floor() - 1.0).abs() <= 1.0,
            "{ms} ms: {here} cells, the curve is at {want}"
        );
        fronts.push(here);
    }
    assert!(fronts.is_sorted(), "{fronts:?}");
    // Not linear: half the text is there well before half the run.
    assert!(fronts[fronts.len() * 2 / 5] >= 9, "{fronts:?}");
    let (plain, buf) = drawn(&theme, Kind::TagStamp, run);
    for x in 40..54 {
        assert_ne!(buf[(x, 5)].fg, buf[(x, 5)].bg, "{x} is there");
    }
    assert_ne!(buf[(53, 5)].bg, plain[(53, 5)].bg, "and still lit");
    let (plain, end) = drawn(&theme, Kind::TagStamp, Kind::TagStamp.duration());
    assert_eq!(plain, end);
}

/// A glow leaves every letter as it is.
#[test]
fn a_glow_only_warms_the_ground() {
    let theme = truecolor();
    let (plain, buf) = drawn(&theme, Kind::TagFound, Duration::from_millis(30));
    for x in 0..80 {
        let (a, b) = (&plain[(x, 5)], &buf[(x, 5)]);
        assert_eq!((a.symbol(), a.fg), (b.symbol(), b.fg));
        assert_ne!(a.bg, b.bg);
    }
}
