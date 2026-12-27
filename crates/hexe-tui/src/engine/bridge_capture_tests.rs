//! Tests of `capture.state` and `credential.offer` (BX6, `hexglass.md` §9):
//! in scope only, digests by default, values on the second choice, the
//! store saved with the project and folded into the Map, a token reaching
//! the credential form only, never the store.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use hexe_core::bridge::protocol::{ErrorCode, Request, RequestType};
use hexe_core::bridge::server::Handler;
use hexe_core::graph::view::{EntityRef, EntityRow, EntitySectionKind};
use hexe_core::graph::NodeId;
use hexe_core::scope::{Scope, ScopeRule};
use serde_json::{json, Value};

use super::super::{EngineBridge, OnceReply};
use super::{CredAnswer, CredAsk};
use crate::engine::graph::EntityReply;
use crate::engine::notice::EngineNotice;
use crate::engine::RequestId;
use crate::testkit::engine::RealEngine;

fn req(kind: RequestType, body: Value) -> Request {
    Request {
        id: 1,
        kind,
        body: body.as_object().cloned().unwrap_or_default(),
    }
}

const DIGEST: &str = "ab12cd34ab12cd34ab12cd34ab12cd34ab12cd34ab12cd34ab12cd34ab12cd34";

/// A capture of shop.example with one HttpOnly cookie, one JWT-shaped
/// local key, an in-scope endpoint and one elsewhere.
fn capture(values: bool) -> Value {
    let mut cookie =
        json!({"name": "sid", "size": 32, "sha256": DIGEST, "http_only": true, "secure": true});
    let mut key = json!({"key": "token", "size": 812, "sha256": DIGEST, "jwt": true});
    if values {
        cookie["value"] = json!("s3cr3t-session");
        key["value"] = json!("eyJhbGciOiJub25lIn0.e30.");
    }
    json!({
        "origin": "https://shop.example",
        "page_url": "https://shop.example/cart",
        "values": values,
        "cookies": [cookie],
        "storage": {"local": [key], "session": []},
        "endpoints": [
            {"url": "https://shop.example/api/orders?page=2", "how": "fetch"},
            {"url": "https://cdn.elsewhere.example/app.js", "how": "link"},
        ],
    })
}

fn in_scope(rig: &RealEngine) {
    rig.engine
        .handle()
        .set_scope(Scope::new().include(ScopeRule::host("shop.example").unwrap()));
}

/// `recorded` with the counts, in scope only; the endpoint elsewhere is
/// counted and never stored; the UI hears of it (toast, Map).
#[tokio::test]
async fn a_capture_records_digests_in_scope_and_says_what() {
    let mut rig = RealEngine::start().await;
    in_scope(&rig);
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (kind, body) = bridge
        .handle(req(RequestType::CaptureState, capture(false)))
        .await
        .unwrap();
    assert_eq!(kind, "recorded");
    assert_eq!(
        body,
        json!({"cookies": 1, "storage_keys": 1, "endpoints": 1, "values": false,
               "dropped_out_of_scope": 1})
    );
    let n = rig
        .wait_for("the capture notice", |n| {
            matches!(n, EngineNotice::BrowserCaptured(_))
        })
        .await;
    let EngineNotice::BrowserCaptured(c) = n else {
        unreachable!()
    };
    assert_eq!(c.host, "shop.example");
    let stored = handle.inner.observations.snapshot();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].cookies[0].value, None, "no value by default");
    assert!(stored[0].endpoints.iter().all(|e| e.path == "/api/orders"));
    let file = crate::engine::DataPaths::under(rig.dir.path())
        .project_dir
        .join("browser-observations.json");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    assert!(!text.contains("elsewhere"), "nothing out of scope is kept");
}

/// Out of scope (an empty scope included) nothing is recorded or told;
/// without a project the capture says so.
#[tokio::test]
async fn out_of_scope_or_without_a_project_records_nothing() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let f = bridge
        .handle(req(RequestType::CaptureState, capture(false)))
        .await
        .unwrap_err();
    assert_eq!(
        f.code,
        ErrorCode::OutOfScope,
        "an empty scope holds nothing"
    );
    handle.set_scope(Scope::new().include(ScopeRule::host("other.example").unwrap()));
    let f = bridge
        .handle(req(RequestType::CaptureState, capture(false)))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::OutOfScope);
    assert!(handle.inner.observations.snapshot().is_empty());
    while let Ok(n) = rig.rx.try_recv() {
        assert!(!matches!(n, EngineNotice::BrowserCaptured(_)), "{n:?}");
    }

    let rig = RealEngine::start_with(64, |o| o.paths = None).await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    let f = bridge
        .handle(req(RequestType::CaptureState, capture(false)))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::NoProject);
}

/// D4: a value rides only on the second choice (`values: true`); one in a
/// default capture is refused whole.
#[tokio::test]
async fn values_only_on_the_second_choice() {
    let rig = RealEngine::start().await;
    in_scope(&rig);
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let mut forged = capture(true);
    forged["values"] = json!(false);
    let f = bridge
        .handle(req(RequestType::CaptureState, forged))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::BadBody);
    assert_eq!(f.detail["field"], "cookies");
    assert!(handle.inner.observations.snapshot().is_empty());
    let (_, body) = bridge
        .handle(req(RequestType::CaptureState, capture(true)))
        .await
        .unwrap();
    assert_eq!(body["values"], true);
    let stored = handle.inner.observations.snapshot();
    assert_eq!(
        stored[0].cookies[0].value.as_deref(),
        Some("s3cr3t-session")
    );
}

async fn card(rig: &mut RealEngine, entity: &EntityRef) -> hexe_core::graph::view::EntityCard {
    let req: RequestId = rig.engine.handle().graph().entity_card(entity.clone());
    let n = rig
        .wait_for(
            "entity reply",
            |n| matches!(n, EngineNotice::Entity { request, .. } if *request == req),
        )
        .await;
    let EngineNotice::Entity { result, .. } = n else {
        unreachable!()
    };
    match result.expect("an answer") {
        EntityReply::Card { card, .. } => *card,
        other => panic!("expected a card, got {other:?}"),
    }
}

/// Asks for the port's card until it shows the browser's cookie and
/// storage (the world folds the store in its own time); bounded.
async fn captured_card(rig: &mut RealEngine) -> Vec<String> {
    use crate::tools::target::card::{build, LandCx, Line};
    let port = EntityRef::from_node(NodeId::Service {
        host: "shop.example".into(),
        port: 443,
    });
    for _ in 0..crate::testkit::engine::polls(50) {
        let c = card(rig, &port).await;
        let cookie = c.section(EntitySectionKind::PortCookies).is_some_and(|s| {
            s.rows
                .iter()
                .any(|r| matches!(r, EntityRow::Cookie(k) if k.browser.is_some()))
        });
        if cookie && c.section(EntitySectionKind::ClientStorage).is_some() {
            return build(&c, &LandCx::default())
                .lines
                .iter()
                .filter_map(|l| match l {
                    Line::Row { segs, .. } => Some(segs.iter().map(|s| s.text.as_str()).collect()),
                    _ => None,
                })
                .collect();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the port card never showed the capture within 5 s");
}

/// The capture reaches the Map: the port card's Cookies and Client storage
/// rows, the endpoint as a never-requested `browser` node; all of it is
/// there again after a restart (the store is the project's).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_capture_reaches_the_map_and_survives_a_reopen() {
    let mut rig = RealEngine::start().await;
    in_scope(&rig);
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    bridge
        .handle(req(RequestType::CaptureState, capture(false)))
        .await
        .unwrap();
    for round in 0..2 {
        let rows = captured_card(&mut rig).await;
        assert!(
            rows.iter().any(|r| r.contains("sid")
                && r.contains("from the browser · HttpOnly · Secure · ab12cd34")),
            "round {round}: {rows:?}"
        );
        assert!(
            rows.iter()
                .any(|r| r.contains("local") && r.contains("token") && r.contains("JWT")),
            "round {round}: {rows:?}"
        );
        let req = rig.engine.handle().surface_extras();
        let n = rig
            .wait_for(
                "surface extras",
                |n| matches!(n, EngineNotice::Surface { request, .. } if *request == req),
            )
            .await;
        let EngineNotice::Surface { result, .. } = n else {
            unreachable!()
        };
        let extras = result.unwrap();
        assert!(
            extras.discovered.iter().any(|d| d.source == "browser"
                && d.path == "/api/orders"
                && d.origin.host == "shop.example"
                && d.status.is_none()),
            "round {round}: {:?}",
            extras.discovered
        );
        if round == 0 {
            rig = rig.restart().await;
        }
    }
}

/// Answers the next `BrowserCredential` with `answer`; returns the ask.
async fn answer_cred(rig: &mut RealEngine, answer: CredAnswer) -> CredAsk {
    let n = rig
        .wait_for("a credential offer", |n| {
            matches!(n, EngineNotice::BrowserCredential(_))
        })
        .await;
    let EngineNotice::BrowserCredential(a) = n else {
        unreachable!()
    };
    a.reply.send(answer);
    *a
}

/// `credential.offer` asks the UI (the prefilled form) and replies
/// `pending_operator`; `busy` and no keychain are said; the token never
/// reaches the store.
#[tokio::test]
async fn a_credential_offer_opens_the_form_and_stores_nothing() {
    let mut rig = RealEngine::start().await;
    in_scope(&rig);
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let body = json!({"origin": "https://shop.example", "page_url": "https://shop.example/cart", "from": "local",
                      "name": "token\u{1b}[2J", "value": "eyJhbGciOiJub25lIn0.e30."});
    for (answer, want) in [
        (CredAnswer::Asking, None),
        (CredAnswer::Busy, Some(ErrorCode::Busy)),
        (CredAnswer::NoKeychain, Some(ErrorCode::Internal)),
    ] {
        let b = bridge.clone();
        let sent = body.clone();
        let call =
            tokio::spawn(async move { b.handle(req(RequestType::CredentialOffer, sent)).await });
        let ask = answer_cred(&mut rig, answer).await;
        assert_eq!(ask.host, "shop.example");
        assert_eq!(
            ask.label, "token[2J · shop.example",
            "no control characters"
        );
        assert_eq!(ask.secret.expose(), "eyJhbGciOiJub25lIn0.e30.");
        assert!(!format!("{ask:?}").contains("eyJ"), "never in a log");
        let got = tokio::time::timeout(crate::testkit::engine::WAIT, call)
            .await
            .unwrap()
            .unwrap();
        match want {
            None => {
                let (kind, b) = got.unwrap();
                assert_eq!(kind, "pending_operator");
                assert_eq!(b["name"], "token\u{1b}[2J");
            }
            Some(code) => assert_eq!(got.unwrap_err().code, code, "{answer:?}"),
        }
    }
    assert!(handle.inner.observations.snapshot().is_empty());

    handle.set_scope(Scope::new());
    let f = bridge
        .handle(req(RequestType::CredentialOffer, body))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::OutOfScope);
    while let Ok(n) = rig.rx.try_recv() {
        assert!(
            !matches!(n, EngineNotice::BrowserCredential(_)),
            "nothing asked"
        );
    }
}

/// BX6 review: HEXE checks the scope on `page_url`, for a capture and an
/// offer alike: a path include takes a page under it (no longer refused
/// because the origin's root is not in it), a path exclude refuses one
/// HEXE-side, not only in the extension.
#[tokio::test]
async fn path_rules_hold_on_the_page_hexe_side() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let at = |page: &str| {
        let mut b = capture(false);
        b["page_url"] = json!(page);
        b
    };
    let offer = |page: &str| {
        json!({"origin": "https://shop.example", "page_url": page, "from": "local",
               "name": "token", "value": "eyJhbGciOiJub25lIn0.e30."})
    };
    // A path include: /app/ only.
    handle.set_scope(
        Scope::new().include(
            ScopeRule::host("shop.example")
                .unwrap()
                .with_path("/app/")
                .unwrap(),
        ),
    );
    let (kind, _) = bridge
        .handle(req(
            RequestType::CaptureState,
            at("https://shop.example/app/cart"),
        ))
        .await
        .unwrap();
    assert_eq!(kind, "recorded", "a page under the path include is taken");
    let f = bridge
        .handle(req(
            RequestType::CaptureState,
            at("https://shop.example/blog"),
        ))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::OutOfScope);
    let b = bridge.clone();
    let sent = offer("https://shop.example/app/settings");
    let call = tokio::spawn(async move { b.handle(req(RequestType::CredentialOffer, sent)).await });
    answer_cred(&mut rig, CredAnswer::Asking).await;
    let got = tokio::time::timeout(crate::testkit::engine::WAIT, call)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        got.unwrap().0,
        "pending_operator",
        "an offer under the path include asks"
    );
    let f = bridge
        .handle(req(
            RequestType::CredentialOffer,
            offer("https://shop.example/"),
        ))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::OutOfScope);

    // A path exclude: the host, but not /admin/.
    handle.set_scope(
        Scope::new()
            .include(ScopeRule::host("shop.example").unwrap())
            .exclude(
                ScopeRule::host("shop.example")
                    .unwrap()
                    .with_path("/admin/")
                    .unwrap(),
            ),
    );
    let before = handle.inner.observations.snapshot();
    let f = bridge
        .handle(req(
            RequestType::CaptureState,
            at("https://shop.example/admin/users"),
        ))
        .await
        .unwrap_err();
    assert_eq!(
        f.code,
        ErrorCode::OutOfScope,
        "a path exclude refuses HEXE-side"
    );
    assert_eq!(
        handle.inner.observations.snapshot(),
        before,
        "nothing recorded"
    );
    let f = bridge
        .handle(req(
            RequestType::CredentialOffer,
            offer("https://shop.example/admin/x"),
        ))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::OutOfScope);
    // A missing page_url is a bad body, for both.
    for kind in [RequestType::CaptureState, RequestType::CredentialOffer] {
        let mut b = if kind == RequestType::CaptureState {
            capture(false)
        } else {
            offer("x")
        };
        b.as_object_mut().unwrap().remove("page_url");
        let f = bridge.handle(req(kind, b)).await.unwrap_err();
        assert_eq!(f.code, ErrorCode::BadBody, "{kind:?}");
    }
}

/// A late answer to a withdrawn ask (the UI dropped it) is no panic.
#[test]
fn a_dropped_credential_ask_is_closed() {
    let (reply, answer) = OnceReply::<CredAnswer>::new();
    drop(answer);
    assert!(reply.is_closed());
    reply.send(CredAnswer::Asking);
}
