//! The shipped directory plugin example (`docs/examples/plugins/token-echo/`,
//! PC6) reads as a valid manifest, hashes stably, loads from the exact
//! hashed bytes and registers the settings section its manifest declares.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::path::PathBuf;
use std::time::Duration;

use hexe_core::plugin::package::{read_package, scan_dir, Found};
use hexe_core::plugin::rhai_bridge::{load_rhai_with, Budget};
use hexe_core::plugin::{
    Capability, DeclaredField, PluginAccess, PluginHost, PluginMeta, PluginRegistry, PluginState,
};

fn example() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/plugins/token-echo")
}

#[test]
fn the_example_folder_is_a_valid_manifest_plugin() {
    let pkg = read_package(&example(), "token-echo").unwrap();
    let m = &pkg.manifest;
    assert_eq!(m.id, "example.token-echo");
    assert_eq!(m.capabilities, [Capability::Secrets]);
    assert_eq!(m.api.to_string(), "1.6");
    let fields: Vec<_> = m
        .settings
        .as_ref()
        .unwrap()
        .fields
        .iter()
        .map(|f| f.key.as_str())
        .collect();
    assert_eq!(fields, ["token", "min_length"]);
    // Read twice: the same hash.
    let again = read_package(&example(), "token-echo").unwrap();
    assert_eq!(pkg.hash, again.hash);
    // The examples folder lists it as a directory plugin, never invalid.
    let scan = scan_dir(&example().join(".."));
    assert!(scan.folders.iter().any(|f| matches!(
        f,
        Found::Package(p) if p.manifest.id == "example.token-echo"
    )));
    assert!(!scan
        .folders
        .iter()
        .any(|f| matches!(f, Found::Invalid { .. })));
}

/// The limits of a user's script with time to spare: these tests are about
/// something else, and wall time is the one limit a busy machine can trip.
fn unhurried() -> Budget {
    Budget {
        max_time: Duration::from_secs(20),
        ..Budget::default()
    }
}

fn load(granted: Vec<Capability>) -> (PluginRegistry, PluginHost) {
    let pkg = read_package(&example(), "token-echo").unwrap();
    let m = pkg.manifest.clone();
    let meta = PluginMeta {
        id: m.id.clone(),
        name: m.name.clone(),
        version: m.version.clone(),
        api_version: m.api,
        description: m.description.clone(),
    };
    let plugin = load_rhai_with(
        meta,
        pkg.entry_source().unwrap(),
        unhurried(),
        m.settings.clone(),
    )
    .unwrap();
    let registry = PluginRegistry::new();
    registry.set_access(
        &m.id,
        PluginAccess::manifest(
            m.capabilities.clone(),
            granted,
            m.settings.as_ref().map(DeclaredField::all),
            Vec::new(),
        ),
    );
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).unwrap();
    (registry, host)
}

#[test]
fn the_example_loads_with_its_manifest_section() {
    let (registry, host) = load(Vec::new());
    assert_eq!(host.state("example.token-echo"), Some(PluginState::Enabled));
    let s = registry.registered_settings();
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].section.title, "Token echo");
    assert_eq!(s[0].key, "example-token-echo");
}

/// PC7: the shipped Oracle provider example reads, loads and, granted,
/// lists its one provider; ungranted it lists none and Oracle says why.
#[test]
fn the_oracle_provider_example_registers_only_when_granted() {
    let dir = example().join("../line-oast");
    let pkg = read_package(&dir, "line-oast").unwrap();
    let m = pkg.manifest.clone();
    assert_eq!(m.api.to_string(), "1.7");
    assert_eq!(
        m.capabilities,
        [
            Capability::OracleProvider,
            Capability::Net("127.0.0.1".to_owned())
        ]
    );
    let names: Vec<String> = m.oracle.iter().map(|o| o.name.clone()).collect();
    assert_eq!(names, ["line"]);
    for granted in [true, false] {
        let meta = PluginMeta {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            api_version: m.api,
            description: m.description.clone(),
        };
        let plugin = load_rhai_with(
            meta,
            pkg.entry_source().unwrap(),
            unhurried(),
            m.settings.clone(),
        )
        .unwrap();
        let registry = PluginRegistry::new();
        registry.set_access(
            &m.id,
            PluginAccess::manifest(
                m.capabilities.clone(),
                if granted {
                    m.capabilities.clone()
                } else {
                    Vec::new()
                },
                m.settings.as_ref().map(DeclaredField::all),
                names.clone(),
            ),
        );
        let mut host = PluginHost::new(registry.clone());
        host.load(plugin).unwrap();
        assert_eq!(host.state(&m.id), Some(PluginState::Enabled));
        let listed = registry.oracle_providers();
        if granted {
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].backend_value(), "plugin:example.line-oast/line");
        } else {
            assert!(listed.is_empty());
            assert_eq!(
                registry.oracle_unavailable(&m.id, "line").unwrap(),
                "provider refused · needs oracle.provider · not granted"
            );
        }
    }
}
