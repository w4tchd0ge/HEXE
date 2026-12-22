//! Plugin tabs (ST6.1): the views of the frozen plugin corpus, loaded for
//! real and fed the corpus fixture traffic as their cell pins are
//! (`tools/plugin_tab/corpus_pins.rs`), drawn in the whole window. Each
//! scenario also writes its tree (`tree__plugin__<corpus>.txt`).

use hexe_core::plugin::demo::demo_plugin;

use super::{sc_at, Scenario};
use crate::testkit::App;
use crate::tools::plugin_tab::corpus_pins::{
    load_view, script, HEADER_TALLY, LIMITS, LIMITS_V2, ROWS_V2,
};

/// The sizes the corpus cell pins are taken at.
const SIZES: &[(u16, u16)] = &[(80, 24), (120, 40)];

fn header_tally(app: &mut App) {
    load_view(app, script("header-tally", HEADER_TALLY), None);
}

fn native_demo(app: &mut App) {
    load_view(app, demo_plugin(), None);
}

fn limits(app: &mut App) {
    load_view(app, script("limits", LIMITS), Some("over"));
}

/// API 1.9 (ST6.5): keyed rows with entities and row actions.
fn rows_v2(app: &mut App) {
    load_view(app, script("rows-v2", ROWS_V2), None);
}

/// API 1.9 (ST6.5): what HEXE fixes in a `Rows` pane.
fn limits_v2(app: &mut App) {
    load_view(app, script("limits-v2", LIMITS_V2), Some("keys"));
}

/// The plugin tab scenarios.
pub fn scenarios() -> Vec<Scenario> {
    vec![
        sc_at(
            "plugin",
            "header-tally",
            "plugin tab (corpus)",
            header_tally,
            SIZES,
        ),
        sc_at(
            "plugin",
            "native-demo",
            "plugin tab (corpus)",
            native_demo,
            SIZES,
        ),
        sc_at("plugin", "limits", "plugin tab (corpus)", limits, SIZES),
        sc_at("plugin", "rows-v2", "plugin tab (corpus)", rows_v2, SIZES),
        sc_at(
            "plugin",
            "limits-v2",
            "plugin tab (corpus)",
            limits_v2,
            SIZES,
        ),
    ]
}
