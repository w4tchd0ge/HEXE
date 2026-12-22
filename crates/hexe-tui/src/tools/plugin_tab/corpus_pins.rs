//! PC1: how the views of the frozen plugin corpus are drawn.
//!
//! **These snapshots are the drawn half of the Phase PC compatibility
//! oracle** (`docs/arch/plugin-contributions.md` §9, §12 risk 1; the core
//! half is `crates/hexe-core/tests/plugin_corpus.rs`). Every corpus plugin
//! that has a view (today `header-tally.rhai`) and the native demo's view
//! are loaded for real, fed the frozen fixture traffic, shown in their tab,
//! and the **tab alone** is drawn into an 80x24 and a 120x40 area under
//! the lens shell: hexe's rail, context line and status line are
//! not in them. They were taken before Phase PC changed anything.
//!
//! The rule (also in the corpus `README.md`): the core pins and the corpus
//! are the hard freeze. These snapshots may change only in a commit whose
//! one purpose is hexe's own look (a UI-overhaul package, or the WP-18 look
//! items in a commit of their own), and only in frames, glyphs and
//! spacing, never in a plugin's text, rows, order, actions or state. A
//! commit that adds or changes a plugin API surface never changes one.
//! New looks get new plugins with new snapshots.
//!
//! The scripts and the fixture are read from the one corpus in
//! `crates/hexe-core/tests/plugin_corpus/` (frozen and hashed there);
//! nothing is copied here. The script is loaded as plugin API **1.2
//! exactly**, never `API_VERSION`.

use std::sync::Arc;
use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::plugin::demo::demo_plugin;
use hexe_core::plugin::rhai_bridge::{load_rhai, Budget};
use hexe_core::plugin::view::config_key;
use hexe_core::plugin::{
    ApiVersion, ObservedExchange, Plugin, PluginContext, PluginHost, PluginMeta, PluginRegistry,
    Source,
};

use crate::action::Action;
use crate::engine::plugin_views::{ViewRow, ViewUpdate, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::hit::HitMap;
use crate::testkit::App;
use crate::tools::tab::{TabId, TabKey};
use crate::tools::ToolView;

/// The frozen fixture (data only), from the one corpus.
mod fixture {
    #![allow(dead_code)]
    include!("../../../../hexe-core/tests/plugin_corpus/fixture.rs");
}

/// The corpus script with a view.
pub(crate) const HEADER_TALLY: &str =
    include_str!("../../../../hexe-core/tests/plugin_corpus/header-tally.rhai");

/// The corpus script `source`, loaded under `script.<stem>` as the API it
/// was written against (as `plugin_corpus.rs` loads it): 1.2, or 1.9 for
/// a `-v2` entry (ST6.3, the `rows` pane).
pub(crate) fn script(stem: &str, source: &str) -> Arc<dyn Plugin> {
    let meta = PluginMeta {
        id: format!("script.{stem}"),
        name: stem.to_owned(),
        version: "1".to_owned(),
        api_version: if stem.ends_with("-v2") {
            ApiVersion::new(1, 9)
        } else {
            ApiVersion::new(1, 2)
        },
        description: String::new(),
    };
    let budget = Budget {
        // Wall time is the one limit a busy machine can trip.
        max_time: Duration::from_secs(60),
        ..Budget::default()
    };
    load_rhai(meta, source, budget).expect("the corpus script loads")
}

/// The test-only corpus script that runs into hexe's limits: its view
/// `over` returns a model over the caps.
pub(crate) const LIMITS: &str =
    include_str!("../../../../hexe-core/tests/plugin_corpus/limits.rhai");

/// The API 1.9 corpus entry with keyed rows, entities and row actions.
pub(crate) const ROWS_V2: &str =
    include_str!("../../../../hexe-core/tests/plugin_corpus/rows-v2.rhai");

/// The API 1.9 corpus entry that asks past every `rows` cap.
pub(crate) const LIMITS_V2: &str =
    include_str!("../../../../hexe-core/tests/plugin_corpus/limits-v2.rhai");

/// [`shown_view`] for a plugin with one view.
fn shown(w: u16, h: u16, plugin: Arc<dyn Plugin>) -> (App, TabId) {
    shown_view(w, h, plugin, None)
}

/// An app at `w`x`h` showing the tab of `plugin`'s view `named` (its one
/// view when `None`) after the
/// fixture traffic, and that tab: the plugin is loaded alone into a real
/// host, fed every exchange the way `plugin_corpus.rs` feeds it, and what
/// its registry then says (the declared view, its model) reaches the tab
/// as the engine's notices do.
fn shown_view(w: u16, h: u16, plugin: Arc<dyn Plugin>, named: Option<&str>) -> (App, TabId) {
    let mut app = App::sized(w, h);
    app.lens();
    let tab = load_view(&mut app, plugin, named);
    (app, tab)
}

/// Loads `plugin` into a real host, feeds it the fixture traffic and
/// shows the tab of its view `named` (its one view when `None`) with
/// that view's model in `app` (ST6: the tree pins and the
/// `tree__plugin__*` captures draw the same views as the cell pins).
pub(crate) fn load_view(app: &mut App, plugin: Arc<dyn Plugin>, named: Option<&str>) -> TabId {
    let id = plugin.meta().id;
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).expect("the corpus plugin registers");
    let cx = PluginContext::new(Source::Proxy);
    for (_, request, response) in fixture::EXCHANGES {
        let request = HttpMessage::request(request.to_vec());
        let response = HttpMessage::response(response.to_vec());
        registry.on_request(&request, &cx);
        registry.on_response(&request, &response, &cx);
        registry.passive_findings(
            &ObservedExchange {
                request: &request,
                response: Some(&response),
                source: Source::Proxy,
            },
            &cx,
        );
    }
    let views = registry.views();
    let registered = match named {
        Some(name) => views
            .iter()
            .find(|v| v.spec.id.as_str() == name)
            .expect("the named view is registered"),
        None => {
            assert_eq!(views.len(), 1, "{id} has one view");
            &views[0]
        }
    };
    let view = registered.spec.id.clone();
    let model = registry.view_model(&id, &view).expect("the view's model");

    app.notice(EngineNotice::PluginViews(Box::new(ViewsUpdate {
        views: views
            .iter()
            .map(|v| ViewRow {
                plugin: id.clone(),
                view: v.spec.id.as_str().to_owned(),
                key: config_key(&id, v.spec.id.as_str()).expect("a config key"),
                spec: v.spec.clone(),
                fault: None,
                generation: v.generation,
            })
            .collect(),
        refused: Vec::new(),
    })));
    let tab = app
        .state
        .tools
        .by_key(&TabKey::plugin(&id, view.as_str()).expect("a tab key"))
        .expect("the view has a tab");
    app.act(Action::SelectTab(tab));
    app.settle();
    app.notice(EngineNotice::PluginView {
        plugin: id,
        view: view.as_str().to_owned(),
        request: None,
        model: ViewUpdate::Model(Arc::new(model)),
    });
    app.settle();
    tab
}

/// The plugin tab `id` alone, drawn into the app's `w`x`h` as the app
/// draws its active tool (focus shown, the size level of that width), as
/// text.
fn tab_alone(app: &App, id: TabId) -> String {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    let (w, h) = app.size();
    let mut cx = app.state.render_cx(true);
    cx.level = crate::shell::levels::Level::of(w);
    let tab = app.state.plugin_tab(id).expect("a plugin tab");
    let mut term = Terminal::new(TestBackend::new(w, h)).expect("a test terminal");
    term.draw(|f| {
        let mut hits = HitMap::new();
        tab.render(id, f.area(), f, &mut hits, &cx);
    })
    .expect("drawn");
    crate::testkit::style::plain_text(term.backend().buffer())
}

/// Snapshots the tab alone as `corpus_tab_<name>_<w>x<h>`.
macro_rules! assert_tab {
    ($shown:expr, $name:expr) => {{
        let (app, id) = $shown;
        let (w, h) = app.size();
        insta::assert_snapshot!(
            format!("corpus_tab_{}_{}x{}", $name, w, h),
            tab_alone(&app, id)
        );
    }};
}

pub(super) fn header_tally(w: u16, h: u16) -> (App, TabId) {
    shown(w, h, script("header-tally", HEADER_TALLY))
}

pub(super) fn native_demo(w: u16, h: u16) -> (App, TabId) {
    shown(w, h, demo_plugin())
}

pub(super) fn limits(w: u16, h: u16) -> (App, TabId) {
    shown_view(w, h, script("limits", LIMITS), Some("over"))
}

pub(super) fn rows_v2(w: u16, h: u16) -> (App, TabId) {
    shown(w, h, script("rows-v2", ROWS_V2))
}

pub(super) fn limits_v2(w: u16, h: u16, view: &str) -> (App, TabId) {
    shown_view(w, h, script("limits-v2", LIMITS_V2), Some(view))
}

/// The corpus scripts whose views are snapshotted below.
const WITH_VIEWS: &[&str] = &["header-tally", "limits", "rows-v2", "limits-v2"];

/// Every corpus script that registers a view is snapshotted here: a new
/// corpus entry with a view cannot be added without its snapshots.
#[test]
fn every_corpus_script_with_a_view_is_snapshotted() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../hexe-core/tests/plugin_corpus");
    let mut scripts = 0;
    for entry in std::fs::read_dir(&dir).expect("the corpus folder") {
        let path = entry.expect("a corpus entry").path();
        if path.extension().is_none_or(|x| x != "rhai") {
            continue;
        }
        scripts += 1;
        let stem = path.file_stem().and_then(|s| s.to_str()).expect("a name");
        let source = std::fs::read_to_string(&path).expect("a script");
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(script(stem, &source)).expect("it registers");
        assert_eq!(
            !registry.views().is_empty(),
            WITH_VIEWS.contains(&stem),
            "{stem}.rhai: a corpus script with a view needs its snapshots here"
        );
    }
    assert!(scripts >= 10, "the corpus has its scripts: {scripts}");
}

// ---- header-tally.rhai: view `tally` ------------------------------------------

#[test]
fn header_tally_lens_80x24() {
    let (app, id) = header_tally(80, 24);
    let screen = tab_alone(&app, id);
    assert!(screen.contains("content-security-policy"), "{screen}");
    // The tab alone: none of hexe's own chrome (the status line's).
    assert!(!screen.contains("Intercept"), "{screen}");
    assert_tab!((app, id), "header_tally_lens");
}

#[test]
fn header_tally_lens_120x40() {
    assert_tab!(header_tally(120, 40), "header_tally_lens");
}

// ---- the native demo: view `hosts` --------------------------------------------

#[test]
fn native_demo_lens_80x24() {
    let (app, id) = native_demo(80, 24);
    let screen = tab_alone(&app, id);
    assert!(screen.contains("api.shop.test:8443"), "{screen}");
    assert!(!screen.contains("Intercept"), "{screen}");
    assert_tab!((app, id), "native_demo_lens");
}

#[test]
fn native_demo_lens_120x40() {
    assert_tab!(native_demo(120, 40), "native_demo_lens");
}

// ---- limits.rhai: view `over`, a model cut to the caps -------------------------

#[test]
fn limits_lens_80x24() {
    let (app, id) = limits(80, 24);
    let screen = tab_alone(&app, id);
    // The rows were cut at the cap.
    assert!(screen.contains("5000"), "{screen}");
    assert!(!screen.contains("Intercept"), "{screen}");
    assert_tab!((app, id), "limits_lens");
}

#[test]
fn limits_lens_120x40() {
    assert_tab!(limits(120, 40), "limits_lens");
}

// ---- rows-v2.rhai (API 1.9): view `hosts`, keyed rows -------------------------

#[test]
fn rows_v2_lens_80x24() {
    let (app, id) = rows_v2(80, 24);
    let screen = tab_alone(&app, id);
    assert!(screen.contains("a.example"), "{screen}");
    assert_tab!((app, id), "rows_v2_lens");
}

#[test]
fn rows_v2_lens_120x40() {
    assert_tab!(rows_v2(120, 40), "rows_v2_lens");
}

// ---- limits-v2.rhai (API 1.9): `rows` panes past the caps ---------------------

#[test]
fn limits_v2_keys_lens_80x24() {
    let (app, id) = limits_v2(80, 24, "keys");
    let screen = tab_alone(&app, id);
    // HEXE says what it fixed.
    assert!(screen.contains("without a usable key"), "{screen}");
    assert_tab!((app, id), "limits_v2_keys_lens");
}

#[test]
fn limits_v2_over_lens_80x24() {
    let (app, id) = limits_v2(80, 24, "over");
    let screen = tab_alone(&app, id);
    assert!(screen.contains("5000"), "{screen}");
    assert_tab!((app, id), "limits_v2_over_lens");
}
