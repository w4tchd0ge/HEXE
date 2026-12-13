//! Directory plugins through the engine half (PC6): the scan lists before
//! any code runs, the answers are pinned to the hash and fail closed, a
//! changed file forgets grants and autoload, and start loads only what is
//! pinned and unchanged.

use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};

use hexe_core::plugin::grants::{GrantStore, GrantsRead, GRANTS_FILE};
use hexe_core::plugin::{Capability, PluginHost, PluginRegistry, PluginState};

use super::*;

const ID: &str = "acme.tok";

/// A manifest for [`ID`] asking for `caps`, with a secret setting.
fn manifest(caps: &[&str]) -> String {
    let caps: Vec<String> = caps.iter().map(|c| format!("\"{c}\"")).collect();
    format!(
        "[plugin]\nid = \"{ID}\"\nname = \"Acme tok\"\nversion = \"0.1.0\"\napi = \"1.6\"\n\
         description = \"test\"\nruntime = \"rhai\"\nentry = \"main.rhai\"\n\
         capabilities = [{}]\n\n[settings]\ntitle = \"Tok\"\n[[settings.field]]\n\
         key = \"token\"\nlabel = \"Token\"\nkind = \"text\"\nsecret = true\n",
        caps.join(", ")
    )
}

const MAIN: &str = "fn inspect(msg) { [] }\n";

struct Rig {
    plugins: tempfile::TempDir,
    state: tempfile::TempDir,
    host: Arc<StdMutex<PluginHost>>,
    registry: PluginRegistry,
    pk: Packages,
}

impl Rig {
    fn new() -> Self {
        let plugins = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let registry = PluginRegistry::new();
        let host = Arc::new(StdMutex::new(PluginHost::new(registry.clone())));
        let pk = packages(Some(plugins.path().to_path_buf()), Some(state.path()));
        Self {
            plugins,
            state,
            host,
            registry,
            pk,
        }
    }

    /// The same folders and state, a fresh host (a restart).
    fn restart(&self) -> (Arc<StdMutex<PluginHost>>, PluginRegistry, Packages) {
        let registry = PluginRegistry::new();
        let host = Arc::new(StdMutex::new(PluginHost::new(registry.clone())));
        let pk = packages(
            Some(self.plugins.path().to_path_buf()),
            Some(self.state.path()),
        );
        (host, registry, pk)
    }

    fn write(&self, folder: &str, toml: &str, main: &str) {
        let d = self.plugins.path().join(folder);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.toml"), toml).unwrap();
        std::fs::write(d.join("main.rhai"), main).unwrap();
    }

    fn grants_path(&self) -> std::path::PathBuf {
        self.state.path().join("plugins").join(GRANTS_FILE)
    }

    fn rows(&self) -> Vec<PluginRow> {
        rescan(&self.pk);
        // What Extensions lists: the host's loaded plugins, then the rest.
        crate::engine::plugins::rows(&self.host, &self.pk)
    }

    fn row(&self) -> PluginRow {
        self.rows().into_iter().find(|r| r.id == ID).unwrap()
    }

    fn hash(&self) -> PluginHash {
        self.row().pkg.unwrap().hash.unwrap()
    }

    fn state_of(&self) -> Option<PluginState> {
        self.host.lock().unwrap().state(ID)
    }

    fn entry(&self) -> Option<hexe_core::plugin::grants::GrantEntry> {
        match GrantStore::in_state_dir(self.state.path()).read() {
            GrantsRead::Ok(g) => g.get(ID).cloned(),
            GrantsRead::Unreadable(why) => panic!("grants unreadable: {why}"),
        }
    }
}

fn granted(registry: &PluginRegistry) -> Vec<Capability> {
    registry
        .access(ID)
        .map(|(a, _)| a.granted)
        .unwrap_or_default()
}

#[test]
fn a_manifest_plugin_lists_before_any_code_runs() {
    let rig = Rig::new();
    // The entry does not even compile: the row still lists, from the
    // manifest alone (acceptance 1).
    rig.write(
        "acme-tok",
        &manifest(&["secrets"]),
        "fn inspect(msg) { this is not rhai",
    );
    let row = rig.row();
    assert_eq!(row.state, "UNLOADED");
    assert_eq!(row.api_version, "1.6");
    assert_eq!(row.version, "0.1.0");
    assert_eq!(row.surfaces, ["settings"]);
    let pkg = row.pkg.unwrap();
    assert_eq!(pkg.requested, [Capability::Secrets]);
    assert_eq!(pkg.answered, Answered::No);
    assert!(pkg.asks());
    assert!(rig.state_of().is_none(), "no code ran");
    // Nothing it can load without asking.
    assert!(loadable(&rig.pk).is_empty());
}

#[test]
fn folders_and_scripts_without_a_manifest() {
    let rig = Rig::new();
    let d = rig.plugins.path().join("loose");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("x.rhai"), MAIN).unwrap();
    std::fs::create_dir_all(rig.plugins.path().join("notes")).unwrap();
    std::fs::write(rig.plugins.path().join("mine.rhai"), MAIN).unwrap();
    let rows = rig.rows();
    let invalid = rows.iter().find(|r| r.state == "INVALID").unwrap();
    assert_eq!(invalid.name, "loose");
    assert_eq!(
        invalid.pkg.as_ref().unwrap().invalid.as_deref(),
        Some("no plugin.toml")
    );
    let script = rows.iter().find(|r| r.id == "script.mine").unwrap();
    assert_eq!(script.state, "UNLOADED");
    assert_eq!(script.api_version, "1.2");
    assert!(matches!(
        script.pkg.as_ref().unwrap().kind,
        PkgKind::Script { .. }
    ));
    assert_eq!(rows.len(), 2, "a folder with no script is ignored");
}

#[test]
fn a_plugin_that_asks_nothing_loads_with_no_entry() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&[]), MAIN);
    let hash = rig.hash();
    enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Answered).unwrap();
    assert_eq!(rig.state_of(), Some(PluginState::Enabled));
    assert!(!rig.grants_path().exists(), "nothing written");
    // The manifest's section was registered for the script.
    assert_eq!(rig.registry.registered_settings().len(), 1);
}

#[test]
fn enable_without_records_an_empty_grant_and_holds_nothing() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&["secrets"]), MAIN);
    let hash = rig.hash();
    // Answered, with no answer: it would ask, so nothing loads.
    assert!(matches!(
        enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Answered),
        Err(PackageFailure::Changed(_))
    ));
    assert!(rig.state_of().is_none());
    enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Without).unwrap();
    assert_eq!(rig.state_of(), Some(PluginState::Enabled));
    let e = rig.entry().unwrap();
    assert_eq!(e.hash, hash);
    assert!(e.granted.is_empty());
    assert!(!e.autoload);
    assert!(granted(&rig.registry).is_empty());
    assert_eq!(
        rig.registry.gate(ID, &Capability::Secrets),
        Err("needs secrets · not granted".to_owned())
    );
    // Not asked again for these files.
    let pkg = rig.row().pkg.unwrap();
    assert_eq!(pkg.answered, Answered::Current);
    assert!(!pkg.asks());
}

#[test]
fn grant_then_a_changed_file_forgets_grants_and_autoload() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&["secrets", "exec"]), MAIN);
    let hash = rig.hash();
    enable_package(
        &rig.host,
        &rig.pk,
        ID,
        Some(hash),
        Decision::Grant(vec![Capability::Secrets, Capability::Exec]),
    )
    .unwrap();
    // `exec` cannot be granted in this build.
    assert_eq!(granted(&rig.registry), [Capability::Secrets]);
    assert_eq!(rig.registry.gate(ID, &Capability::Secrets), Ok(()));
    assert_eq!(
        set_autoload(&rig.host, &rig.pk, ID, true).unwrap(),
        hash.short()
    );
    assert!(rig.entry().unwrap().autoload);
    // One byte of one file changes.
    std::fs::write(
        rig.plugins.path().join("acme-tok/main.rhai"),
        format!("{MAIN}// edited\n"),
    )
    .unwrap();
    let row = rig.row();
    let pkg = row.pkg.unwrap();
    assert!(
        pkg.changed_since_load(),
        "the running bytes are the old ones"
    );
    assert_eq!(pkg.answered, Answered::Stale);
    assert!(!pkg.autoload);
    assert!(pkg.autoload_lost);
    // Autoload cannot be turned on for files that are not running.
    assert_eq!(
        set_autoload(&rig.host, &rig.pk, ID, true),
        Err(PackageFailure::ReloadFirst(ID.to_owned()))
    );
    // At the next start: not loaded, named once, no grant counts.
    let (host, registry, pk) = rig.restart();
    let (skipped, errors) = autoload(&host, &pk);
    assert_eq!(skipped, [ID]);
    assert!(errors.is_empty());
    assert!(host.lock().unwrap().state(ID).is_none());
    assert!(registry.access(ID).is_none());
    let row = merge_rows(Vec::new(), &registry, &pk)
        .into_iter()
        .find(|r| r.id == ID)
        .unwrap();
    let pkg = row.pkg.unwrap();
    assert_eq!(row.state, "UNLOADED");
    assert!(pkg.granted.is_empty());
    assert!(pkg.asks(), "enabling asks again");
    // The file is only rewritten by the user: the old entry stands.
    assert_eq!(rig.entry().unwrap().hash, hash);
}

#[test]
fn start_loads_an_autoload_plugin_whose_files_are_unchanged() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&["secrets"]), MAIN);
    let hash = rig.hash();
    enable_package(
        &rig.host,
        &rig.pk,
        ID,
        Some(hash),
        Decision::Grant(vec![Capability::Secrets]),
    )
    .unwrap();
    set_autoload(&rig.host, &rig.pk, ID, true).unwrap();
    let (host, registry, pk) = rig.restart();
    let (skipped, errors) = autoload(&host, &pk);
    assert!(
        skipped.is_empty() && errors.is_empty(),
        "{skipped:?} {errors:?}"
    );
    assert_eq!(host.lock().unwrap().state(ID), Some(PluginState::Enabled));
    assert_eq!(granted(&registry), [Capability::Secrets]);
    // A plugin without autoload stays where it is.
    set_autoload(&host, &pk, ID, false).unwrap();
    let (host, _, pk) = rig.restart();
    autoload(&host, &pk);
    assert!(host.lock().unwrap().state(ID).is_none());
}

#[test]
fn files_swapped_after_the_dialog_opened_grant_and_load_nothing() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&["secrets"]), MAIN);
    let seen = rig.hash();
    std::fs::write(
        rig.plugins.path().join("acme-tok/main.rhai"),
        "fn inspect(msg) { [#{ title: \"swapped\" }] }\n",
    )
    .unwrap();
    let r = enable_package(
        &rig.host,
        &rig.pk,
        ID,
        Some(seen),
        Decision::Grant(vec![Capability::Secrets]),
    );
    let Err(PackageFailure::Changed(info)) = r else {
        panic!("{r:?}");
    };
    assert!(info.reask);
    assert_ne!(info.hash, seen);
    assert_eq!(info.asks, [Capability::Secrets]);
    assert!(rig.state_of().is_none());
    assert!(!rig.grants_path().exists());
}

#[test]
fn an_unreadable_grants_file_fails_closed_and_stays_untouched() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&["secrets"]), MAIN);
    std::fs::create_dir_all(rig.grants_path().parent().unwrap()).unwrap();
    let junk = b"format = \"something else\"\n";
    std::fs::write(rig.grants_path(), junk).unwrap();
    let row = rig.row();
    let pkg = row.pkg.unwrap();
    assert!(pkg.grants_unreadable);
    let hash = pkg.hash.unwrap();
    for d in [
        Decision::Without,
        Decision::Grant(vec![Capability::Secrets]),
    ] {
        assert_eq!(
            enable_package(&rig.host, &rig.pk, ID, Some(hash), d),
            Err(PackageFailure::GrantsNotSaved(ID.to_owned()))
        );
    }
    assert!(rig.state_of().is_none());
    assert_eq!(std::fs::read(rig.grants_path()).unwrap(), junk);
}

#[test]
fn revoke_withdraws_at_once_and_keeps_the_plugin_and_autoload() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&["secrets"]), MAIN);
    let hash = rig.hash();
    enable_package(
        &rig.host,
        &rig.pk,
        ID,
        Some(hash),
        Decision::Grant(vec![Capability::Secrets]),
    )
    .unwrap();
    set_autoload(&rig.host, &rig.pk, ID, true).unwrap();
    revoke(&rig.host, &rig.pk, ID, &Capability::Secrets).unwrap();
    assert_eq!(rig.state_of(), Some(PluginState::Enabled), "never unloaded");
    assert!(granted(&rig.registry).is_empty());
    let e = rig.entry().unwrap();
    assert!(e.granted.is_empty());
    assert_eq!(e.hash, hash);
    assert!(e.autoload, "autoload unchanged");
    // A reload does not grant it back.
    enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Answered).unwrap();
    assert!(granted(&rig.registry).is_empty());
    // The review's grant gives it back at once.
    grant_more(&rig.host, &rig.pk, ID, hash, vec![Capability::Secrets]).unwrap();
    assert_eq!(granted(&rig.registry), [Capability::Secrets]);
}

#[test]
fn autoload_needs_the_plugin_running() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&[]), MAIN);
    rig.row();
    assert_eq!(
        set_autoload(&rig.host, &rig.pk, ID, true),
        Err(PackageFailure::NotEnabled(ID.to_owned()))
    );
    assert!(!rig.grants_path().exists());
    let hash = rig.hash();
    enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Answered).unwrap();
    set_autoload(&rig.host, &rig.pk, ID, true).unwrap();
    assert!(rig.entry().unwrap().autoload);
}

/// No file I/O or hashing on the UI thread: the engine's rescan (the
/// one the UI asks for) reads and hashes on a plugin thread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_scan_and_the_hash_run_on_a_plugin_thread() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&[]), MAIN);
    let dir = rig.plugins.path().to_path_buf();
    let (d, s) = (dir.clone(), rig.state.path().to_path_buf());
    let mut engine = crate::testkit::RealEngine::start_with(
        crate::engine::notice::UI_CHANNEL_CAPACITY,
        move |o| {
            o.plugins_dir = Some(d);
            o.data_dir = Some(s);
        },
    )
    .await;
    let request = engine.engine.handle().plugins().rescan();
    engine
        .wait_for("the rescan", |n| {
            matches!(n, crate::engine::EngineNotice::Plugins { request: r, .. } if *r == request)
        })
        .await;
    let seen: Vec<Option<String>> = SCAN_THREADS
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, at)| at.as_deref() == Some(dir.as_path()))
        .map(|(name, _)| name.clone())
        .collect();
    assert!(!seen.is_empty());
    let here = std::thread::current().name().map(str::to_owned);
    for name in seen {
        assert_eq!(
            name.as_deref(),
            Some(super::super::plugins::LOAD_THREAD_NAME)
        );
        assert_ne!(name, here);
    }
    let _ = Path::new("");
}

/// A plugin with id `id` and nothing to register, declaring `caps`.
struct Bare {
    id: &'static str,
    caps: Vec<Capability>,
}

impl hexe_core::plugin::Plugin for Bare {
    fn meta(&self) -> hexe_core::plugin::PluginMeta {
        hexe_core::plugin::PluginMeta {
            id: self.id.to_owned(),
            name: self.id.to_owned(),
            version: "1".to_owned(),
            api_version: hexe_core::plugin::API_VERSION,
            description: String::new(),
        }
    }

    fn register(
        &self,
        _registrar: &hexe_core::plugin::Registrar<'_>,
    ) -> Result<(), hexe_core::plugin::PluginError> {
        Ok(())
    }

    fn capabilities(&self) -> Vec<Capability> {
        self.caps.clone()
    }
}

/// PC6 review: the access is set only once the reload has taken the old
/// code out. A reload the host refuses (the plugin is still registering)
/// leaves the running bytes with the access they were approved with,
/// never with the grants of the answer that could not be carried out.
#[test]
fn a_refused_reload_leaves_the_running_access_alone() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&["secrets"]), MAIN);
    let hash = rig.hash();
    enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Without).unwrap();
    assert!(granted(&rig.registry).is_empty());
    // The plugin is busy: a reload of it has begun and not finished.
    let pending = rig
        .host
        .lock()
        .unwrap()
        .begin_reload(ID, None)
        .unwrap()
        .unwrap();
    let refused = enable_package(
        &rig.host,
        &rig.pk,
        ID,
        Some(hash),
        Decision::Grant(vec![Capability::Secrets]),
    );
    assert!(
        matches!(refused, Err(PackageFailure::Load(_))),
        "{refused:?}"
    );
    assert!(
        granted(&rig.registry).is_empty(),
        "the old bytes hold nothing new"
    );
    assert_eq!(
        rig.registry.gate(ID, &Capability::Secrets),
        Err("needs secrets · not granted".to_owned())
    );
    // The first reload ends; the plugin still holds nothing.
    let registered = pending.run();
    rig.host
        .lock()
        .unwrap()
        .finish(pending, registered)
        .unwrap();
    assert!(granted(&rig.registry).is_empty());
    // Carried out now, the grant holds.
    enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Answered).unwrap();
    assert_eq!(granted(&rig.registry), [Capability::Secrets]);
}

/// PC6 review: a directory plugin whose load failed is not loaded. It is
/// described nowhere (no access left behind), and its manifest's section
/// is still offered to Settings as pending.
#[test]
fn a_failed_load_leaves_no_access_and_keeps_the_section_pending() {
    let rig = Rig::new();
    rig.write("acme-tok", &manifest(&[]), MAIN);
    let hash = rig.hash();
    let pending_ids = |pk: &Packages| -> Vec<String> {
        unloaded_sections(pk, |_| false)
            .into_iter()
            .map(|s| s.0)
            .collect()
    };
    assert_eq!(pending_ids(&rig.pk), [ID]);
    // Another plugin of that id is registering: the load is refused.
    let other: Arc<dyn hexe_core::plugin::Plugin> = Arc::new(Bare {
        id: ID,
        caps: Vec::new(),
    });
    let busy = rig.host.lock().unwrap().begin_load(other).unwrap();
    let failed = enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Answered);
    assert!(matches!(failed, Err(PackageFailure::Load(_))), "{failed:?}");
    assert!(
        !matches!(
            rig.registry.access(ID).map(|(a, _)| a.kind),
            Some(hexe_core::plugin::AccessKind::Manifest)
        ),
        "no manifest access is left behind"
    );
    assert_eq!(pending_ids(&rig.pk), [ID], "still pending in Settings");
    drop(busy);
    // Loaded for real, it is pending no more.
    rig.host.lock().unwrap().unload(ID);
    enable_package(&rig.host, &rig.pk, ID, Some(hash), Decision::Answered).unwrap();
    assert!(pending_ids(&rig.pk).is_empty());
}

/// PC6 (user decision 2026-12-12): a native plugin that declares
/// `secrets` holds it with no dialog and is listed with it; one that
/// declares nothing is listed as before PC6 (no access rows at all).
#[test]
fn a_native_plugin_is_listed_with_what_it_declares() {
    let rig = Rig::new();
    for (id, caps) in [
        (
            "demo.keys",
            vec![Capability::Secrets, Capability::HistoryRead],
        ),
        ("demo.plain", Vec::new()),
    ] {
        let plugin: Arc<dyn hexe_core::plugin::Plugin> = Arc::new(Bare { id, caps });
        rig.host.lock().unwrap().load(plugin).unwrap();
    }
    let rows = rig.rows();
    let keys = rows.iter().find(|r| r.id == "demo.keys").unwrap();
    let pkg = keys.pkg.as_deref().unwrap();
    assert_eq!(pkg.kind, PkgKind::Native);
    assert_eq!(
        pkg.requested,
        [Capability::Secrets, Capability::HistoryRead]
    );
    assert_eq!(pkg.granted, [Capability::Secrets]);
    assert!(!pkg.asks(), "a native never opens the dialog");
    assert!(!pkg.is_directory());
    let plain = rows.iter().find(|r| r.id == "demo.plain").unwrap();
    assert!(plain.pkg.is_none(), "listed as before PC6");
    // Refused a secret it did not declare: listed with the refusal.
    let _ = rig.registry.gate("demo.plain", &Capability::Secrets);
    let rows = rig.rows();
    let plain = rows.iter().find(|r| r.id == "demo.plain").unwrap();
    let pkg = plain.pkg.as_deref().unwrap();
    assert!(pkg.requested.is_empty());
    assert_eq!(pkg.refused[0].reason, "needs secrets · not granted");
}
