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
    buf.set_string(0, 0, " ".repeat(usize::from(w)), bar);
    buf.set_string(1, 0, "Held 1", bar);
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

/// The rects the targets of every kind resolve to in [`frame`].
fn hits() -> HitMap {
    let mut hits = HitMap::new();
    hits.place(Rect::new(0, 5, 80, 1), NodeId(5), Part::Body);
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
            row: Some(0),
        }],
        Kind::ToastIn | Kind::ToastOut => vec![Target::Toast],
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
        if !matches!(kind, Kind::Signal | Kind::Held | Kind::ToastOut) {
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
