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
    if let Err(e) = term.draw(|f| hits = crate::ui::render_startup(&prompt.state, f)) {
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
