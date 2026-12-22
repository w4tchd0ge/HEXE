//! Installing a ZIP through the engine half (PC11): the installed plugin
//! lists `UNLOADED`, its enable still asks for consent and then loads
//! through the real plugin host, and a reinstall unloads the old copy
//! (its handles dropped) and asks again for the new files.

use std::sync::{Arc, Mutex as StdMutex};

use hexe_core::plugin::install::testkit::{zip_of, E};
use hexe_core::plugin::{Capability, PluginHost, PluginRegistry, PluginState};

use super::*;

const ID: &str = "acme.zipped";

fn manifest(caps: &[&str]) -> String {
    let caps: Vec<String> = caps.iter().map(|c| format!("\"{c}\"")).collect();
    format!(
        "[plugin]\nid = \"{ID}\"\nname = \"Acme zipped\"\nversion = \"0.1.0\"\n\
         api = \"1.6\"\nruntime = \"rhai\"\nentry = \"main.rhai\"\ncapabilities = [{}]\n",
        caps.join(", ")
    )
}

const MAIN: &str = "fn inspect(msg) { [] }\n";

struct Rig {
    config: tempfile::TempDir,
    state: tempfile::TempDir,
    host: Arc<StdMutex<PluginHost>>,
    registry: PluginRegistry,
    pk: Packages,
}

impl Rig {
    fn new() -> Self {
        let config = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let registry = PluginRegistry::new();
        let host = Arc::new(StdMutex::new(PluginHost::new(registry.clone())));
        let pk = packages(Some(config.path().join("plugins")), Some(state.path()));
        Self {
            config,
            state,
            host,
            registry,
            pk,
        }
    }

    /// Writes an archive of `entries` and installs it.
    fn install(
        &self,
        entries: &[E],
        overwrite: bool,
    ) -> Result<hexe_core::plugin::install::Installed, PluginsFailure> {
        let archive = self.config.path().join("in.zip");
        std::fs::write(&archive, zip_of(entries)).unwrap();
        install_zip(&self.host, &self.pk, &archive, overwrite)
    }

    fn row(&self) -> PluginRow {
        crate::engine::plugins::rows(&self.host, &self.pk)
            .into_iter()
            .find(|r| r.id == ID)
            .unwrap()
    }

    fn state_of(&self) -> Option<PluginState> {
        self.host.lock().unwrap().state(ID)
    }
}

fn files(caps: &[&str], main: &str) -> Vec<E> {
    vec![
        E::file("plugin.toml", manifest(caps).as_bytes()),
        E::file("main.rhai", main.as_bytes()),
    ]
}

#[test]
fn an_installed_plugin_lists_unloaded_and_its_enable_still_asks() {
    let rig = Rig::new();
    let got = rig.install(&files(&["secrets"], MAIN), false).unwrap();
    assert_eq!(got.id, ID);
    let row = rig.row();
    assert_eq!(row.state, "UNLOADED");
    let pkg = row.pkg.unwrap();
    assert_eq!(pkg.hash, Some(got.hash));
    assert!(pkg.asks(), "installing grants nothing");
    assert!(rig.state_of().is_none(), "installing runs no code");
    assert!(loadable(&rig.pk).is_empty(), "load all skips it: it asks");
    // The consent path is the folder's: an enable that was not answered
    // loads nothing.
    assert!(matches!(
        enable_package(&rig.host, &rig.pk, ID, Some(got.hash), Decision::Answered),
        Err(PackageFailure::Changed(_))
    ));
    assert!(rig.state_of().is_none());
    // Answered: it loads through the real host from the installed bytes.
    enable_package(
        &rig.host,
        &rig.pk,
        ID,
        Some(got.hash),
        Decision::Grant(vec![Capability::Secrets]),
    )
    .unwrap();
    assert_eq!(rig.state_of(), Some(PluginState::Enabled));
    assert_eq!(rig.registry.passive_check_ids().len(), 1);
    assert_eq!(rig.registry.gate(ID, &Capability::Secrets), Ok(()));
}

#[test]
fn a_reinstall_needs_overwrite_unloads_the_old_copy_and_asks_again() {
    let rig = Rig::new();
    let first = rig.install(&files(&["secrets"], MAIN), false).unwrap();
    enable_package(
        &rig.host,
        &rig.pk,
        ID,
        Some(first.hash),
        Decision::Grant(vec![Capability::Secrets]),
    )
    .unwrap();
    set_autoload(&rig.host, &rig.pk, ID, true).unwrap();
    assert_eq!(rig.registry.passive_check_ids().len(), 1);

    // Without overwrite: refused, the running plugin untouched.
    let refused = rig
        .install(&files(&["secrets"], "fn inspect(m) { [] }\n// v2\n"), false)
        .unwrap_err();
    assert!(
        refused.to_string().contains("is already there"),
        "{refused}"
    );
    assert_eq!(rig.state_of(), Some(PluginState::Enabled));

    let second = rig
        .install(&files(&["secrets"], "fn inspect(m) { [] }\n// v2\n"), true)
        .unwrap();
    assert!(second.replaced);
    assert_ne!(second.hash, first.hash);
    // The old copy is gone from the host: every handle dropped (rule 8),
    // its access forgotten.
    assert!(rig.state_of().is_none());
    assert!(rig.registry.passive_check_ids().is_empty());
    assert!(rig.registry.access(ID).is_none());
    // The grant and the autoload pin were for the old files: the new
    // ones ask again and do not autoload.
    let row = rig.row();
    assert_eq!(row.state, "UNLOADED");
    let pkg = row.pkg.unwrap();
    assert_eq!(pkg.hash, Some(second.hash));
    assert!(pkg.asks());
    assert!(!pkg.autoload);
    let (skipped, errors) = autoload(&rig.host, &rig.pk);
    assert_eq!(skipped, [ID]);
    assert!(errors.is_empty());
    assert!(rig.state_of().is_none());
    // Enable with an answer for the new files loads them.
    enable_package(&rig.host, &rig.pk, ID, Some(second.hash), Decision::Without).unwrap();
    assert_eq!(rig.state_of(), Some(PluginState::Enabled));
    assert_eq!(rig.registry.passive_check_ids().len(), 1);
    // Unload drops its handles as for any folder plugin.
    rig.host.lock().unwrap().unload(ID);
    forget(&rig.pk, ID);
    assert!(rig.registry.passive_check_ids().is_empty());
}

#[test]
fn a_refused_archive_changes_nothing_and_says_why() {
    let rig = Rig::new();
    let mut evil = files(&[], MAIN);
    evil.push(E::file("../escape.rhai", b"x"));
    let e = rig.install(&evil, true).unwrap_err().to_string();
    assert!(e.starts_with("Plugin not installed · entry"), "{e}");
    assert!(!rig.config.path().join("escape.rhai").exists());
    let mut listed: Vec<String> = std::fs::read_dir(rig.config.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    listed.sort();
    // Refused before any write: not even the plugins folder was made.
    assert_eq!(listed, ["in.zip"]);
    let _ = &rig.state;
}

#[test]
fn no_plugins_folder_installs_nothing() {
    let registry = PluginRegistry::new();
    let host = StdMutex::new(PluginHost::new(registry));
    let pk = packages(None, None);
    let e = install_zip(&host, &pk, std::path::Path::new("x.zip"), false).unwrap_err();
    assert_eq!(e.to_string(), "Plugin not installed · no plugins folder");
}

#[test]
fn replacing_a_folder_unloads_whatever_plugin_was_loaded_from_it() {
    // The folder named like the new id holds another plugin, loaded.
    let rig = Rig::new();
    let dir = rig.config.path().join("plugins").join(ID);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.toml"),
        manifest(&[]).replace(ID, "other.one"),
    )
    .unwrap();
    std::fs::write(dir.join("main.rhai"), MAIN).unwrap();
    rescan(&rig.pk);
    let hash = crate::engine::plugins::rows(&rig.host, &rig.pk)
        .into_iter()
        .find(|r| r.id == "other.one")
        .and_then(|r| r.pkg?.hash)
        .unwrap();
    enable_package(
        &rig.host,
        &rig.pk,
        "other.one",
        Some(hash),
        Decision::Answered,
    )
    .unwrap();
    assert_eq!(
        rig.host.lock().unwrap().state("other.one"),
        Some(PluginState::Enabled)
    );
    assert!(matches!(
        rig.install(&files(&[], MAIN), false),
        Err(PluginsFailure::Other(_))
    ));
    assert!(rig.host.lock().unwrap().state("other.one").is_some());
    rig.install(&files(&[], MAIN), true).unwrap();
    assert!(rig.host.lock().unwrap().state("other.one").is_none());
    assert!(rig.registry.passive_check_ids().is_empty());
    assert_eq!(rig.row().state, "UNLOADED");
}
