//! Tests of `canary.watchlist` and `canary.sighting` (BX7, `hexglass.md`
//! §10.4, §10.5): the watchlist and its generation, a sighting recorded,
//! folded, linked to its page, an unknown id counted and never stored, out
//! of scope and every bad body refused, nothing sent to the target.

#![allow(clippy::unwrap_used)]

use std::time::{Duration, SystemTime};

use hexe_core::bridge::protocol::{ErrorCode, Request, RequestType};
use hexe_core::bridge::server::Handler;
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scope::{Scope, ScopeRule};
use serde_json::{json, Value};

use super::super::{changes, status_body, EngineBridge};
use crate::engine::notice::EngineNotice;
use crate::engine::EngineHandle;
use crate::testkit::engine::RealEngine;

fn req(kind: RequestType, body: Value) -> Request {
    Request {
        id: 1,
        kind,
        body: body.as_object().cloned().unwrap_or_default(),
    }
}

fn in_scope(handle: &EngineHandle) {
    handle.set_scope(Scope::new().include(ScopeRule::host("shop.example").unwrap()));
}

fn sighting(id: &str, url: &str, snippet: &str) -> Value {
    json!({
        "id": id,
        "url": url,
        "frame_url": url,
        "where": "innerHTML",
        "snippet": snippet,
        "stack": "at render (https://shop.example/app.js:12:5)",
        "when_ms": 1_766_142_192_000_i64,
    })
}

/// A proxy row `GET <target>` to `https://shop.example`, `ago` before now.
fn page_row(target: &str, method: &str, source: ToolSource, ago: Duration) -> NewEntry {
    let raw = format!("{method} {target} HTTP/1.1\r\nHost: shop.example\r\n\r\n");
    let mut e = NewEntry::new(
        source,
        Target::new(Scheme::Https, "shop.example", 443),
        HttpMessage::request(raw.into_bytes()),
        Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
    );
    e.started = SystemTime::now() - ago;
    e
}

/// The ids of the active user canaries and a generation that moves with
/// them; `status` carries both and the tick pushes `event.canary_changed`.
#[tokio::test]
async fn the_watchlist_and_its_generation() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (kind, body) = bridge
        .handle(req(RequestType::CanaryWatchlist, json!({})))
        .await
        .unwrap();
    assert_eq!(kind, "ok");
    assert_eq!(body["ids"], json!([]));
    let g0 = body["generation"].as_u64().unwrap();
    let before = status_body(&handle, "demo");
    assert_eq!(before["canaries"], 0);

    let a = handle.canary_create("probe").unwrap();
    let paused = handle.canary_create("paused").unwrap();
    handle.canary_set_active(&paused.id, false);
    let (_, body) = bridge
        .handle(req(RequestType::CanaryWatchlist, json!({})))
        .await
        .unwrap();
    assert_eq!(body["ids"], json!([a.id.as_str()]), "active canaries only");
    let g1 = body["generation"].as_u64().unwrap();
    assert!(g1 > g0);
    // Asked again with nothing changed: the same generation.
    let (_, again) = bridge
        .handle(req(RequestType::CanaryWatchlist, json!({})))
        .await
        .unwrap();
    assert_eq!(again["generation"].as_u64().unwrap(), g1);
    let after = status_body(&handle, "demo");
    assert_eq!(after["canaries"], 1);
    assert_eq!(after["canary_generation"].as_u64().unwrap(), g1);
    let pushed = changes(Some(&before), &after);
    assert!(
        pushed.contains(&("event.canary_changed", json!({ "generation": g1 }))),
        "{pushed:?}"
    );
    assert!(changes(Some(&after), &after).is_empty());

    let none = RealEngine::start_with(64, |o| o.paths = None).await;
    let bridge = EngineBridge::new(none.engine.handle(), "demo".into());
    let f = bridge
        .handle(req(RequestType::CanaryWatchlist, json!({})))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::NoProject);
}

/// Recorded, linked to the page's newest proxy GET, toasted once; a repeat
/// folds into its row; saved with the project; nothing sent.
#[tokio::test]
async fn a_sighting_is_recorded_linked_and_folded() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    in_scope(&handle);
    let canary = handle.canary_create("probe").unwrap();
    let id = canary.id.as_str().to_owned();
    let history = handle.history().unwrap();
    let ids: Vec<_> = history
        .insert(vec![
            page_row(
                "/profile",
                "GET",
                ToolSource::Proxy,
                Duration::from_secs(60),
            ),
            page_row("/profile", "GET", ToolSource::Proxy, Duration::from_secs(5)),
            page_row(
                "/profile",
                "POST",
                ToolSource::Proxy,
                Duration::from_secs(1),
            ),
            page_row(
                "/profile",
                "GET",
                ToolSource::Recast,
                Duration::from_secs(1),
            ),
            page_row(
                "/profile?x=1",
                "GET",
                ToolSource::Proxy,
                Duration::from_secs(1),
            ),
        ])
        .await
        .unwrap()
        .iter()
        .map(|s| s.id)
        .collect();
    let sent_before = history
        .count(hexe_core::history::HistoryQuery::default())
        .await
        .unwrap();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let body = sighting(&id, "https://shop.example/profile", &format!("<b>{id}</b>"));
    let (kind, reply) = bridge
        .handle(req(RequestType::CanarySighting, body.clone()))
        .await
        .unwrap();
    assert_eq!(kind, "recorded");
    assert_eq!(reply["new"], true);
    assert_eq!(
        reply["page"], ids[1].0,
        "the newest proxy GET of exactly that URL"
    );
    let n = rig
        .wait_for("the sighting toast", |n| {
            matches!(n, EngineNotice::CanarySighted(_))
        })
        .await;
    let EngineNotice::CanarySighted(s) = n else {
        unreachable!()
    };
    assert_eq!(
        (s.sink, s.host.as_str(), s.count),
        ("innerHTML", "shop.example", 1)
    );

    let (_, again) = bridge
        .handle(req(RequestType::CanarySighting, body))
        .await
        .unwrap();
    assert_eq!(again["new"], false);
    assert_eq!(again["sighting"], reply["sighting"]);
    let rows = handle.sightings().snapshot();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].count, 2);
    while let Ok(n) = rig.rx.try_recv() {
        assert!(
            !matches!(n, EngineNotice::CanarySighted(_)),
            "a repeat does not toast"
        );
    }
    // No page row: linked to nothing.
    let (_, other) = bridge
        .handle(req(
            RequestType::CanarySighting,
            sighting(&id, "https://shop.example/elsewhere", &id),
        ))
        .await
        .unwrap();
    assert_eq!(other["page"], Value::Null);
    // Writes wait to coalesce a burst; shutdown flushes like this.
    handle.inner.sightings_writer.flush().await;
    let file = crate::engine::DataPaths::under(rig.dir.path())
        .project_dir
        .join("canary-sightings.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("/elsewhere"));
    assert_eq!(
        history
            .count(hexe_core::history::HistoryQuery::default())
            .await
            .unwrap(),
        sent_before,
        "a sighting never sends"
    );
    // Deleting the canary deletes its sightings.
    assert!(handle.canary_remove(&canary.id));
    assert!(handle.sightings().snapshot().is_empty());
}

/// An id that is no active canary: `unknown_id`, counted, nothing stored;
/// a scan's own tracer token is no user canary either.
#[tokio::test]
async fn an_unknown_id_is_dropped_and_counted() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    in_scope(&handle);
    let paused = handle.canary_create("paused").unwrap();
    handle.canary_set_active(&paused.id, false);
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    for (n, id) in ["cnry_7fQ2xZabcd", paused.id.as_str()].iter().enumerate() {
        let (kind, body) = bridge
            .handle(req(
                RequestType::CanarySighting,
                sighting(id, "https://shop.example/", id),
            ))
            .await
            .unwrap();
        assert_eq!(kind, "unknown_id");
        assert_eq!(body["dropped"], n as u64 + 1);
    }
    assert!(handle.sightings().is_empty());
    assert_eq!(handle.sightings().unknown(), 2);
}

/// Out of scope (an empty scope too) nothing is stored; every bad body
/// names its field; no project says so.
#[tokio::test]
async fn out_of_scope_bad_bodies_and_no_project_are_refused() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let canary = handle.canary_create("probe").unwrap();
    let id = canary.id.as_str().to_owned();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let good = sighting(&id, "https://shop.example/", &id);
    let f = bridge
        .handle(req(RequestType::CanarySighting, good.clone()))
        .await
        .unwrap_err();
    assert_eq!(
        f.code,
        ErrorCode::OutOfScope,
        "an empty scope holds nothing"
    );
    handle.set_scope(Scope::new().include(ScopeRule::host("other.example").unwrap()));
    let f = bridge
        .handle(req(RequestType::CanarySighting, good.clone()))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::OutOfScope);
    assert!(handle.sightings().is_empty());
    in_scope(&handle);
    let bad: &[(&str, Value)] = &[
        ("id", json!("not-a-canary")),
        ("url", json!("javascript:alert(1)")),
        (
            "url",
            json!(format!("https://shop.example/{}", "a".repeat(2100))),
        ),
        ("frame_url", json!("file:///etc/passwd")),
        ("where", json!("eval")),
        ("snippet", json!("")),
        ("snippet", json!(format!("{id}{}", "x".repeat(600)))),
        ("stack", json!("s".repeat(2049))),
        ("when_ms", json!(-1)),
    ];
    for (field, value) in bad {
        let mut body = good.clone();
        body[*field] = value.clone();
        let f = bridge
            .handle(req(RequestType::CanarySighting, body))
            .await
            .unwrap_err();
        assert_eq!(f.code, ErrorCode::BadBody, "{field}");
        assert_eq!(f.detail["field"], *field, "{field}");
    }
    assert!(handle.sightings().is_empty());

    let none = RealEngine::start_with(64, |o| o.paths = None).await;
    let bridge = EngineBridge::new(none.engine.handle(), "demo".into());
    let f = bridge
        .handle(req(RequestType::CanarySighting, good))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::NoProject);
}

/// Security review (BX7 fix round): a burst of sightings (a page flooding
/// them) is one write of the newest state and one toast with its count,
/// never a write and a toast per sighting.
#[tokio::test]
async fn a_burst_is_one_write_and_one_toast_with_the_newest_state() {
    use hexe_core::canary::sightings::SightingStore;

    use super::{SightingsWriter, SAVE_EVERY};

    let dir = tempfile::tempdir().unwrap();
    let (store, err) = SightingStore::open(dir.path());
    assert!(err.is_none());
    let store = std::sync::Arc::new(store);
    let (tx, mut rx) = crate::engine::notice::channel(64);
    let writer = SightingsWriter::new(store.clone(), tx, Duration::from_millis(200));
    assert_eq!(
        SAVE_EVERY,
        Duration::from_secs(1),
        "at most one write a second"
    );
    let id = "cnry_7fQ2xZabcd";
    for i in 0..50 {
        let body = sighting(id, "https://shop.example/p", &format!("{id} {i}"));
        let r = hexe_core::canary::sightings::parse_sighting(body.as_object().unwrap()).unwrap();
        let rec = store.record(&r, None, i);
        writer.changed(rec.new.then(|| (r.sink.as_str(), r.page.host.clone())));
    }
    let toast = match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
        Ok(Some(n)) => n,
        other => panic!("no toast for the burst within 10 s: {other:?}"),
    };
    let EngineNotice::CanarySighted(t) = toast else {
        panic!("{toast:?}")
    };
    assert_eq!(t.count, 50, "one toast for the burst");
    assert_eq!(writer.writes(), 1, "one write for the burst");
    let text = std::fs::read_to_string(dir.path().join("canary-sightings.json")).unwrap();
    assert!(
        text.contains(&format!("{id} 49")),
        "the newest state is on disk"
    );
    assert!(rx.try_recv().is_err(), "nothing else was sent");

    // A repeat after the burst: written again, no toast.
    let r = hexe_core::canary::sightings::parse_sighting(
        sighting(id, "https://shop.example/p", &format!("{id} 49"))
            .as_object()
            .unwrap(),
    )
    .unwrap();
    assert!(!store.record(&r, None, 99).new);
    writer.changed(None);
    // The flush shutdown calls writes the pending state at once.
    writer.flush().await;
    assert_eq!(writer.writes(), 2);
    assert!(rx.try_recv().is_err(), "a repeat does not toast");
    let reopened = SightingStore::open(dir.path()).0;
    assert_eq!(reopened.snapshot().last().unwrap().count, 2);
}

/// Sightings recorded through the bridge and not yet written (the write
/// waits a second) survive a shutdown right after them.
#[tokio::test]
async fn shutdown_writes_the_last_sightings() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    in_scope(&handle);
    let canary = handle.canary_create("probe").unwrap();
    let id = canary.id.as_str().to_owned();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    for i in 0..5 {
        let (kind, _) = bridge
            .handle(req(
                RequestType::CanarySighting,
                sighting(&id, "https://shop.example/x", &format!("{id} {i}")),
            ))
            .await
            .unwrap();
        assert_eq!(kind, "recorded");
    }
    let rig = rig.restart().await;
    assert_eq!(
        rig.engine.handle().sightings().len(),
        5,
        "flushed at shutdown"
    );
}
