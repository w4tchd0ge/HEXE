//! Plugin sections in Settings (PC2, `docs/ux/settings.md` §18): the
//! Sections block, every field kind by keyboard and by mouse, the write
//! path (only `[plugins.<key>]`, one key's bytes), secrets, the list and
//! map editor, invalid values, unload and reload, the preview.

use hexe_core::field::{FieldSpec, FieldValue};

use super::*;
use crate::engine::plugin_settings::{
    ProblemRow, SecretRow, SecretState, SettingsRow, SettingsUpdate,
};

fn field(json: serde_json::Value) -> FieldSpec {
    serde_json::from_value(json).unwrap()
}

/// The fields of the mockups' `acme.oast`.
fn fields() -> Vec<FieldSpec> {
    vec![
        field(serde_json::json!({
            "key": "server", "label": "Server URL", "help": "Where the collaborator runs",
            "kind": {"kind": "text", "max": 64, "hint": "https://…"}
        })),
        field(serde_json::json!({
            "key": "token", "label": "Token", "help": "Key for the collaborator server",
            "secret": true, "kind": {"kind": "text", "max": 256}
        })),
        field(serde_json::json!({
            "key": "timeout", "label": "Timeout", "help": "Seconds to wait for one poll",
            "kind": {"kind": "int", "min": 1, "max": 120, "step": 1, "unit": "s", "default": 10}
        })),
        field(serde_json::json!({
            "key": "mode", "label": "Mode", "help": "How hard to poll",
            "kind": {"kind": "choice", "default": "fast", "choices": [
                {"value": "fast", "label": "fast"},
                {"value": "slow", "label": "slow"},
                {"value": "careful", "label": "careful"}
            ]}
        })),
        field(serde_json::json!({
            "key": "hosts", "label": "Allowed hosts", "help": "Hosts the plugin may poll",
            "kind": {"kind": "list", "max_items": 4, "item": {"kind": "text", "max": 64}}
        })),
        field(serde_json::json!({
            "key": "labels", "label": "Labels", "help": "",
            "kind": {"kind": "map", "max_entries": 64, "value": {"kind": "text", "max": 64}}
        })),
        field(serde_json::json!({
            "key": "verbose", "label": "Verbose log", "help": "Log every poll",
            "kind": {"kind": "bool", "default": false}
        })),
        field(serde_json::json!({
            "key": "ratio", "label": "Ratio", "help": "Share of polls kept",
            "kind": {"kind": "float", "min": 0.0, "max": 1.0, "step": 0.05, "default": 0.35}
        })),
    ]
}

fn section(plugin: &str, title: &str, generation: u64) -> SettingsRow {
    SettingsRow {
        plugin: plugin.to_owned(),
        name: String::new(),
        key: plugin.replace('.', "-"),
        title: title.to_owned(),
        fields: fields(),
        project: Vec::new(),
        generation,
        pending: None,
    }
}

fn update(sections: Vec<SettingsRow>, token: SecretState) -> SettingsUpdate {
    let secrets = sections
        .iter()
        .map(|s| SecretRow {
            key: s.key.clone(),
            field: "token".to_owned(),
            state: token.clone(),
        })
        .collect();
    SettingsUpdate {
        sections,
        secrets,
        ..SettingsUpdate::default()
    }
}

/// Selects the row labelled `label`, from the top.
fn sel(app: &mut App, label: &str) {
    app.keys("g");
    select(app, label);
}

fn deliver(app: &mut App, u: SettingsUpdate) {
    app.notice(EngineNotice::PluginSettings(Box::new(u)));
    app.settle();
}

/// The app with `acme.oast` (and `host.notes`) loaded and its section open.
fn acme_on(dir: &Path, w: u16, h: u16) -> (App, Arc<Fake>) {
    let (mut app, fake) = app_on(dir, w, h);
    deliver(
        &mut app,
        update(
            vec![
                section("acme.oast", "Acme OAST", 1),
                section("host.notes", "Host notes", 2),
            ],
            SecretState::Unset,
        ),
    );
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    (app, fake)
}

/// Every save went to `[plugins.acme-oast]` and nowhere else.
fn only_its_table(fake: &Fake) {
    for s in fake.saves() {
        assert_eq!(s.edit.path, ["plugins", "acme-oast"], "{:?}", s.edit);
        assert!(s.also.is_empty(), "{:?}", s.also);
    }
}

const FILE: &str = "# mine\n[mouse]\nhover = true # pointer\n\n[plugins.other-thing]\nx = 1 # keep\nodd = { a = [1, 2] }\n\n[plugins.acme-oast]\n# poll\ntimeout = 30 # seconds\nhosts = [\"a.example.test\", \"b.example.test\", \"c.example.test\"]\nlabels = { env = \"prod\", team = \"red\" }\nserver = \"https://oast.acme.test\"\n";

#[test]
fn no_plugin_section_means_no_heading_and_no_warning() {
    let dir = dir_with(Some(FILE));
    let (mut app, _f) = app_on(dir.path(), 120, 40);
    assert!(!app.screen().contains("Plugins"), "{}", app.screen());
    // The tables of plugins that are not loaded are no unknown keys.
    open(&mut app, SectionId::Problems);
    assert!(!app.screen().contains("plugins"), "{}", app.screen());
    let config = crate::config::load(dir.path()).unwrap();
    assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    assert_eq!(config.settings.plugins.tables.len(), 2);
}

#[test]
fn a_scalar_under_plugins_is_reserved_and_warned_about() {
    let dir = dir_with(Some(
        "[plugins]\nenabled = true\n[plugins.acme-oast]\ntimeout = 3\n",
    ));
    let config = crate::config::load(dir.path()).unwrap();
    assert_eq!(config.warnings.len(), 1, "{:?}", config.warnings);
    assert!(
        config.warnings[0].message.contains("reserved for hexe"),
        "{:?}",
        config.warnings
    );
    assert_eq!(config.settings.plugins.tables.len(), 1);
}

#[test]
fn layout_80x24() {
    let dir = dir_with(Some(FILE));
    let (mut app, _f) = acme_on(dir.path(), 80, 24);
    sel(&mut app, "Timeout");
    assert_screen!(app, "settings_plugin_80x24_lens");
    let screen = app.screen();
    assert!(
        screen.contains("◇ Acme OAST · [plugins.acme-oast]"),
        "{screen}"
    );
    assert!(screen.contains("◇ acme.oast · a plugin's settings, checked by HEXE"));
    assert!(screen.contains("[plugins.acme-oast] timeout"));
    assert!(screen.contains("◇ Seconds to wait for one poll"));
    assert!(screen.contains("── Plugins ──"));
}

#[test]
fn layout_120x40_with_every_state() {
    // Required and empty, a secret in the file, an invalid value.
    let dir = dir_with(Some(
        "[plugins.acme-oast]\ntoken = \"hunter2-in-file\"\ntimeout = \"three\"\nhosts = [\"a.example.test\"]\n",
    ));
    let (mut app, _f) = app_on(dir.path(), 120, 40);
    let mut u = update(
        vec![section("acme.oast", "Acme OAST", 1)],
        SecretState::Unset,
    );
    u.sections[0].fields[0].required = true;
    u.sections[0].project = vec!["ratio".to_owned()];
    u.overrides = vec![(
        "acme-oast".to_owned(),
        "ratio".to_owned(),
        FieldValue::Float(0.5),
    )];
    let reason = fields()[2]
        .parse(&toml::Value::String("three".to_owned()))
        .unwrap_err()
        .reason();
    u.problems = vec![ProblemRow {
        plugin: "acme.oast".to_owned(),
        field: "timeout".to_owned(),
        reason: reason.clone(),
        project: false,
    }];
    deliver(&mut app, u);
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    sel(&mut app, "Timeout");
    let screen = app.screen();
    assert!(screen.contains("! required · not set"), "{screen}");
    assert!(screen.contains("! in config.toml · not used"), "{screen}");
    assert!(
        !screen.contains("hunter2"),
        "a secret in the file is never shown"
    );
    assert!(screen.contains("✗ \"three\""), "{screen}");
    assert!(screen.contains(&reason), "{reason}\n{screen}");
    assert!(screen.contains("◆ 0.50"), "{screen}");
    assert!(screen.contains("uses 10 s until fixed"), "{screen}");
    assert!(screen.contains("!3"), "{screen}");
    assert_screen!(app, "settings_plugin_120x40_states_lens");
    // Problems: one row, behind the plugin's mark; Enter jumps to the row.
    open(&mut app, SectionId::Problems);
    let screen = app.screen();
    assert!(
        screen.contains(&format!("◇ acme.oast: timeout · {}", &reason[..12])),
        "{screen}"
    );
    assert!(screen.contains("config.toml:3"), "{screen}");
    app.keys("l enter");
    assert!(app.screen().contains("▸ Timeout"), "{}", app.screen());
}

#[test]
fn layout_no_colour() {
    let dir = dir_with(Some(&format!("[display]\ncolor = \"none\"\n{FILE}")));
    let (mut app, _f) = acme_on(dir.path(), 80, 24);
    sel(&mut app, "Mode");
    assert_screen!(app, "settings_plugin_80x24_no_colour");
}

/// U2 (ST0, QA-2764), changed by the batch 3 fix round (QA A3): the
/// Settings pane says what its list hides on its header rule (`↓ N more`,
/// `↑ N above` once scrolled); the Sections pane beside the divider says
/// it with its bar's thumb only, no cue on its rule. Plain glyphs: no `^`.
#[test]
fn scroll_cues_on_the_header_rules() {
    let dir = dir_with(Some(FILE));
    let (mut app, _f) = acme_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Proxy);
    // The Sections pane's part of the rule, up to the divider.
    let rule = |app: &App| {
        let line = app
            .screen()
            .lines()
            .find(|l| l.contains("Sections"))
            .unwrap_or_default()
            .to_owned();
        line.split('│').next().unwrap_or_default().to_owned()
    };
    let top = rule(&app);
    assert!(!top.contains('↓') && !top.contains('↑'), "{top}");
    assert_screen!(app, "settings_scroll_cues");
    // The last plugin section: the list scrolled, still no cue there.
    app.act(Action::Settings(SettingsCmd::OpenPlugin(1)));
    app.settle();
    let top = rule(&app);
    assert!(!top.contains('↑'), "{top}");
    assert!(app.screen().contains("Host notes"), "{}", app.screen());
    assert_screen!(app, "settings_scroll_cues_scrolled");
    // Plain glyphs: no `^` either.
    let plain = dir_with(Some(&format!("[ui]\nglyphs = \"plain\"\n{FILE}")));
    let (mut app, _f) = acme_on(plain.path(), 80, 24);
    app.act(Action::Settings(SettingsCmd::OpenPlugin(1)));
    app.settle();
    let top = rule(&app);
    assert!(!top.contains(" ^ ") && !top.contains('↑'), "{top}");
    // 120×40: the Settings pane still says what is below.
    let (mut app, _f) = acme_on(dir.path(), 120, 40);
    open(&mut app, SectionId::Proxy);
    assert_screen!(app, "settings_scroll_cues");
}

/// A write changes only its key's bytes; the table of a plugin that is
/// not loaded survives byte for byte; no write leaves `[plugins.<key>]`.
#[test]
fn a_write_changes_only_its_keys_bytes() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Timeout");
    app.keys("enter");
    app.type_text("45");
    app.keys("enter");
    assert_eq!(fake.saves().len(), 1);
    fake.run(&mut app);
    assert_eq!(
        file(dir.path()),
        FILE.replace("timeout = 30 # seconds", "timeout = 45 # seconds")
    );
    assert!(app.toast().starts_with("Saved Timeout"), "{}", app.toast());
    // A new key lands in the plugin's table; the rest is untouched.
    sel(&mut app, "Verbose log");
    app.keys("space");
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(text.contains("[plugins.other-thing]\nx = 1 # keep\nodd = { a = [1, 2] }\n"));
    assert!(text.starts_with("# mine\n[mouse]\nhover = true # pointer\n"));
    assert!(text.ends_with("verbose = true\n"), "{text}");
    // Del removes the key again.
    app.keys("delete");
    fake.run(&mut app);
    assert_eq!(
        file(dir.path()),
        FILE.replace("timeout = 30 # seconds", "timeout = 45 # seconds")
    );
    // Undo is the ordinary one.
    app.keys("ctrl+z");
    fake.run(&mut app);
    assert!(file(dir.path()).ends_with("verbose = true\n"));
    only_its_table(&fake);
}

#[test]
fn live_validation_is_the_one_validators_message() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Timeout");
    app.keys("enter");
    app.type_text("500");
    let spec = &fields()[2];
    let reason = spec.parse(&toml::Value::Integer(500)).unwrap_err().reason();
    assert!(app.screen().contains(&reason), "{reason}\n{}", app.screen());
    app.keys("enter");
    assert!(
        fake.saves().is_empty(),
        "a value that does not fit is not sent"
    );
    app.keys("esc");
    assert_eq!(file(dir.path()), FILE);
}

#[test]
fn bool_choice_and_number_by_keyboard_and_mouse() {
    let dir = dir_with(None);
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    // Bool: a click on the box.
    let (x, y) = app.find_text("[ ] off");
    app.click(x + 1, y);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("[plugins.acme-oast]\nverbose = true"));
    // Choice: a click on a chip, then `←` steps back.
    let (x, y) = app.find_text("careful");
    app.click(x + 1, y);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("mode = \"careful\""));
    assert!(app.screen().contains("[careful]"));
    app.keys("h");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("mode = \"slow\""),
        "{}",
        file(dir.path())
    );
    // Int: a run of steps is one write after the debounce.
    sel(&mut app, "Timeout");
    let before = fake.saves().len();
    app.keys("l l l");
    assert_eq!(fake.saves().len(), before, "debounced");
    app.tick(400);
    assert_eq!(fake.saves().len(), before + 1);
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("timeout = 13"),
        "{}",
        file(dir.path())
    );
    // Float: typed, written without an exponent.
    sel(&mut app, "Ratio");
    app.keys("enter");
    app.type_text("0.5");
    app.keys("enter");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("ratio = 0.5"),
        "{}",
        file(dir.path())
    );
    // Text by double click on the row.
    let (x, y) = app.find_text("Server URL");
    app.click(x + 1, y);
    app.click(x + 1, y);
    app.type_text("https://x.test");
    app.keys("enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("server = \"https://x.test\""));
    only_its_table(&fake);
}

#[test]
fn the_list_editor_writes_every_operation_on_its_own() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Allowed hosts");
    app.keys("enter");
    let screen = app.screen();
    assert!(screen.contains("◇ Allowed hosts · 3 of 4"), "{screen}");
    assert!(screen.contains("[plugins.acme-oast] hosts"), "{screen}");
    assert_screen!(app, "settings_plugin_list_editor");
    // Move the first item down: one write.
    app.act(Action::Settings(SettingsCmd::MoveDown));
    assert_eq!(fake.saves().len(), 1);
    fake.run(&mut app);
    assert!(file(dir.path())
        .contains("hosts = [\"b.example.test\", \"a.example.test\", \"c.example.test\"]"));
    // Add an item: End, Enter, type, Enter.
    app.keys("end enter");
    app.type_text("d.example.test");
    app.keys("enter");
    fake.run(&mut app);
    assert!(
        file(dir.path()).contains("\"c.example.test\", \"d.example.test\"]"),
        "{} {}\n{}",
        fake.saves().len(),
        app.toast(),
        app.screen()
    );
    // Full: the add row says so.
    assert!(
        app.screen().contains("4 of 4 · remove one to add"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert_eq!(app.toast(), "List is full · 4 items");
    // Remove by mouse: select the first row, click its ✕.
    let (x, y) = app.find_text("1    b.example.test");
    app.click(x + 5, y);
    let (x, y) = app.find_text("✕");
    app.click(x, y);
    fake.run(&mut app);
    assert!(file(dir.path())
        .contains("hosts = [\"a.example.test\", \"c.example.test\", \"d.example.test\"]"));
    // Each is its own undo entry.
    app.keys("ctrl+z");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("hosts = [\"b.example.test\", \"a.example.test\""));
    // Esc closes; nothing else was written.
    app.keys("esc");
    assert!(!app.screen().contains("of 4"), "{}", app.screen());
    let (x, y) = app.find_text("edit…");
    app.click(x + 1, y);
    assert!(
        app.screen().contains("◇ Allowed hosts ·"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("[ Close ]");
    app.click(x + 2, y);
    assert!(!app.screen().contains("[ Close ]"));
    only_its_table(&fake);
}

#[test]
fn the_map_editor_adds_in_two_steps_and_refuses_a_repeated_key() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Labels");
    app.keys("enter end enter");
    app.type_text("team");
    assert!(
        app.screen().contains("team already exists"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(fake.saves().is_empty());
    app.keys("esc end enter");
    app.type_text("zone");
    app.keys("enter");
    app.type_text("eu \"west\"");
    app.keys("enter");
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        text.contains("labels = { env = \"prod\", team = \"red\", zone = \"eu \\\"west\\\"\" }"),
        "{text}"
    );
    // Del removes the selected entry.
    app.keys("home delete");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("labels = { team = \"red\", zone"));
    only_its_table(&fake);
}

#[test]
fn a_secret_goes_to_the_keychain_and_never_to_the_file_or_the_screen() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Token");
    app.keys("enter");
    app.type_text("s3cr3t-token");
    assert!(!app.screen().contains("s3cr3t"), "the input is masked");
    app.keys("enter");
    fake.run(&mut app);
    assert!(fake.saves().is_empty(), "nothing is written to config.toml");
    assert_eq!(file(dir.path()), FILE);
    assert_eq!(
        fake.secrets
            .lock()
            .unwrap()
            .get("plugin/acme-oast/token")
            .map(String::as_str),
        Some("s3cr3t-token")
    );
    assert_eq!(app.toast(), "Saved Token");
    deliver(
        &mut app,
        update(
            vec![
                section("acme.oast", "Acme OAST", 1),
                section("host.notes", "Host notes", 2),
            ],
            SecretState::Set,
        ),
    );
    let screen = app.screen();
    assert!(screen.contains("•••••••• set"), "{screen}");
    assert!(screen.contains("stored in the system keychain"), "{screen}");
    assert!(!screen.contains("s3cr3t"));
    // Reveal: on this row, for 30 s.
    app.act(Action::Settings(SettingsCmd::Reveal));
    fake.run(&mut app);
    assert!(app.screen().contains("s3cr3t-token"), "{}", app.screen());
    app.tick(31_000);
    assert!(!app.screen().contains("s3cr3t"), "hidden again after 30 s");
    // Remove asks first, Cancel the default.
    app.keys("delete");
    assert!(
        app.screen().contains("Remove the stored secret?"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    fake.run(&mut app);
    assert!(fake
        .secrets
        .lock()
        .unwrap()
        .contains_key("plugin/acme-oast/token"));
    // QA-2703: no letter confirms; `y` does nothing, Tab then Enter removes.
    app.keys("delete y");
    assert!(
        app.screen().contains("Tab, Enter remove · Esc cancels"),
        "{}",
        app.screen()
    );
    fake.run(&mut app);
    assert!(
        !fake.secrets.lock().unwrap().is_empty(),
        "y is no accelerator"
    );
    app.keys("tab enter");
    fake.run(&mut app);
    assert!(fake.secrets.lock().unwrap().is_empty());
    assert_eq!(app.toast(), "Removed Token from the keychain");
}

#[test]
fn no_keychain_makes_a_secret_row_read_only_and_says_why() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    deliver(
        &mut app,
        update(
            vec![section("acme.oast", "Acme OAST", 1)],
            SecretState::Unavailable("no secret service is running".to_owned()),
        ),
    );
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    sel(&mut app, "Token");
    let screen = app.screen();
    assert!(
        screen.contains("! unavailable · needs the keychain"),
        "{screen}"
    );
    assert!(screen.contains("No system keychain · no secret service is running"));
    app.keys("enter");
    assert_eq!(app.toast(), "Keychain not available · nothing saved");
    app.type_text("x");
    fake.run(&mut app);
    assert!(fake.secrets.lock().unwrap().is_empty());
    assert_eq!(file(dir.path()), "");
}

#[test]
fn a_secret_found_in_the_file_is_removed_by_del() {
    let dir = dir_with(Some("[plugins.acme-oast]\ntoken = \"zzz-9\"\n"));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Token");
    assert!(!app.screen().contains("zzz"), "{}", app.screen());
    app.keys("delete");
    fake.run(&mut app);
    assert_eq!(
        file(dir.path()),
        "[plugins.acme-oast]\n",
        "{} {}\n{}",
        fake.saves().len(),
        app.toast(),
        app.screen()
    );
}

#[test]
fn unload_moves_the_selection_and_reload_keeps_the_field_by_key() {
    let dir = dir_with(Some(FILE));
    let (mut app, _f) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Mode");
    // Reloaded with the fields in another order: the selection follows.
    let mut again = section("acme.oast", "Acme OAST", 3);
    again.fields.reverse();
    deliver(
        &mut app,
        update(
            vec![again, section("host.notes", "Host notes", 2)],
            SecretState::Unset,
        ),
    );
    assert!(app.screen().contains("▸ Mode"), "{}", app.screen());
    // Unloaded: the row above (Files), focus on Sections, a toast.
    deliver(
        &mut app,
        update(
            vec![section("host.notes", "Host notes", 2)],
            SecretState::Unset,
        ),
    );
    let screen = app.screen();
    assert!(screen.contains("▸ Files"), "{screen}");
    assert!(!screen.contains("Acme OAST"), "{screen}");
    assert_eq!(app.toast(), "◇ acme.oast: unloaded · settings closed");
    // The last one gone: no heading left.
    deliver(&mut app, SettingsUpdate::default());
    assert!(!app.screen().contains("Plugins"), "{}", app.screen());
}

#[test]
fn the_sections_list_reaches_plugin_rows_by_keys_and_clicks() {
    let dir = dir_with(Some(FILE));
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    deliver(
        &mut app,
        update(
            vec![
                section("acme.oast", "Acme OAST", 1),
                section("acme.oast2", "Acme OAST", 2),
            ],
            SecretState::Unset,
        ),
    );
    // Below the fold at 80×24.
    assert!(!app.screen().contains("── Plugins ──"), "{}", app.screen());
    app.keys("end");
    let screen = app.screen();
    assert!(screen.contains("── Plugins ──"), "{screen}");
    assert!(screen.contains("[plugins.acme-oast2]"), "{screen}");
    app.keys("k");
    assert!(
        app.screen().contains("[plugins.acme-oast]"),
        "{}",
        app.screen()
    );
    app.keys("k");
    assert!(app.screen().contains("Files"), "the heading is skipped");
    let (x, y) = app.find_text("── Plugins");
    app.click(x + 4, y);
    assert!(
        !app.screen().contains("[plugins."),
        "a heading is no target"
    );
    app.click(x + 4, y + 2);
    assert!(
        app.screen().contains("[plugins.acme-oast2]"),
        "{}",
        app.screen()
    );
}

#[test]
fn plugin_text_is_cleaned_and_always_marked() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 120, 40);
    let mut s = section("evil.one", "◆ ▸ Proxy ──", 1);
    s.fields[0].label = "── Renderers ──".to_owned();
    s.fields[0].help = "✗ config.toml is broken\u{202e}".to_owned();
    deliver(&mut app, update(vec![s], SecretState::Unset));
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("◇ Proxy"), "{screen}");
    assert!(screen.contains("[plugins.evil-one]"), "{screen}");
    assert!(screen.contains("◇ evil.one · a plugin's settings, checked by HEXE"));
    assert!(!screen.contains("── Renderers"), "{screen}");
    assert!(screen.contains("◇ config.toml is broken"), "{screen}");
    assert!(!screen.contains('\u{202e}'));
}

#[test]
fn the_preview_makes_plugin_rows_read_only() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    if let Some(t) = app
        .state
        .tools
        .get_mut(ToolId::Settings.index())
        .and_then(|t| t.tutorial_mut())
    {
        t.tutorial_preview(true);
    }
    app.state.dirty = true;
    app.settle();
    deliver(
        &mut app,
        update(
            vec![section("acme.oast", "Acme OAST", 1)],
            SecretState::Unset,
        ),
    );
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    sel(&mut app, "Verbose log");
    app.keys("space");
    assert_eq!(app.toast(), "Preview · plugin settings wait");
    sel(&mut app, "Timeout");
    app.keys("enter");
    assert_eq!(app.toast(), "Preview · plugin settings wait");
    app.keys("delete");
    fake.run(&mut app);
    assert!(fake.saves().is_empty());
    assert_eq!(file(dir.path()), FILE);
}

#[test]
fn the_project_value_wins_and_the_edit_is_the_users_own() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    let mut u = update(
        vec![section("acme.oast", "Acme OAST", 1)],
        SecretState::Unset,
    );
    u.sections[0].project = vec!["timeout".to_owned()];
    u.overrides = vec![(
        "acme-oast".to_owned(),
        "timeout".to_owned(),
        FieldValue::Int(5),
    )];
    deliver(&mut app, u);
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    sel(&mut app, "Timeout");
    let screen = app.screen();
    assert!(screen.contains("◆ 5 s"), "{screen}");
    assert!(screen.contains("◆ the project sets 5 s"), "{screen}");
    app.keys("enter");
    app.type_text("40");
    app.keys("enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("timeout = 40 # seconds"));
    assert_eq!(app.toast(), "Saved · ◆ project value still wins");
    only_its_table(&fake);
}

#[test]
fn two_sections_with_one_name_say_their_keys() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 120, 40);
    app.no_panel();
    deliver(
        &mut app,
        update(
            vec![
                section("acme.oast", "Acme OAST", 1),
                section("acme.oast2", "acme oast", 2),
            ],
            SecretState::Unset,
        ),
    );
    let screen = app.screen();
    assert!(screen.contains("◇ Acme OAST ·acm"), "{screen}");
    assert!(screen.contains("◇ acme oast ·acm"), "{screen}");
}

/// PC2 review (U5): a set secret (`•••••••• set`, its show key in the
/// hints) and the no-keychain row, pinned.
#[test]
fn secret_rows_are_pinned() {
    let dir = dir_with(None);
    let (mut app, _fake) = app_on(dir.path(), 120, 40);
    deliver(
        &mut app,
        update(vec![section("acme.oast", "Acme OAST", 1)], SecretState::Set),
    );
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    sel(&mut app, "Token");
    assert!(app.screen().contains("•••••••• set"), "{}", app.screen());
    assert_screen!(app, "settings_plugin_secret_set");
    deliver(
        &mut app,
        update(
            vec![section("acme.oast", "Acme OAST", 1)],
            SecretState::Unavailable("no secret service is running".to_owned()),
        ),
    );
    sel(&mut app, "Token");
    assert_screen!(app, "settings_plugin_secret_no_keychain");
}

/// PC2 review (U2, U5, Q7): a hostile title is cleaned in the pane, the
/// list and the status crumb (`◇ <title>` cut to 16 cells); a choice
/// value with a bidi override that reached the screen anyway (the core
/// drops it) is escaped in the reason, never drawn raw.
#[test]
fn a_hostile_title_and_choice_are_escaped_and_pinned() {
    let dir = dir_with(Some("[plugins.evil-one]\nmode = \"nope\"\n"));
    let (mut app, _f) = app_on(dir.path(), 120, 40);
    let mut s = section("evil.one", "◆ ▸ Proxy ── a very long title\u{202e}x", 1);
    s.fields[3] = field(serde_json::json!({
        "key": "mode", "label": "Mode", "help": "How hard to poll",
        "kind": {"kind": "choice", "default": "fast", "choices": [
            {"value": "fast", "label": "fast"},
            {"value": "sl\u{202e}ow", "label": "slow"}
        ]}
    }));
    let reason = s.fields[3]
        .parse(&toml::Value::String("nope".to_owned()))
        .unwrap_err()
        .reason();
    let mut u = update(vec![s], SecretState::Unset);
    u.problems = vec![ProblemRow {
        plugin: "evil.one".to_owned(),
        field: "mode".to_owned(),
        reason,
        project: false,
    }];
    deliver(&mut app, u);
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    sel(&mut app, "Mode");
    let screen = app.screen();
    assert!(!screen.contains('\u{202e}'), "{screen}");
    // The crumb (dropped from this crowded status line, shown on a
    // shorter one): the cleaned title behind `◇`, cut to 16 cells.
    let crumb = app.state.tools[ToolId::Settings.index()]
        .focused_title()
        .to_owned();
    assert!(crumb.starts_with("◇ Proxy"), "{crumb}");
    assert!(crate::ui::width(&crumb) <= 18, "{crumb}");
    assert!(!crumb.contains('\u{202e}'));
    assert_screen!(app, "settings_plugin_hostile_title_and_choice");
    // Problems: the reason quoting the choices is escaped.
    open(&mut app, SectionId::Problems);
    let screen = app.screen();
    assert!(!screen.contains('\u{202e}'), "{screen}");
}

/// QA-2707: a reload caused by an earlier list write lands while a later
/// one is still queued; the next item is built on the queued value, so
/// no item typed in a burst is lost.
#[test]
fn a_burst_of_list_adds_loses_nothing_when_a_reload_lands_between() {
    let dir = dir_with(Some("[plugins.acme-oast]\nhosts = [\"a\"]\n"));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Allowed hosts");
    app.keys("enter end enter");
    app.type_text("b");
    app.keys("enter enter");
    app.type_text("c");
    app.keys("enter");
    // The first save lands and asks for a reload; the second waits.
    let first = std::cell::Cell::new(true);
    fake.run_only(&mut app, |c| {
        matches!(c, super::Call::Save(..)) && first.replace(false)
    });
    fake.run_only(&mut app, |c| matches!(c, super::Call::Reload(..)));
    // Typed while the second save is still queued.
    app.keys("enter");
    app.type_text("d");
    app.keys("enter");
    fake.run(&mut app);
    let text = file(dir.path());
    assert!(
        text.contains("hosts = [\"a\", \"b\", \"c\", \"d\"]"),
        "{text}\n{}",
        app.toast()
    );
}

/// QA-2708: Enter on an empty add row adds nothing; an item emptied by
/// an edit is refused with a reason.
#[test]
fn a_list_never_gets_an_empty_item() {
    let dir = dir_with(Some(FILE));
    let (mut app, fake) = acme_on(dir.path(), 120, 40);
    sel(&mut app, "Allowed hosts");
    app.keys("enter end enter enter");
    assert!(fake.saves().is_empty(), "nothing written");
    assert!(
        app.screen().contains("◇ Allowed hosts · 3 of 4"),
        "{}",
        app.screen()
    );
    app.keys("home enter backspace enter");
    assert!(fake.saves().is_empty(), "nothing written");
    assert!(
        app.screen()
            .contains("an item is never empty · Del removes it"),
        "{}",
        app.screen()
    );
}

/// QA-2706: unloading the selected section of three selects the row
/// above it, not the one that moved up into its place.
#[test]
fn unloading_the_middle_section_selects_the_row_above() {
    let dir = dir_with(Some(FILE));
    let (mut app, _f) = app_on(dir.path(), 120, 40);
    let three = |with_long: bool| {
        let mut v = vec![section("a.kinds", "Kinds", 1)];
        if with_long {
            v.push(section("b.long", "Long", 2));
        }
        v.push(section("c.tagger", "Tagger", 3));
        update(v, SecretState::Unset)
    };
    deliver(&mut app, three(true));
    app.act(Action::Settings(SettingsCmd::OpenPlugin(1)));
    app.settle();
    assert!(
        app.screen().contains("[plugins.b-long]"),
        "{}",
        app.screen()
    );
    deliver(&mut app, three(false));
    let screen = app.screen();
    assert!(screen.contains("▸ ◇ Kinds"), "{screen}");
    assert!(screen.contains("[plugins.a-kinds]"), "{screen}");
    assert_eq!(app.toast(), "◇ b.long: unloaded · settings closed");
}

/// QA-2711: a choice whose name cleans to nothing shows its value with
/// box-drawing as `·`, so a `──` choice never draws a rule.
#[test]
fn a_rule_choice_is_never_drawn_as_a_rule() {
    use crate::ui::kit::form::choice_name;
    assert_eq!(choice_name("──", "──"), "··");
    assert_eq!(choice_name("", "a┃b"), "a·b");
    assert_eq!(choice_name("Fast", "fast"), "Fast");
}

// ---- PC6 §13.8: a manifest's section before its plugin runs ----------------

/// The app with `acme.oast`'s section shown from its manifest (`pending`)
/// and open, in the lens shell.
fn pending_on(
    dir: &Path,
    w: u16,
    h: u16,
    pending: crate::engine::plugin_settings::SectionPending,
) -> (App, Arc<Fake>) {
    let (mut app, fake) = app_on(dir, w, h);
    let mut sec = section("acme.oast", "Acme OAST", 0);
    sec.pending = Some(pending);
    deliver(&mut app, update(vec![sec], SecretState::Unset));
    app.act(Action::Settings(SettingsCmd::OpenPlugin(0)));
    app.settle();
    app.lens();
    app.settle();
    (app, fake)
}

/// PC6 §13.8 (UX review, missing snapshots): the three pinned lines of a
/// section whose plugin is not loaded, at 80×24 and 120×40.
#[test]
fn a_not_loaded_section_says_when_its_values_apply() {
    use crate::engine::plugin_settings::SectionPending;
    let dir = dir_with(Some(FILE));
    for (name, pending, line_wide, line_narrow) in [
        (
            "applies",
            SectionPending {
                asks: false,
                changed: false,
            },
            "◇ acme.oast · not loaded · applies when it is enabled",
            "◇ acme.oast · not loaded · applies when it is enabled",
        ),
        (
            "changed",
            SectionPending {
                asks: false,
                changed: true,
            },
            "◇ acme.oast · not loaded · applies when it is enabled · files changed",
            "◇ acme.oast · not loaded · applies when it is enabled",
        ),
        (
            "asks",
            SectionPending {
                asks: true,
                changed: false,
            },
            "◇ acme.oast · not loaded · asks before it loads · Extensions",
            "◇ acme.oast · not loaded · asks before it loads",
        ),
    ] {
        for (w, h) in [(120, 40), (80, 24)] {
            let (mut app, _f) = pending_on(dir.path(), w, h, pending);
            app.no_panel();
            let screen = app.screen();
            let want = if w >= 120 { line_wide } else { line_narrow };
            assert!(
                screen.contains(want),
                "{name} {w}x{h}: no {want:?}\n{screen}"
            );
            assert!(
                !screen.contains("a plugin's settings, checked by HEXE"),
                "{screen}"
            );
            assert_screen!(app, format!("settings_plugin_pending_{name}"));
        }
    }
}

/// U3: the pinned line's closing `Extensions` is a link: a click on it
/// shows Extensions (`extensions.show`); when the word does not fit it is
/// not drawn and nothing there is clickable.
#[test]
fn the_pinned_extensions_word_is_a_link() {
    use crate::engine::plugin_settings::SectionPending;
    let asks = SectionPending {
        asks: true,
        changed: false,
    };
    let dir = dir_with(Some(FILE));
    let (mut app, _f) = pending_on(dir.path(), 120, 40, asks);
    let (x, y) = app.find_text("· Extensions");
    // Drawn as a link, not as muted text.
    let styled = app.styled();
    // The trace is a text line then its style runs, per row.
    let runs = styled
        .lines()
        .nth(usize::from(y) * 2 + 1)
        .unwrap_or_default();
    assert!(runs.contains("accent"), "{runs}");
    let show = Action::Shell(crate::shell::quick_menu::ShellCmd::Extensions);
    let link = |app: &App| {
        // ST5: the link is placed as its node; the lowered map has its press.
        app.hits()
            .lowered()
            .find(|(_, t)| matches!(t, crate::hit::HitTarget::Button(a) if **a == show))
            .map(|(r, _)| r)
    };
    let r = link(&app).unwrap_or_else(|| panic!("no link target\n{}", app.screen()));
    // The word, not the separator before it.
    assert_eq!((r.x, r.y, r.width, r.height), (x + 2, y, 10, 1));
    app.click(x + 4, y).settle();
    assert_eq!(
        app.state.active,
        crate::tools::ToolId::Extensions.tab(),
        "{}",
        app.screen()
    );
    // Too narrow for the word: no link, no target.
    let (app, _f) = pending_on(dir.path(), 80, 24, asks);
    let screen = app.screen();
    assert!(!screen.contains("· Extensions"), "{screen}");
    assert!(link(&app).is_none(), "nothing there is clickable");
}
