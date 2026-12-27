//! PC2: settings sections, change notifications and plugin storage through
//! the registry, native and Rhai.

use std::sync::{Arc, Mutex};

use serde_json::json;

use crate::field::{FieldKind, FieldSpec, FieldValue};
use crate::http::HttpMessage;

use super::rhai_bridge::{load_rhai, Budget};
use super::store::{
    parse_store, MAX_STORE_BYTES, MAX_STORE_KEYS, MAX_STORE_VALUE_BYTES, STORE_FILE, STORE_FORMAT,
};
use super::surface::{MenuContext, MenuSurface, ObservedExchange, PluginEffect, Selection};
use super::tests::unhurried;
use super::view::ViewId;
use super::{
    plugin_key, Capability, Plugin, PluginContext, PluginError, PluginHost, PluginMeta,
    PluginRegistry, PluginState, PluginStore, Registrar, SettingsHandle, SettingsSection, Source,
    StoreError, StoreScope, Surface, API_VERSION,
};

fn meta(id: &str) -> PluginMeta {
    PluginMeta {
        id: id.to_owned(),
        name: id.to_owned(),
        version: "1".to_owned(),
        api_version: API_VERSION,
        description: String::new(),
    }
}

fn field(key: &str, kind: FieldKind) -> FieldSpec {
    FieldSpec {
        key: key.to_owned(),
        label: key.to_uppercase(),
        help: String::new(),
        secret: false,
        required: false,
        kind,
    }
}

fn text(key: &str, default: &str) -> FieldSpec {
    field(
        key,
        FieldKind::Text {
            max: 64,
            default: default.to_owned(),
            hint: String::new(),
        },
    )
}

fn int(key: &str, min: i64, max: i64, default: i64) -> FieldSpec {
    field(
        key,
        FieldKind::Int {
            min,
            max,
            step: 1,
            unit: String::new(),
            default,
        },
    )
}

fn section() -> SettingsSection {
    let mut token = text("token", "");
    token.secret = true;
    SettingsSection::new(
        "Tagger",
        vec![text("prefix", "todo"), int("limit", 10, 5000, 200), token],
    )
}

fn table(source: &str) -> toml::Table {
    toml::from_str(source).unwrap()
}

/// What a test plugin kept from its `register`.
#[derive(Default)]
struct Kept {
    settings: Option<SettingsHandle>,
    settings_error: Option<String>,
    second_error: Option<String>,
    stores: Vec<Result<PluginStore, String>>,
    changed: Vec<Vec<String>>,
}

/// A native plugin that declares a section and asks for stores.
struct Native {
    id: &'static str,
    section: SettingsSection,
    /// Declare the section twice.
    twice: bool,
    scopes: Vec<StoreScope>,
    panic_on_change: bool,
    /// What its code declares (PC6): `secrets`, to read its secret field.
    caps: Vec<Capability>,
    kept: Arc<Mutex<Kept>>,
}

impl Native {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            section: section(),
            twice: false,
            scopes: Vec::new(),
            panic_on_change: false,
            caps: vec![Capability::Secrets],
            kept: Arc::default(),
        }
    }
}

impl Plugin for Native {
    fn meta(&self) -> PluginMeta {
        meta(self.id)
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        let mut kept = self.kept.lock().unwrap();
        match registrar.settings(self.section.clone()) {
            Ok(handle) => kept.settings = Some(handle),
            Err(e) => kept.settings_error = Some(e.to_string()),
        }
        if self.twice {
            kept.second_error = registrar
                .settings(self.section.clone())
                .err()
                .map(|e| e.to_string());
        }
        kept.stores = self
            .scopes
            .iter()
            .map(|s| registrar.store(*s).map_err(|e| e.to_string()))
            .collect();
        Ok(())
    }

    fn capabilities(&self) -> Vec<Capability> {
        self.caps.clone()
    }

    fn on_settings_changed(&self, keys: &[String]) {
        assert!(crate::contain::is_contained());
        if self.panic_on_change {
            panic!("boom");
        }
        self.kept.lock().unwrap().changed.push(keys.to_vec());
    }
}

fn loaded(plugin: Native) -> (PluginRegistry, PluginHost, Arc<Mutex<Kept>>) {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let kept = Arc::clone(&plugin.kept);
    host.load(Arc::new(plugin)).unwrap();
    (registry, host, kept)
}

fn handle(kept: &Arc<Mutex<Kept>>) -> SettingsHandle {
    kept.lock().unwrap().settings.clone().expect("a handle")
}

// ---- settings ------------------------------------------------------------

#[test]
fn a_section_registers_and_reads_its_defaults() {
    let (registry, host, kept) = loaded(Native::new("acme.tagger"));
    let listed = registry.registered_settings();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].plugin_id, "acme.tagger");
    assert_eq!(listed[0].key, "acme-tagger");
    assert_eq!(listed[0].section.title, "Tagger");
    assert_eq!(plugin_key("acme.tagger").as_deref(), Some("acme-tagger"));
    assert_eq!(plugin_key("Not An Id"), None);
    assert!(host.views()[0].surfaces.contains(&Surface::Settings));
    assert_eq!(Surface::Settings.label(), "settings");

    let h = handle(&kept);
    assert_eq!(h.get("prefix"), Some(FieldValue::Text("todo".to_owned())));
    assert_eq!(h.get("limit"), Some(FieldValue::Int(200)));
    assert_eq!(h.get("nope"), None);
    // A secret is never a plain value, and the keychain is not wired yet.
    assert_eq!(h.get("token"), None);
    assert_eq!(h.secret("token"), None);
    assert_eq!(h.all().len(), 2);
    assert!(registry.settings_refusals().is_empty());
}

#[test]
fn values_are_validated_and_a_change_is_told_once() {
    let (registry, _host, kept) = loaded(Native::new("acme.tagger"));
    let h = handle(&kept);
    let problems = registry.set_values("acme-tagger", table("prefix = \"bug\"\nlimit = 100\n"));
    assert!(problems.is_empty());
    assert_eq!(h.get("prefix"), Some(FieldValue::Text("bug".to_owned())));
    assert_eq!(h.get("limit"), Some(FieldValue::Int(100)));
    // Nothing is called until the engine hands the change over.
    assert!(kept.lock().unwrap().changed.is_empty());
    let changes = registry.take_settings_changes();
    assert_eq!(
        changes,
        vec![(
            "acme.tagger".to_owned(),
            vec!["prefix".to_owned(), "limit".to_owned()]
        )]
    );
    for (plugin, keys) in &changes {
        assert!(registry.settings_changed(plugin, keys));
    }
    assert_eq!(kept.lock().unwrap().changed.len(), 1);

    // The same table again changes nothing.
    registry.set_values("acme-tagger", table("prefix = \"bug\"\nlimit = 100\n"));
    assert!(registry.take_settings_changes().is_empty());

    // A value that does not fit reads as the default and is a problem.
    let problems = registry.set_values(
        "acme-tagger",
        table("prefix = \"bug\"\nlimit = 7\nunknown = 1\n"),
    );
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].field, "limit");
    assert_eq!(
        problems[0].reason,
        "expected a whole number from 10 to 5000"
    );
    assert_eq!(h.get("limit"), Some(FieldValue::Int(200)));
    assert_eq!(registry.settings_problems().len(), 1);
    assert_eq!(
        registry.take_settings_changes(),
        vec![("acme.tagger".to_owned(), vec!["limit".to_owned()])]
    );

    // An empty table: everything is the default again.
    assert!(registry
        .set_values("acme-tagger", toml::Table::new())
        .is_empty());
    assert_eq!(h.get("prefix"), Some(FieldValue::Text("todo".to_owned())));
    // Another plugin's table is not this plugin's.
    registry.set_values("other", table("prefix = \"x\"\n"));
    assert_eq!(h.get("prefix"), Some(FieldValue::Text("todo".to_owned())));
}

#[test]
fn a_secret_is_never_read_from_the_table_and_never_echoed() {
    let (registry, _host, kept) = loaded(Native::new("acme.tagger"));
    let problems = registry.set_values("acme-tagger", table("token = \"hunter2\"\n"));
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].field, "token");
    assert!(!problems[0].reason.contains("hunter2"));
    let h = handle(&kept);
    assert_eq!(h.get("token"), None);
    assert_eq!(h.secret("token"), None);
    assert!(h.all().iter().all(|(k, _)| k != "token"));
    // A secret is no change either.
    assert!(registry.take_settings_changes().is_empty());
}

#[test]
fn a_table_handed_over_before_the_plugin_loads_is_read_at_registration() {
    let registry = PluginRegistry::new();
    registry.set_values("acme-tagger", table("limit = 4000\n"));
    let mut host = PluginHost::new(registry.clone());
    let plugin = Native::new("acme.tagger");
    let kept = Arc::clone(&plugin.kept);
    host.load(Arc::new(plugin)).unwrap();
    assert_eq!(handle(&kept).get("limit"), Some(FieldValue::Int(4000)));
    // Reading at registration is no change to tell.
    assert!(registry.take_settings_changes().is_empty());

    // Unloaded: the section is gone, the old handle answers nothing, the
    // table stays for the next load.
    let old = handle(&kept);
    assert!(host.unload("acme.tagger"));
    assert!(registry.registered_settings().is_empty());
    assert_eq!(old.get("limit"), None);
    assert!(old.all().is_empty());
    let again = Native::new("acme.tagger");
    let kept = Arc::clone(&again.kept);
    host.load(Arc::new(again)).unwrap();
    assert_eq!(handle(&kept).get("limit"), Some(FieldValue::Int(4000)));
}

#[test]
fn a_second_section_and_a_taken_key_are_refused_not_faulted() {
    let mut twice = Native::new("acme.tagger");
    twice.twice = true;
    let (registry, mut host, kept) = loaded(twice);
    assert_eq!(
        kept.lock().unwrap().second_error.as_deref(),
        Some("plugin registration rejected: settings refused: one settings section per plugin")
    );
    assert_eq!(registry.registered_settings().len(), 1);
    assert_eq!(host.state("acme.tagger"), Some(PluginState::Enabled));
    assert_eq!(host.poll_faults(), 0);

    // `acme-tagger` folds to the same config key.
    let other = Native::new("acme-tagger");
    let other_kept = Arc::clone(&other.kept);
    host.load(Arc::new(other)).unwrap();
    assert_eq!(
        other_kept.lock().unwrap().settings_error.as_deref(),
        Some("plugin registration rejected: settings refused: config key taken by acme.tagger")
    );
    assert_eq!(host.state("acme-tagger"), Some(PluginState::Enabled));
    let refusals = registry.settings_refusals();
    assert_eq!(refusals.len(), 2);
    assert_eq!(refusals[1].plugin_id, "acme-tagger");
    assert_eq!(refusals[1].reason, "config key taken by acme.tagger");
    // The first plugin's values are not the second's.
    registry.set_values("acme-tagger", table("limit = 99\n"));
    assert_eq!(handle(&kept).get("limit"), Some(FieldValue::Int(99)));

    // Unloading forgets the refusal.
    host.unload("acme-tagger");
    assert_eq!(registry.settings_refusals().len(), 1);
}

#[test]
fn a_field_cannot_name_a_key_outside_the_plugins_table() {
    for bad in ["a.b", "A", "", "ui.theme", "a b", "ä", "x\"]\n[ui"] {
        let mut plugin = Native::new("acme.tagger");
        plugin.section = SettingsSection::new("T", vec![text(bad, "")]);
        let (registry, host, kept) = loaded(plugin);
        assert!(
            kept.lock().unwrap().settings_error.is_some(),
            "{bad:?} was accepted"
        );
        assert!(registry.registered_settings().is_empty());
        assert_eq!(host.state("acme.tagger"), Some(PluginState::Enabled));
    }
    // Other refusals: a title that is not one line, too many fields, a key
    // used twice, a list of lists.
    let cases: Vec<(SettingsSection, &str)> = vec![
        (SettingsSection::new("", vec![]), "the title is 1 to 48"),
        (SettingsSection::new("a\nb", vec![]), "the title is 1 to 48"),
        (
            SettingsSection::new("T", (0..33).map(|i| text(&format!("k{i}"), "")).collect()),
            "at most 32 fields",
        ),
        (
            SettingsSection::new("T", vec![text("a", ""), text("a", "")]),
            "the key is taken",
        ),
        (
            SettingsSection::new(
                "T",
                vec![field(
                    "a",
                    FieldKind::List {
                        item: Box::new(FieldKind::List {
                            item: Box::new(FieldKind::Bool { default: false }),
                            max_items: 2,
                        }),
                        max_items: 2,
                    },
                )],
            ),
            "a list holds",
        ),
    ];
    for (section, why) in cases {
        let mut plugin = Native::new("acme.tagger");
        plugin.section = section;
        let (registry, _host, _kept) = loaded(plugin);
        let refusals = registry.settings_refusals();
        assert_eq!(refusals.len(), 1, "{why}");
        assert!(refusals[0].reason.contains(why), "{}", refusals[0].reason);
    }
}

#[test]
fn a_declaration_over_the_caps_is_cut() {
    let mut plugin = Native::new("acme.tagger");
    let mut long = text("a", &"d".repeat(10_000));
    long.label = "l".repeat(500);
    long.help = "h".repeat(500);
    plugin.section = SettingsSection::new("T", vec![long]);
    let (registry, _host, _kept) = loaded(plugin);
    let listed = registry.registered_settings();
    let f = &listed[0].section.fields[0];
    assert_eq!(f.label.chars().count(), 64);
    assert_eq!(f.help.chars().count(), 120);
    assert!(f.within_limits());
}

#[test]
fn a_panic_in_on_settings_changed_is_the_plugins_fault() {
    let mut plugin = Native::new("acme.tagger");
    plugin.panic_on_change = true;
    let (registry, mut host, _kept) = loaded(plugin);
    registry.set_values("acme-tagger", table("limit = 11\n"));
    let changes = registry.take_settings_changes();
    assert_eq!(changes.len(), 1);
    assert!(!registry.settings_changed("acme.tagger", &changes[0].1));
    assert_eq!(host.poll_faults(), 1);
    assert_eq!(host.state("acme.tagger"), Some(PluginState::Faulted));
    let view = &host.views()[0];
    assert_eq!(view.fault.as_ref().unwrap().surface, Surface::Settings);
    // A disabled plugin is not called again; its section is still listed.
    assert!(!registry.settings_changed("acme.tagger", &["limit".to_owned()]));
    assert_eq!(registry.registered_settings().len(), 1);
    // A plugin with no section is told nothing.
    assert!(!registry.settings_changed("nobody", &[]));
}

// ---- storage -------------------------------------------------------------

fn with_store(scope: StoreScope, root: Option<&std::path::Path>) -> (PluginRegistry, PluginStore) {
    let registry = PluginRegistry::new();
    registry.set_store_root(scope, root.map(std::path::Path::to_path_buf));
    let mut plugin = Native::new("acme.tagger");
    plugin.scopes = vec![scope];
    let kept = Arc::clone(&plugin.kept);
    let mut host = PluginHost::new(registry.clone());
    host.load(Arc::new(plugin)).unwrap();
    let store = kept.lock().unwrap().stores[0].clone().expect("a store");
    (registry, store)
}

#[test]
fn a_store_gets_sets_and_removes() {
    let (registry, store) = with_store(StoreScope::User, None);
    assert_eq!(store.get("a"), None);
    store.set("a", Some(json!({ "n": [1, 2, 3] }))).unwrap();
    store.set("b", Some(json!("text"))).unwrap();
    assert_eq!(store.get("a"), Some(json!({ "n": [1, 2, 3] })));
    assert_eq!(store.keys(), ["a", "b"]);
    store.set("a", None).unwrap();
    store.set("never-there", None).unwrap();
    assert_eq!(store.keys(), ["b"]);
    assert_eq!(store.scope(), StoreScope::User);
    assert!(store.available().is_ok());
    assert_eq!(
        registry.take_dirty_stores(),
        vec![("acme-tagger".to_owned(), StoreScope::User)]
    );
    assert!(registry.take_dirty_stores().is_empty());
    // No folder: in memory only, nothing to write.
    assert!(!registry
        .write_store("acme-tagger", StoreScope::User)
        .unwrap());
    let info = registry.stores();
    assert_eq!(info.len(), 1);
    assert_eq!(
        (info[0].keys, info[0].plugin_id.as_str()),
        (1, "acme.tagger")
    );
}

#[test]
fn a_write_over_a_cap_is_an_error_never_a_cut() {
    let (_registry, store) = with_store(StoreScope::User, None);
    assert_eq!(store.set("", Some(json!(1))), Err(StoreError::Key));
    assert_eq!(
        store.set(&"k".repeat(65), Some(json!(1))),
        Err(StoreError::Key)
    );
    store.set(&"k".repeat(64), Some(json!(1))).unwrap();
    store.set(&"k".repeat(64), None).unwrap();

    let big = "x".repeat(MAX_STORE_VALUE_BYTES);
    assert_eq!(
        store.set("big", Some(json!(big))),
        Err(StoreError::ValueTooLarge)
    );
    assert_eq!(store.get("big"), None);
    // Exactly at the cap (the quotes count).
    let fits = "x".repeat(MAX_STORE_VALUE_BYTES - 2);
    store.set("big", Some(json!(fits))).unwrap();

    let mut deep = json!(1);
    for _ in 0..16 {
        deep = json!([deep]);
    }
    store.set("deep", Some(deep.clone())).unwrap();
    assert_eq!(
        store.set("deeper", Some(json!([deep]))),
        Err(StoreError::TooDeep)
    );

    // 1 MiB in all: sixteen 64 KiB values do not fit beside the header.
    let mut full = None;
    for i in 0..20 {
        if let Err(e) = store.set(&format!("v{i}"), Some(json!(fits))) {
            full = Some((i, e));
            break;
        }
    }
    let (at, e) = full.expect("the store fills");
    assert_eq!(e, StoreError::StoreFull);
    assert!(at >= 13, "{at}");
    assert_eq!(store.get(&format!("v{at}")), None);
    // Replacing a value of the same size still fits; a failed write kept
    // the old value.
    store.set("v0", Some(json!(fits))).unwrap();
}

#[test]
fn a_store_holds_at_most_256_keys() {
    let (_registry, store) = with_store(StoreScope::User, None);
    for i in 0..MAX_STORE_KEYS {
        store.set(&format!("k{i}"), Some(json!(i))).unwrap();
    }
    assert_eq!(
        store.set("one-more", Some(json!(1))),
        Err(StoreError::TooManyKeys)
    );
    // An existing key can still be written, and a removed one makes room.
    store.set("k0", Some(json!("again"))).unwrap();
    store.set("k1", None).unwrap();
    store.set("one-more", Some(json!(1))).unwrap();
    assert_eq!(store.keys().len(), MAX_STORE_KEYS);
}

#[test]
fn the_project_store_is_refused_without_a_project_and_the_user_store_works() {
    let registry = PluginRegistry::new();
    let mut plugin = Native::new("acme.tagger");
    plugin.scopes = vec![StoreScope::Project, StoreScope::User];
    let kept = Arc::clone(&plugin.kept);
    let mut host = PluginHost::new(registry.clone());
    host.load(Arc::new(plugin)).unwrap();
    let stores = kept.lock().unwrap().stores.clone();
    assert_eq!(
        stores[0].as_ref().err().map(String::as_str),
        Some("plugin registration rejected: store refused: no project is open")
    );
    assert!(stores[1].is_ok());
    // A refusal, not a fault.
    assert_eq!(host.state("acme.tagger"), Some(PluginState::Enabled));
    assert_eq!(host.poll_faults(), 0);
    let problems = registry.store_problems();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].scope, StoreScope::Project);
    assert_eq!(problems[0].reason, "no project is open");
    host.unload("acme.tagger");
    assert!(registry.store_problems().is_empty());
}

#[test]
fn a_store_survives_unload_reload_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("plugins");
    {
        let (registry, store) = with_store(StoreScope::Project, Some(&root));
        store.set("tags", Some(json!(["a", "b"]))).unwrap();
        // In memory across an unload of everything the plugin registered.
        let again = registry
            .store_handle("acme.tagger", StoreScope::Project)
            .unwrap();
        assert_eq!(again.get("tags"), Some(json!(["a", "b"])));
        for (key, scope) in registry.take_dirty_stores() {
            assert!(registry.write_store(&key, scope).unwrap());
        }
    }
    let path = root.join("acme-tagger").join(STORE_FILE);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        String::from_utf8(bytes.clone()).unwrap(),
        r#"{"format":"hexe.plugin-store/v1","plugin":"acme.tagger","entries":{"tags":["a","b"]}}"#
    );
    assert_eq!(parse_store(&bytes).unwrap().plugin, "acme.tagger");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(dir_mode & 0o777, 0o700);
    }

    // A new process: the same folder, the same plugin.
    let (registry, store) = with_store(StoreScope::Project, Some(&root));
    assert_eq!(store.get("tags"), Some(json!(["a", "b"])));
    assert!(registry.take_dirty_stores().is_empty());
    assert_eq!(
        registry.store_path("acme-tagger", StoreScope::Project),
        Some(path.clone())
    );

    // Another project: the stores of the old one are not this one's.
    let other = tempfile::tempdir().unwrap();
    registry.set_store_root(StoreScope::Project, Some(other.path().to_path_buf()));
    assert_eq!(store.get("tags"), None);
    registry.set_store_root(StoreScope::Project, None);
    assert_eq!(store.get("tags"), None);
    assert!(matches!(
        store.set("tags", Some(json!(1))),
        Err(StoreError::Unavailable(_))
    ));
    registry.set_store_root(StoreScope::Project, Some(root.clone()));
    assert_eq!(store.get("tags"), Some(json!(["a", "b"])));

    // Only the host's explicit call deletes it.
    registry
        .delete_store("acme.tagger", StoreScope::Project)
        .unwrap();
    assert!(!path.exists());
    assert_eq!(store.get("tags"), None);
    registry
        .delete_store("acme.tagger", StoreScope::Project)
        .unwrap();
    // A key that is no config key never names a path.
    assert_eq!(registry.store_path("../x", StoreScope::Project), None);
    assert!(super::store::write_store_file(&root, "../x", b"{}").is_err());
}

#[test]
fn a_hostile_store_file_is_left_alone_and_takes_no_write() {
    let huge = vec![b' '; MAX_STORE_BYTES + 1];
    let deep = format!(
        r#"{{"format":"{STORE_FORMAT}","plugin":"acme.tagger","entries":{{"k":{}1{}}}}}"#,
        "[".repeat(40),
        "]".repeat(40)
    );
    let many = format!(
        r#"{{"format":"{STORE_FORMAT}","plugin":"acme.tagger","entries":{{{}}}}}"#,
        (0..300)
            .map(|i| format!("\"k{i}\":1"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (b"not json at all".to_vec(), "not a hexe plugin store"),
        (b"[1,2,3]".to_vec(), "not a hexe plugin store"),
        (
            br#"{"format":"hexe.plugin-store/v9","plugin":"acme.tagger","entries":{}}"#.to_vec(),
            "unknown format \"hexe.plugin-store/v9\"",
        ),
        (
            br#"{"format":"hexe.plugin-store/v1","plugin":"evil.other","entries":{"a":1}}"#
                .to_vec(),
            "belongs to plugin \"evil.other\"",
        ),
        (
            br#"{"format":"hexe.plugin-store/v1","plugin":"acme.tagger"}"#.to_vec(),
            "no entries table",
        ),
        (huge, "over 1 MiB"),
        (deep.into_bytes(), "over hexe's limits"),
        (many.into_bytes(), "over 256 keys"),
        ("[".repeat(100_000).into_bytes(), "not a hexe plugin store"),
    ];
    for (content, why) in cases {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("acme-tagger");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(STORE_FILE);
        std::fs::write(&path, &content).unwrap();

        let (registry, store) = with_store(StoreScope::User, Some(dir.path()));
        // The plugin sees an empty store and cannot write.
        assert_eq!(store.get("a"), None, "{why}");
        assert!(store.keys().is_empty());
        let refused = store.set("a", Some(json!(1))).unwrap_err();
        assert!(
            matches!(&refused, StoreError::Unavailable(r) if r.contains(why)),
            "{refused}"
        );
        assert!(store.available().is_err());
        // The host knows why, and nothing is ever written over the file.
        let problems = registry.store_problems();
        assert_eq!(problems.len(), 1, "{why}");
        assert!(problems[0].reason.contains(why), "{}", problems[0].reason);
        assert!(registry.take_dirty_stores().is_empty());
        assert_eq!(
            registry.serialize_store("acme-tagger", StoreScope::User),
            None
        );
        assert!(!registry
            .write_store("acme-tagger", StoreScope::User)
            .unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), content, "{why}");
    }
}

#[test]
fn two_ids_with_one_key_do_not_share_a_store() {
    let registry = PluginRegistry::new();
    let first = registry
        .store_handle("acme.tagger", StoreScope::User)
        .unwrap();
    let second = registry
        .store_handle("acme-tagger", StoreScope::User)
        .unwrap();
    first.set("a", Some(json!(1))).unwrap();
    assert_eq!(second.get("a"), None);
    assert_eq!(
        second.set("a", Some(json!(2))),
        Err(StoreError::Unavailable(
            "store key taken by acme.tagger".to_owned()
        ))
    );
    assert_eq!(first.get("a"), Some(json!(1)));
}

// ---- Rhai ----------------------------------------------------------------

const SCRIPT: &str = r#"
fn settings() {
    #{ title: "Tagger", fields: [
        #{ key: "prefix", label: "Tag prefix", kind: "text", "default": "todo" },
        #{ key: "limit", label: "Rows kept", kind: "int", min: 10, max: 5000, "default": 200 },
        #{ key: "token", label: "Token", secret: true },
    ] }
}
fn inspect(msg) {
    let n = store_get("user", "n");
    if n == () { n = 0; }
    store_set("user", "n", n + 1);
    let secret = setting_secret("token") == () && setting("token") == ();
    let project = store_available("project");
    [finding(`${setting("prefix")}:${setting("limit")}:${n + 1}:${secret}:${project}:${setting("nope") == ()}`, "info")]
}
fn on_settings_changed(keys) {
    store_set("user", "changed", keys);
}
"#;

fn status(model: &super::ViewModel) -> String {
    model.status.as_ref().map(|s| s.text()).unwrap_or_default()
}

fn script(id: &str, source: &str) -> Arc<dyn Plugin> {
    load_rhai(meta(id), source, unhurried()).expect("the script compiles")
}

fn inspect(registry: &PluginRegistry) -> Vec<String> {
    let req = HttpMessage::request(&b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n"[..]);
    let resp = HttpMessage::response(&b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"[..]);
    let exchange = ObservedExchange {
        request: &req,
        response: Some(&resp),
        source: Source::Proxy,
    };
    registry
        .passive_findings(&exchange, &PluginContext::new(Source::Proxy))
        .into_iter()
        .map(|f| f.title)
        .collect()
}

#[test]
fn a_script_declares_settings_reads_them_and_keeps_a_store() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.tagger", SCRIPT)).unwrap();
    let listed = registry.registered_settings();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].key, "script-tagger");
    // PC6 (QA-2724): a bare script cannot hold a secret; `token` is left out.
    assert_eq!(listed[0].section.fields.len(), 2);
    assert!(registry.settings_refusals().is_empty());

    assert_eq!(inspect(&registry), ["todo:200:1:true:false:true"]);
    registry.set_values("script-tagger", table("prefix = \"bug\"\nlimit = 20\n"));
    assert_eq!(inspect(&registry), ["bug:20:2:true:false:true"]);
    for (plugin, keys) in registry.take_settings_changes() {
        assert!(registry.settings_changed(&plugin, &keys));
    }
    let store = registry
        .store_handle("script.tagger", StoreScope::User)
        .unwrap();
    assert_eq!(store.get("changed"), Some(json!(["prefix", "limit"])));

    // A reload empties `state_*`, not the store.
    let pending = host.begin_reload("script.tagger", None).unwrap().unwrap();
    let registered = pending.run();
    host.finish(pending, registered).unwrap();
    assert_eq!(inspect(&registry), ["bug:20:3:true:false:true"]);
    assert_eq!(host.poll_faults(), 0);
}

#[test]
fn a_malformed_settings_declaration_is_a_refused_section() {
    let cases = [
        ("fn settings() { 42 }", "settings() must return a map"),
        (
            r#"fn settings() { #{ title: "T", fields: [#{ key: "A.B", label: "x" }] } }"#,
            "the key is 1 to 32 of a-z, 0-9 and _",
        ),
        (
            r#"fn settings() { #{ title: "T", fields: [#{ key: "a", label: "x", kind: "nope" }] } }"#,
            "unknown kind",
        ),
        ("fn settings() { throw \"no\"; }", "no"),
    ];
    for (settings, why) in cases {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let source = format!(
            "{settings}\nfn inspect(msg) {{ [finding(`${{setting(\"a\") == ()}}`, \"info\")] }}"
        );
        host.load(script("script.bad", &source)).unwrap();
        assert!(registry.registered_settings().is_empty(), "{why}");
        let refusals = registry.settings_refusals();
        assert_eq!(refusals.len(), 1, "{why}");
        assert!(refusals[0].reason.contains(why), "{}", refusals[0].reason);
        // The script's other surface stands, and `setting` answers `()`.
        assert_eq!(host.state("script.bad"), Some(PluginState::Enabled));
        assert_eq!(inspect(&registry), ["true"]);
        assert_eq!(host.poll_faults(), 0);
    }
}

#[test]
fn settings_alone_is_not_a_plugin() {
    let err = load_rhai(
        meta("script.only"),
        r#"fn settings() { #{ title: "T", fields: [] } }"#,
        Budget::default(),
    )
    .err()
    .expect("refused");
    assert!(err.to_string().contains("defines none of"), "{err}");
}

#[test]
fn a_store_error_is_a_script_error_with_clear_text() {
    let run = |body: &str| -> String {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let source = format!(
            "fn inspect(msg) {{ let out = \"ok\"; try {{ {body} }} catch (e) {{ out = `${{e}}`; }} [finding(out, \"info\")] }}"
        );
        host.load(script("script.s", &source)).unwrap();
        let out = inspect(&registry);
        assert_eq!(host.poll_faults(), 0);
        out.into_iter().next().unwrap()
    };
    assert_eq!(run(r#"store_set("user", "a", 1);"#), "ok");
    assert_eq!(
        run(r#"store_set("project", "a", 1);"#),
        "store_set: no project is open"
    );
    assert_eq!(
        run(r#"store_set("elsewhere", "a", 1);"#),
        "store_set: the scope is \"project\" or \"user\""
    );
    assert_eq!(
        run(r#"store_get("elsewhere", "a");"#),
        "store_get: the scope is \"project\" or \"user\""
    );
    assert_eq!(
        run(r#"store_set("user", "", 1);"#),
        "store_set: a key is 1 to 64 bytes"
    );
    assert!(run(r#"store_set("user", "a", || 1);"#).starts_with("store_set: a value is text"));
    // Reading an unavailable store is `()`, not an error.
    assert_eq!(
        run(r#"if store_get("project", "a") != () { throw "set"; }"#),
        "ok"
    );
    // A value round-trips; `()` removes the key.
    assert_eq!(
        run(r#"store_set("user", "m", #{ a: [1, 2.5, "x", true] });
               let m = store_get("user", "m");
               if m.a[1] != 2.5 || m.a[2] != "x" || !m.a[3] { throw "lost"; }
               store_set("user", "m", ());
               if store_get("user", "m") != () { throw "kept"; }"#),
        "ok"
    );
}

const VIEW_SCRIPT: &str = r#"
fn views() {
    [#{ id: "v", title: "V", panes: [#{ title: "P", kind: "table" }] }]
}
fn view(id) {
    if state_get("write") == true {
        store_set("user", "a", 1);
    }
    let n = store_get("user", "n");
    #{ status: `n=${n}`, panes: [#{ kind: "table", columns: ["C"], rows: [] }], actions: [] }
}
fn on_view_event(id, ev) {
    if ev.kind == "opened" { store_set("user", "n", 7); }
    if ev.kind == "closed" { state_set("write", true); }
    ()
}
"#;

#[test]
fn a_store_write_in_view_is_refused_and_one_elsewhere_refreshes_the_view() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.v", VIEW_SCRIPT)).unwrap();
    let view = ViewId::new("v").unwrap();
    let model = registry.view_model("script.v", &view).unwrap();
    assert_eq!(status(&model), "n=");
    let _ = registry.take_dirty_views();

    registry
        .view_event("script.v", &view, super::ViewEvent::Opened)
        .unwrap();
    // The write marked the view dirty, as `state_set` does.
    assert_eq!(
        registry.take_dirty_views(),
        vec![("script.v".to_owned(), view.clone())]
    );
    assert_eq!(
        status(&registry.view_model("script.v", &view).unwrap()),
        "n=7"
    );

    registry
        .view_event("script.v", &view, super::ViewEvent::Closed)
        .unwrap();
    let err = registry.view_model("script.v", &view).unwrap_err();
    assert!(
        err.to_string()
            .contains("store_set is not available in view(id)"),
        "{err}"
    );
    let store = registry.store_handle("script.v", StoreScope::User).unwrap();
    assert_eq!(store.get("a"), None);
}

/// A script written before PC2 that happens to use the new names for its
/// own functions keeps its own.
#[test]
fn a_scripts_own_functions_win_over_the_new_names() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let source = r#"
        fn setting(key) { "mine:" + key }
        fn store_get(scope, key) { "mine" }
        fn inspect(msg) { [finding(setting("a") + "/" + store_get("user", "k"), "info")] }
    "#;
    host.load(script("script.old", source)).unwrap();
    assert_eq!(inspect(&registry), ["mine:a/mine"]);
}

#[test]
fn a_script_operation_takes_the_new_argument_kinds() {
    let source = r#"
        fn operations() {
            [#{ name: "scale", title: "Scale", help: "A test operation", args: [
                #{ key: "ratio", label: "Ratio", help: "A ratio", kind: "float",
                   min: 0, max: 1, "default": 0.5 },
                #{ key: "ports", label: "Ports", help: "Some ports", kind: "list",
                   item: #{ kind: "int", min: 1, max: 65535, "default": 1 }, max_items: 4 },
                #{ key: "out", label: "Folder", help: "A folder", kind: "path", dir: true },
                #{ key: "flags", label: "Flags", help: "Some flags", kind: "map", value: "bool" },
             ] },
             #{ name: "nested", title: "Nested", help: "A test operation", args: [
                #{ key: "a", label: "A", help: "A list", kind: "list", item: #{ kind: "list" } },
             ] }]
        }
        fn run_operation(name, input, args) {
            `${args.ratio}:${args.ports.len()}:${args.out}:${args.flags.len()}`
        }
    "#;
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.o", source)).unwrap();
    let refusals = registry.operation_refusals();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0].op, "nested");
    assert_eq!(
        refusals[0].reason,
        "a: a list or a map holds plain values only"
    );
    let def = registry
        .operations()
        .lookup("plugin.script.o.scale")
        .expect("registered");
    let run = |wire: serde_json::Value| -> String {
        let args = crate::ops::Args::parse(def.meta().args, &wire).unwrap();
        let op = def.build(&args).unwrap();
        String::from_utf8(op.apply_within(b"", 1024).unwrap()).unwrap()
    };
    assert_eq!(run(json!({})), "0.5:0::0");
    assert_eq!(
        run(json!({ "ratio": 0.25, "ports": [80, 443], "out": "/x", "flags": { "a": true } })),
        "0.25:2:/x:1"
    );
    let bad = crate::ops::Args::parse(def.meta().args, &json!({ "ports": [0] })).unwrap_err();
    assert!(bad.to_string().contains("item 1"), "{bad}");
    assert_eq!(host.poll_faults(), 0);
}

// ---- the shipped example (design §7.1, the core half) --------------------

#[test]
fn the_tagger_example_tags_cuts_and_survives_a_restart() {
    let source = include_str!("../../../../docs/examples/plugins/tagger.rhai");
    let dir = tempfile::tempdir().unwrap();
    let cx = |text: &str| MenuContext {
        surface: MenuSurface::Request,
        selection: Some(Selection {
            bytes: text.as_bytes().to_vec(),
            span: crate::http::Span::new(0, text.len()),
        }),
    };
    let view = ViewId::new("tagger").unwrap();
    {
        let registry = PluginRegistry::new();
        registry.set_store_root(StoreScope::User, Some(dir.path().to_path_buf()));
        let mut host = PluginHost::new(registry.clone());
        host.load(script("script.tagger", source)).unwrap();
        // Step 1: the section, two rows.
        let listed = registry.registered_settings();
        assert_eq!(listed[0].key, "script-tagger");
        assert_eq!(
            listed[0]
                .section
                .fields
                .iter()
                .map(|f| f.key.as_str())
                .collect::<Vec<_>>(),
            ["prefix", "limit"]
        );
        assert!(registry.settings_refusals().is_empty());

        for i in 0..12 {
            let effects = registry.invoke_menu("script.tagger", "tag", &cx(&format!("host-{i}")));
            assert!(
                matches!(effects.as_slice(), [PluginEffect::Notice(_)]),
                "{effects:?}"
            );
        }
        let store = registry
            .store_handle("script.tagger", StoreScope::User)
            .unwrap();
        assert_eq!(store.get("tags").unwrap().as_array().unwrap().len(), 12);
        assert_eq!(store.get("tags").unwrap()[0], json!("todo: host-11"));
        let model = registry.view_model("script.tagger", &view).unwrap();
        assert_eq!(status(&model), "12 of 50 tags, kept with the user");

        // Step 5: `limit` changes, the script cuts its list.
        registry.set_values("script-tagger", table("limit = 10\nprefix = \"bug\"\n"));
        for (plugin, keys) in registry.take_settings_changes() {
            assert!(registry.settings_changed(&plugin, &keys));
        }
        assert_eq!(store.get("tags").unwrap().as_array().unwrap().len(), 10);
        registry.invoke_menu("script.tagger", "tag", &cx("late"));
        assert_eq!(store.get("tags").unwrap()[0], json!("bug: late"));
        assert_eq!(store.get("tags").unwrap().as_array().unwrap().len(), 10);
        for (key, scope) in registry.take_dirty_stores() {
            assert!(registry.write_store(&key, scope).unwrap());
        }
        assert_eq!(host.poll_faults(), 0);
    }
    // The tags survive a restart.
    let registry = PluginRegistry::new();
    registry.set_store_root(StoreScope::User, Some(dir.path().to_path_buf()));
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.tagger", source)).unwrap();
    let model = registry.view_model("script.tagger", &view).unwrap();
    assert_eq!(status(&model), "10 of 50 tags, kept with the user");
}

// ---- PC2b: keychain secrets and project overrides --------------------------

#[test]
fn a_secret_handed_over_by_the_host_is_read_and_told_by_key_only() {
    use crate::creds::Secret;
    let (registry, mut host, kept) = loaded(Native::new("acme.tagger"));
    let h = handle(&kept);
    // Nothing is kept for a plugin that is not registered.
    registry.set_secrets("nobody", vec![("token".to_owned(), Secret::new("x"))]);
    registry.set_secrets(
        "acme-tagger",
        vec![
            ("token".to_owned(), Secret::new("hunter2")),
            // Not a secret field: never stored.
            ("prefix".to_owned(), Secret::new("nope")),
        ],
    );
    assert_eq!(h.secret("token").as_deref(), Some("hunter2"));
    assert_eq!(h.secret("prefix"), None);
    assert_eq!(h.get("token"), None);
    assert_eq!(
        registry.take_settings_changes(),
        [("acme.tagger".to_owned(), vec!["token".to_owned()])]
    );
    // The same text again is no change; removing it is one.
    registry.set_secrets(
        "acme-tagger",
        vec![("token".to_owned(), Secret::new("hunter2"))],
    );
    assert!(registry.take_settings_changes().is_empty());
    registry.set_secrets("acme-tagger", Vec::new());
    assert_eq!(h.secret("token"), None);
    assert_eq!(registry.take_settings_changes().len(), 1);
    // Unloaded: the secret goes with the section.
    registry.set_secrets(
        "acme-tagger",
        vec![("token".to_owned(), Secret::new("again"))],
    );
    assert!(host.unload("acme.tagger"));
    assert_eq!(h.secret("token"), None);
}

/// Every secret HEXE holds for the plugin is taken out of a text, the
/// longest first, so one that contains another is not half left.
#[test]
fn redact_takes_out_the_plugins_secrets_longest_first() {
    use crate::creds::Secret;
    let mut plugin = Native::new("acme.tagger");
    let mut long = text("long", "");
    long.secret = true;
    plugin.section.fields.push(long);
    let (registry, _host, kept) = loaded(plugin);
    let h = handle(&kept);
    let secret = |key: &str, value: &str| (key.to_owned(), Secret::new(value));
    registry.set_secrets(
        "acme-tagger",
        vec![secret("token", "abc"), secret("long", "abcdef")],
    );
    assert_eq!(
        h.redact("abcdef, abc, plain".to_owned()),
        "<long>, <token>, plain"
    );
}

/// What an Oracle provider script throws is shown on the Oracle tab: the
/// secret it read is not in it, not even the first line of one.
#[tokio::test]
async fn a_secret_in_a_provider_scripts_own_error_is_not_shown() {
    use crate::creds::Secret;
    use crate::plugin::access::{DeclaredField, PluginAccess};
    use crate::plugin::fetch::FetchPolicy;
    let source = r#"
fn oracle_providers() { [#{ name: "loop", title: "Loop" }] }
fn oracle_register(name, cfg, session) { throw "bad key " + setting_secret("token") + " for h" }
fn oracle_payload(name, cfg, session, id) { id + ".oast.test" }
fn oracle_poll(name, cfg, session) { () }
fn oracle_parse(name, cfg, session, response) { [] }
"#;
    let registry = PluginRegistry::new();
    let caps = vec![Capability::OracleProvider, Capability::Secrets];
    registry.set_access(
        "acme.loop",
        PluginAccess::manifest(
            caps.clone(),
            caps,
            Some(DeclaredField::all(&section())),
            vec!["loop".to_owned()],
        ),
    );
    let plugin = crate::plugin::rhai_bridge::load_rhai_with(
        meta("acme.loop"),
        source,
        unhurried(),
        Some(section()),
    )
    .unwrap();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).unwrap();
    registry.set_secrets(
        "acme-loop",
        vec![("token".to_owned(), Secret::new("s3cr3t\nsecond"))],
    );
    let err = registry
        .oracle_backend(
            "acme.loop",
            "loop",
            FetchPolicy::new(Arc::new(|_: &str| false)),
            None,
            None,
        )
        .unwrap()
        .create_client()
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(err.contains("bad key <token> for h"), "{err}");
}

#[test]
fn a_project_value_wins_only_for_a_field_declared_project() {
    let mut plugin = Native::new("acme.tagger");
    plugin.section = section().with_project(vec!["limit".to_owned()]);
    let (registry, _host, kept) = loaded(plugin);
    let h = handle(&kept);
    registry.set_values("acme-tagger", table("prefix = \"mine\"\nlimit = 20\n"));
    registry.take_settings_changes();
    registry.set_project_values(vec![(
        "acme-tagger".to_owned(),
        table("prefix = \"theirs\"\nlimit = 50\n"),
    )]);
    assert_eq!(h.get("limit"), Some(FieldValue::Int(50)));
    // `prefix` is not a project field: the user's value stands.
    assert_eq!(h.get("prefix"), Some(FieldValue::Text("mine".to_owned())));
    assert_eq!(
        registry.project_overrides("acme-tagger"),
        [("limit".to_owned(), FieldValue::Int(50))]
    );
    assert_eq!(
        registry.take_settings_changes(),
        [("acme.tagger".to_owned(), vec!["limit".to_owned()])]
    );
    // A project value that does not fit: a problem marked project, the
    // user's value is read.
    registry.set_project_values(vec![("acme-tagger".to_owned(), table("limit = 1\n"))]);
    assert_eq!(h.get("limit"), Some(FieldValue::Int(20)));
    let problems = registry.settings_problems();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].1.project);
    assert!(problems[0].1.reason.starts_with("project value: "));
    assert!(registry.project_overrides("acme-tagger").is_empty());
    // The project closes.
    registry.set_project_values(Vec::new());
    assert_eq!(h.get("limit"), Some(FieldValue::Int(20)));
    assert!(registry.settings_problems().is_empty());
}

#[test]
fn a_secret_or_an_unknown_field_cannot_be_a_project_field() {
    for (keys, reason) in [
        (
            vec!["token".to_owned()],
            "a secret cannot be set by a project",
        ),
        (
            vec!["nope".to_owned()],
            "a project field names a field the section does not declare",
        ),
    ] {
        let mut plugin = Native::new("acme.tagger");
        plugin.section = section().with_project(keys);
        let (registry, _host, _kept) = loaded(plugin);
        assert!(registry.registered_settings().is_empty());
        assert_eq!(registry.settings_refusals()[0].reason, reason);
    }
}

/// QA-2724 (PC6, design D9; corrects PC2's unreleased behaviour): a bare
/// script can hold no capability. Its `secret: true` field is left out of
/// its section and `setting_secret` answers `()`, both recorded as `needs
/// a plugin.toml`; the rest of the section works and nothing faults.
#[test]
fn a_script_marks_a_field_project_and_cannot_hold_a_secret() {
    use crate::creds::Secret;
    let source = r#"
fn settings() {
    #{ title: "T", fields: [
        #{ key: "limit", label: "Rows", kind: "int", min: 1, max: 99, "default": 5, project: true },
        #{ key: "token", label: "Token", secret: true },
    ] }
}
fn inspect(msg) { [finding(`${setting("limit")}:${setting_secret("token") == ()}`, "info")] }
"#;
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.t", source)).unwrap();
    let section = &registry.registered_settings()[0].section;
    assert_eq!(section.project, ["limit"]);
    let keys: Vec<&str> = section.fields.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["limit"], "the secret field is left out");
    assert!(registry.settings_refusals().is_empty());
    registry.set_project_values(vec![("script-t".to_owned(), table("limit = 7\n"))]);
    // Nothing is kept for a field the section does not hold.
    registry.set_secrets("script-t", vec![("token".to_owned(), Secret::new("s3"))]);
    assert_eq!(inspect(&registry), ["7:true"]);
    assert_eq!(inspect(&registry), ["7:true"]);
    assert_eq!(host.state("script.t"), Some(PluginState::Enabled));
    let (access, refused) = registry.access("script.t").unwrap();
    assert!(access.granted.is_empty());
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].reason, "needs a plugin.toml");
    assert_eq!(refused[0].capability, Some(Capability::Secrets));
    // The field at registration, then one per read.
    assert_eq!(refused[0].count, 3);
}

/// QA-2724: a script with no section at all, or only secret fields, is
/// told the same when it asks.
#[test]
fn a_script_without_a_section_is_refused_its_secret_read_too() {
    for (source, section_refused) in [
        (
            r#"fn inspect(msg) { [finding(`${setting_secret("token") == ()}`, "info")] }"#,
            false,
        ),
        (
            r#"
fn settings() { #{ title: "T", fields: [ #{ key: "token", label: "Token", secret: true } ] } }
fn inspect(msg) { [finding(`${setting_secret("token") == ()}`, "info")] }
"#,
            true,
        ),
    ] {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(script("script.t", source)).unwrap();
        assert!(registry.registered_settings().is_empty());
        assert_eq!(
            registry
                .settings_refusals()
                .iter()
                .map(|r| r.reason.as_str())
                .collect::<Vec<_>>(),
            if section_refused {
                vec!["needs a plugin.toml"]
            } else {
                Vec::new()
            }
        );
        assert_eq!(inspect(&registry), ["true"]);
        assert_eq!(host.state("script.t"), Some(PluginState::Enabled));
        let (_, refused) = registry.access("script.t").unwrap();
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].reason, "needs a plugin.toml");
    }
}

/// PC6 (user decision 2026-12-12): a native plugin that declares
/// `secrets` holds it without a dialog; one that does not is refused
/// `needs secrets · not granted`, counted, never a fault.
#[test]
fn a_native_reads_its_secret_only_when_it_declares_secrets() {
    use crate::creds::Secret;
    let mut plugin = Native::new("acme.tagger");
    plugin.caps = Vec::new();
    let (registry, host, kept) = loaded(plugin);
    let h = handle(&kept);
    registry.set_secrets(
        "acme-tagger",
        vec![("token".to_owned(), Secret::new("hunter2"))],
    );
    assert_eq!(h.secret("token"), None);
    assert_eq!(h.secret("token"), None);
    let (access, refused) = registry.access("acme.tagger").unwrap();
    assert!(access.requested.is_empty() && access.granted.is_empty());
    assert_eq!(refused[0].reason, "needs secrets · not granted");
    assert_eq!(refused[0].count, 2);
    assert_eq!(host.state("acme.tagger"), Some(PluginState::Enabled));
    // The same plugin declaring it.
    let (registry, _host, kept) = loaded(Native::new("acme.tagger"));
    registry.set_secrets(
        "acme-tagger",
        vec![("token".to_owned(), Secret::new("hunter2"))],
    );
    assert_eq!(handle(&kept).secret("token").as_deref(), Some("hunter2"));
    let (access, refused) = registry.access("acme.tagger").unwrap();
    assert_eq!(access.granted, [Capability::Secrets]);
    assert!(refused.is_empty());
}

// ---- PC2 review fixes ------------------------------------------------------

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// QA (PC2 review, Q9): a store file of any bytes is read or refused,
    /// never a panic; what is read is within the caps.
    #[test]
    fn parse_store_never_panics(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048)) {
        if let Ok(file) = parse_store(&bytes) {
            proptest::prop_assert!(file.entries.len() <= MAX_STORE_KEYS);
        }
    }

    /// The same for text that looks like a store.
    #[test]
    fn parse_store_never_panics_on_near_stores(
        tag in "\\PC{0,20}",
        plugin in "\\PC{0,20}",
        body in "\\PC{0,200}",
    ) {
        let text = format!(r#"{{"format":"{tag}","plugin":"{plugin}","entries":{{{body}}}}}"#);
        let _ = parse_store(text.as_bytes());
        let text = format!(r#"{{"format":"{STORE_FORMAT}","plugin":"{plugin}","entries":{body}}}"#);
        let _ = parse_store(text.as_bytes());
    }
}

/// QA (PC2 review, N2): a project field named twice, apart, is listed once.
#[test]
fn a_project_field_named_twice_apart_is_listed_once() {
    let mut s = section();
    s.project = vec!["limit".to_owned(), "prefix".to_owned(), "limit".to_owned()];
    let mut plugin = Native::new("acme.tagger");
    plugin.section = s;
    let (registry, _host, _kept) = loaded(plugin);
    assert_eq!(
        registry.registered_settings()[0].section.project,
        ["limit", "prefix"]
    );
}

/// A native plugin `id` holding its user store under `root`, loaded.
fn native_with_user_store(
    id: &'static str,
    root: &std::path::Path,
) -> (PluginRegistry, PluginHost, Result<PluginStore, String>) {
    let registry = PluginRegistry::new();
    registry.set_store_root(StoreScope::User, Some(root.to_path_buf()));
    let mut plugin = Native::new(id);
    plugin.scopes = vec![StoreScope::User];
    let kept = Arc::clone(&plugin.kept);
    let mut host = PluginHost::new(registry.clone());
    host.load(Arc::new(plugin)).unwrap();
    let store = kept.lock().unwrap().stores[0].clone();
    (registry, host, store)
}

fn flush(registry: &PluginRegistry) {
    for (key, scope) in registry.take_dirty_stores() {
        registry.write_store(&key, scope).unwrap();
    }
}

/// QA (PC2 review, Q1): a store is read when the plugin registers, on the
/// loader's thread; a store call afterwards (a script's menu built on the
/// UI thread) reads no file.
#[test]
fn a_store_call_after_registration_reads_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script-m").join(STORE_FILE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        br#"{"format":"hexe.plugin-store/v1","plugin":"script.m","entries":{"n":1}}"#,
    )
    .unwrap();
    let source = r#"
fn context_menu(cx) { [#{ id: "a", label: `n=${store_get("user", "n")}` }] }
fn invoke(id, cx) { [] }
"#;
    let registry = PluginRegistry::new();
    registry.set_store_root(StoreScope::User, Some(dir.path().to_path_buf()));
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.m", source)).unwrap();
    // The file turns unreadable: the menu still shows what registration
    // read, so the store call read nothing.
    std::fs::write(&path, b"garbage").unwrap();
    let cx = MenuContext {
        surface: MenuSurface::Request,
        selection: None,
    };
    let labels: Vec<String> = registry
        .context_menu_items(&cx)
        .into_iter()
        .map(|(_, item)| item.label)
        .collect();
    assert_eq!(labels, ["n=1"]);
    assert!(registry.store_problems().is_empty());
    // A handle no registration loaded touches no file either: it says so.
    let other = PluginRegistry::new();
    other.set_store_root(StoreScope::User, Some(dir.path().to_path_buf()));
    let unread = other.store_handle("script.m", StoreScope::User).unwrap();
    assert_eq!(unread.get("n"), None);
    assert!(
        matches!(unread.available(), Err(StoreError::Unavailable(r)) if r.contains("not loaded"))
    );
    assert!(other.stores().is_empty());
    // A script that names no store function holds no store.
    let quiet = PluginRegistry::new();
    quiet.set_store_root(StoreScope::User, Some(dir.path().to_path_buf()));
    let mut host = PluginHost::new(quiet.clone());
    host.load(script("script.q", "fn inspect(msg) { [] }"))
        .unwrap();
    assert!(quiet.stores().is_empty());
}

/// QA (PC2 review, Q1): moving a store's folder (another project) reads
/// the stores the loaded plugins hold from the new folder at once.
#[test]
fn a_new_store_folder_is_read_for_the_loaded_plugins() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let path = second.path().join("acme-tagger").join(STORE_FILE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        br#"{"format":"hexe.plugin-store/v1","plugin":"acme.tagger","entries":{"at":"second"}}"#,
    )
    .unwrap();
    let (registry, _host, store) = native_with_user_store("acme.tagger", first.path());
    let store = store.unwrap();
    assert_eq!(store.get("at"), None);
    registry.set_store_root(StoreScope::User, Some(second.path().to_path_buf()));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(store.get("at"), Some(json!("second")));
}

/// QA (PC2 review, Q2 and Q8): `a.b` and `a-b` fold to one key; loaded one
/// at a time, neither reads, overwrites nor deletes the other's store.
#[test]
fn two_ids_with_one_key_loaded_in_turn_do_not_share_a_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a-b").join(STORE_FILE);
    {
        let (registry, mut host, store) = native_with_user_store("a.b", dir.path());
        store.unwrap().set("k", Some(json!("of a.b"))).unwrap();
        flush(&registry);
        // The same run, after an unload: still a.b's.
        host.unload("a.b");
        let mut other = Native::new("a-b");
        other.scopes = vec![StoreScope::User];
        let kept = Arc::clone(&other.kept);
        host.load(Arc::new(other)).unwrap();
        let refused = kept.lock().unwrap().stores[0].clone().unwrap_err();
        assert!(refused.contains("taken by a.b"), "{refused}");
        assert!(registry.delete_store("a-b", StoreScope::User).is_err());
        assert!(registry.stores()[0].plugin_id == "a.b");
    }
    let before = std::fs::read(&path).unwrap();
    // Another run with only a-b loaded: the file is refused, not read.
    let (registry, _host, store) = native_with_user_store("a-b", dir.path());
    let store = store.unwrap();
    assert_eq!(store.get("k"), None);
    assert!(store.set("mine", Some(json!(1))).is_err());
    let problems = registry.store_problems();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].plugin_id, "a-b");
    assert!(
        problems[0].reason.contains("belongs to plugin \"a.b\""),
        "{}",
        problems[0].reason
    );
    let refused = registry.delete_store("a-b", StoreScope::User).unwrap_err();
    assert!(refused.to_string().contains("a.b"), "{refused}");
    assert!(!registry.write_store("a-b", StoreScope::User).unwrap());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // The owner's delete works, loaded or not.
    registry.delete_store("a.b", StoreScope::User).unwrap();
    assert!(!path.exists());
}

/// QA (PC2 review, Q4): a write that read the store before a delete does
/// not bring the deleted data back.
#[test]
fn a_write_after_a_delete_does_not_bring_the_data_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("acme-tagger").join(STORE_FILE);
    let (registry, _host, store) = native_with_user_store("acme.tagger", dir.path());
    let store = store.unwrap();
    store.set("k", Some(json!("v"))).unwrap();
    // The flush took the dirty list, then the user deleted.
    let dirty = registry.take_dirty_stores();
    registry
        .delete_store("acme.tagger", StoreScope::User)
        .unwrap();
    for (key, scope) in dirty {
        assert!(!registry.write_store(&key, scope).unwrap());
    }
    assert!(!path.exists());
    // The plugin sees an empty store and can write again.
    assert!(store.keys().is_empty());
    store.set("new", Some(json!(1))).unwrap();
    assert_eq!(store.get("new"), Some(json!(1)));

    // Writes and deletes at once: whichever runs last, no file is left.
    for _ in 0..50 {
        store.set("x", Some(json!(1))).unwrap();
        let (a, b) = (registry.clone(), registry.clone());
        let w = std::thread::spawn(move || a.write_store("acme-tagger", StoreScope::User));
        let d = std::thread::spawn(move || b.delete_store("acme.tagger", StoreScope::User));
        w.join().unwrap().unwrap();
        d.join().unwrap().unwrap();
        assert!(!path.exists());
        let _ = registry.take_dirty_stores();
    }
}
