//! Settings › Apprentice › `API key` (AP6, apprentice-driver §7): the row
//! says where the key comes from, its editor is masked and hands the value
//! to the keychain write, `Del` removes it; the key never reaches the
//! screen, a `Debug`, the config file or a Settings write.

use super::*;

const SENTINEL: &str = "sk-SENTINEL-7f3a9c";

/// The engine stand-in for the key: records each keychain call.
#[derive(Default)]
struct KeyFake {
    keys: Mutex<Vec<Option<String>>>,
    saves: Mutex<usize>,
    view: Mutex<Option<crate::engine::apprentice::KeyView>>,
}

impl SettingsApi for KeyFake {
    fn save(&self, _dir: PathBuf, _edit: SettingsEdit) -> RequestId {
        *self.saves.lock().unwrap() += 1;
        1
    }

    fn reload(&self, _dir: PathBuf) -> RequestId {
        2
    }

    fn stat(&self, _path: String) -> RequestId {
        3
    }

    fn set_api_key(&self, key: Option<hexe_core::creds::Secret>) -> Option<RequestId> {
        self.keys
            .lock()
            .unwrap()
            .push(key.map(|k| k.expose().to_owned()));
        Some(40)
    }

    fn api_key(&self) -> Option<crate::engine::apprentice::KeyView> {
        self.view.lock().unwrap().clone()
    }
}

fn key_app(
    w: u16,
    h: u16,
    view: crate::engine::apprentice::KeyView,
) -> (App, Arc<KeyFake>, tempfile::TempDir) {
    let dir = dir_with(Some(
        "[apprentice]\nendpoint = \"http://127.0.0.1:11434/v1\"\nmodel = \"qwen\"\nuse_api_key = true\n",
    ));
    let config = crate::config::load(dir.path()).unwrap();
    let mut state = AppState::from_config(&config);
    let fake = Arc::new(KeyFake::default());
    *fake.view.lock().unwrap() = Some(view);
    let mut tool = Settings {
        test_api: Some(TestApi(fake.clone())),
        ..Settings::default()
    };
    tool.set_config(&Arc::new(config), None);
    if let Some(slot) = state.tools.get_mut(ToolId::Settings.index()) {
        *slot = Box::new(tool);
    }
    let mut app = App::with_state(state, w, h);
    // These snapshots are of the classic chrome: pinned explicitly (U7).
    app.classic();
    app.act(Action::Settings(SettingsCmd::Show));
    app.settle();
    open(&mut app, SectionId::Apprentice);
    select(&mut app, "API key");
    (app, fake, dir)
}

#[test]
fn the_row_says_where_the_key_comes_from() {
    use crate::engine::apprentice::KeyView;
    for (view, text) in [
        (KeyView::Keychain, "API key"),
        (KeyView::Environment, "set · from environment"),
        (
            KeyView::Missing("no key is saved for this endpoint".into()),
            "not set · no key is saved",
        ),
    ] {
        let (app, _f, _d) = key_app(120, 30, view);
        let screen = app.screen();
        assert!(screen.contains(text), "{text}:\n{screen}");
    }
    let (app, _f, _d) = key_app(120, 30, KeyView::Keychain);
    let row = app
        .screen()
        .lines()
        .find(|l| l.contains("▸ API key"))
        .unwrap()
        .to_owned();
    assert!(row.contains(" set "), "{row}");
    assert!(row.contains("keychain"), "{row}");
    assert_screen!(app, "settings_apprentice_api_key");
}

#[test]
fn the_key_is_masked_handed_to_the_keychain_and_never_shown_or_written() {
    let (mut app, fake, dir) = key_app(120, 30, crate::engine::apprentice::KeyView::Keychain);
    let before = file(dir.path());
    app.keys("enter");
    assert_eq!(
        app.chain(),
        [
            Context::TextInput,
            Context::SettingsFields,
            Context::Settings
        ]
    );
    app.type_text(SENTINEL);
    let screen = app.screen();
    assert!(!screen.contains(SENTINEL), "{screen}");
    assert!(!screen.contains("SENTINEL"), "{screen}");
    assert!(screen.contains("••••"), "masked:\n{screen}");
    let tool = format!("{:?}", app.state.tools[ToolId::Settings.index()]);
    assert!(!tool.contains("SENTINEL"), "{tool}");
    app.keys("enter");
    assert_eq!(*fake.keys.lock().unwrap(), vec![Some(SENTINEL.to_owned())]);
    assert_eq!(*fake.saves.lock().unwrap(), 0, "no config.toml write");
    assert_eq!(file(dir.path()), before, "config.toml unchanged");
    assert!(!file(dir.path()).contains("SENTINEL"));
    // The engine's answer is a toast without the key.
    app.notice(EngineNotice::Apprentice(
        crate::engine::apprentice::ApprenticeNotice::ApiKeySaved(
            crate::engine::apprentice::ApiKeySaved {
                request: 40,
                result: Ok(()),
            },
        ),
    ));
    assert!(
        app.toast().contains("API key saved in the keychain"),
        "{}",
        app.toast()
    );
    assert!(!app.screen().contains("SENTINEL"));
    // Del asks first, with Cancel the default: Enter keeps the key.
    app.keys("delete");
    let screen = app.screen();
    assert!(screen.contains("Remove the API key?"), "{screen}");
    assert_eq!(fake.keys.lock().unwrap().len(), 1, "nothing removed yet");
    app.keys("enter");
    assert_eq!(fake.keys.lock().unwrap().len(), 1, "Cancel is the default");
    // Confirmed, it removes it.
    app.keys("delete");
    assert_screen!(app, "settings_apprentice_api_key_remove");
    app.keys("y");
    assert_eq!(fake.keys.lock().unwrap().last(), Some(&None));
}

/// A key from the environment is not the keychain's to remove.
#[test]
fn an_environment_key_is_not_removed_from_the_keychain() {
    let (mut app, fake, _d) = key_app(120, 30, crate::engine::apprentice::KeyView::Environment);
    app.keys("delete");
    assert!(
        app.toast().contains("from the environment"),
        "{}",
        app.toast()
    );
    assert!(fake.keys.lock().unwrap().is_empty());
}

#[test]
fn esc_cancels_and_an_empty_key_saves_nothing() {
    let (mut app, fake, _d) = key_app(80, 24, crate::engine::apprentice::KeyView::NotUsed);
    app.keys("enter");
    app.type_text("abc");
    app.keys("esc");
    app.keys("enter");
    app.keys("enter");
    assert!(fake.keys.lock().unwrap().is_empty());
}

/// AP6 fix round (UX 6): the Settings › Apprentice memory and task rows
/// at 80×24 and 120×30, each selected with its help.
#[test]
fn the_memory_and_task_rows() {
    use crate::engine::apprentice::KeyView;
    for (w, h) in [(120, 30), (80, 24)] {
        for (tag, label) in [
            ("memory", "Project memory"),
            ("memory_bytes", "Memory per prompt"),
            ("tasks", "Open tasks"),
        ] {
            let (mut app, _f, _d) = key_app(w, h, KeyView::Keychain);
            select(&mut app, label);
            assert!(app.screen().contains(label), "{}", app.screen());
            assert_screen!(app, format!("settings_apprentice_{tag}"));
        }
    }
}
