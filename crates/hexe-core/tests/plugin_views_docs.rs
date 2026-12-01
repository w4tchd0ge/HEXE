//! The plugin-author guide's examples work as written (TV5 review,
//! QA-2582): the native example in `docs/PLUGIN_VIEWS.md` compiles against
//! the real API and registers its view, and every shipped example script in
//! `docs/examples/plugins/` loads and registers.

use std::path::PathBuf;

use hexe_core::plugin::rhai_bridge::{load_rhai, Budget};
use hexe_core::plugin::view::{ActionId, PaneModel, ViewEffect, ViewEvent, ViewId};
use hexe_core::plugin::{PluginHost, PluginMeta, PluginRegistry, PluginState, API_VERSION};

/// The guide's native example, verbatim (`native_example_is_the_guides`
/// keeps the two the same).
mod native {
    #![allow(dead_code)]
    include!("plugin_views_docs/native_example.rs");

    pub fn plugin() -> Arc<dyn Plugin> {
        Arc::new(NotesPlugin)
    }
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn native_example_is_the_guides() {
    let guide = std::fs::read_to_string(repo().join("docs/PLUGIN_VIEWS.md")).unwrap();
    let after = guide
        .split_once("## A native example")
        .expect("the guide has its native example")
        .1;
    let block = after
        .split_once("```rust\n")
        .and_then(|(_, rest)| rest.split_once("```\n"))
        .expect("a rust block")
        .0;
    let ours = include_str!("plugin_views_docs/native_example.rs");
    assert_eq!(
        block, ours,
        "docs/PLUGIN_VIEWS.md's native example changed: copy it to \
         crates/hexe-core/tests/plugin_views_docs/native_example.rs"
    );
}

#[test]
fn native_example_registers_and_answers() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(native::plugin()).unwrap();
    assert_eq!(host.state("acme.notes"), Some(PluginState::Enabled));
    assert!(registry.view_refusals().is_empty());
    let views = registry.views();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].spec.title, "Notes");
    let id = ViewId::new("notes").unwrap();
    let model = registry.view_model("acme.notes", &id).unwrap();
    assert!(matches!(&model.panes[0], PaneModel::List { .. }));
    let answer = registry
        .view_event(
            "acme.notes",
            &id,
            ViewEvent::Invoke {
                action: ActionId("greet".to_owned()),
            },
        )
        .unwrap();
    assert!(
        matches!(answer.effects.as_slice(), [ViewEffect::Notify(t)] if t == "hello from alpha")
    );
}

#[test]
fn every_shipped_example_script_loads_and_registers() {
    let dir = repo().join("docs/examples/plugins");
    let mut scripts: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "rhai"))
        .collect();
    scripts.sort();
    assert!(scripts.len() >= 5, "{scripts:?}");
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    for path in &scripts {
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let source = std::fs::read_to_string(path).unwrap();
        let meta = PluginMeta {
            id: format!("script.{stem}"),
            name: stem.to_owned(),
            version: "-".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        };
        let plugin = load_rhai(meta, &source, Budget::default())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        host.load(plugin)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(
            host.state(&format!("script.{stem}")),
            Some(PluginState::Enabled),
            "{}",
            path.display()
        );
    }
    assert!(registry.view_refusals().is_empty());
    assert_eq!(host.poll_faults(), 0);
}
