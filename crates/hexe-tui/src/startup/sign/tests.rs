use super::*;
use crate::theme::Theme;

fn geom() -> Geom {
    Geom::new(100, 30, 88, 12).unwrap()
}

fn sign(seed: u64) -> Sign {
    Sign::new(Kit::new(&Theme::dark()), geom(), Under::Horizon, seed)
}

fn run(s: &mut Sign, seconds: f32) {
    for _ in 0..(seconds / DT) as usize {
        s.event(Event::Tick);
    }
}

fn idle(seed: u64) -> Sign {
    let mut s = sign(seed);
    run(&mut s, 8.0);
    assert_eq!(s.state(), State::Idle);
    s
}

fn lay(s: &mut Sign) -> EggKind {
    for _ in 0..EGG_CLICKS {
        s.event(Event::Click { x: 50, y: 4 });
        run(s, 0.1);
    }
    s.egg().expect("five clicks start an egg")
}

/// One tick, checked: no grain moves or changes colour more than the
/// limits allow.
fn tick_checked(s: &mut Sign, what: &str) {
    let before: Vec<(V, C, f32)> = s.grains().iter().map(|g| (g.pos, g.col, g.alpha)).collect();
    s.event(Event::Tick);
    for (g, (pos, col, alpha)) in s.grains().iter().zip(before) {
        let moved = g.pos.sub(pos).len();
        assert!(
            moved <= MAX_STEP + 1e-3,
            "{what}: a grain moved {moved} in one step"
        );
        let tint = g.col.diff(col).max((g.alpha - alpha).abs());
        assert!(
            tint <= MAX_TINT + 1e-4,
            "{what}: a grain's colour changed {tint} in one step"
        );
        assert!(
            g.pos.0.is_finite() && g.pos.1.is_finite(),
            "{what}: a grain is lost"
        );
    }
}

/// How much of the picture changed between two frames: the mean
/// difference over all half cells.
fn change(a: &Picture, b: &Picture) -> f32 {
    let (w, h) = a.size();
    let mut sum = 0.0;
    for y in 0..h {
        for x in 0..w {
            let (p, q) = (a.seen(x, y), b.seen(x, y));
            sum += p.0.diff(q.0) + p.1.diff(q.1);
        }
    }
    sum / (f32::from(w) * f32::from(h) * 2.0)
}

/// The frames that count as "at a state change": the two after it.
const AT_CHANGE: f32 = 0.07;

/// Runs `s` for `seconds` at 30 frames a second, every step checked, and
/// sorts each frame's change: at a state change (the two frames after one) or
/// within a state. Frames lit by lightning are left out: the strike is
/// the one thing that starts at once.
fn film(s: &mut Sign, seconds: f32, what: &str, at: &mut f32, within: &mut f32) {
    let mut last = s.paint();
    let mut state = s.state();
    let mut since = 1.0;
    for step in 0..(seconds / DT) as usize {
        tick_checked(s, what);
        since += DT;
        if s.state() != state {
            state = s.state();
            since = 0.0;
        }
        if step % 4 != 3 {
            continue;
        }
        let now = s.paint();
        let d = change(&last, &now);
        last = now;
        if s.strikes.iter().flatten().any(|age| *age < 0.5) {
            continue;
        }
        if since < AT_CHANGE {
            if d > *at {
                println!("  {what}: {d:.4} at {:?} + {since:.2} s", s.state());
            }
            *at = at.max(d);
        } else {
            *within = within.max(d);
        }
    }
}

#[test]
fn the_start_runs_through_its_states_in_about_six_seconds() {
    let mut s = sign(1);
    let mut seen = vec![s.state()];
    let mut t = 0.0;
    while s.state() != State::Idle && t < 10.0 {
        s.event(Event::Tick);
        t += DT;
        if seen.last() != Some(&s.state()) {
            seen.push(s.state());
        }
    }
    assert_eq!(
        seen,
        [
            State::Storm,
            State::Ignite,
            State::Alive,
            State::Rise,
            State::Idle
        ]
    );
    assert!((5.5..6.6).contains(&t), "the start took {t} s");
    // Lightning: soft, and never more than three strikes a second.
    for pair in STRIKES.windows(2) {
        assert!(pair[1] - pair[0] > 1.0 / 3.0);
    }
}

#[test]
fn at_rest_the_letters_are_exactly_her_art() {
    let s = idle(2);
    let pic = s.paint();
    let g = s.geom();
    for y in 0..art::BODY {
        for x in 0..art::W {
            let want = art::at(x, y);
            if want == ' ' {
                continue;
            }
            let cell = pic.cell(g.sx + ART_X + x as u16, g.top + ART_Y + y as u16);
            assert_eq!(cell.map(|c| c.ch), Some(want), "column {x}, row {y}");
        }
    }
    assert!(s.grains().iter().all(|g| g.resting() && g.alpha > 0.99));
}

#[test]
fn nothing_jumps_over_the_start_the_eggs_and_their_ends() {
    let (mut at, mut within) = (0.0f32, 0.0f32);
    let mut s = sign(3);
    film(&mut s, 8.0, "start", &mut at, &mut within);
    for round in 0..EggKind::ALL.len() {
        let kind = lay(&mut s);
        let what = format!("egg {} (round {round})", kind.name());
        film(&mut s, 13.0, &what, &mut at, &mut within);
        assert_eq!(s.state(), State::Idle, "{what} did not come home");
        assert!(s.grains().iter().all(Grain::resting), "{what}");
    }
    s.event(Event::Opened);
    film(&mut s, 1.0, "leave", &mut at, &mut within);
    s.event(Event::Refused);
    film(&mut s, 2.0, "refused", &mut at, &mut within);
    assert_eq!(s.state(), State::Idle);
    println!("picture change per frame: at a state change {at:.4}, within the effects {within:.4}");
    assert!(
        at <= within,
        "a state change shows: {at} per frame, the effects themselves reach {within}"
    );
}

#[test]
fn a_skip_at_any_moment_arrives_within_a_quarter_second_without_a_cut() {
    let mut rng = Rng::new(11);
    let (mut at, mut within) = (0.0f32, 0.0f32);
    // What the picture changes per frame without a skip.
    let mut edge = 0.0f32;
    film(&mut sign(4), 7.0, "plain", &mut edge, &mut within);
    let within = within.max(edge);
    for round in 0..40 {
        let mut s = sign(100 + round);
        let when = rng.range(0.0, 6.4);
        let what = format!("skip at {when:.2} s");
        for _ in 0..(when / DT) as usize {
            tick_checked(&mut s, &what);
        }
        let lit = s.strikes.iter().flatten().any(|a| *a < 0.5);
        s.event(Event::Skip);
        assert_eq!(s.state(), State::Idle);
        let (mut a, mut b) = (0.0f32, 0.0f32);
        film(&mut s, HASTE + 0.02, &what, &mut a, &mut b);
        if !lit {
            at = at.max(a).max(b);
        }
        let targets = s.targets();
        for (i, (f, t)) in s.vals.iter().zip(targets).enumerate() {
            // Heat and sparks only ever decay; they are nearly out.
            let slack = if i >= Val::Heat as usize { 0.2 } else { 0.03 };
            assert!(
                (f.x - t).abs() < slack,
                "{what}: value {i} is {} not {t}",
                f.x
            );
        }
        for g in s.grains() {
            assert!(
                g.pos.sub(g.home).len() < 0.2 && g.alpha > 0.95,
                "{what}: {g:?}"
            );
        }
        assert!(s.picker_out(), "{what}");
    }
    println!("picture change per frame: after a skip {at:.4}, a plain start {within:.4}");
    assert!(
        at <= within * 2.0,
        "a skip cuts: {at} per frame against {within}"
    );
}

#[test]
fn every_event_is_valid_in_every_state() {
    let mut rng = Rng::new(5);
    for round in 0..30 {
        let mut s = sign(round);
        for _ in 0..400 {
            let n = rng.below(40);
            for _ in 0..n {
                tick_checked(&mut s, "fuzz");
            }
            match rng.below(9) {
                0 => s.event(Event::Skip),
                1..=4 => s.event(Event::Click {
                    x: 45 + rng.below(9) as u16,
                    y: 3,
                }),
                5 => s.event(Event::Opened),
                6 => s.event(Event::Refused),
                7 => {
                    let (w, h) = (60 + rng.below(140) as u16, 22 + rng.below(40) as u16);
                    if let Some(g) = Geom::new(w, h, w - 4, 9 + rng.below(4) as u16) {
                        s.event(Event::Resize(g));
                    }
                }
                _ => s.advance(Duration::from_millis(rng.below(900) as u64)),
            }
            let pic = s.paint();
            assert_eq!(pic.size(), (s.geom().w, s.geom().h));
        }
        // Whatever happened, it comes to rest.
        s.event(Event::Refused);
        run(&mut s, 16.0);
        assert!(
            matches!(s.state(), State::Idle | State::Leave),
            "{:?}",
            s.state()
        );
        assert!(s.grains().iter().all(Grain::resting));
    }
}

#[test]
fn five_clicks_start_an_egg_and_none_repeats_before_all_were_shown() {
    let mut s = idle(6);
    // Four clicks are not enough, and slow clicks never are.
    for _ in 0..4 {
        s.event(Event::Click { x: 50, y: 4 });
    }
    assert_eq!(s.egg(), None);
    run(&mut s, 2.0);
    s.event(Event::Click { x: 50, y: 4 });
    assert_eq!(s.egg(), None);
    run(&mut s, 2.0);
    for round in 0..2 {
        let mut seen = Vec::new();
        for _ in 0..EggKind::ALL.len() {
            let kind = lay(&mut s);
            assert!(!seen.contains(&kind), "round {round}: {kind:?} twice");
            seen.push(kind);
            // Clicks during an egg do nothing.
            s.event(Event::Click { x: 50, y: 4 });
            run(&mut s, 13.0);
            assert_eq!(s.state(), State::Idle);
        }
    }
}

#[test]
fn clicks_and_keys_before_idle_do_not_start_an_egg() {
    let mut s = sign(7);
    run(&mut s, 2.0);
    for _ in 0..8 {
        s.event(Event::Click { x: 50, y: 12 });
    }
    assert_eq!(s.state(), State::Ignite);
}

#[test]
fn the_simulation_does_not_depend_on_the_frame_rate() {
    let total = Duration::from_millis(7000);
    let mut a = sign(8);
    let mut b = sign(8);
    let mut left = total;
    while left > Duration::ZERO {
        let d = left.min(Duration::from_millis(7));
        a.advance(d);
        left -= d;
    }
    let mut left = total;
    while left > Duration::ZERO {
        let d = left.min(Duration::from_millis(61));
        b.advance(d);
        left -= d;
    }
    assert_eq!(a.state(), b.state());
    for (x, y) in a.grains().iter().zip(b.grains()) {
        assert!(x.pos.sub(y.pos).len() < 0.05);
    }
    assert!((a.val(Val::Picker) - b.val(Val::Picker)).abs() < 0.02);
}

#[test]
fn the_same_seed_gives_the_same_start() {
    let frame = |seed| {
        let mut s = sign(seed);
        run(&mut s, 4.0);
        s.paint()
    };
    assert_eq!(frame(9), frame(9));
    assert_ne!(frame(9), frame(10));
}

#[test]
fn opening_a_project_calms_the_sign_and_a_refusal_wakes_it() {
    let mut s = idle(12);
    lay(&mut s);
    run(&mut s, 2.0);
    s.event(Event::Opened);
    assert_eq!(s.state(), State::Leave);
    run(&mut s, 3.0);
    assert_eq!(s.state(), State::Leave);
    assert!(s.val(Val::Run) < 0.02 && s.val(Val::Egg) < 0.02);
    assert!(s.grains().iter().all(Grain::resting));
    assert_eq!(s.frame(), FRAME_IDLE);
    s.event(Event::Refused);
    run(&mut s, 3.0);
    assert_eq!(s.state(), State::Idle);
    assert!(s.val(Val::Run) > 0.98);
}

#[test]
fn the_hexdump_is_derived_from_its_text() {
    assert_eq!(
        eggs::dump_lines(),
        [
            "00000000  74 65 6c 6c 20 79 6f 75 72  |tell your|",
            "00000009  20 66 72 69 65 6e 64 73 21  | friends!|",
        ]
    );
}
