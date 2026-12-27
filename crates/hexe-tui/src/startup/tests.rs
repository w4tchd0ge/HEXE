use std::path::PathBuf;

use hexe_core::project::{OpenMode, RecentProject};

use super::*;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::project::KnownProject;

fn config() -> Config {
    match crate::config::from_sources(Path::new(""), &crate::config::Sources::default()) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

fn info() -> ProjectInfo {
    ProjectInfo {
        root: Some(PathBuf::from("/d/projects")),
        recent: vec![RecentProject {
            path: PathBuf::from("/work/engagement"),
            name: "engagement".into(),
            opened: 1,
        }],
        known: vec![KnownProject {
            path: PathBuf::from("/d/projects/acme"),
            name: "acme".into(),
        }],
        ..ProjectInfo::default()
    }
}

fn key(c: char) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(c)))
}

fn draw(prompt: &Prompt, w: u16, h: u16) -> (String, HitMap) {
    use ratatui::backend::TestBackend;
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    if let Err(e) =
        term.draw(|f| hits = crate::ui::render_startup(&prompt.state, prompt.sign.as_ref(), f))
    {
        panic!("{e}");
    }
    let buf = term.backend().buffer();
    let mut out = String::new();
    for y in 0..h {
        for x in 0..w {
            out.push_str(buf.cell((x, y)).map_or(" ", |c| c.symbol()));
        }
        out.push('\n');
    }
    (out, hits)
}

#[test]
fn the_prompt_renders() {
    let p = Prompt::new(&config(), info());
    let (screen, _) = draw(&p, 80, 24);
    insta::assert_snapshot!("startup_prompt_80x24", screen);
    let (small, _) = draw(&p, 60, 16);
    insta::assert_snapshot!("startup_prompt_60x16", small);
}

#[test]
fn enter_opens_a_temporary_project_and_waits() {
    let mut p = Prompt::new(&config(), info());
    let step = p.handle(&Action::Confirm);
    assert!(
        matches!(&step, Step::Open(t) if t.temporary && t.path == Path::new("/d/temporary")),
        "{step:?}"
    );
    // While it opens, input does nothing (not even Esc).
    assert_eq!(p.handle(&key('x')), Step::Stay);
    assert_eq!(p.handle(&Action::Cancel), Step::Stay);
    let (screen, _) = draw(&p, 80, 24);
    assert!(screen.contains("Checking…"), "{screen}");
}

#[test]
fn a_refusal_shows_inline_and_keeps_the_text() {
    let mut p = Prompt::new(&config(), info());
    for c in "acme".chars() {
        p.handle(&key(c));
    }
    let step = p.handle(&Action::Confirm);
    assert!(
        matches!(&step, Step::Open(t) if !t.temporary && t.path == Path::new("/d/projects/acme")),
        "{step:?}"
    );
    p.refused(ProjectRefusal::Locked(Some(4242)));
    let (screen, _) = draw(&p, 80, 24);
    assert!(
        screen.contains("acme is open in another hexe · pid 4242"),
        "{screen}"
    );
    assert!(screen.contains("› acme"), "{screen}");
    // Input works again.
    assert_eq!(p.handle(&Action::ScrollDown), Step::Stay);
}

#[test]
fn a_missing_path_names_the_create_row_and_selects_it() {
    // CQ-8 (b): `No project at … · New project… creates it`, but the row
    // is `Create project in …`, and Enter picked `Open …` again.
    let mut p = Prompt::new(&config(), info());
    for c in "../x/escaped".chars() {
        p.handle(&key(c));
    }
    let step = p.handle(&Action::Confirm);
    assert!(
        matches!(&step, Step::Open(t) if t.mode == OpenMode::Open),
        "{step:?}"
    );
    p.refused(ProjectRefusal::NotFound("/d/x/escaped".into()));
    let (screen, _) = draw(&p, 80, 24);
    assert!(
        screen.contains("No project at /d/x/escaped · Create project below creates it"),
        "{screen}"
    );
    assert!(!screen.contains("New project…"), "{screen}");
    assert!(
        screen.contains("▸ Create project in ../x/escaped"),
        "{screen}"
    );
    // Enter now takes the row that can succeed.
    let step = p.handle(&Action::Confirm);
    assert!(
        matches!(&step, Step::Open(t) if t.mode == OpenMode::Create && !t.temporary),
        "{step:?}"
    );
}

#[test]
fn esc_clears_the_text_then_quits() {
    let mut p = Prompt::new(&config(), info());
    p.handle(&key('a'));
    assert_eq!(p.handle(&Action::Cancel), Step::Stay);
    let (screen, _) = draw(&p, 80, 24);
    assert!(screen.contains("Temporary project"), "{screen}");
    assert_eq!(p.handle(&Action::Cancel), Step::Quit);
    let mut p = Prompt::new(&config(), info());
    assert_eq!(p.handle(&Action::Quit), Step::Quit);
}

#[test]
fn clicks_pick_rows_and_the_backdrop_is_inert() {
    let mut p = Prompt::new(&config(), info());
    let (_, hits) = draw(&p, 80, 24);
    let at = |x: u16, y: u16| crate::action::MouseAt {
        column: x,
        row: y,
        target: hits.hit(x, y).cloned(),
        mods: Mods::NONE,
    };
    assert_eq!(hits.hit(0, 23), Some(&HitTarget::Backdrop));
    assert_eq!(p.handle(&Action::Click(at(0, 23))), Step::Stay);
    // The second row is the recent project.
    let row = (0..24u16).find_map(|y| {
        (0..80u16).find_map(|x| match hits.hit(x, y) {
            Some(HitTarget::PaletteRow(1)) => Some((x, y)),
            _ => None,
        })
    });
    let Some((x, y)) = row else {
        panic!("no row 1");
    };
    let _ = at(x, y);
    let step = p.handle(&Action::ActivateRow(1));
    assert!(
        matches!(&step, Step::Open(t) if t.path == Path::new("/work/engagement")),
        "{step:?}"
    );
}

/// The cell of the first row whose text holds `needle`, with its target.
fn row_cell(screen: &str, hits: &HitMap, needle: &str) -> (u16, u16, Option<HitTarget>) {
    let y = screen
        .lines()
        .position(|l| l.contains(needle))
        .and_then(|y| u16::try_from(y).ok());
    let Some(y) = y else {
        panic!("no row with {needle:?}: {screen}");
    };
    (10, y, hits.hit(10, y).cloned())
}

/// QA-2917 (playtest B6): in the startup prompt, Enter on the New project
/// row with nothing typed creates the project named by today's date, as
/// New project… in the app does (one function for both). It was a
/// disabled hint: Enter did nothing and said nothing. The mouse does the
/// same on the row, and a date already taken gives `<date>-2`.
#[test]
fn enter_or_a_click_on_the_empty_new_project_row_creates_the_date_named_project() {
    let today = "2026-11-18"; // the mock day of the test clock
    let is_dated = |step: &Step, name: &str| {
        matches!(step, Step::Open(t)
            if t.mode == OpenMode::Create
                && !t.temporary
                && t.parent_made_on_open
                && t.label == name
                && t.path == Path::new("/d/projects").join(name))
    };
    // Keyboard: down to the last row, Enter.
    let mut p = Prompt::new(&config(), info());
    assert_eq!(
        p.state.theme.shell,
        crate::shell::Shell::Lens,
        "the prompt is a lens screen"
    );
    let (screen, _) = draw(&p, 80, 24);
    assert!(
        screen.contains(&format!(
            "Create project {today}  Enter creates it · or type a name, or a path"
        )),
        "{screen}"
    );
    for _ in 0..3 {
        assert_eq!(p.handle(&Action::ScrollDown), Step::Stay);
    }
    let (screen, _) = draw(&p, 80, 24);
    assert!(
        screen.contains(&format!("▸ Create project {today}")),
        "{screen}"
    );
    let step = p.handle(&Action::Confirm);
    assert!(is_dated(&step, today), "{step:?}");
    let (screen, _) = draw(&p, 80, 24);
    assert!(screen.contains("Checking…"), "{screen}");

    // Mouse: a press leaves the highlight where it is (QA-MENU-1: moving it
    // scrolled a long list under the pointer), and the release on the row (a
    // list row's `ActivateRow`, also the second press of a double click)
    // creates the same project.
    let mut p = Prompt::new(&config(), info());
    let (screen, hits) = draw(&p, 80, 24);
    let (x, y, target) = row_cell(&screen, &hits, "Create project");
    assert_eq!(target, Some(HitTarget::PaletteRow(3)), "{screen}");
    let at = crate::action::MouseAt {
        column: x,
        row: y,
        target,
        mods: Mods::NONE,
    };
    assert_eq!(p.handle(&Action::Click(at.clone())), Step::Stay);
    let (screen, _) = draw(&p, 80, 24);
    assert!(screen.contains("▸ Temporary project"), "{screen}");
    let step = p.handle(&Action::ActivateRow(3));
    assert!(is_dated(&step, today), "{step:?}");
    let mut p = Prompt::new(&config(), info());
    assert_eq!(p.handle(&Action::DoubleClick(at)), Step::Stay);
    let step = p.handle(&Action::ActivateRow(3));
    assert!(is_dated(&step, today), "{step:?}");

    // The date is taken: the row names the next free one and creates it.
    let mut taken = info();
    taken.known.push(KnownProject {
        path: PathBuf::from(format!("/d/projects/{today}")),
        name: today.into(),
    });
    let mut p = Prompt::new(&config(), taken);
    let (screen, _) = draw(&p, 80, 24);
    assert!(
        screen.contains(&format!(
            "Create project {today}-2  {today} is taken · Enter creates this"
        )),
        "{screen}"
    );
    for _ in 0..9 {
        p.handle(&Action::ScrollDown);
    }
    let step = p.handle(&Action::Confirm);
    assert!(is_dated(&step, &format!("{today}-2")), "{step:?}");

    // No data directory: the row says what to do and Enter stays.
    let mut none = info();
    none.root = None;
    let mut p = Prompt::new(&config(), none);
    for _ in 0..9 {
        p.handle(&Action::ScrollDown);
    }
    let (screen, _) = draw(&p, 80, 24);
    assert!(screen.contains("▸ Type a project name"), "{screen}");
    assert_eq!(p.handle(&Action::Confirm), Step::Stay);
}

/// A prompt with the moving sign on a `w`×`h` screen.
fn moving(w: u16, h: u16, under: sign::Under, seed: u64) -> Prompt {
    let mut p = Prompt::new(&config(), info());
    p.animate(Rect::new(0, 0, w, h), under, seed);
    assert!(p.sign.is_some(), "{w}x{h} has room for the sign");
    p
}

fn advance(p: &mut Prompt, ms: u64) {
    if let Some(s) = &mut p.sign {
        s.advance(std::time::Duration::from_millis(ms));
    }
}

fn click_at(hits: &HitMap, x: u16, y: u16) -> Action {
    Action::Click(crate::action::MouseAt {
        column: x,
        row: y,
        target: hits.hit(x, y).cloned(),
        mods: Mods::NONE,
    })
}

/// With `HEXE_SIGN_FRAMES=<dir>`: writes the start, each easter egg and
/// the picker in use as frame dumps for `scripts/eyecandy-gif.py`, at
/// 173x53 and 80x24.
#[test]
#[ignore = "writes frame dumps for GIFs; set HEXE_SIGN_FRAMES"]
fn record_start_sign_frames() {
    use crate::testkit::recorder::{Recorder, FRAME_MS};
    use ratatui::backend::TestBackend;
    let Some(dir) = std::env::var_os("HEXE_SIGN_FRAMES").map(std::path::PathBuf::from) else {
        return;
    };
    let only = std::env::var("HEXE_SIGN_ONLY").ok();
    std::fs::create_dir_all(&dir).unwrap();
    let shoot = |p: &mut Prompt, term: &mut Terminal<TestBackend>, rec: &mut Recorder, ms: u64| {
        let mut hits = HitMap::new();
        for _ in 0..ms.div_ceil(FRAME_MS) {
            advance(p, FRAME_MS);
            let size = term.size().unwrap();
            p.fit(Rect::new(0, 0, size.width, size.height));
            term.draw(|f| hits = crate::ui::render_startup(&p.state, p.sign.as_ref(), f))
                .unwrap();
            rec.frame_of(term.backend().buffer());
        }
        hits
    };
    for (w, h) in [(173u16, 53u16), (80, 24)] {
        let write = |name: &str, rec: &Recorder| {
            let file = dir.join(format!("{name}-{w}x{h}.json"));
            std::fs::write(&file, rec.json(name, "start sign").to_string()).unwrap();
        };
        let wanted = |name: &str| only.as_deref().is_none_or(|o| name.contains(o));
        // The start, then the picker in use: typing, moving, a click.
        for (i, under) in sign::Under::ALL.into_iter().enumerate() {
            let name = format!("intro-{}", under.name().to_lowercase());
            if !wanted(&name) {
                continue;
            }
            let mut p = moving(w, h, under, 40 + i as u64);
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut rec = Recorder::themed(&p.state.theme, Rect::new(0, 0, w, h));
            shoot(&mut p, &mut term, &mut rec, 9000);
            if i == 0 {
                for c in "acme".chars() {
                    p.handle(&key(c));
                    shoot(&mut p, &mut term, &mut rec, 200);
                }
                shoot(&mut p, &mut term, &mut rec, 800);
                p.handle(&Action::Cancel);
                shoot(&mut p, &mut term, &mut rec, 300);
                for _ in 0..3 {
                    p.handle(&Action::ScrollDown);
                    shoot(&mut p, &mut term, &mut rec, 250);
                }
                shoot(&mut p, &mut term, &mut rec, 1200);
            }
            write(&name, &rec);
        }
        // A skip in the middle of the storm.
        if wanted("skip") {
            let mut p = moving(w, h, sign::Under::Horizon, 3);
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut rec = Recorder::themed(&p.state.theme, Rect::new(0, 0, w, h));
            shoot(&mut p, &mut term, &mut rec, 1000);
            p.handle(&Action::Confirm);
            shoot(&mut p, &mut term, &mut rec, 2500);
            write("skip", &rec);
        }
        // Each egg: five clicks on the sign, the egg, and home again.
        let mut p = moving(w, h, sign::Under::Circuit, 5);
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut rec = Recorder::themed(&p.state.theme, Rect::new(0, 0, w, h));
        p.handle(&Action::Confirm);
        let mut hits = shoot(&mut p, &mut term, &mut rec, 1500);
        for _ in 0..sign::EggKind::ALL.len() {
            let mut rec = Recorder::themed(&p.state.theme, Rect::new(0, 0, w, h));
            shoot(&mut p, &mut term, &mut rec, 500);
            for _ in 0..sign::EGG_CLICKS {
                let on = p.sign.as_ref().map(Sign::rect).expect("a sign");
                p.handle(&click_at(&hits, on.x + on.width / 2, on.y + 4));
                hits = shoot(&mut p, &mut term, &mut rec, 130);
            }
            let kind = p.sign.as_ref().and_then(Sign::egg).expect("an egg");
            hits = shoot(&mut p, &mut term, &mut rec, 11_000);
            if wanted(kind.name()) {
                write(&format!("egg-{}", kind.name()), &rec);
            }
        }
    }
}

fn run_sign(p: &mut Prompt, ms: u64) {
    for _ in 0..ms / 10 {
        advance(p, 10);
    }
}

fn state_of(p: &Prompt) -> sign::State {
    p.sign.as_ref().map(Sign::state).expect("a sign")
}

/// During the start Esc, Enter, Space and a left click only skip: no
/// project opens and hexe does not quit; other keys do nothing.
#[test]
fn the_four_skip_inputs_only_skip_the_start() {
    let space = key(' ');
    for (name, action) in [
        ("enter", Action::Confirm),
        ("esc", Action::Cancel),
        ("space", space),
        ("click", click_at(&HitMap::new(), 40, 12)),
    ] {
        let mut p = moving(100, 30, sign::Under::Mirror, 1);
        run_sign(&mut p, 700);
        assert_eq!(state_of(&p), sign::State::Storm);
        // Another key does nothing, and is not typed ahead.
        assert_eq!(p.handle(&key('x')), Step::Stay, "{name}");
        assert_eq!(state_of(&p), sign::State::Storm);
        assert_eq!(p.handle(&action), Step::Stay, "{name} only skips");
        assert_eq!(state_of(&p), sign::State::Idle, "{name}");
        // The key repeating while the skip arrives is not a pick either.
        assert_eq!(p.handle(&action), Step::Stay, "{name} again");
        assert!(p.pending.is_none(), "{name}");
        run_sign(&mut p, 300);
        let s = p.sign.as_ref().unwrap();
        assert!(s.picker_out() && !s.arriving(), "{name}: there in 250 ms");
        let (screen, _) = draw(&p, 100, 30);
        assert!(screen.contains("Open a project"), "{name}\n{screen}");
        assert!(!screen.contains("› x"), "{name}: nothing was typed ahead");
    }
    // Leaving always works.
    let mut p = moving(100, 30, sign::Under::Mirror, 1);
    assert_eq!(p.handle(&Action::Quit), Step::Quit);
}

/// The picker takes keys as soon as it shows, and Enter opens once the
/// start is over.
#[test]
fn the_picker_takes_input_as_soon_as_it_shows() {
    let mut p = moving(100, 30, sign::Under::Scope, 2);
    run_sign(&mut p, 5600);
    assert_eq!(state_of(&p), sign::State::Rise);
    assert!(p.sign.as_ref().unwrap().picker_visible());
    assert_eq!(p.handle(&key('a')), Step::Stay);
    assert_eq!(p.picker().unwrap().query.text(), "a");
    run_sign(&mut p, 2500);
    assert_eq!(state_of(&p), sign::State::Idle);
    assert!(matches!(p.handle(&Action::Confirm), Step::Open(_)));
    assert_eq!(state_of(&p), sign::State::Leave, "a pick calms the sign");
    p.refused(ProjectRefusal::Other {
        path: PathBuf::from("/x"),
        reason: "no".into(),
    });
    assert_eq!(state_of(&p), sign::State::Return);
}

/// Five clicks on the sign start an egg; the list stays usable.
#[test]
fn five_clicks_on_the_sign_start_an_egg_and_the_list_still_works() {
    let mut p = moving(100, 30, sign::Under::Tesla, 3);
    p.handle(&Action::Confirm);
    run_sign(&mut p, 600);
    let (_, hits) = draw(&p, 100, 30);
    assert_eq!(
        hits.hit(50, 5),
        Some(&HitTarget::Node(sign_node())),
        "the sign is its node"
    );
    for _ in 0..sign::EGG_CLICKS {
        assert_eq!(p.handle(&click_at(&hits, 50, 5)), Step::Stay);
        run_sign(&mut p, 100);
    }
    assert!(matches!(state_of(&p), sign::State::Egg(_)));
    let before = p.picker().unwrap().selected;
    p.handle(&Action::ScrollDown);
    assert_eq!(p.picker().unwrap().selected, before + 1);
    let (screen, hits) = draw(&p, 100, 30);
    assert!(screen.contains("Temporary project"), "{screen}");
    assert!(
        (0..30).any(|y| matches!(hits.hit(10, y), Some(HitTarget::PaletteRow(_)))),
        "the rows take the mouse during an egg"
    );
    // A click beside the sign is no egg click and no pick.
    assert_eq!(p.handle(&click_at(&hits, 2, 3)), Step::Stay);
}

/// Rule 10: the sign is one node with HEXE's own label and no action,
/// and nothing the animation does changes the tree.
#[test]
fn the_tree_is_the_same_whatever_the_sign_shows() {
    let plain = crate::tree::snapshot::snapshot(&tree());
    insta::assert_snapshot!("startup_tree", plain);
    let t = tree();
    let node = t.get(sign_node()).expect("the sign's node");
    assert_eq!(node.label.text, "HEXE");
    assert!(node.actions.is_empty() && node.value.is_none());
    let mut p = moving(100, 30, sign::Under::Glitch, 4);
    for _ in 0..40 {
        run_sign(&mut p, 250);
        let (_, hits) = draw(&p, 100, 30);
        p.handle(&click_at(&hits, 50, 5));
        assert_eq!(crate::tree::snapshot::snapshot(&tree()), plain);
    }
}

/// Reduced motion, a terminal without colour and a small screen get the
/// still sign and the picker at once.
#[test]
fn no_motion_draws_the_still_sign_and_the_picker_at_once() {
    let cfg = |text: &str| {
        let sources = crate::config::Sources {
            config: Some(text.to_owned()),
            ..crate::config::Sources::default()
        };
        crate::config::from_sources(Path::new(""), &sources).unwrap()
    };
    let plain = cfg("");
    assert!(motion(&plain, &Prompt::new(&plain, info()).state));
    let reduced = cfg("[ui]\nreduced_motion = true\n");
    assert!(!motion(&reduced, &Prompt::new(&reduced, info()).state));
    let mono = cfg("[ui]\ncolor = \"none\"\n");
    assert!(!motion(&mono, &Prompt::new(&mono, info()).state));
    // FIRSTRUN D3: eye candy off keeps the sign still too (one switch for
    // everything that moves), and the still sign is what is drawn.
    let off = cfg("[ui]\neyecandy = false\n");
    assert!(!motion(&off, &Prompt::new(&off, info()).state));
    // Too small for the sign and the list: nothing moves.
    let mut p = Prompt::new(&plain, info());
    p.animate(Rect::new(0, 0, 59, 30), sign::Under::Mirror, 1);
    assert!(p.sign.is_none());
    p.animate(Rect::new(0, 0, 80, 21), sign::Under::Mirror, 1);
    assert!(p.sign.is_none());
    // A resize below the minimum ends the animation for good.
    let mut p = moving(80, 24, sign::Under::Mirror, 1);
    p.fit(Rect::new(0, 0, 80, 20));
    assert!(p.sign.is_none());
    // Without a sign Enter opens at once, as ever.
    let mut p = Prompt::new(&mono, info());
    let (screen, _) = draw(&p, 80, 24);
    assert!(
        screen.contains("██░ ██") && screen.contains("Open a project"),
        "{screen}"
    );
    assert!(matches!(p.handle(&Action::Confirm), Step::Open(_)));
}

/// The layouts: the moving sign at rest equals the still one, cell for
/// cell of the letters; 100x30 and the compact 60x16.
#[test]
fn the_layouts_hold() {
    let mut p = moving(80, 24, sign::Under::Mirror, 1);
    p.handle(&Action::Confirm);
    run_sign(&mut p, 1000);
    let (moving_screen, _) = draw(&p, 80, 24);
    let still = Prompt::new(&config(), info());
    let (still_screen, _) = draw(&still, 80, 24);
    let rows = |s: &str| {
        s.lines()
            .skip(2)
            .take(5)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for (a, b) in rows(&moving_screen).iter().zip(rows(&still_screen)) {
        // Where the art has a character the moving sign shows the same
        // one (between the letters lives the effect).
        for (m, s) in a.chars().zip(b.chars()).skip(24).take(31) {
            assert!(s == ' ' || m == s, "{a}\n{b}");
        }
    }
    insta::assert_snapshot!("startup_prompt_100x30", draw(&still, 100, 30).0);
    // 80x24: the picker's box ends above the authorised-use line.
    let last = still_screen.lines().nth(23).unwrap();
    assert!(last.contains("Only test systems you own"), "{still_screen}");
    assert!(still_screen
        .lines()
        .nth(12)
        .unwrap()
        .contains("Open a project"));
}
