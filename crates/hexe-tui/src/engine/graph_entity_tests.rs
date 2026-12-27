//! The world read API through the engine (EG5): every `entity_*` call
//! answers off the UI thread with one `EngineNotice::Entity`; counts stay
//! bounded over a large store; a loaded plugin's pivot rows reach the
//! answer (EG6) and route back to it.

use hexe_core::graph::view::{EntityRef, GroupKind, Tracked, ViewKind};
use hexe_core::graph::{EdgeKind, NodeId};
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::*;
use crate::testkit::engine::RealEngine;

fn entry(target: &str) -> NewEntry {
    let req = format!("GET {target} HTTP/1.1\r\nHost: shop.example\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "shop.example", 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
    )
}

async fn ask(rig: &mut RealEngine, req: RequestId) -> EntityReply {
    let notice = rig
        .wait_for(
            "entity reply",
            |n| matches!(n, EngineNotice::Entity { request, .. } if *request == req),
        )
        .await;
    let EngineNotice::Entity { result, .. } = notice else {
        unreachable!()
    };
    result.expect("an answer")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn entity_calls_answer_off_thread_from_the_world() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let ids = handle
        .history()
        .unwrap()
        .insert(vec![entry("/a?id=1"), entry("/b?id=2")])
        .await
        .unwrap();
    let host = EntityRef::from_node(NodeId::Host("shop.example".into()));

    // The world takes the rows in its own time; ask until it holds them.
    let mut held = None;
    for _ in 0..crate::testkit::engine::polls(50) {
        let req = handle.graph().entity_focus(host.clone());
        let EntityReply::Focus(f) = ask(&mut rig, req).await else {
            panic!("expected Focus")
        };
        let v = &f.view;
        // The endpoint facet fills in apart from the observed count (a
        // load flake, coordinator 2026-12-13): wait for both.
        if v.tracked == Tracked::Entity
            && v.observed.as_ref().is_some_and(|o| o.1.value() == 2)
            && f.facets.endpoints.value() >= 2
        {
            held = Some(f);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let focus = held.expect("the world holds the host and its two endpoints within 5 s");
    assert_eq!(focus.view.kind, ViewKind::Host);
    let to = focus
        .neighbors
        .groups
        .iter()
        .find(|g| g.kind == GroupKind::Edge(EdgeKind::RequestTo))
        .expect("requests");
    assert_eq!(to.nodes.len(), 2);
    assert!(focus.facets.endpoints.value() >= 2);

    let req = handle.graph().entity_pivots(host.clone());
    let EntityReply::Pivots { pivots, .. } = ask(&mut rig, req).await else {
        panic!("expected Pivots")
    };
    assert_eq!(pivots[0].label, "→ requests to shop.example");

    let req = handle.graph().entity_card(host.clone());
    let EntityReply::Card { card, .. } = ask(&mut rig, req).await else {
        panic!("expected Card")
    };
    assert_eq!(card.title, "shop.example");

    let req = handle.graph().entity_roots();
    let EntityReply::Roots { nodes, .. } = ask(&mut rig, req).await else {
        panic!("expected Roots")
    };
    assert!(nodes.iter().any(|n| n.label == "shop.example"));

    let req = handle.graph().entity_enrich(ids[1].id);
    let EntityReply::Enrich { enrichment, .. } = ask(&mut rig, req).await else {
        panic!("expected Enrich")
    };
    assert!(enrichment.is_some());
    rig.shutdown(std::time::Duration::from_secs(2)).await;
}

/// A pivot on a param name in 400 rows never scans the store: its count
/// comes back capped (`N+`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivots_over_a_large_store_stay_bounded_off_thread() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let entries: Vec<NewEntry> = (0..400).map(|i| entry(&format!("/p?id={i}"))).collect();
    handle.history().unwrap().insert(entries).await.unwrap();
    let req = handle
        .graph()
        .entity_pivots(EntityRef::Node(NodeId::ParamName("id".to_owned())));
    let EntityReply::Pivots { pivots, .. } = ask(&mut rig, req).await else {
        panic!("expected Pivots")
    };
    let related = pivots
        .iter()
        .find_map(|p| p.count)
        .expect("a counted pivot");
    assert!(related.is_capped(), "count should be bounded: {related:?}");
    rig.shutdown(std::time::Duration::from_secs(2)).await;
}

/// The example graph plugin (EG6), the file the integration test builds.
// Also loaded by the plugin runtime's own tests (`graph_plugins`), whose
// module is private to them: each test module compiles its own copy.
#[allow(clippy::duplicate_mod)]
#[path = "../../tests/graph_plugin/example.rs"]
mod example;

/// EG5 (EG6 acceptance): a loaded plugin's pivot row reaches the pivot
/// popup of a host carrying its component (every reader asks the world
/// task's live providers, the plugins' adapter included), and choosing it
/// routes through `PivotAction::Plugin` back to the plugin, whose notice
/// shows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plugin_pivot_reaches_the_popup_and_runs_through_its_plugin() {
    use hexe_core::findings::{Asset, FindingDraft};
    use hexe_core::graph::world::DurableKey;
    use hexe_core::graph::PivotAction;

    use crate::action::Action;
    use crate::testkit::App;

    const KEY: &str = "host:ip:192.0.2.10";
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    handle
        .inner
        .plugins
        .host()
        .lock()
        .unwrap()
        .load(std::sync::Arc::new(example::RiskPlugin))
        .unwrap();
    let req = "GET /a HTTP/1.1\r\nHost: 192.0.2.10\r\n\r\n";
    handle
        .history()
        .unwrap()
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "192.0.2.10", 443),
            HttpMessage::request(req.as_bytes().to_vec()),
            Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
        )])
        .await
        .unwrap();
    let mut draft = FindingDraft::titled("Reflected XSS");
    draft.assets = vec![Asset::host("192.0.2.10")];
    handle
        .inner
        .findings
        .clone()
        .unwrap()
        .create(draft, Vec::new())
        .await
        .unwrap();
    // The plugin's system gives the host its component in its own time.
    let world = handle.inner.world.shared();
    let key: DurableKey = KEY.parse().unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    while world.read(|w, _| {
        w.lookup_durable(&key)
            .and_then(|id| w.get_dyn(id, example::RISK))
            .is_none()
    }) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no risk on the host"
        );
        app.pump(&mut rig, std::time::Duration::from_millis(20))
            .await;
    }

    // The engine's answer lists the plugin's row (the providers it asks
    // are the task's, not the built-ins alone).
    let host = EntityRef::from_node(NodeId::Host("192.0.2.10".into()));
    let req = handle.graph().entity_pivots(host);
    let EntityReply::Pivots { pivots, .. } = ask(&mut rig, req).await else {
        panic!("expected Pivots")
    };
    assert!(
        pivots
            .iter()
            .any(|p| p.label == "Explain risk (low, 1 findings)"),
        "{pivots:?}"
    );

    // The popup in the app: the Graph view's entry list, on the host.
    app.act(Action::SelectTab(crate::tools::ToolId::Target.tab()));
    app.act(Action::Target(crate::action::TargetCmd::ShowGraph));
    app.wait_for_screen(&mut rig, "192.0.2.10").await;
    app.keys("alt+m");
    app.wait_for_screen(&mut rig, "Explain risk (low, 1 findings)")
        .await;
    let run = match &app.state.overlay {
        Some(crate::app::Overlay::Menu(m)) => m.entries().iter().find_map(|e| match e {
            crate::menu::Entry::Item(i) if i.label.contains("Explain risk") => {
                Some(i.action.clone())
            }
            _ => None,
        }),
        _ => None,
    }
    .expect("the plugin's row in the popup");
    let Action::Pivot(pivot) = &run else {
        panic!("{run:?}")
    };
    assert!(
        matches!(
            pivot.as_ref(),
            PivotAction::Plugin { plugin, item, entity_key }
                if plugin == example::ID && item == "explain" && entity_key == KEY
        ),
        "{pivot:?}"
    );
    // Choosing it (the row under the first pivot, then Enter) runs the
    // plugin's own effect.
    app.keys("down");
    assert_eq!(
        match &app.state.overlay {
            Some(crate::app::Overlay::Menu(m)) => m.selected_action(),
            _ => None,
        },
        Some(run)
    );
    app.keys("enter");
    app.settle();
    assert_eq!(
        app.state.toast.as_ref().map(|t| t.text.as_str()),
        Some("Risk of host:ip:192.0.2.10: counted from its findings"),
        "{}",
        app.screen()
    );
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

/// QA-EG5-3: a hostile `Server` header (ESC + U+202E) goes feed → world →
/// card and Apprentice digest with its bytes intact, so every surface shows
/// `\x1b[2J` and `\u{202e}` as visible escapes and no raw control or bidi
/// character survives (never a bare `[2J` that reads like literal text).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hostile_server_header_reaches_card_and_digest_as_visible_escapes() {
    use crate::tools::target::card::{build, LandCx, Line};
    use hexe_core::apprentice::tools::{ApprenticeTools, GetEntityArgs};
    use hexe_core::graph::view::EntityFact;

    let raw = |s: &str| {
        s.chars()
            .any(|c| c.is_control() || hexe_core::http::display::is_hidden_char(c))
    };
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let req = b"GET /t HTTP/1.1\r\nHost: shop.example\r\n\r\n".to_vec();
    let resp = "HTTP/1.1 200 OK\r\nServer: nginx/1.24.0\x1b[2J\u{202e}evil\r\n\r\n";
    handle
        .history()
        .unwrap()
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "shop.example", 443),
            HttpMessage::request(req),
            Some(HttpMessage::response(resp.as_bytes().to_vec())),
        )])
        .await
        .unwrap();
    let want = "nginx 1.24.0\\x1b[2J\\u{202e}evil";
    for node in [
        NodeId::Host("shop.example".into()),
        NodeId::Service {
            host: "shop.example".into(),
            port: 443,
        },
    ] {
        let entity = EntityRef::from_node(node);
        // The world takes the row in its own time; ask until Tech is there.
        let mut card = None;
        for _ in 0..crate::testkit::engine::polls(50) {
            let req = handle.graph().entity_card(entity.clone());
            let EntityReply::Card { card: c, .. } = ask(&mut rig, req).await else {
                panic!("expected Card")
            };
            if c.facts().any(|f| matches!(f, EntityFact::Tech(_))) {
                card = Some(c);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let card = card.expect("the card shows the Tech fact");
        let texts: Vec<String> = build(&card, &LandCx::default())
            .lines
            .iter()
            .map(|l| match l {
                Line::Row { segs, .. } => segs.iter().map(|s| s.text.as_str()).collect(),
                Line::Fact { value, .. } => value.clone(),
                Line::Issue { text, .. } => text.clone(),
                Line::Rule { title, crumb, .. } => {
                    format!("{title} {}", crumb.as_deref().unwrap_or_default())
                }
            })
            .collect();
        assert!(
            texts.iter().any(|t| t.contains(want)),
            "{entity}: {texts:?}"
        );
        assert!(!texts.iter().any(|t| raw(t)), "{entity}: {texts:?}");
    }

    let tools = handle.apprentice().build_tools().unwrap();
    let e = tools
        .get_entity(GetEntityArgs {
            node: "host:shop.example".into(),
        })
        .await
        .unwrap();
    assert!(
        e.facts.tech.iter().any(|t| t.contains(want)),
        "{:?}",
        e.facts.tech
    );
    let json = serde_json::to_string(&e).unwrap();
    assert!(
        json.contains(r"nginx 1.24.0\\x1b[2J\\u{202e}evil"),
        "{json}"
    );
    assert!(
        !json.contains('\u{1b}') && !json.contains('\u{202e}'),
        "{json}"
    );
    // Nor serde's JSON escapes of them.
    assert!(
        !json.contains("\\u001b") && !json.contains("\\u202e"),
        "{json}"
    );
    rig.shutdown(std::time::Duration::from_secs(2)).await;
}
