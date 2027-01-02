//! Tags and notes through the engine (EG5b): an edit is applied by the
//! world task, answers with the entity's state, raises the graph-changed
//! notice, is saved through the overlay and survives a restart; a
//! store-derived node is refused with a reason; the Apprentice sees the
//! tags, never the note.

use std::time::Duration;

use hexe_core::graph::view::{EditState, EntityRef};
use hexe_core::graph::NodeId;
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

fn host() -> EntityRef {
    EntityRef::from_node(NodeId::Host("shop.example".into()))
}

async fn answer(rig: &mut RealEngine, req: RequestId) -> Result<EditState, String> {
    let notice = rig
        .wait_for(
            "edit reply",
            |n| matches!(n, EngineNotice::Entity { request, .. } if *request == req),
        )
        .await;
    let EngineNotice::Entity { result, .. } = notice else {
        unreachable!()
    };
    result.map(|r| match r {
        EntityReply::Edited { state, .. } => *state,
        other => panic!("expected Edited, got {other:?}"),
    })
}

/// A rig whose world holds `shop.example`.
async fn seeded() -> RealEngine {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(vec![entry("/a?id=1"), entry("/b?id=2")])
        .await
        .unwrap();
    // The world takes the rows in its own time.
    for _ in 0..crate::testkit::engine::polls(20) {
        let req = handle.graph().entity_edit_load(host());
        if answer(&mut rig, req).await.is_ok() {
            return rig;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the world never held shop.example");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tags_and_a_note_are_applied_announced_and_survive_a_restart() {
    let mut rig = seeded().await;
    let handle = rig.engine.handle();
    let g = handle.graph();
    let before = rig.seen.len();
    let s = answer(&mut rig, g.entity_tag_add(host(), "Prod".into()))
        .await
        .unwrap();
    assert_eq!(s.tags, ["prod"], "folded");
    assert_eq!(s.title, "shop.example");
    // Every view hears of it through the coalesced notice (it may already
    // have come while the reply was awaited).
    let changed = |n: &EngineNotice| matches!(n, EngineNotice::GraphChanged { .. });
    if !rig
        .seen
        .get(before..)
        .unwrap_or_default()
        .iter()
        .any(changed)
    {
        rig.wait_for("graph changed", changed).await;
    }
    let s = answer(&mut rig, g.entity_tag_add(host(), "keep".into()))
        .await
        .unwrap();
    assert_eq!(s.tags, ["keep", "prod"]);
    // Refusals carry the dialog's words and change nothing.
    let e = answer(&mut rig, g.entity_tag_add(host(), "PROD".into()))
        .await
        .unwrap_err();
    assert_eq!(e, "Tag already set");
    let e = answer(&mut rig, g.entity_tag_add(host(), "a,b".into()))
        .await
        .unwrap_err();
    assert_eq!(e, "A tag holds no comma, control or invisible character");
    let s = answer(&mut rig, g.entity_tag_remove(host(), "keep".into()))
        .await
        .unwrap();
    assert_eq!(s.tags, ["prod"]);
    let s = answer(
        &mut rig,
        g.entity_note_set(host(), "PRIVATE-NOTE ask Sam first".into()),
    )
    .await
    .unwrap();
    assert_eq!(s.note, "PRIVATE-NOTE ask Sam first");
    // Saved through the overlay, then read back after a restart.
    let world = handle.inner.world.shared();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !(handle.inner.world.overlay_idle() && handle.inner.world.inbox_empty()) {
        assert!(tokio::time::Instant::now() < deadline, "overlay never idle");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(world);
    drop(handle);
    let mut rig = rig.restart().await;
    let handle = rig.engine.handle();
    let mut back = None;
    for _ in 0..crate::testkit::engine::polls(20) {
        let req = handle.graph().entity_edit_load(host());
        match answer(&mut rig, req).await {
            Ok(s) if !s.tags.is_empty() => {
                back = Some(s);
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let back = back.expect("the tags came back after a restart");
    assert_eq!(back.tags, ["prod"]);
    assert_eq!(back.note, "PRIVATE-NOTE ask Sam first");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_derived_node_is_refused_with_a_reason() {
    let mut rig = seeded().await;
    let handle = rig.engine.handle();
    let request = EntityRef::from_node(NodeId::Request(hexe_core::history::HistoryId(1)));
    let e = answer(&mut rig, handle.graph().entity_edit_load(request.clone()))
        .await
        .unwrap_err();
    assert_eq!(e, "Can't tag this · a request is not an entity");
    let e = answer(&mut rig, handle.graph().entity_tag_add(request, "x".into()))
        .await
        .unwrap_err();
    assert!(e.starts_with("Can't tag this"), "{e}");
    let missing = EntityRef::from_node(NodeId::Host("gone.example".into()));
    let e = answer(
        &mut rig,
        handle.graph().entity_note_set(missing, "x".into()),
    )
    .await
    .unwrap_err();
    assert!(e.starts_with("Can't tag this"), "{e}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Spec question 5 = `tags`: a note set through this path never reaches
/// the Apprentice; the tags do.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_apprentice_sees_the_tags_and_never_the_note() {
    let mut rig = seeded().await;
    let handle = rig.engine.handle();
    let g = handle.graph();
    answer(&mut rig, g.entity_tag_add(host(), "reviewed".into()))
        .await
        .unwrap();
    answer(
        &mut rig,
        g.entity_note_set(host(), "SECRET-NOTE-TEXT staging copy".into()),
    )
    .await
    .unwrap();
    // The digest `get_entity` answers with.
    let ctx = GraphCtx::of(&handle.inner).expect("a graph");
    let e = ctx.world_graph().digest(&host()).await.unwrap();
    assert_eq!(e.tags, ["reviewed"]);
    let text = format!("{e:?} {}", serde_json::to_string(&e).unwrap());
    assert!(!text.contains("SECRET-NOTE"), "{text}");
    assert!(!text.contains("staging copy"), "{text}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Review regression (spec P5b): edits sent back to back, none awaited
/// before the next leaves, all land (the world task plans each against
/// the world the one before it left), and the note sent among them stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quick_edits_sent_together_are_all_kept() {
    let mut rig = seeded().await;
    let handle = rig.engine.handle();
    let g = handle.graph();
    let sent = [
        g.entity_tag_add(host(), "one".into()),
        g.entity_tag_add(host(), "two".into()),
        g.entity_note_set(host(), "both".into()),
        g.entity_tag_add(host(), "three".into()),
        g.entity_tag_remove(host(), "one".into()),
    ];
    // The answers come in any order: each is looked for among the notices
    // already read too (`wait_for` keeps what it passed over in `seen`).
    let from = rig.seen.len();
    for req in sent {
        let mine =
            |n: &EngineNotice| matches!(n, EngineNotice::Entity { request, .. } if *request == req);
        let notice = match rig
            .seen
            .get(from..)
            .unwrap_or_default()
            .iter()
            .find(|n| mine(n))
        {
            Some(n) => n.clone(),
            None => rig.wait_for("edit reply", mine).await,
        };
        let EngineNotice::Entity { result, .. } = notice else {
            unreachable!()
        };
        assert!(result.is_ok(), "{result:?}");
    }
    let s = answer(&mut rig, g.entity_edit_load(host())).await.unwrap();
    assert_eq!(s.tags, ["three", "two"]);
    assert_eq!(s.note, "both");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Review regression (spec P5b): while the overlay is unavailable (here a
/// newer graph format on disk) every edit, and opening a dialog, is
/// refused with the reason; nothing is applied that would only look saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unavailable_overlay_refuses_edits_with_the_reason() {
    let mut rig = seeded().await;
    let handle = rig.engine.handle();
    answer(
        &mut rig,
        handle.graph().entity_tag_add(host(), "kept".into()),
    )
    .await
    .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !(handle.inner.world.overlay_idle() && handle.inner.world.inbox_empty()) {
        assert!(tokio::time::Instant::now() < deadline, "overlay never idle");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(handle);
    let path = rig.db_path();
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        conn.execute(
            "UPDATE subsystem_schema SET version = 99 WHERE name = 'graph'",
            [],
        )
        .unwrap();
    }
    let mut rig = rig.restart().await;
    let handle = rig.engine.handle();
    let not_saved = "Tags and notes are not saved here";
    let mut why = None;
    for _ in 0..crate::testkit::engine::polls(20) {
        match answer(&mut rig, handle.graph().entity_tag_add(host(), "x".into())).await {
            Err(e) if e.starts_with(not_saved) => {
                why = Some(e);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            Ok(s) => panic!("an edit was applied without an overlay: {s:?}"),
        }
    }
    let why = why.expect("the edit was never refused for the overlay");
    assert!(why.contains("newer"), "{why}");
    let e = answer(&mut rig, handle.graph().entity_note_set(host(), "n".into()))
        .await
        .unwrap_err();
    assert!(e.starts_with(not_saved), "{e}");
    let e = answer(&mut rig, handle.graph().entity_edit_load(host()))
        .await
        .unwrap_err();
    assert!(e.starts_with(not_saved), "{e}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Waits until every submitted edit and overlay write is done.
async fn idle(handle: &EngineHandle) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !(handle.inner.world.overlay_idle() && handle.inner.world.inbox_empty()) {
        assert!(tokio::time::Instant::now() < deadline, "overlay never idle");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The `(key, component, version, value)` rows of the overlay on disk.
fn overlay_rows(path: &std::path::Path) -> Vec<(String, String, i64, String)> {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT entity_key, component, version, CAST(value AS TEXT)
             FROM graph_components ORDER BY entity_key, component",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Seeds a tag on `shop.example` and lets it save; the rig, the database
/// path and the host's key text.
async fn with_saved_tag() -> (RealEngine, std::path::PathBuf, String) {
    let mut rig = seeded().await;
    let handle = rig.engine.handle();
    answer(
        &mut rig,
        handle.graph().entity_tag_add(host(), "seed".into()),
    )
    .await
    .unwrap();
    idle(&handle).await;
    drop(handle);
    let path = rig.db_path();
    let key = overlay_rows(&path)
        .into_iter()
        .find(|r| r.1 == "tags")
        .map(|r| r.0)
        .expect("the seed tag was saved");
    (rig, path, key)
}

/// QA-EG5b-1: a frozen row (a newer version, unreadable JSON) is never
/// edited: the edit and opening its dialog are refused with the reason the
/// user sees, nothing changes in the world, and the rows on disk stay byte
/// for byte (the EG3 guarantee). The world never holds an unsaved edit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_of_a_frozen_row_is_refused_and_changes_nothing() {
    use hexe_core::graph::view::EditPart;
    let (rig, path, key) = with_saved_tag().await;
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        conn.execute(
            "UPDATE graph_components SET version = 9, value = '{\"labels\":[\"v9\"]}'
             WHERE component = 'tags'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO graph_components VALUES (?1, 'note', 1, '{not json')",
            [&key],
        )
        .unwrap();
    }
    let planted = overlay_rows(&path);
    let mut rig = rig.restart().await;
    let handle = rig.engine.handle();
    let newer = "Can't edit the tags · saved by a newer HEXE · not changed";
    let mut refused = false;
    for _ in 0..crate::testkit::engine::polls(20) {
        match answer(&mut rig, handle.graph().entity_tag_add(host(), "x".into())).await {
            Err(e) if e == newer => {
                refused = true;
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            Ok(s) => panic!("an edit of a frozen row was applied: {s:?}"),
        }
    }
    assert!(refused, "the edit was never refused for the frozen row");
    let g = handle.graph();
    let e = answer(&mut rig, g.entity_tag_remove(host(), "seed".into()))
        .await
        .unwrap_err();
    assert_eq!(e, newer);
    let e = answer(&mut rig, g.entity_edit_open(host(), EditPart::Tags))
        .await
        .unwrap_err();
    assert_eq!(e, newer);
    let unreadable = "Can't edit the note · saved data unreadable · not changed";
    let e = answer(&mut rig, g.entity_note_set(host(), "mine".into()))
        .await
        .unwrap_err();
    assert_eq!(e, unreadable);
    let e = answer(&mut rig, g.entity_edit_open(host(), EditPart::Note))
        .await
        .unwrap_err();
    assert_eq!(e, unreadable);
    // Nothing in memory …
    let s = answer(&mut rig, g.entity_edit_load(host())).await.unwrap();
    assert!(s.tags.is_empty() && s.note.is_empty(), "{s:?}");
    // … the coverage names both kept rows, so the card and menu say why …
    let kept = match handle.inner.world.shared().coverage().overlay {
        hexe_core::graph::OverlayCover::Loaded(load) => load.kept_rows,
        other => panic!("overlay not loaded: {other:?}"),
    };
    assert_eq!(kept.len(), 2, "{kept:?}");
    idle(&handle).await;
    // … and nothing changed on disk.
    assert_eq!(overlay_rows(&path), planted);
    drop(handle);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-EG5b-1/2: a stored row that is only over the caps (300 tags, a
/// 20 KiB note) is loaded cut to them (256 tags, 16 KiB); an edit is then
/// saved, cut, and survives a reopen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_over_cap_row_loads_cut_and_its_edit_is_saved() {
    use hexe_core::graph::world::components::{MAX_NOTE_BYTES, MAX_TAGS};
    let (rig, path, key) = with_saved_tag().await;
    {
        let many: Vec<String> = (0..300).map(|i| format!("t{i:03}")).collect();
        let tags = serde_json::json!({ "tags": many }).to_string();
        let note = serde_json::json!({ "text": "n".repeat(20_011) }).to_string();
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        conn.execute(
            "UPDATE graph_components SET value = ?1 WHERE component = 'tags'",
            [&tags],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO graph_components VALUES (?1, 'note', 1, ?2)",
            [&key, &note],
        )
        .unwrap();
    }
    let mut rig = rig.restart().await;
    let handle = rig.engine.handle();
    let mut loaded = None;
    for _ in 0..crate::testkit::engine::polls(20) {
        match answer(&mut rig, handle.graph().entity_edit_load(host())).await {
            Ok(s) if !s.tags.is_empty() && !s.note.is_empty() => {
                loaded = Some(s);
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let loaded = loaded.expect("the over-cap row was never loaded");
    assert_eq!(loaded.tags.len(), MAX_TAGS, "cut to 256 tags");
    assert_eq!(loaded.note.len(), MAX_NOTE_BYTES, "cut to 16 KiB");
    let g = handle.graph();
    answer(&mut rig, g.entity_tag_remove(host(), "t000".into()))
        .await
        .unwrap();
    let s = answer(&mut rig, g.entity_tag_add(host(), "fresh".into()))
        .await
        .unwrap();
    assert!(s.tags.contains(&"fresh".to_owned()));
    answer(&mut rig, g.entity_note_set(host(), "mine".into()))
        .await
        .unwrap();
    idle(&handle).await;
    drop(handle);
    let mut rig = rig.restart().await;
    let handle = rig.engine.handle();
    let mut back = None;
    for _ in 0..crate::testkit::engine::polls(20) {
        match answer(&mut rig, handle.graph().entity_edit_load(host())).await {
            Ok(s) if !s.tags.is_empty() => {
                back = Some(s);
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let back = back.expect("the edit came back after a reopen");
    assert_eq!(back.tags.len(), MAX_TAGS);
    assert!(back.tags.contains(&"fresh".to_owned()), "{:?}", back.tags);
    assert!(!back.tags.contains(&"t000".to_owned()));
    assert_eq!(back.note, "mine");
    drop(handle);
    rig.shutdown(Duration::from_secs(3)).await;
}
