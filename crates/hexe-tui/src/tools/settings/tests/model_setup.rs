//! Settings › Apprentice sets the built-in model up without leaving
//! Settings (playtest #9, QA-2323): endpoint and model in either order (a
//! quiet note while half set up, never a refusal), `[ Test connection ]`
//! lists the server's models and `[ Use <id> ]` writes one, and the server
//! rows run the palette's actions (Tier 2 asks first).

use super::*;
use crate::apprentice::ApprenticeCmd;
use crate::engine::apprentice::{ApprenticeNotice, ModelsProbed};

const URL: &str = "http://127.0.0.1:11434/v1";

fn apprentice(text: Option<&str>) -> (App, Arc<Fake>, tempfile::TempDir) {
    let dir = dir_with(text);
    let (mut app, fake) = app_on(dir.path(), 120, 60);
    open(&mut app, SectionId::Apprentice);
    (app, fake, dir)
}

fn set_text(app: &mut App, fake: &Fake, text: &str) {
    app.keys("enter ctrl+u");
    app.type_text(text);
    app.keys("enter");
    fake.run(app);
}

#[test]
fn endpoint_first_then_model_both_save() {
    let (mut app, fake, dir) = apprentice(None);
    select(&mut app, "Model endpoint");
    set_text(&mut app, &fake, URL);
    assert!(
        file(dir.path()).contains(&format!("endpoint = \"{URL}\"")),
        "{}",
        file(dir.path())
    );
    let screen = app.screen();
    assert!(screen.contains("needs a model"), "{screen}");
    assert!(!screen.contains("set without"), "no warning: {screen}");
    // The model row is the next one.
    app.keys("j");
    set_text(&mut app, &fake, "qwen2.5:7b");
    let text = file(dir.path());
    assert!(text.contains("model = \"qwen2.5:7b\""), "{text}");
    assert!(!app.screen().contains("needs a model"), "{}", app.screen());
}

#[test]
fn model_first_then_endpoint_both_save() {
    let (mut app, fake, dir) = apprentice(None);
    select(&mut app, "Model endpoint");
    app.keys("j");
    set_text(&mut app, &fake, "llama3");
    assert!(
        file(dir.path()).contains("model = \"llama3\""),
        "{}",
        file(dir.path())
    );
    assert!(
        app.screen().contains("needs an endpoint"),
        "{}",
        app.screen()
    );
    // The endpoint row is the one above.
    app.keys("k");
    assert!(
        app.screen().contains("▸ Model endpoint"),
        "{}",
        app.screen()
    );
    set_text(&mut app, &fake, URL);
    assert!(
        file(dir.path()).contains("endpoint"),
        "{}",
        file(dir.path())
    );
}

#[test]
fn test_connection_lists_models_and_a_pick_writes_one() {
    let (mut app, fake, dir) = apprentice(Some(&format!("[apprentice]\nendpoint = \"{URL}\"\n")));
    select(&mut app, "[ Test connection ]");
    app.keys("enter");
    let (request, cfg) = fake.probes.lock().unwrap().pop().expect("a test was asked");
    // The endpoint goes with the test even without a model.
    assert_eq!(
        cfg.endpoint.map(|e| e.label()).as_deref(),
        Some("127.0.0.1:11434")
    );
    assert!(
        app.screen().contains("testing the connection"),
        "{}",
        app.screen()
    );
    app.notice(EngineNotice::Apprentice(ApprenticeNotice::ModelsProbed(
        ModelsProbed {
            request,
            endpoint: "127.0.0.1:11434".into(),
            result: Ok(vec!["qwen2.5:7b".into(), "llama3".into()]),
        },
    )));
    let screen = app.screen();
    assert!(screen.contains("2 models"), "{screen}");
    assert!(screen.contains("[ Use llama3 ]"), "{screen}");
    // By mouse: click the pick.
    let (x, y) = app.find_text("[ Use llama3 ]");
    app.click(x + 2, y);
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("model = \"llama3\""),
        "{}",
        file(dir.path())
    );
    // No secret ever reaches the file.
    assert!(!file(dir.path()).contains("key"), "{}", file(dir.path()));
}

#[test]
fn a_failed_test_says_why_and_a_stale_answer_is_ignored() {
    let (mut app, fake, _dir) = apprentice(Some(&format!("[apprentice]\nendpoint = \"{URL}\"\n")));
    select(&mut app, "[ Test connection ]");
    app.keys("enter");
    let (request, _) = fake.probes.lock().unwrap().pop().unwrap();
    // Another request's answer changes nothing.
    app.notice(EngineNotice::Apprentice(ApprenticeNotice::ModelsProbed(
        ModelsProbed {
            request: request + 100,
            endpoint: "x".into(),
            result: Ok(vec!["ghost".into()]),
        },
    )));
    assert!(!app.screen().contains("ghost"));
    app.notice(EngineNotice::Apprentice(ApprenticeNotice::ModelsProbed(
        ModelsProbed {
            request,
            endpoint: "127.0.0.1:11434".into(),
            result: Err("not reachable: connection refused".into()),
        },
    )));
    assert!(
        app.screen().contains("✗ not reachable: connection refused"),
        "{}",
        app.screen()
    );
}

#[test]
fn test_connection_without_an_endpoint_asks_for_it_and_sends_nothing() {
    let (mut app, fake, _dir) = apprentice(None);
    select(&mut app, "[ Test connection ]");
    app.keys("enter");
    assert!(fake.probes.lock().unwrap().is_empty());
    assert!(
        app.screen().contains("set the model endpoint first"),
        "{}",
        app.screen()
    );
}

#[test]
fn the_server_rows_run_the_palette_actions_and_tier_two_asks() {
    let mut s = Settings::default();
    let mut cx = ToolCx::new(None);
    assert_eq!(
        s.button(ButtonId::ApprenticeStart, None, &mut cx),
        Handled::Instead(Action::Apprentice(ApprenticeCmd::Start))
    );
    assert_eq!(
        s.button(ButtonId::ApprenticeStop, None, &mut cx),
        Handled::Instead(Action::Apprentice(ApprenticeCmd::Halt))
    );
    // Tier 2: a confirm, Cancel the default; nothing runs before it.
    assert_eq!(
        s.button(ButtonId::ApprenticeStartTier2, None, &mut cx),
        Handled::Yes
    );
    let requests = cx.take_requests();
    let Some(AppRequest::Confirm(d)) = requests.first() else {
        panic!("{requests:?}");
    };
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    let id = d.id;
    s.answer(id, false, None, &mut cx);
    assert!(cx.take_requests().is_empty(), "cancel runs nothing");
    // Asked again and confirmed: the palette's own action.
    let _ = s.button(ButtonId::ApprenticeStartTier2, None, &mut cx);
    let Some(AppRequest::Confirm(d)) = cx.take_requests().into_iter().next() else {
        panic!()
    };
    s.answer(d.id, true, None, &mut cx);
    let ran = cx.take_requests();
    assert!(
        matches!(ran.first(), Some(AppRequest::Run(a)) if **a == Action::Apprentice(ApprenticeCmd::StartTier2)),
        "{ran:?}"
    );
}

#[test]
fn every_server_row_is_listed_in_the_apprentice_section() {
    let (app, _fake, _dir) = apprentice(None);
    let screen = app.screen();
    for row in [
        crate::tools::settings::model_setup::START_TIER1,
        crate::tools::settings::model_setup::START_TIER2,
        crate::tools::settings::model_setup::STOP,
        crate::tools::settings::model_setup::TEST_CONNECTION,
    ] {
        assert!(screen.contains(row), "{row}:\n{screen}");
    }
}
