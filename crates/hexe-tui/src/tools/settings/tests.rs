//! Settings tests (J5, `docs/ux/settings.md` §14): the write pipeline
//! driven by actions and clicks through the whole UI (a fake engine that
//! runs the real writer and loader), the step debounce, conflicts, the
//! error states, undo, the guards, secrets, the live check against the
//! loader for every key, and snapshots at 80×24, 60×16 and 200×60.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::*;
use crate::app::{AppState, Overlay};
use crate::config::edit::SaveError;
use crate::testkit::{assert_screen, App};

/// The engine stand-in: records each call; [`Fake::run`] carries them out
/// with the real writer and loader and delivers the answers.
#[derive(Default)]
pub(super) struct Fake {
    calls: Mutex<Vec<Call>>,
    next: Mutex<RequestId>,
    /// Test connection calls (playtest #9), with the config they carried.
    probes: Mutex<Vec<(RequestId, crate::engine::apprentice::DriverConfig)>>,
    /// The keychain stand-in (PC2): account to secret.
    secrets: Mutex<std::collections::BTreeMap<String, String>>,
    /// The Oracle providers plugins registered (PC7).
    providers: Mutex<Vec<hexe_core::plugin::OracleProviderInfo>>,
    /// BX-E: the project's extension list and this machine's consent
    /// (name to fingerprint).
    ext_on: Mutex<std::collections::BTreeSet<String>>,
    ext_allowed: Mutex<std::collections::BTreeMap<String, String>>,
}

enum Call {
    Save(RequestId, PathBuf, SettingsEdit),
    Reload(RequestId, PathBuf),
    Stat(RequestId, String),
    /// K4: complete a typed path.
    Complete(RequestId, String),
    /// PC2: store or remove a plugin secret (config key, field, value).
    Secret(RequestId, String, String, Option<String>),
    /// PC2: read a plugin secret for the reveal.
    Reveal(RequestId, String, String),
    /// BX-E: inspect the extension list (after a change, when given).
    Ext(Vec<(String, String)>, ExtChange),
}

/// What a BX-E call changes before the list is inspected.
enum ExtChange {
    None,
    Set(String, bool),
    Allow(Vec<(String, String)>),
}

impl Fake {
    fn id(&self) -> RequestId {
        let mut n = self.next.lock().unwrap();
        *n += 1;
        *n
    }

    fn saves(&self) -> Vec<SettingsEdit> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                Call::Save(_, _, e) => Some(e.clone()),
                _ => None,
            })
            .collect()
    }

    /// Runs every queued call (and the ones their answers cause).
    fn run(&self, app: &mut App) {
        for _ in 0..8 {
            let calls: Vec<Call> = std::mem::take(&mut *self.calls.lock().unwrap());
            if calls.is_empty() {
                return;
            }
            for c in calls {
                let notice = self.answer(c);
                app.notice(notice);
            }
        }
    }

    /// Runs the queued calls `pick` chooses, once, and keeps the others
    /// queued in order (QA-2707: a reload that lands between two saves).
    fn run_only(&self, app: &mut App, pick: impl Fn(&Call) -> bool) {
        let calls: Vec<Call> = std::mem::take(&mut *self.calls.lock().unwrap());
        let (now, later): (Vec<Call>, Vec<Call>) = calls.into_iter().partition(|c| pick(c));
        self.calls.lock().unwrap().extend(later);
        for c in now {
            let notice = self.answer(c);
            app.notice(notice);
        }
    }

    /// What the engine answers to `c`.
    fn answer(&self, c: Call) -> EngineNotice {
        match c {
            Call::Save(request, dir, edit) => EngineNotice::SettingsSaved {
                request,
                result: crate::config::edit::write(&dir, &edit),
            },
            Call::Reload(request, dir) => {
                let sources = crate::config::Sources::read(&dir).ok();
                let result = sources
                    .as_ref()
                    .map_or_else(
                        || Err(crate::config::ConfigError::Builtin("unreadable".into())),
                        |s| crate::config::from_sources(&dir, s),
                    )
                    .map(Arc::new);
                EngineNotice::ConfigLoaded {
                    request,
                    sources,
                    result,
                }
            }
            Call::Stat(request, path) => {
                let full = crate::engine::scope_file::expand_home(&path);
                let kind = match std::fs::metadata(full) {
                    Ok(m) if m.is_dir() => PathKind::Dir,
                    Ok(m) if m.is_file() => PathKind::File,
                    Ok(_) => PathKind::Other,
                    Err(_) => PathKind::Missing,
                };
                EngineNotice::PathStat {
                    request,
                    path,
                    kind,
                }
            }
            Call::Complete(request, typed) => {
                let expanded = crate::engine::scope_file::expand_home(&typed);
                let completion = hexe_core::assets::batch::complete(&typed, &expanded);
                EngineNotice::Assets {
                    request,
                    result: Ok(crate::engine::assets::AssetsReply::Completed { typed, completion }),
                }
            }
            Call::Secret(request, key, field, value) => {
                let account = crate::engine::plugin_settings::secret_account(&key, &field);
                let mut held = self.secrets.lock().unwrap();
                match value {
                    Some(v) => {
                        held.insert(account, v);
                    }
                    None => {
                        held.remove(&account);
                    }
                }
                EngineNotice::PluginSecretSaved {
                    request,
                    key,
                    field,
                    result: Ok(()),
                }
            }
            Call::Ext(catalogue, change) => self.ext_answer(&catalogue, change),
            Call::Reveal(request, key, field) => {
                let account = crate::engine::plugin_settings::secret_account(&key, &field);
                let value = self
                    .secrets
                    .lock()
                    .unwrap()
                    .get(&account)
                    .map(|v| hexe_core::creds::Secret::new(v.clone()));
                EngineNotice::PluginSecret {
                    request,
                    key,
                    field,
                    value,
                }
            }
        }
    }

    /// BX-E: the engine's answer, over the real folder inspection.
    fn ext_answer(&self, catalogue: &[(String, String)], change: ExtChange) -> EngineNotice {
        use crate::engine::browser_ext::{Allowed, ExtReport, ExtView};
        use hexe_core::browser::user_ext;
        let fp = |path: &str| {
            user_ext::inspect(Path::new(path))
                .map(|i| user_ext::fingerprint(Path::new(path), &i.hash))
                .unwrap_or_default()
        };
        match change {
            ExtChange::None => {}
            ExtChange::Set(name, on) => {
                if on {
                    self.ext_on.lock().unwrap().insert(name.clone());
                    if let Some((_, p)) = catalogue.iter().find(|(n, _)| *n == name) {
                        self.ext_allowed.lock().unwrap().insert(name, fp(p));
                    }
                } else {
                    self.ext_on.lock().unwrap().remove(&name);
                }
            }
            ExtChange::Allow(items) => self.ext_allowed.lock().unwrap().extend(items),
        }
        let on = self.ext_on.lock().unwrap().clone();
        let allowed = self.ext_allowed.lock().unwrap().clone();
        let views = catalogue
            .iter()
            .map(|(name, path)| {
                let status = user_ext::inspect(Path::new(path));
                let fingerprint = fp(path);
                ExtView {
                    name: name.clone(),
                    path: path.clone(),
                    on: on.contains(name),
                    status,
                    allowed: match allowed.get(name) {
                        Some(f) if *f == fingerprint && !f.is_empty() => Allowed::Yes,
                        Some(_) => Allowed::Changed,
                        None => Allowed::New,
                    },
                    fingerprint,
                }
            })
            .collect();
        let unlisted = on
            .iter()
            .filter(|n| !catalogue.iter().any(|(c, _)| c == *n))
            .cloned()
            .collect();
        EngineNotice::BrowserExtensions(Arc::new(ExtReport { views, unlisted }))
    }

    /// Answers the queued saves with `result` instead of writing.
    fn answer_saves(&self, app: &mut App, result: Result<crate::config::edit::Saved, SaveError>) {
        let calls: Vec<Call> = std::mem::take(&mut *self.calls.lock().unwrap());
        for c in calls {
            if let Call::Save(request, ..) = c {
                app.notice(EngineNotice::SettingsSaved {
                    request,
                    result: result.clone(),
                });
            }
        }
    }
}

impl SettingsApi for Fake {
    fn oracle_providers(&self) -> Vec<hexe_core::plugin::OracleProviderInfo> {
        self.providers.lock().unwrap().clone()
    }

    fn save(&self, dir: PathBuf, edit: SettingsEdit) -> RequestId {
        let id = self.id();
        self.calls.lock().unwrap().push(Call::Save(id, dir, edit));
        id
    }

    fn reload(&self, dir: PathBuf) -> RequestId {
        let id = self.id();
        self.calls.lock().unwrap().push(Call::Reload(id, dir));
        id
    }

    fn stat(&self, path: String) -> RequestId {
        let id = self.id();
        self.calls.lock().unwrap().push(Call::Stat(id, path));
        id
    }

    fn complete_path(&self, typed: String) -> Option<RequestId> {
        let id = self.id();
        self.calls.lock().unwrap().push(Call::Complete(id, typed));
        Some(id)
    }

    fn test_model(&self, cfg: crate::engine::apprentice::DriverConfig) -> Option<RequestId> {
        let id = self.id();
        self.probes.lock().unwrap().push((id, cfg));
        Some(id)
    }

    fn set_plugin_secret(
        &self,
        key: String,
        field: String,
        value: Option<hexe_core::creds::Secret>,
    ) -> Option<RequestId> {
        let id = self.id();
        let value = value.map(|v| v.expose().to_owned());
        self.calls
            .lock()
            .unwrap()
            .push(Call::Secret(id, key, field, value));
        Some(id)
    }

    fn reveal_plugin_secret(&self, key: String, field: String) -> Option<RequestId> {
        let id = self.id();
        self.calls
            .lock()
            .unwrap()
            .push(Call::Reveal(id, key, field));
        Some(id)
    }

    fn browser_ext_inspect(&self, catalogue: Vec<(String, String)>) {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Ext(catalogue, ExtChange::None));
    }

    fn browser_ext_set(&self, catalogue: Vec<(String, String)>, name: String, on: bool) {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Ext(catalogue, ExtChange::Set(name, on)));
    }

    fn browser_ext_allow(&self, catalogue: Vec<(String, String)>, items: Vec<(String, String)>) {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Ext(catalogue, ExtChange::Allow(items)));
    }
}

/// A config dir holding `text` as config.toml (absent when `None`).
pub(super) fn dir_with(text: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    if let Some(t) = text {
        std::fs::write(dir.path().join("config.toml"), t).unwrap();
    }
    dir
}

/// The whole UI on `dir`'s config, Settings shown, with the fake engine.
pub(super) fn app_on(dir: &Path, w: u16, h: u16) -> (App, Arc<Fake>) {
    let config = crate::config::load(dir).unwrap();
    let mut state = AppState::from_config(&config);
    let fake = Arc::new(Fake::default());
    let mut tool = Settings {
        test_api: Some(TestApi(fake.clone())),
        ..Settings::default()
    };
    tool.set_config(&Arc::new(config), None);
    if let Some(slot) = state.tools.get_mut(ToolId::Settings.index()) {
        *slot = Box::new(tool);
    }
    let mut app = App::with_state(state, w, h);
    app.act(Action::Settings(SettingsCmd::Show));
    app.settle();
    // Path stats asked on the way in.
    fake.run(&mut app);
    (app, fake)
}

pub(super) fn open(app: &mut App, section: SectionId) {
    app.act(Action::Settings(SettingsCmd::OpenSection(section)));
    app.settle();
}

fn file(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("config.toml")).unwrap_or_default()
}

/// Selects the row whose label is `label` by key (`j`).
pub(super) fn select(app: &mut App, label: &str) {
    for _ in 0..40 {
        let screen = app.screen();
        if screen.lines().any(|l| l.contains(&format!("▸ {label}"))) {
            return;
        }
        app.keys("j");
    }
    panic!("{label} not found:\n{}", app.screen());
}

#[test]
fn layout_80x24_mouse() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\n"));
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    assert_screen!(app, "settings_mouse");
    assert_eq!(
        app.chain(),
        [Context::List, Context::SettingsFields, Context::Settings]
    );
}

#[test]
fn layout_80x24_render_headings_and_cycler() {
    let dir = dir_with(Some(
        "[render]\nprotocol = \"sixel\"\n[render.pdf]\ndpi = 90\n",
    ));
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Render);
    select(&mut app, "Protocol");
    assert_screen!(app, "settings_render");
}

#[test]
fn layout_200x60_jobs_doc_column() {
    let dir = dir_with(Some("[jobs]\nper_host_concurrent = 2\n"));
    let (mut app, _f) = app_on(dir.path(), 200, 60);
    open(&mut app, SectionId::Jobs);
    select(&mut app, "Per host");
    assert_screen!(app, "settings_jobs");
    assert!(app.screen().contains("Jobs at once against the same host"));
}

#[test]
fn layout_60x16_deck_both_faces() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\n[ui]\ntheme = \"dark\"\n"));
    let (mut app, _f) = app_on(dir.path(), 60, 16);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    assert_screen!(app, "settings_deck_fields");
    // Esc flips back to Sections.
    app.keys("esc");
    assert_screen!(app, "settings_deck_sections");
    assert_eq!(
        app.chain(),
        [Context::List, Context::SettingsSections, Context::Settings]
    );
    // The other title is a click target.
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a) if **a == Action::Settings(SettingsCmd::ShowPane(FIELDS)))
    });
    app.click(x, y);
    assert!(app.screen().contains("Scroll lines"));
}

/// §6.2/§6.3: a toggle by key is one write that keeps the file's comments,
/// then an explicit reload; the toast names the undo key.
#[test]
fn bool_toggle_writes_reloads_and_keeps_comments() {
    let dir = dir_with(Some("# mine\n[mouse]\nhover = true # pointer\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Hover highlight");
    app.keys("space");
    assert_eq!(fake.saves().len(), 1);
    assert!(app.screen().contains("…"), "pending marker");
    fake.run(&mut app);
    assert_eq!(
        file(dir.path()),
        "# mine\n[mouse]\nhover = false # pointer\n"
    );
    assert!(!app.state.mouse.hover, "reloaded without the watcher");
    assert!(
        app.toast().starts_with("Saved Hover highlight"),
        "{}",
        app.toast()
    );
    assert!(app.toast().contains("undoes"), "{}", app.toast());
    assert!(app.screen().contains("[ ] off"));
}

/// §10.2: clicks on `[x] on`, a chip and the footer's reset write too.
#[test]
fn clicks_toggle_pick_and_reset() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Display);
    let (x, y) = app.find_text("[x] on");
    app.click(x + 1, y);
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        text.starts_with(crate::config::edit::NEW_FILE_HEADER),
        "{text}"
    );
    assert!(text.contains("set_title = false"), "{text}");
    assert_eq!(app.toast(), "Created config.toml · see Files");
    let (x, y) = app.find_text("light");
    app.click(x + 1, y);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("theme = \"light\""));
    // The footer's reset button of the selected row (Theme).
    let (x, y) = app.find_text("[ Reset to auto ]");
    app.click(x + 2, y);
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("theme"), "{}", file(dir.path()));
    assert!(app.toast().starts_with("Reset Theme"), "{}", app.toast());
}

/// §4.3: a run of steps is written once, 300 ms after the last step.
#[test]
fn a_step_run_is_one_write() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    app.keys("right right right shift+right");
    app.tick(100);
    assert!(fake.saves().is_empty(), "debounced");
    assert!(app.screen().contains("18 lines"), "{}", app.screen());
    app.tick(350);
    assert_eq!(fake.saves().len(), 1);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("scroll_lines = 18"));
    assert_eq!(app.state.mouse.scroll_lines, 18);
    // One undo entry restores the start.
    app.keys("ctrl+z");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("scroll_lines = 5"));
    assert_eq!(app.toast(), "Undid Scroll lines");
    // The wheel scrolls; it never changes a value.
    let (x, y) = app.find_text("Scroll lines");
    app.wheel(x, y, 3);
    app.tick(400);
    assert!(fake.saves().is_empty());
}

/// §4.3: steps stop at the range ends; the default is removed, not
/// written.
#[test]
fn steps_stop_at_the_ends_and_defaults_are_removed() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 4\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    app.keys("left");
    app.tick(400);
    fake.run(&mut app);
    assert_eq!(file(dir.path()), "[mouse]\n", "3 is the default: removed");
    for _ in 0..12 {
        app.keys("shift+left");
    }
    app.tick(400);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("scroll_lines = 1"));
}

/// §4.9: typed values get the loader's message live; Enter on an invalid
/// one writes nothing; Esc cancels.
#[test]
fn input_live_validation_uses_the_loader_message() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    app.keys("0");
    assert_eq!(
        app.chain(),
        [
            Context::TextInput,
            Context::SettingsFields,
            Context::Settings
        ]
    );
    // The live loader dry-run is debounced (QA-173): it lands after typing
    // settles, not on the keystroke itself.
    app.tick(200);
    assert!(app.screen().contains("0 is out of range 1..=100"));
    assert_screen!(app, "settings_input_error");
    app.keys("enter");
    assert!(fake.saves().is_empty(), "refused inline");
    app.keys("backspace 4 2 enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("scroll_lines = 42"));
    // Esc restores.
    app.keys("enter ctrl+u 9 esc");
    assert!(fake.saves().is_empty());
    assert!(app.screen().contains("42 lines"));
}

/// §7: a reload that changes the key under an open input shows the
/// conflict block; Enter overwrites explicitly.
#[test]
fn a_conflict_under_an_open_input_and_an_explicit_overwrite() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\nhover = true\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    app.keys("enter ctrl+u 7");
    // vim changes the same key meanwhile; the watcher reloads.
    std::fs::write(
        dir.path().join("config.toml"),
        "[mouse]\nscroll_lines = 9\nhover = true\n",
    )
    .unwrap();
    let c = crate::config::load(dir.path()).unwrap();
    let _ = app
        .state
        .handle_config_event(crate::config::ConfigEvent::Reloaded(Arc::new(c)));
    app.settle();
    assert!(app
        .screen()
        .contains("Changed in config.toml to 9 meanwhile"));
    assert_screen!(app, "settings_conflict");
    app.keys("enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("scroll_lines = 7"));
}

/// §7: a write refused by `expect` (changed after the last reload) is a
/// Warn toast; a change to another key is no conflict.
#[test]
fn conflicts_are_per_key_through_the_ui() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\nhover = true\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Hover highlight");
    // Another key changed outside, not yet reloaded.
    std::fs::write(
        dir.path().join("config.toml"),
        "[mouse]\nscroll_lines = 6\nhover = true\n",
    )
    .unwrap();
    app.keys("space");
    fake.run(&mut app);
    assert_eq!(
        file(dir.path()),
        "[mouse]\nscroll_lines = 6\nhover = false\n"
    );
    // The same key changed outside: refused.
    std::fs::write(
        dir.path().join("config.toml"),
        "[mouse]\nscroll_lines = 6\nhover = true\n",
    )
    .unwrap();
    app.keys("space");
    fake.run(&mut app);
    assert_eq!(app.toast(), "Not saved · config.toml changed meanwhile");
    assert_eq!(
        file(dir.path()),
        "[mouse]\nscroll_lines = 6\nhover = true\n"
    );
    assert!(app.screen().contains("[x] on"), "shows the file's value");
}

/// §8.1: a reload that fails to parse makes everything read-only with a
/// banner and a Problems entry.
#[test]
fn a_parse_error_makes_everything_read_only() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    std::fs::write(dir.path().join("config.toml"), "[mouse]\nscroll_lines = \n").unwrap();
    let e = crate::config::load(dir.path()).unwrap_err();
    let _ = app
        .state
        .handle_config_event(crate::config::ConfigEvent::Error(e));
    fake.run(&mut app);
    // UX §16.8 #3: the toast names the file, not the absolute dir, so the
    // reason fits the status bar (and snapshots never hold a path).
    let toast = app.toast();
    assert!(
        toast.starts_with("Config not reloaded: config.toml:2:"),
        "{toast}"
    );
    assert!(
        !toast.contains(&dir.path().display().to_string()),
        "{toast}"
    );
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    assert_screen!(app, "settings_parse_error");
    assert!(app.screen().contains("read-only"));
    assert!(app.screen().contains("does not parse"));
    app.keys("right");
    app.tick(400);
    assert!(fake.saves().is_empty(), "nothing written");
    open(&mut app, SectionId::Problems);
    assert!(app.screen().contains("config.toml:2"), "{}", app.screen());
}

/// §8.2: a bad value shows its raw text; it can be fixed in place while
/// other rows are refused with `Fix config.toml:L:C first`.
#[test]
fn a_bad_value_can_be_fixed_while_others_are_refused() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    std::fs::write(
        dir.path().join("config.toml"),
        "[mouse]\nscroll_lines = \"three\"\ncolour = 1\n",
    )
    .unwrap();
    let e = crate::config::load(dir.path()).unwrap_err();
    let _ = app
        .state
        .handle_config_event(crate::config::ConfigEvent::Error(e));
    fake.run(&mut app);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    assert_screen!(app, "settings_bad_value");
    // Another row: refused inline.
    select(&mut app, "Hover highlight");
    app.keys("space");
    assert!(fake.saves().is_empty());
    assert!(
        app.screen().contains("Fix config.toml:2:"),
        "{}",
        app.screen()
    );
    // The broken row: fixed by typing a value.
    app.keys("k enter ctrl+u 4 enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("scroll_lines = 4"));
    assert!(crate::config::load(dir.path()).is_ok());
    // The unknown key: Del removes it.
    select(&mut app, "colour");
    app.keys("delete");
    fake.run(&mut app);
    assert_eq!(file(dir.path()), "[mouse]\nscroll_lines = 4\n");
}

/// QA-171: Ctrl+Z after Del on an unknown key says why it cannot come
/// back (the dry run refuses its new warning), and the entry is dropped so
/// older ones stay reachable.
#[test]
fn undoing_the_reset_of_an_unknown_key_says_why_not() {
    let dir = dir_with(Some("[mouse]\nbogus = 1 # x\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Hover highlight");
    app.keys("space");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("hover = false"));
    select(&mut app, "bogus");
    app.keys("delete");
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("bogus"));
    app.keys("ctrl+z");
    assert_eq!(app.toast(), "Not undone · bogus is an unknown key");
    assert!(fake.saves().is_empty());
    // The next Ctrl+Z reaches the hover change.
    app.keys("ctrl+z");
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("hover"), "{}", file(dir.path()));
    assert!(app.toast().starts_with("Undid"), "{}", app.toast());
}

/// §8.3: Problems lists the warnings and jumps to the row.
#[test]
fn problems_list_warnings_and_jump() {
    let dir = dir_with(Some("[ui]\ntheme = \"sepia\"\n[mouse]\ncolour = 1\n"));
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Problems);
    assert_screen!(app, "settings_problems");
    // UX §16.8 #1: the breadcrumb names the section.
    assert_eq!(
        app.state.tools[ToolId::Settings.index()].focused_title(),
        "Problems"
    );
    app.keys("enter");
    assert!(app.screen().contains("▸ colour"), "{}", app.screen());
    open(&mut app, SectionId::Problems);
    app.keys("j enter");
    assert!(app.screen().contains("▸ Theme"), "{}", app.screen());
    assert!(app.screen().contains("[sepia]"));
}

/// §6.5: undo removes a key that was absent before.
#[test]
fn undo_restores_an_absent_key_by_removal() {
    let dir = dir_with(Some("# keep\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Logging);
    select(&mut app, "Log level");
    app.keys("right");
    app.tick(400);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("level = \"debug\""));
    assert_eq!(app.toast(), "Saved · applies on next start");
    assert!(app.screen().contains("restart to apply"));
    app.keys("ctrl+z");
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("level"), "{}", file(dir.path()));
    app.keys("ctrl+z");
    assert_eq!(app.toast(), "Nothing to undo");
}

/// §5.4: an unsafe value asks first; Cancel is the default, no letter
/// confirms, Esc writes nothing; confirming writes. Verification is off by
/// default (playtest B1), so the guard is met on the way back from an
/// explicit `true`: there the write is a removal that lands on the default.
#[test]
fn unsafe_values_ask_first_with_cancel_as_default() {
    let dir = dir_with(Some("[proxy]\nupstream_tls_verify = true\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Proxy);
    select(&mut app, "Verify upstream TLS");
    app.keys("space");
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("no dialog: {:?}", app.state.overlay);
    };
    assert_eq!(d.title, "Stop verifying upstream certificates?");
    assert_eq!(d.selected, Button::Cancel);
    assert!(!d.accelerators);
    assert_screen!(app, "settings_guard");
    app.keys("y enter");
    assert!(app.state.overlay.is_none());
    assert!(
        fake.saves().is_empty(),
        "y and Enter (on Cancel) write nothing"
    );
    assert!(file(dir.path()).contains("upstream_tls_verify = true"));
    app.keys("space tab enter");
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("upstream_tls_verify"));
    // Turning verification on never asks.
    app.keys("space");
    assert!(app.state.overlay.is_none());
    fake.run(&mut app);
    assert!(file(dir.path()).contains("upstream_tls_verify = true"));
    // Reset lands on the default, which is off: it asks like any other way
    // there; Esc keeps verifying.
    app.act(Action::Settings(SettingsCmd::Reset));
    app.settle();
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("reset did not ask: {:?}", app.state.overlay);
    };
    assert_eq!(d.title, "Stop verifying upstream certificates?");
    app.keys("esc");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("upstream_tls_verify = true"));
}

/// Playtest B1: with verification off by default, a write that leaves it off
/// (dropping an explicit `false`) asks nothing, and the row says what off
/// means.
#[test]
fn verification_is_off_by_default_and_leaving_it_off_never_asks() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Proxy);
    select(&mut app, "Verify upstream TLS");
    assert!(
        app.screen().contains("accepts any certificate"),
        "{}",
        app.screen()
    );
    // Off → on: no question.
    app.keys("space");
    assert!(app.state.overlay.is_none());
    fake.run(&mut app);
    assert!(file(dir.path()).contains("upstream_tls_verify = true"));

    let dir = dir_with(Some("[proxy]\nupstream_tls_verify = false\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Proxy);
    select(&mut app, "Verify upstream TLS");
    app.act(Action::Settings(SettingsCmd::Reset));
    app.settle();
    assert!(app.state.overlay.is_none(), "{:?}", app.state.overlay);
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("upstream_tls_verify"));
    // Undo puts the explicit `false` back: still off, still no question.
    app.keys("ctrl+z");
    assert!(app.state.overlay.is_none(), "{:?}", app.state.overlay);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("upstream_tls_verify = false"));
}

#[test]
fn guard_dialog_at_60x16() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 60, 16);
    open(&mut app, SectionId::Oracle);
    select(&mut app, "Invalid certs");
    app.keys("space");
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    assert_screen!(app, "settings_guard");
}

/// §5.4: the listen address asks for a non-loopback IP (typed).
#[test]
fn a_non_loopback_listen_address_asks() {
    let dir = dir_with(Some(""));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Proxy);
    select(&mut app, "Listen address");
    app.keys("enter ctrl+u");
    app.type_text("0.0.0.0:8080");
    app.keys("enter");
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("no dialog");
    };
    assert_eq!(d.title, "Listen on 0.0.0.0:8080?");
    app.keys("tab enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("listen = \"0.0.0.0:8080\""));
    assert_eq!(app.toast(), "Saved · applies on next start");
}

/// §4.8: a secret is masked, revealed on request for 30 s, and never in a
/// toast or `Debug`.
#[test]
fn secrets_are_masked_revealed_and_never_leak() {
    let dir = dir_with(Some("[oracle]\ntoken = \"s3cr3t-value\"\n"));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Oracle);
    select(&mut app, "Token");
    assert!(app.screen().contains("•••••••• set"));
    assert!(!app.screen().contains("s3cr3t"));
    assert_screen!(app, "settings_secret_hidden");
    app.keys("ctrl+c");
    assert!(app.toast().starts_with("Token hidden"), "{}", app.toast());
    app.keys("v");
    assert!(app.screen().contains("s3cr3t-value"));
    assert_screen!(app, "settings_secret_revealed");
    app.tick(31_000);
    assert!(!app.screen().contains("s3cr3t"), "hidden after 30 s");
    // Editing: masked input, the value never in the toast.
    app.keys("enter ctrl+u");
    app.type_text("n3w-t0ken");
    assert!(!app.screen().contains("n3w-t0ken"));
    app.keys("enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("token = \"n3w-t0ken\""));
    assert!(!app.toast().contains("n3w"), "{}", app.toast());
    let shown = format!("{:?}", app.state.tools[ToolId::Settings.index()]);
    assert!(
        !shown.contains("n3w-t0ken") && !shown.contains("s3cr3t"),
        "{shown}"
    );
    app.keys("ctrl+z");
    fake.run(&mut app);
    assert_eq!(app.toast(), "Undid Token");
}

/// §5.1: for one bad value per key, the live message equals the loader's
/// message (without its `config.toml:L:C: ` prefix and, for render's soft
/// validation, the `; using …` tail).
#[test]
fn live_messages_equal_the_loader_for_every_key() {
    let dir = dir_with(None);
    let config = Arc::new(crate::config::load(dir.path()).unwrap());
    let mut tool = Settings::default();
    tool.set_config(&config, None);
    let mut checked = 0;
    for s in schema::SETTINGS {
        let bad = match s.kind {
            Kind::Bool => EditValue::Str("yes".into()),
            Kind::Int { max, .. } => EditValue::Int(max + 1),
            Kind::Float { .. } => EditValue::Float(2.5),
            Kind::Enum(_) => EditValue::Int(3),
            Kind::AutoOrInt { .. } => EditValue::Bool(true),
            Kind::Str { .. } | Kind::Path { .. } | Kind::Secret => EditValue::Int(3),
        };
        let target = Target::of(s);
        let op = EditOp::Set(bad.clone());
        let live = tool.check(&target, &op, &[]).expect_err(&s.dotted());
        let text =
            crate::config::edit::apply("", &crate::config::edit::KeyEdit::set(s.path, s.key, bad))
                .unwrap();
        std::fs::write(dir.path().join("config.toml"), &text).unwrap();
        let loader = match crate::config::load(dir.path()) {
            Err(crate::config::ConfigError::Parse { message, .. }) => message,
            Err(e) => panic!("{}: {e}", s.dotted()),
            Ok(c) => c
                .warnings
                .first()
                .map(|w| w.message.clone())
                .unwrap_or_else(|| panic!("{} loads cleanly with {text}", s.dotted())),
        };
        assert_eq!(live, model::inline_message(&loader), "{}", s.dotted());
        checked += 1;
    }
    assert_eq!(checked, schema::SETTINGS.len());
}

/// QA-173: typing must stay cheap. Each keystroke only inserts the
/// character and queues the live check; it never runs the whole-config
/// loader dry run, so a 200-key burst costs at most one run (when typing
/// settles) instead of one per key.
#[test]
fn typing_defers_the_loader_dry_run() {
    let dir = dir_with(Some("[oracle]\nbackend = \"interactsh\"\n"));
    let config = Arc::new(crate::config::load(dir.path()).unwrap());
    let mut tool = Settings::default();
    tool.set_config(&config, None);
    let s = schema::SETTINGS
        .iter()
        .find(|s| matches!(s.kind, Kind::Str { .. }))
        .expect("a string setting to edit");
    tool.input = Some(Input {
        target: Target::of(s),
        line: LineInput::default(),
        expect: None,
        error: None,
        conflict: None,
        adding: None,
        rule: None,
    });
    let mut cx = ToolCx::at(None, std::time::Instant::now());
    for _ in 0..200 {
        if let Some(i) = tool.input.as_mut() {
            i.line.insert("a"); // the character shows at once
        }
        tool.live_check(&mut cx); // only queues the dry run
    }
    assert_eq!(tool.live_checks, 0, "no loader dry run per key");
    assert!(tool.live_due.is_some(), "one is queued instead");
    // It runs once when typing settles.
    tool.flush_live_check();
    assert_eq!(tool.live_checks, 1);
    assert!(tool.live_due.is_none());
}

/// §4.5: a path gets a status from a stat off the UI thread.
#[test]
fn paths_show_a_status() {
    let tmp = tempfile::tempdir().unwrap();
    let text = format!("[jobs]\ntemp_dir = \"{}\"\n", tmp.path().display());
    let dir = dir_with(Some(&text));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Jobs);
    fake.run(&mut app);
    assert!(app.screen().contains(" ✓"), "{}", app.screen());
    select(&mut app, "Temp dir");
    app.keys("enter ctrl+u");
    app.type_text("/no/such/dir");
    app.keys("enter");
    fake.run(&mut app);
    open(&mut app, SectionId::Jobs);
    fake.run(&mut app);
    assert!(app.screen().contains("! not found"), "{}", app.screen());
}

/// §8.4: a write that fails for good marks the pane read-only.
#[test]
fn a_permission_error_is_shown_until_a_write_succeeds() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Hover highlight");
    app.keys("space");
    fake.answer_saves(&mut app, Err(SaveError::Io("permission denied".into())));
    assert_eq!(app.toast(), "Not saved · permission denied");
    assert!(app.screen().contains("read-only (permission denied)"));
    assert!(app.screen().contains("✗ not saved: permission denied"));
}

/// QA-174: a server URL the interactsh client refuses is refused inline,
/// with the client's reason, and nothing is written.
#[test]
fn oracle_server_urls_use_the_clients_check() {
    let dir = dir_with(Some("[oracle]\nbackend = \"interactsh\"\n"));
    let (mut app, fake) = app_on(dir.path(), 120, 30);
    app.no_panel();
    open(&mut app, SectionId::Oracle);
    for (typed, why) in [
        ("ftp://x", "scheme must be http or https"),
        (
            "http://evil.com\\@127.0.0.1",
            "credentials in the URL are not allowed",
        ),
    ] {
        select(&mut app, "Server URL");
        app.keys("enter ctrl+u");
        app.type_text(typed);
        app.tick(200); // the live dry-run is debounced (QA-173)
        assert!(app.screen().contains(why), "{typed}: {}", app.screen());
        app.keys("enter");
        assert!(fake.saves().is_empty(), "{typed}: refused inline");
        assert!(app.state.overlay.is_none(), "{typed}: no guard dialog");
        app.keys("esc");
    }
    assert!(!file(dir.path()).contains("server_url"));
}

/// QA-3066: the Payload domain row refuses a URL or a port inline (the
/// loader's reason) and saves a DNS name.
#[test]
fn oracle_payload_domain_is_refused_inline_unless_a_dns_name() {
    let dir = dir_with(Some(
        "[oracle]\nbackend = \"hexe-oracle\"\nserver_url = \"https://api.example:8443\"\n",
    ));
    let (mut app, fake) = app_on(dir.path(), 120, 30);
    app.no_panel();
    open(&mut app, SectionId::Oracle);
    for (typed, why) in [
        ("https://oast.example", "no scheme, only a DNS name"),
        ("oast.example:53", "no port, only a DNS name"),
    ] {
        select(&mut app, "Payload domain");
        app.keys("enter ctrl+u");
        app.type_text(typed);
        app.tick(200); // the live dry-run is debounced (QA-173)
        assert!(app.screen().contains(why), "{typed}: {}", app.screen());
        app.keys("enter");
        assert!(fake.saves().is_empty(), "{typed}: refused inline");
        app.keys("esc");
    }
    select(&mut app, "Payload domain");
    app.keys("enter ctrl+u");
    app.type_text("coven.hexe-proxy.com");
    app.keys("enter");
    assert_eq!(fake.saves().len(), 1);
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("payload_domain = \"coven.hexe-proxy.com\""),
        "{}",
        file(dir.path())
    );
}

/// QA-3068: switching the backend with a Payload domain set is applied; the
/// value stays in the file and its row says it is ignored.
#[test]
fn switching_the_oracle_backend_keeps_an_unused_payload_domain() {
    let dir = dir_with(Some(
        "[oracle]\nbackend = \"hexe-oracle\"\nserver_url = \"https://api.example:8443\"\n\
         payload_domain = \"oast.example\"\n",
    ));
    let sources = crate::config::Sources::read(dir.path()).unwrap();
    let switched = file(dir.path()).replace("hexe-oracle", "interactsh");
    crate::config::edit::check_candidate_file(
        dir.path(),
        &sources,
        crate::config::edit::ConfigFile::Config,
        &switched,
    )
    .unwrap();
    // A bad value is still refused.
    let bad = switched.replace("oast.example", "https://oast.example");
    assert!(crate::config::edit::check_candidate_file(
        dir.path(),
        &sources,
        crate::config::edit::ConfigFile::Config,
        &bad,
    )
    .is_err());
    std::fs::write(dir.path().join("config.toml"), &switched).unwrap();
    let (mut app, _fake) = app_on(dir.path(), 120, 30);
    app.no_panel();
    open(&mut app, SectionId::Oracle);
    select(&mut app, "Payload domain");
    let screen = app.screen();
    assert!(screen.contains("oast.example"), "{screen}");
    assert!(
        screen.contains("only the hexe-oracle backend uses it"),
        "{screen}"
    );
}

/// QA-172: a locked config.toml reads `Not saved · config.toml is
/// read-only` and titles the pane read-only (without repeating why).
#[test]
fn a_read_only_file_titles_the_pane_read_only() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Hover highlight");
    app.keys("space");
    fake.answer_saves(
        &mut app,
        Err(SaveError::Io(crate::config::edit::READ_ONLY_FILE.into())),
    );
    assert_eq!(app.toast(), "Not saved · config.toml is read-only");
    let screen = app.screen();
    assert!(screen.contains("Mouse · [mouse] · read-only"), "{screen}");
    assert!(!screen.contains("read-only (config"), "{screen}");
}

/// Q9 §6.4 (QA-1703): Display's `[ Choose your terminal… ]` row opens the
/// step (a reopen, not the first start) by mouse and by `Enter`.
#[test]
fn display_reopens_the_terminal_step() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Display);
    let (x, y) = app.find_text("[ Choose your terminal… ]");
    app.click(x + 2, y);
    match &app.state.overlay {
        Some(Overlay::Terminal(t)) => assert!(!t.first_start),
        other => panic!("no terminal step: {other:?}"),
    }
    assert!(!app.screen().contains("first start"), "{}", app.screen());
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(!app.state.terminal_seen, "a reopen's Esc writes nothing");
}

/// `onboarding.md` §7: Display's `[ Choose your colours… ]` row opens the
/// card (a reopen) by mouse; `Esc` writes nothing.
#[test]
fn display_reopens_the_colours_card() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Display);
    let (x, y) = app.find_text("[ Choose your colours… ]");
    app.click(x + 2, y);
    match &app.state.overlay {
        Some(Overlay::Colours(c)) => assert!(!c.first_start),
        other => panic!("no colours card: {other:?}"),
    }
    app.keys("down esc");
    assert!(app.state.overlay.is_none());
    assert!(fake.saves().is_empty(), "Esc writes nothing");
}

#[test]
fn no_colour_markers_carry_every_state() {
    let dir = dir_with(Some("[ui]\ntheme = \"sepia\"\n[mouse]\nscroll_lines = 5\n"));
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Display);
    let screen = app.screen();
    // `!` for the off-list value, `•` for a set one, brackets for the
    // current chip: readable without colour.
    assert!(screen.contains("! [sepia]"), "{screen}");
    assert_screen!(app, "settings_no_color");
}

/// ST0: the classic shell is gone, and so is Settings' Shell row: the
/// schema has no `[ui] shell` setting and Display shows no shell choice.
#[test]
fn display_has_no_shell_row() {
    use crate::config::schema::SETTINGS;
    assert!(
        !SETTINGS
            .iter()
            .any(|s| s.path == ["ui"] && s.key == "shell"),
        "no [ui] shell row"
    );
    let dir = dir_with(None);
    let (mut app, _fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::Display);
    let screen = app.screen();
    assert!(screen.contains("Glyphs"), "the Display section:\n{screen}");
    assert!(!screen.contains("Shell"), "{screen}");
    assert!(!screen.contains("classic"), "{screen}");
}

/// ST0 review: an old config naming the removed classic shell loads with
/// no problem row, and a Settings change writes only its own key: the
/// user's `shell = "classic"`, comments and other keys stay as written
/// (never rewritten unasked, never dropped).
#[test]
fn a_settings_change_keeps_an_old_classic_shell_key_as_written() {
    let text = "# mine\n[ui]\nshell = \"classic\" # old\ntheme = \"dark\"\n";
    let dir = dir_with(Some(text));
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::Display);
    let screen = app.screen();
    assert!(!screen.contains("classic"), "{screen}");
    let (x, y) = app.find_text("[auto]  unicode  plain");
    app.click(x + 17, y);
    fake.run(&mut app);
    app.settle();
    let after = file(dir.path());
    assert!(after.contains("glyphs = \"plain\""), "{after}");
    assert!(after.contains("shell = \"classic\" # old"), "{after}");
    assert!(after.contains("# mine"), "{after}");
    assert!(after.contains("theme = \"dark\""), "{after}");
    assert!(!after.contains("shell = \"lens\""), "{after}");
}

/// U3: `[ui] glyphs` is a Display enum that applies at once: a click on
/// `plain` writes the key and the reload switches the theme's glyphs.
#[test]
fn the_glyphs_setting_writes_and_applies_live() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::Display);
    let (x, y) = app.find_text("[auto]  unicode  plain");
    app.click(x + 17, y);
    fake.run(&mut app);
    app.settle();
    assert!(
        file(dir.path()).contains("glyphs = \"plain\""),
        "{}",
        file(dir.path())
    );
    assert_eq!(app.state.theme.glyphs, crate::shell::glyphs::Glyphs::Plain);
    let (x, y) = app.find_text("auto  unicode  [plain]");
    app.click(x + 7, y);
    fake.run(&mut app);
    app.settle();
    assert_eq!(
        app.state.theme.glyphs,
        crate::shell::glyphs::Glyphs::Unicode
    );
}

#[test]
fn read_only_sections_list_values() {
    let dir = dir_with(Some(
        "[wordlists]\ncommon = \"~/w/common.txt\"\n[editors]\ndefault = \"nano\"\n",
    ));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Wordlists);
    assert!(app.screen().contains("common"));
    open(&mut app, SectionId::Editors);
    assert!(app.screen().contains("read-only"));
    app.keys("tab space");
    assert!(fake.saves().is_empty());
    assert!(app.screen().contains("nano"));
    open(&mut app, SectionId::Files);
    assert!(app.screen().contains("present"));
    open(&mut app, SectionId::Keymap);
    assert!(app.screen().contains("Default keys"));
}

/// `Open settings for this tool` goes to the active tool's section.
#[test]
fn settings_for_this_tool() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.act(Action::Settings(SettingsCmd::ShowForTool));
    assert_eq!(app.active(), ToolId::Settings);
    assert!(app.screen().contains("Jobs · [jobs]"), "{}", app.screen());
}

/// The value menu lists each choice with its doc; a pick writes it.
#[test]
fn the_value_menu_picks_a_choice() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Clipboard);
    select(&mut app, "Clipboard");
    app.keys("enter");
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu");
    };
    assert!(m
        .entries()
        .iter()
        .any(|e| e.label().contains("hexe's own clipboard")));
    // The fourth row, run from the menu itself.
    app.keys("down down down enter");
    assert!(app.state.overlay.is_none());
    fake.run(&mut app);
    assert!(file(dir.path()).contains("backend = \"internal\""));
}

/// §5.4: each of the five guards trips on its unsafe value only, and its
/// dialog defaults to Cancel with no letter accelerators.
#[test]
fn the_five_guards_trip_on_unsafe_values_only() {
    let cases: [(&[&str], &str, Val, Val); 9] = [
        (
            &["proxy"],
            "listen",
            Val::Str("0.0.0.0:8080".into()),
            Val::Str("127.0.0.1:9090".into()),
        ),
        (
            &["proxy"],
            "upstream_tls_verify",
            Val::Bool(false),
            Val::Bool(true),
        ),
        (
            &["oracle"],
            "accept_invalid_certs",
            Val::Bool(true),
            Val::Bool(false),
        ),
        (
            &["oracle"],
            "server_url",
            Val::Str("http://oast.example".into()),
            Val::Str("http://127.0.0.1:8000".into()),
        ),
        (
            &["render"],
            "allow_tmux_passthrough",
            Val::Bool(true),
            Val::Bool(false),
        ),
        // AP6: one guard, Cancel default, on both remote-model keys.
        (
            &["apprentice"],
            "allow_remote",
            Val::Bool(true),
            Val::Bool(false),
        ),
        (
            &["apprentice"],
            "allow_remote_plaintext",
            Val::Bool(true),
            Val::Bool(false),
        ),
        // UPSTREAM-PROXY: names whose address nobody checks.
        (
            &["upstream_proxy"],
            "allow_unchecked_names",
            Val::Bool(true),
            Val::Bool(false),
        ),
        // AP6 §15: the observer uploading in the background asks too.
        (
            &["apprentice"],
            "observe_remote",
            Val::Bool(true),
            Val::Bool(false),
        ),
    ];
    let mut titles = std::collections::HashSet::new();
    for (path, key, unsafe_value, safe) in cases {
        let s = schema::find(path, key).unwrap();
        let g = guard_trips(s, &unsafe_value).unwrap_or_else(|| panic!("{key}"));
        assert!(guard_trips(s, &safe).is_none(), "{key}");
        let d = guard_dialog(g, &unsafe_value);
        assert_eq!(d.selected, Button::Cancel, "{key}");
        assert!(!d.accelerators, "{key}");
        assert!(d.keys.ends_with("· Esc cancels"), "{}", d.keys);
        titles.insert(d.title.clone());
    }
    assert_eq!(titles.len(), 8);
    assert_eq!(
        schema::SETTINGS
            .iter()
            .filter(|s| s.guard.is_some())
            .count(),
        9
    );
}

mod api_key;
mod browser_ext;
mod letters;
mod model_setup;
mod plugin;
mod qa;
mod upstream;
mod wordlists;

mod keymap;
mod rules;
mod tree;

/// F-KA-11 (ux-loop iter 2, security): a secret typed into an empty token
/// row is never drawn in clear, during or after the entry, at any size;
/// the row and the status line use the same word for the reveal key.
#[test]
fn an_entered_secret_stays_masked_and_the_reveal_word_agrees() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let dir = dir_with(None);
        let (mut app, fake) = app_on(dir.path(), w, h);
        open(&mut app, SectionId::Oracle);
        select(&mut app, "Token");
        // The tester's path: shown first, then entered.
        app.keys("v");
        app.keys("enter");
        app.type_text("secret99");
        assert!(
            !app.screen().contains("secret99"),
            "{w}x{h} typing\n{}",
            app.screen()
        );
        app.keys("enter");
        assert!(
            !app.screen().contains("secret99"),
            "{w}x{h} entered\n{}",
            app.screen()
        );
        fake.run(&mut app);
        app.settle();
        assert!(file(dir.path()).contains("token = \"secret99\""), "{w}x{h}");
        let screen = app.screen();
        assert!(!screen.contains("secret99"), "{w}x{h} saved\n{screen}");
        assert!(!app.toast().contains("secret99"));
        // Masked: the reveal key's word is `show` on the row and in the
        // status line (one source: the reveal state).
        assert!(!screen.contains("v hide"), "{w}x{h}\n{screen}");
        assert_eq!(reveal_word(&app), "show", "{w}x{h}");
        app.keys("v");
        let screen = app.screen();
        assert!(screen.contains("secret99"), "{w}x{h}: shown on request");
        assert!(!screen.contains("v show"), "{w}x{h}: one word\n{screen}");
        assert_eq!(reveal_word(&app), "hide", "{w}x{h}");
        app.keys("v");
        assert!(!app.screen().contains("secret99"), "{w}x{h}: hidden again");
    }
}

/// The status-line verb of the reveal key in Settings now.
fn reveal_word(app: &App) -> &'static str {
    let Some(t) = app.state.tools.get(ToolId::Settings.index()) else {
        panic!("no Settings");
    };
    t.hints()
        .iter()
        .find(|h| h.action == Action::Settings(SettingsCmd::Reveal))
        .map_or("", |h| h.verb)
}

/// UX-02-01 (ux-loop iter 2, F-MA-08): a box flips on one click on its
/// label or on its word, not only on `[x]`, and a double click flips it
/// once (never back).
#[test]
fn a_click_anywhere_on_a_box_row_flips_it_once() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Display);
    let (x, y) = app.find_text("Window title");
    app.click(x + 1, y);
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("set_title = false"),
        "a click on the label flips the box: {}",
        app.screen()
    );
    let (x, y) = app.find_text("Window title");
    app.dbl(x + 1, y);
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        !text.contains("set_title = false"),
        "a double click flips once: {text}"
    );
}

/// Playtest B8: Settings › Proxy › History hides is a list row with a
/// default of its own. A new list is written as an array, an empty one as
/// `[]` (hide nothing, not "back to the default"), the default itself
/// removes the key, and a class the loader does not know is refused inline.
#[test]
fn the_history_hide_list_is_a_settings_row() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 100, 30);
    open(&mut app, SectionId::Proxy);
    select(&mut app, "History hides");
    let row = |app: &App| {
        app.screen()
            .lines()
            .find(|l| l.contains("History hides"))
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert!(row(&app).contains("image, media, c"), "{}", app.screen());
    app.keys("enter ctrl+u");
    app.type_text("script, css");
    app.keys("enter");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("history_hide = [\"script\", \"css\"]"),
        "{}",
        file(dir.path())
    );
    assert!(
        app.state.config.as_ref().is_some_and(|c| {
            c.settings.proxy.history_hide
                == hexe_core::history::HideSet::of([
                    hexe_core::history::HideClass::Script,
                    hexe_core::history::HideClass::Css,
                ])
        }),
        "reloaded: applied without a restart"
    );
    // Empty: `[]`, shown as none.
    app.keys("enter ctrl+u enter");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("history_hide = []"),
        "{}",
        file(dir.path())
    );
    assert!(row(&app).contains("none"), "{}", app.screen());
    // The default again: the key goes.
    app.keys("enter ctrl+u");
    app.type_text("image, media, css, font, sourcemap");
    app.keys("enter");
    fake.run(&mut app);
    assert!(
        !file(dir.path()).contains("history_hide"),
        "{}",
        file(dir.path())
    );
    // An unknown class is refused before anything is written.
    app.keys("enter ctrl+u");
    app.type_text("images");
    app.tick(200);
    assert!(app.screen().contains("unknown class"), "{}", app.screen());
    app.keys("enter");
    assert!(fake.saves().is_empty(), "refused inline");
}

/// The Transmuter's favourites: emptied means none (`[]`), and the 12 of
/// the default come back only by the reset button, which says so.
#[test]
fn emptied_favourites_are_none_and_the_reset_is_its_own_button() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 100, 30);
    app.no_panel();
    let count = |app: &App| {
        app.state
            .config
            .as_ref()
            .map_or(usize::MAX, |c| c.settings.transmutations.favourites.len())
    };
    open(&mut app, SectionId::Display);
    select(&mut app, "Recipe favourites");
    app.keys("enter ctrl+u enter");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("favourites = []"),
        "{}",
        file(dir.path())
    );
    assert_eq!(count(&app), 0);
    let (x, y) = app.find_text("[ Reset to default ]");
    app.click(x + 2, y);
    fake.run(&mut app);
    assert!(
        !file(dir.path()).contains("favourites"),
        "{}",
        file(dir.path())
    );
    assert_eq!(count(&app), 12);
}

/// Playtest B2: `Refuse out of scope` is off by default; it is switched on
/// by key and off again by mouse, each one write to `[browser]`.
#[test]
fn refuse_out_of_scope_is_an_opt_in_by_key_and_mouse() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 100, 30);
    open(&mut app, SectionId::Browser);
    select(&mut app, "Refuse out of scope");
    let row = |app: &App| {
        app.screen()
            .lines()
            .find(|l| l.contains("Refuse out of scope"))
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert!(row(&app).contains("[ ] off"), "{}", app.screen());
    app.keys("space");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("block_out_of_scope = true"),
        "{}",
        file(dir.path())
    );
    assert!(
        app.state
            .config
            .as_ref()
            .is_some_and(|c| c.settings.browser.block_out_of_scope),
        "applied without a restart"
    );
    assert!(row(&app).contains("[x] on"), "{}", app.screen());
    let (x, y) = app.find_text("Refuse out of scope");
    app.click(x + 1, y);
    fake.run(&mut app);
    assert!(
        !file(dir.path()).contains("block_out_of_scope = true"),
        "{}",
        file(dir.path())
    );
    assert!(row(&app).contains("[ ] off"), "{}", app.screen());
}

// ---- PC7: plugin Oracle providers ------------------------------------------

fn line_oast() -> hexe_core::plugin::OracleProviderInfo {
    hexe_core::plugin::OracleProviderInfo {
        plugin_id: "example.line-oast".to_owned(),
        name: "line".to_owned(),
        title: "Line OAST".to_owned(),
    }
}

/// §19: the Backend menu lists registered providers after the built-ins;
/// picking one writes `plugin:<id>/<name>` and the row shows its title.
#[test]
fn the_backend_menu_lists_plugin_providers_after_the_built_ins() {
    let dir = dir_with(Some(""));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    *fake.providers.lock().unwrap() = vec![line_oast()];
    open(&mut app, SectionId::Oracle);
    select(&mut app, "Backend");
    app.keys("enter");
    assert_screen!(app, "settings_oracle_provider_menu");
    app.keys("down down down enter");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("backend = \"plugin:example.line-oast/line\""),
        "{}",
        file(dir.path())
    );
    open(&mut app, SectionId::Oracle);
    fake.run(&mut app);
    assert!(app.screen().contains("◇ Line OAST ›"), "{}", app.screen());
    assert_screen!(app, "settings_oracle_provider_picked");
}

/// §19: a configured provider that is not there says so, marked.
#[test]
fn a_provider_that_is_not_loaded_is_marked() {
    let dir = dir_with(Some(
        "[oracle]\nbackend = \"plugin:example.line-oast/line\"\n",
    ));
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Oracle);
    fake.run(&mut app);
    let screen = app.screen();
    assert!(
        screen.contains("◇ example.line-oast · unavailable"),
        "{screen}"
    );
    assert_screen!(app, "settings_oracle_provider_missing");
}
