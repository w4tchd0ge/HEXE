//! The other lenses and tools: Map, Findings, Jobs (tools and scans),
//! Signals (Oracle, Canary), Settings, Extensions and the Apprentice.

use super::shell::{traffic, use_state};
use super::{sc, skip, Scenario, Skipped};
use crate::action::Action;
use crate::action::ApprenticeCmd;
use crate::engine::apprentice::ApprenticeSnapshot;
use crate::shell::lens::{Lens, LensView};
use crate::testkit::App;
use crate::tools::target::Target;
use crate::tools::ToolId;
use hexe_core::apprentice::Tier;
use hexe_core::graph::{Card, CardRow, Count, FactKind, FactValue, NodeId, Section, SectionKind};

fn map_empty(app: &mut App) {
    app.act(LensView::Surface.action());
}

fn map_surface(app: &mut App) {
    app.install(Box::new(crate::tools::target::surface::tests::mock_target()));
    app.act(LensView::Surface.action());
}

/// The host card of `shop.acme.test`, as the engine's graph answers it.
fn host_card() -> Card {
    let fact = |kind, v: &str| CardRow::Fact {
        kind,
        value: FactValue::Text(v.to_owned()),
        warn: false,
    };
    let svc = |port: u16, label: &str, detail: &str| CardRow::Node {
        node: NodeId::Service {
            host: "shop.acme.test".into(),
            port,
        },
        label: label.into(),
        detail: detail.into(),
        note: None,
    };
    Card {
        node: NodeId::Host("shop.acme.test".into()),
        sections: vec![
            Section {
                kind: SectionKind::Facts,
                total: None,
                rows: vec![
                    fact(FactKind::Address, "192.0.2.10"),
                    fact(FactKind::Names, "shop.acme.test certificate"),
                    fact(FactKind::Os, "Linux 5.0 - 6.2  nmap guess · 95%"),
                    fact(FactKind::Scope, "rule *.acme.test"),
                ],
                more: None,
            },
            Section {
                kind: SectionKind::Services,
                total: Some(Count::Exact(4)),
                rows: vec![
                    svc(22, "22 ssh", "OpenSSH 9.7p1"),
                    svc(80, "80 http", "nginx"),
                    svc(443, "443 https", "nginx 1.24.0"),
                    svc(8080, "8080 http", "Jetty 11"),
                ],
                more: None,
            },
        ],
    }
}

fn map_card(app: &mut App) {
    map_surface(app);
    app.act(Action::Confirm);
    let target = app.state.tools[ToolId::Target.index()]
        .as_any_mut()
        .and_then(|t| t.downcast_mut::<Target>());
    if let Some(t) = target {
        t.card_land_for_test(host_card());
    }
    app.state.dirty = true;
    app.settle();
}

fn map_menu(app: &mut App) {
    map_surface(app);
    app.act(Action::ScrollDown);
    app.act(Action::ContextMenu);
}

fn map_scope(app: &mut App) {
    app.install(Box::new(crate::tools::target::surface::tests::mock_target()));
    app.act(LensView::Scope.action());
}

fn map_creds(app: &mut App) {
    app.act(LensView::Creds.action());
}

fn findings_empty(app: &mut App) {
    app.act(Lens::Findings.go_action());
}

fn findings_detail(app: &mut App) {
    use_state(app, crate::tools::findings::tests::evidence_state(false));
    app.act(Lens::Findings.go_action());
}

fn findings_list(app: &mut App) {
    app.install(Box::new(crate::tools::findings::tests::sample_loaded()));
    app.act(Lens::Findings.go_action());
}

fn jobs_empty(app: &mut App) {
    app.act(LensView::Tools.action());
}

fn scans_empty(app: &mut App) {
    app.act(LensView::Scans.action());
}

fn scans_populated(app: &mut App) {
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    app.act(LensView::Scans.action());
}

fn scans_tasks(app: &mut App) {
    app.install(Box::new(crate::tools::scanner::q5_tests::q5_tool()));
    app.act(LensView::Scans.action());
}

fn oracle_off(app: &mut App) {
    app.act(LensView::Oracle.action());
}

fn oracle_detail(app: &mut App) {
    let (w, h) = app.size();
    *app = crate::tools::oracle::tests::http_detail_app(w, h);
    app.lens();
    app.act(LensView::Oracle.action());
}

fn canary_empty(app: &mut App) {
    app.act(LensView::Canary.action());
}

/// The one-line field dialog (new label, rename, add a chain, pair): a
/// bare `TextInput` under the dialog, which no scenario opened before.
fn canary_field(app: &mut App) {
    app.act(LensView::Canary.action());
    app.act(Action::Canary(
        crate::tools::canary::actions::CanaryCmd::New,
    ));
}

fn settings(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Settings.tab()));
}

fn settings_section(app: &mut App) {
    settings(app);
    for _ in 0..4 {
        app.act(Action::ScrollDown);
    }
    app.act(Action::FocusNext);
}

fn extensions(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
}

fn apprentice_window(app: &mut App) {
    traffic(app);
    app.act(Action::Apprentice(ApprenticeCmd::Toggle));
}

/// The Apprentice server running at Tier 1 with one client, no handoffs.
fn apprentice_running(app: &mut App) {
    let snap = ApprenticeSnapshot {
        running: true,
        tier: Tier::ReadOnly,
        addr: Some(std::net::SocketAddr::from(([127, 0, 0, 1], 8072))),
        clients: 1,
        ..ApprenticeSnapshot::default()
    };
    traffic(app);
    app.state.set_apprentice_snapshot(snap);
    app.state.toast = None;
    app.act(Action::Apprentice(ApprenticeCmd::Toggle));
}

fn apprentice_lens(app: &mut App) {
    app.act(Lens::Apprentice.go_action());
}

fn apprentice_activity(app: &mut App) {
    app.act(LensView::Activity.action());
}

fn apprentice_cage(app: &mut App) {
    app.act(LensView::Cage.action());
}

pub fn scenarios() -> Vec<Scenario> {
    vec![
        sc("map", "empty", "map-surface", map_empty),
        sc("map", "surface", "map-surface", map_surface),
        sc("map", "node-card", "map-card", map_card),
        sc("map", "row-menu", "map-menu", map_menu),
        sc("map", "scope", "map-scope", map_scope),
        sc("map", "creds", "map-creds", map_creds),
        sc("findings", "empty", "findings", findings_empty),
        sc("findings", "list", "findings", findings_list),
        sc("findings", "detail-evidence", "findings", findings_detail),
        sc("jobs", "tools-empty", "jobs", jobs_empty),
        sc("jobs", "scans-empty", "scans", scans_empty),
        sc("jobs", "scans-issues", "scans", scans_populated),
        sc("jobs", "scans-tasks", "scans, scans-menu", scans_tasks),
        sc("signals", "oracle-off", "signals-oracle", oracle_off),
        sc(
            "signals",
            "oracle-interaction",
            "signals-oracle",
            oracle_detail,
        ),
        sc("signals", "canary-empty", "signals-canary", canary_empty),
        sc(
            "signals",
            "canary-field-dialog",
            "signals-canary",
            canary_field,
        ),
        sc("settings", "sections", "settings", settings),
        sc("settings", "section-focused", "settings", settings_section),
        sc("extensions", "list", "extensions", extensions),
        sc("apprentice", "window", "ovl-apprentice", apprentice_window),
        sc(
            "apprentice",
            "window-running",
            "ovl-apprentice",
            apprentice_running,
        ),
        sc(
            "apprentice",
            "lens-inbox",
            "apprentice-lens",
            apprentice_lens,
        ),
        sc(
            "apprentice",
            "lens-activity",
            "apprentice-lens",
            apprentice_activity,
        ),
        sc(
            "apprentice",
            "lens-cage",
            "apprentice-lens",
            apprentice_cage,
        ),
    ]
}

pub fn skipped() -> Vec<Skipped> {
    vec![
        skip(
            "signals",
            "canary-populated",
            "signals-canary",
            "Canary reads the engine's CanaryEngine snapshot; its populated fixture is private to the canary tests",
        ),
        skip(
            "jobs",
            "browser",
            "jobs-browser",
            "the managed browser needs a Chromium process",
        ),
        skip(
            "render",
            "image",
            "render-view",
            "pictures need a graphics protocol and the render worker; text captures cannot show them",
        ),
    ]
}
