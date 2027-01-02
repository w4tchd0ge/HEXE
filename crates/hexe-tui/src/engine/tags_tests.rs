//! Tags through the engine (TAGS): rows and Map entities share the names,
//! a rename or a delete reaches both, and the calls HEXE's browser uses
//! keep the field's rules.

use std::time::Duration;

use hexe_core::graph::view::EntityRef;
use hexe_core::graph::NodeId;
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::*;
use crate::testkit::engine::RealEngine;

fn entry(path: &str) -> NewEntry {
    let req = format!("GET {path} HTTP/1.1\r\nHost: shop.example\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "shop.example", 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
    )
}

async fn reply(rig: &mut RealEngine, req: RequestId) -> Result<TagReply, String> {
    let notice = rig
        .wait_for(
            "tag reply",
            |n| matches!(n, EngineNotice::Tags { request, .. } if *request == req),
        )
        .await;
    let EngineNotice::Tags { result, .. } = notice else {
        unreachable!()
    };
    result
}

/// A rig with two rows whose world holds their host, tagged `mapped`.
async fn seeded() -> (RealEngine, Vec<HistoryId>) {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let history = handle.history().unwrap();
    let rows = history.insert(vec![entry("/a"), entry("/b")]).await;
    let ids: Vec<HistoryId> = rows.unwrap().iter().map(|r| r.id).collect();
    let host = EntityRef::from_node(NodeId::Host("shop.example".into()));
    for _ in 0..crate::testkit::engine::polls(20) {
        let req = handle.graph().entity_tag_add(host.clone(), "Mapped".into());
        let notice = rig
            .wait_for(
                "entity reply",
                |n| matches!(n, EngineNotice::Entity { request, .. } if *request == req),
            )
            .await;
        if matches!(notice, EngineNotice::Entity { result: Ok(_), .. }) {
            return (rig, ids);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the world never held shop.example");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_and_the_map_share_the_names_a_rename_and_a_delete() {
    let (mut rig, ids) = seeded().await;
    let handle = rig.engine.handle();
    let got = reply(
        &mut rig,
        handle.tag_rows(ids.clone(), vec![" PDF  Generator ".into()]),
    )
    .await
    .unwrap();
    let TagReply::Rows(rows) = got else {
        panic!("{got:?}")
    };
    assert!(
        rows.iter().all(|(_, t)| *t == ["pdf generator"]),
        "{rows:?}"
    );
    let _ = reply(
        &mut rig,
        handle.tag_rows(vec![ids[0]], vec!["mapped".into()]),
    )
    .await;
    let names = reply(&mut rig, handle.tag_names()).await.unwrap();
    let TagReply::Names(names) = names else {
        panic!("{names:?}")
    };
    let seen: Vec<_> = names
        .iter()
        .map(|t| (t.name.as_str(), t.rows, t.entities))
        .collect();
    assert_eq!(seen, [("mapped", 1, 1), ("pdf generator", 2, 0)]);
    let done = reply(
        &mut rig,
        handle.retag("mapped".into(), Some("Admin panel".into())),
    )
    .await
    .unwrap();
    assert_eq!(
        done,
        TagReply::Retagged {
            from: "mapped".into(),
            to: Some("admin panel".into()),
            rows: 1,
            entities: 1
        }
    );
    let done = reply(&mut rig, handle.retag("admin panel".into(), None)).await;
    assert!(
        matches!(
            done,
            Ok(TagReply::Retagged {
                rows: 1,
                entities: 1,
                ..
            })
        ),
        "{done:?}"
    );
    let left = reply(&mut rig, handle.row_tags(vec![ids[0]])).await;
    assert_eq!(
        left,
        Ok(TagReply::Rows(vec![(ids[0], vec!["pdf generator".into()])]))
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// BX9: the calls a caller without the dialog uses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_direct_calls_keep_the_fields_rules_and_a_cap() {
    let (rig, ids) = seeded().await;
    let handle = rig.engine.handle();
    let rows = handle.add_tags(vec![ids[0]], vec!["Idor".into()]).await;
    assert_eq!(rows, Ok(vec![(ids[0], vec!["idor".to_owned()])]));
    for bad in ["", "a,b", "a\u{202e}b", &"x".repeat(65)] {
        let said = handle.add_tags(ids.clone(), vec![bad.to_owned()]).await;
        let why = hexe_core::tag::normalise(bad).unwrap_err().to_string();
        assert_eq!(said, Err(why), "{bad:?}");
    }
    assert_eq!(
        handle.known_tags(10).await.unwrap(),
        ["idor", "mapped"],
        "the most recent first"
    );
    assert_eq!(handle.known_tags(1).await.unwrap(), ["idor"]);
    rig.shutdown(Duration::from_secs(3)).await;
}
