//! Plugin settings through the engine (PC2): a script's section reaches
//! the UI as a delivered notice, a value that does not fit is a problem,
//! the script is told which keys changed on its own worker (it answers by
//! writing its store, which hexe flushes and can delete), and a secret
//! goes to an in-memory keychain (never the user's) and into no notice's
//! `Debug` text.
//!
//! PC6 (QA-2724): a bare script can hold no secret, so the secret tests
//! load a **directory plugin** granted `secrets`; the script keeps the
//! rest (its `secret: true` field is left out of its section).

use std::sync::Arc;

use hexe_core::creds::{MemoryBackend, Secret};
use hexe_core::plugin::StoreScope;

use super::creds::KeychainChoice;
use super::notice::EngineNotice;
use super::plugin_settings::{SecretState, SettingsUpdate};
use crate::testkit::engine::RealEngine;

const SCRIPT: &str = r#"
fn settings() {
    #{ title: "Acme", fields: [
        #{ key: "limit", label: "Rows", kind: "int", min: 1, max: 99, "default": 5 },
        #{ key: "token", label: "Token", secret: true },
    ] }
}
fn on_settings_changed(keys) { store_set("user", "changed", keys.len()); }
fn inspect(msg) { [] }
"#;

const CANARY: &str = "PC2-engine-Canary#9";

/// A directory plugin `id` asking for `secrets`, with the script's two
/// fields declared in its manifest.
fn plant(plugins: &std::path::Path, folder: &str, id: &str) {
    let d = plugins.join(folder);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("plugin.toml"),
        format!(
            "[plugin]\nid = \"{id}\"\nname = \"Acme\"\nversion = \"0.1.0\"\napi = \"1.6\"\n\
             description = \"test\"\nruntime = \"rhai\"\nentry = \"main.rhai\"\n\
             capabilities = [\"secrets\"]\n\n[settings]\ntitle = \"Acme\"\n\
             [[settings.field]]\nkey = \"limit\"\nlabel = \"Rows\"\nkind = \"int\"\nmin = 1\n\
             max = 99\ndefault = 5\n[[settings.field]]\nkey = \"token\"\nlabel = \"Token\"\n\
             kind = \"text\"\nsecret = true\n"
        ),
    )
    .unwrap();
    std::fs::write(
        d.join("main.rhai"),
        "fn inspect(msg) { [finding(`${setting_secret(\"token\")}`, \"info\")] }\n",
    )
    .unwrap();
}

/// Scans, then enables directory plugin `id` granting it `secrets` (the
/// user's `[ Grant and enable ]`), and waits for its registered section.
async fn enable_granted(e: &mut RealEngine, id: &str) {
    use crate::engine::plugin_packages::Decision;
    use crate::engine::plugins::PluginsReply;
    let h = e.engine.handle();
    let request = h.plugins().rescan();
    let listed = e
        .wait_for(
            "the scan",
            |n| matches!(n, EngineNotice::Plugins { request: r, .. } if *r == request),
        )
        .await;
    let EngineNotice::Plugins {
        result: Ok(PluginsReply::List(rows)),
        ..
    } = listed
    else {
        panic!("no list: {listed:?}");
    };
    let hash = rows
        .iter()
        .find(|r| r.id == id)
        .and_then(|r| r.pkg.as_deref())
        .and_then(|p| p.hash)
        .unwrap_or_else(|| panic!("{id} is not listed: {rows:?}"));
    h.plugins().enable_package(
        id.to_owned(),
        Some(hash),
        Decision::Grant(vec![hexe_core::plugin::Capability::Secrets]),
    );
    update(e, "the registered section", |u| {
        u.sections
            .iter()
            .any(|s| s.plugin == id && s.pending.is_none())
    })
    .await;
}

fn table(text: &str) -> toml::Table {
    text.parse().unwrap()
}

/// [`update`], also reading what was seen since `mark`: the service
/// refreshes before it answers a secret request, so the update may have
/// gone by while the test waited for the answer.
async fn update_since(
    e: &mut RealEngine,
    mark: usize,
    what: &str,
    want: impl Fn(&SettingsUpdate) -> bool,
) -> SettingsUpdate {
    let early = e
        .seen
        .get(mark..)
        .unwrap_or_default()
        .iter()
        .find_map(|n| match n {
            EngineNotice::PluginSettings(u) if want(u) => Some((**u).clone()),
            _ => None,
        });
    match early {
        Some(u) => u,
        None => update(e, what, want).await,
    }
}

async fn update(
    e: &mut RealEngine,
    what: &str,
    want: impl Fn(&SettingsUpdate) -> bool,
) -> SettingsUpdate {
    match e
        .wait_for(
            what,
            |n| matches!(n, EngineNotice::PluginSettings(u) if want(u)),
        )
        .await
    {
        EngineNotice::PluginSettings(u) => *u,
        _ => unreachable!("wait_for matched a PluginSettings notice"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scripts_settings_and_store_through_the_engine() {
    let plugins = tempfile::tempdir().unwrap();
    std::fs::write(plugins.path().join("acme.rhai"), SCRIPT).unwrap();
    let data = tempfile::tempdir().unwrap();
    let backend = Arc::new(MemoryBackend::default());
    let (dir, data_dir, chain) = (
        plugins.path().to_path_buf(),
        data.path().to_path_buf(),
        backend.clone(),
    );
    let mut e = RealEngine::start_with(256, move |o| {
        o.plugins_dir = Some(dir);
        o.data_dir = Some(data_dir);
        o.keychain = KeychainChoice::Custom(chain);
    })
    .await;
    let h = e.engine.handle();
    h.plugins().load();
    let u = update(&mut e, "the section", |u| !u.sections.is_empty()).await;
    let s = &u.sections[0];
    assert_eq!(
        (s.plugin.as_str(), s.key.as_str()),
        ("script.acme", "script-acme")
    );
    // PC6 (QA-2724): the script's secret field is left out.
    assert_eq!(s.fields.len(), 1);
    assert_eq!(s.fields[0].key, "limit");
    assert!(u.secrets.is_empty(), "{:?}", u.secrets);

    // A value that does not fit: a problem, by key, never the value.
    h.plugin_settings().set_tables(
        vec![("script-acme".to_owned(), table("limit = 500\n"))],
        Vec::new(),
    );
    let u = update(&mut e, "the problem", |u| !u.problems.is_empty()).await;
    assert_eq!(u.problems[0].field, "limit");
    assert!(!u.problems[0].reason.is_empty());

    // A value that fits: the script is told the key changed (on its
    // worker) and writes its store; the flush puts it on disk.
    h.plugin_settings().set_tables(
        vec![("script-acme".to_owned(), table("limit = 7\n"))],
        Vec::new(),
    );
    let u = update(&mut e, "the store", |u| {
        u.problems.is_empty()
            && u.stores
                .iter()
                .any(|s| s.scope == StoreScope::User && s.keys > 0)
    })
    .await;
    assert!(u.stores.iter().all(|s| s.key == "script-acme"));
    let root = data.path().join("plugins");
    let mut on_disk = false;
    for _ in 0..crate::testkit::engine::polls(10) {
        on_disk = walk(&root).iter().any(|p| p.is_file());
        if on_disk {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(on_disk, "the store was flushed under {}", root.display());

    // Deleting the stored data: answered, and the file is gone.
    let request = h
        .plugin_settings()
        .delete_store("script.acme".to_owned(), StoreScope::User);
    e.wait_for("the store deleted", |n| {
        matches!(n, EngineNotice::PluginStoreDeleted { request: r, result: Ok(()), .. } if *r == request)
    })
    .await;
    assert!(
        !walk(&root).iter().any(|p| p.is_file()),
        "{:?}",
        walk(&root)
    );

    // Unloaded: the section goes with it.
    h.plugins().unload("script.acme".to_owned());
    update(&mut e, "no section", |u| u.sections.is_empty()).await;
}

/// A secret through the engine, for a directory plugin granted `secrets`
/// (PC6: the only kind of file-backed plugin that can hold one): stored
/// in the keychain, its state told, its text shown only to the reveal
/// and never in a notice.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_plugins_secret_through_the_engine() {
    let plugins = tempfile::tempdir().unwrap();
    plant(plugins.path(), "acme-tok", "acme.tok");
    let data = tempfile::tempdir().unwrap();
    let backend = Arc::new(MemoryBackend::default());
    let (dir, data_dir, chain) = (
        plugins.path().to_path_buf(),
        data.path().to_path_buf(),
        backend.clone(),
    );
    let mut e = RealEngine::start_with(256, move |o| {
        o.plugins_dir = Some(dir);
        o.data_dir = Some(data_dir);
        o.keychain = KeychainChoice::Custom(chain);
    })
    .await;
    enable_granted(&mut e, "acme.tok").await;
    let h = e.engine.handle();
    // A secret: stored in the keychain, its state told, its text shown
    // only to the reveal.
    let mark = e.seen.len();
    let request = h.plugin_settings().set_secret(
        "acme-tok".to_owned(),
        "token".to_owned(),
        Some(Secret::new(CANARY)),
    );
    e.wait_for("the secret saved", |n| {
        matches!(n, EngineNotice::PluginSecretSaved { request: r, result: Ok(()), .. } if *r == request)
    })
    .await;
    update_since(&mut e, mark, "the secret's state", |u| {
        u.secrets
            .iter()
            .any(|s| s.field == "token" && s.state == SecretState::Set)
    })
    .await;
    let request = h
        .plugin_settings()
        .reveal_secret("acme-tok".to_owned(), "token".to_owned());
    let shown = e
        .wait_for(
            "the reveal",
            |n| matches!(n, EngineNotice::PluginSecret { request: r, .. } if *r == request),
        )
        .await;
    match shown {
        EngineNotice::PluginSecret { value: Some(v), .. } => assert_eq!(v.expose(), CANARY),
        other => panic!("no secret: {other:?}"),
    }
    let mark = e.seen.len();
    let request = h
        .plugin_settings()
        .set_secret("acme-tok".to_owned(), "token".to_owned(), None);
    e.wait_for("the secret removed", |n| {
        matches!(n, EngineNotice::PluginSecretSaved { request: r, result: Ok(()), .. } if *r == request)
    })
    .await;
    update_since(&mut e, mark, "the secret unset", |u| {
        u.secrets
            .iter()
            .any(|s| s.field == "token" && s.state == SecretState::Unset)
    })
    .await;

    use hexe_core::creds::SecretBackend as _;
    assert!(backend.get("plugin/acme.tok/token").is_err(), "removed");

    // Nothing hexe said holds the secret.
    let said = format!("{:?}", e.seen);
    assert!(!said.contains(CANARY), "a notice leaked the secret");
}

/// QA (PC2 review, Q2): a secret is owned by the plugin id. `x.y` and
/// `x-y` fold to one config key; loaded one at a time, the second reads
/// nothing of the first's secret. Directory plugins since PC6 (a bare
/// script holds no secret).
#[tokio::test(flavor = "multi_thread")]
async fn two_ids_with_one_key_never_share_a_secret() {
    let plugins = tempfile::tempdir().unwrap();
    plant(plugins.path(), "first", "x.y");
    let data = tempfile::tempdir().unwrap();
    let backend = Arc::new(MemoryBackend::default());
    let (dir, data_dir, chain) = (
        plugins.path().to_path_buf(),
        data.path().to_path_buf(),
        backend.clone(),
    );
    let mut e = RealEngine::start_with(256, move |o| {
        o.plugins_dir = Some(dir);
        o.data_dir = Some(data_dir);
        o.keychain = KeychainChoice::Custom(chain);
    })
    .await;
    enable_granted(&mut e, "x.y").await;
    let h = e.engine.handle();
    let request = h.plugin_settings().set_secret(
        "x-y".to_owned(),
        "token".to_owned(),
        Some(Secret::new(CANARY)),
    );
    e.wait_for("the secret saved", |n| {
        matches!(n, EngineNotice::PluginSecretSaved { request: r, result: Ok(()), .. } if *r == request)
    })
    .await;
    // The account names the id, not the folded key.
    use hexe_core::creds::SecretBackend as _;
    assert_eq!(backend.get("plugin/x.y/token").unwrap().expose(), CANARY);
    assert!(backend.get("plugin/x-y/token").is_err());

    // The other id, alone: its secret is unset and reveals nothing.
    h.plugins().unload("x.y".to_owned());
    std::fs::remove_dir_all(plugins.path().join("first")).unwrap();
    plant(plugins.path(), "second", "x-y");
    enable_granted(&mut e, "x-y").await;
    let h = e.engine.handle();
    update_since(&mut e, 0, "the second section, unset", |u| {
        u.sections
            .iter()
            .any(|s| s.plugin == "x-y" && s.pending.is_none())
            && u.secrets
                .iter()
                .any(|s| s.field == "token" && s.state == SecretState::Unset)
    })
    .await;
    let request = h
        .plugin_settings()
        .reveal_secret("x-y".to_owned(), "token".to_owned());
    match e
        .wait_for(
            "the reveal",
            |n| matches!(n, EngineNotice::PluginSecret { request: r, .. } if *r == request),
        )
        .await
    {
        EngineNotice::PluginSecret { value, .. } => assert!(value.is_none()),
        other => panic!("{other:?}"),
    }
}

/// QA (PC2 review, Q3): two quick config writes may be applied in either
/// order on the blocking pool; the older one is dropped, never applied
/// over the newer.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_table_apply_never_wins() {
    let registry = hexe_core::plugin::PluginRegistry::new();
    let svc = super::plugin_settings::SettingsSvc::start(
        registry,
        Arc::new(MemoryBackend::default()),
        None,
        None,
    );
    let newer = vec![("script-acme".to_owned(), table("limit = 7\n"))];
    let older = vec![("script-acme".to_owned(), table("limit = 500\n"))];
    assert!(svc.apply_tables(2, newer, Vec::new()));
    assert!(!svc.apply_tables(1, older.clone(), Vec::new()));
    assert!(!svc.apply_tables(2, older.clone(), Vec::new()));
    assert!(svc.apply_tables(3, older, Vec::new()));
}

fn walk(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path.clone());
            }
            out.push(path);
        }
    }
    out
}
