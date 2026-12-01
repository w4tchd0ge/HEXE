//! QC2 flow tests through the A8 testkit: the one fuzz-menu builder from
//! both entry points (a manual selection with and without matching checks,
//! the insertion dropdown's `Saved Casts` section), New Cast from file…
//! (missing file, run, remembered path), the configurator (each payload
//! kind's fields, validation, the preview, save to config then listed) and
//! the overwrite question. Snapshots at 80×24 and 120×40; the engine is
//! attached but not pumped where a snapshot is taken, so the status bar
//! stays deterministic.

use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use crate::action::Action;
use crate::app::Overlay;
use crate::testkit::{assert_screen, App, RealEngine};
use crate::tools::insertion::InsertionCmd;
use crate::tools::quick_cast_form::{Field, FormMode, Kind};
use crate::tools::{AppRequest, ToolId};

const RAW: &[u8] = b"GET /?q=abc HTTP/1.1\r\nHost: a.test\r\n\r\n";

fn a_test() -> Target {
    Target::new(Scheme::Https, "a.test", 443)
}

/// A Recast tab holding [`RAW`], the request pane focused, `abc` selected.
fn recast_with_selection(app: &mut App) {
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(RAW.to_vec()),
        target: a_test(),
    });
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)))
        .keys("ctrl+home right right right right right right right right");
    app.keys("shift+right shift+right shift+right");
    // Past the `Sent to Recast` toast.
    app.tick(10_000);
}

fn form(app: &App) -> Option<&crate::tools::quick_cast_form::CastForm> {
    match &app.state.overlay {
        Some(Overlay::CastForm(f)) => Some(f),
        _ => None,
    }
}

async fn rig_with_casts(dir: &std::path::Path) -> RealEngine {
    let casts = dir.to_path_buf();
    RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.casts_dir = Some(casts);
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_manual_selection_lists_casts_then_its_checks_then_new_rows() {
    let rig = RealEngine::start().await;
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.attach(&rig);
        recast_with_selection(&mut app);
        app.act(Action::QuickCast);
        let screen = app.screen();
        for want in [
            "Saved Casts",
            "Byte range %00–%ff · 256 requests",
            "New Cast…",
            "Checks for param.value · ",
        ] {
            assert!(screen.contains(want), "{want}: {screen}");
        }
        // Enter's default is still the first saved Cast.
        let Some(Overlay::Menu(m)) = &app.state.overlay else {
            panic!("no menu");
        };
        let sel = m.levels()[0].selected.and_then(|i| m.entries().get(i));
        assert!(
            matches!(sel, Some(crate::menu::Entry::Item(i))
                if matches!(i.action, Action::QuickCastRun { .. })),
            "{sel:?}"
        );
        assert!(m.item(&Action::QuickCastNew).is_some());
        assert!(m.item(&Action::QuickCastFromFile).is_some());
        assert_screen!(app, "quick_cast_menu_with_checks");
    }
}

#[test]
fn without_matching_checks_the_menu_has_no_checks_section() {
    // No engine: no checks; the new rows are still offered.
    let mut app = App::sized(120, 40);
    recast_with_selection(&mut app);
    app.act(Action::QuickCast);
    let screen = app.screen();
    assert!(!screen.contains("Checks for"), "{screen}");
    assert!(screen.contains("New Cast from file…"), "{screen}");
    assert!(screen.contains("New Cast…"), "{screen}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_insertion_dropdown_offers_the_saved_casts_after_its_checks() {
    let rig = RealEngine::start().await;
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.attach(&rig);
        recast_with_selection(&mut app);
        app.act(Action::Insertion(InsertionCmd::Toggle));
        app.act(Action::Insertion(InsertionCmd::Open));
        let screen = app.screen();
        assert!(screen.contains("Saved Casts"), "{screen}");
        assert_screen!(app, "insertion_dropdown_with_casts");
    }
    // A Cast row runs against the hot point and the pane's target.
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    recast_with_selection(&mut app);
    app.act(Action::Insertion(InsertionCmd::Toggle));
    app.act(Action::Insertion(InsertionCmd::Open));
    let captured = app
        .state
        .quick_cast_capture()
        .is_some_and(|s| s.point.is_some());
    assert!(captured, "the dropdown captured the hot point");
    let (x, y) = app.find_text("Numbers 0–999 · 1,000 requests");
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Ritual, "{}", app.screen());
    assert!(
        app.screen().contains("Quick Cast: Numbers"),
        "{}",
        app.screen()
    );
}

#[test]
fn the_from_file_prompt_snapshot_and_a_relative_path() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        recast_with_selection(&mut app);
        app.act(Action::QuickCast);
        let (x, y) = app.find_text("New Cast from file…");
        app.click(x, y);
        assert_eq!(form(&app).map(|f| f.mode), Some(FormMode::FromFile));
        assert_screen!(app, "quick_cast_from_file");
    }
    let mut app = App::sized(120, 40);
    recast_with_selection(&mut app);
    app.act(Action::QuickCastFromFile);
    app.type_text("words.txt");
    app.keys("enter");
    let f = form(&app).expect("still open");
    assert!(
        f.error
            .as_ref()
            .is_some_and(|(_, e)| e.contains("absolute path")),
        "{:?}",
        f.error
    );
    // QA-2421: said once on screen, not on the preview and the help line.
    let screen = app.screen();
    assert_eq!(
        screen.matches("type an absolute path").count(),
        1,
        "{screen}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_from_file_prompt_checks_the_file_then_runs_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = rig_with_casts(&dir.path().join("casts")).await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    recast_with_selection(&mut app);
    // A missing file: the check (off the UI thread) says so in the prompt.
    app.act(Action::QuickCastFromFile);
    let missing = dir.path().join("nope.txt");
    app.type_text(&missing.to_string_lossy());
    app.keys("enter");
    app.wait_for_screen(&mut rig, "no such file").await;
    assert!(form(&app).is_some());
    // A real one runs at once, in a Quick Cast tab named after it.
    let words = dir.path().join("words.txt");
    std::fs::write(&words, "one\ntwo\n").unwrap();
    app.keys("ctrl+a");
    app.type_text(&words.to_string_lossy());
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Quick Cast: words.txt").await;
    assert!(form(&app).is_none() || matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    assert_eq!(app.active(), ToolId::Ritual);
    // The path is remembered for the session.
    app.wait_for_screen(&mut rig, "out of scope").await;
    app.tick(1_100);
    app.act(Action::Cancel);
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)));
    app.act(Action::QuickCastFromFile);
    let shown = form(&app)
        .and_then(|f| f.input(Field::Path))
        .map(|i| i.text().to_owned());
    assert_eq!(shown.as_deref(), Some(&*words.to_string_lossy()));
    app.pump(&mut rig, Duration::from_millis(50)).await;
    rig.shutdown(Duration::from_secs(3)).await;
}

#[test]
fn the_configurator_shows_each_kind_and_its_preview() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        recast_with_selection(&mut app);
        app.act(Action::QuickCast);
        let (x, y) = app.find_text("New Cast…");
        app.click(x, y);
        assert_eq!(form(&app).map(|f| f.mode), Some(FormMode::Build));
        let screen = app.screen();
        assert!(
            screen.contains("256 requests · first: %00 · last: %FF"),
            "{screen}"
        );
        assert_screen!(app, "quick_cast_configurator");
    }
    let mut app = App::sized(120, 40);
    recast_with_selection(&mut app);
    app.act(Action::QuickCastNew);
    // Tab to Payloads, then → through every kind.
    app.keys("tab");
    let wants: [(Kind, &[&str]); 4] = [
        (Kind::Numbers, &["Base", "Min digits", "101 requests"]),
        (Kind::Chars, &["Characters"]),
        (Kind::List, &["Items"]),
        (Kind::File, &["~/wordlists/words.txt"]),
    ];
    for (kind, fields) in wants {
        app.keys("right");
        assert_eq!(form(&app).map(|f| f.kind), Some(kind));
        let screen = app.screen();
        for want in fields {
            assert!(screen.contains(want), "{kind:?} {want}: {screen}");
        }
    }
    // Back to numbers; a zero step is refused inline with the core text.
    app.keys("right right");
    assert_eq!(form(&app).map(|f| f.kind), Some(Kind::Numbers));
    app.keys("tab tab tab"); // From, To, Step
    app.keys("ctrl+a");
    app.type_text("0");
    assert!(app
        .screen()
        .contains("cast.payloads.step: must be at least 1"));
    // Enter on the last field submits; the error names the field.
    app.act(Action::CastForm(
        crate::tools::quick_cast_form::CastFormClick::Run,
    ));
    let f = form(&app).expect("still open");
    assert_eq!(f.focus, Field::NumStep);
    assert!(f.error.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_configurator_saves_to_config_and_the_cast_is_listed() {
    let dir = tempfile::tempdir().unwrap();
    let casts = dir.path().join("casts");
    let mut rig = rig_with_casts(&casts).await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    recast_with_selection(&mut app);
    app.act(Action::QuickCastNew);
    app.type_text("Mine");
    // Save is the last field: → to `config`, Enter runs.
    let save = Field::Save.index();
    app.act(Action::CastForm(
        crate::tools::quick_cast_form::CastFormClick::Next(save),
    ));
    assert!(app.screen().contains("‹ config ›"), "{}", app.screen());
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Quick Cast: Mine").await;
    assert!(casts.join("mine.toml").is_file());
    assert!(rig.engine.handle().casts().get("mine").is_some());
    // It is in the menu at once (past the scope question's grace).
    app.wait_for_screen(&mut rig, "out of scope").await;
    app.tick(1_100);
    app.act(Action::Cancel);
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)));
    app.act(Action::QuickCast);
    assert!(
        app.screen().contains("Mine · 256 requests"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    // Saving it again asks before overwriting; Cancel keeps the form.
    app.act(Action::QuickCastNew);
    app.type_text("Mine");
    app.act(Action::CastForm(
        crate::tools::quick_cast_form::CastFormClick::Next(save),
    ));
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Overwrite the saved Cast?")
        .await;
    assert!(
        app.screen().contains("mine.toml exists"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    let f = form(&app).expect("the form comes back");
    assert!(f
        .error
        .as_ref()
        .is_some_and(|(_, e)| e.contains("choose another name")));
    // Overwrite: Run again, Tab to the button, Enter.
    app.act(Action::CastForm(
        crate::tools::quick_cast_form::CastFormClick::Run,
    ));
    app.wait_for_screen(&mut rig, "Overwrite the saved Cast?")
        .await;
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "Saved Cast Mine").await;
    app.pump(&mut rig, Duration::from_millis(50)).await;
    rig.shutdown(Duration::from_secs(3)).await;
}
