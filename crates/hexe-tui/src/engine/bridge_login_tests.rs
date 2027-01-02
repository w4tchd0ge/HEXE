//! Tests of `identity.save`, `tag.known`, `tag.add` and `replay.open` (BX9,
//! `hexglass.md` §11): strict scope, `exists` before a name is replaced, a
//! token only in the header it was seen in, and no value in any answer.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use hexe_core::bridge::protocol::{ErrorCode, Request, RequestType};
use hexe_core::bridge::server::{Answer, Failure, Handler};
use hexe_core::browser::listener::ManagedListener;
use hexe_core::creds::Secret;
use hexe_core::history::{HistoryId, ToolSource};
use hexe_core::replay::Identity;
use hexe_core::scope::{Scope, ScopeRule};
use serde_json::{json, Value};

use super::super::tests::{insert, live_listener, row};
use super::super::{EngineBridge, SendAnswer, SendWhat};
use super::{parse_login, token_headers, HttpMessage, Kept, HEAD_CAP};
use crate::engine::notice::EngineNotice;
use crate::testkit::engine::RealEngine;

const COOKIE: &str = "s3cr3t-session-value";
const TOKEN: &str = "tok-3f9a1c77d2b04e5f";

struct Rig {
    engine: RealEngine,
    bridge: EngineBridge,
    listener: Arc<ManagedListener>,
    _tmp: tempfile::TempDir,
}

/// An engine with HEXE's browser and `shop.example` in scope.
async fn rig() -> Rig {
    let engine = RealEngine::start().await;
    let handle = engine.engine.handle();
    handle.set_scope(Scope::new().include(ScopeRule::host("shop.example").unwrap()));
    let (listener, tmp) = live_listener(&handle, false).await;
    Rig {
        bridge: EngineBridge::new(handle, "demo".into()),
        engine,
        listener,
        _tmp: tmp,
    }
}

/// The body of a verb about the row `id`, from a page on `shop.example`.
fn on_shop(id: HistoryId, tag: &str) -> Value {
    json!({ "history_id": id.0, "tag": tag, "origin": "https://shop.example" })
}

impl Rig {
    async fn ask(&self, kind: RequestType, body: Value) -> Result<Answer, Failure> {
        let body = body.as_object().cloned().unwrap_or_default();
        self.bridge.handle(Request { id: 1, kind, body }).await
    }

    async fn save(&self, change: Value) -> Result<Value, Failure> {
        let mut body = json!({
            "origin": "https://shop.example",
            "page_url": "https://shop.example/cart",
            "name": "admin",
            "cookies": [{"name": "sid", "value": COOKIE}, {"name": "theme", "value": "dark"}],
        });
        for (k, v) in change.as_object().unwrap() {
            body[k] = v.clone();
        }
        let answer = self.ask(RequestType::IdentitySave, body).await;
        // Whatever it says, it says no value.
        let said = format!("{answer:?}");
        assert!(!said.contains(COOKIE) && !said.contains(TOKEN), "{said}");
        answer.map(|(_, body)| body)
    }

    fn kept(&self) -> Vec<Identity> {
        self.engine.engine.handle().identities().list().to_vec()
    }

    /// A row of this browser with `head` after the Host line.
    async fn row(&self, head: &str) -> HistoryId {
        let raw = format!("GET /cart HTTP/1.1\r\nHost: shop.example\r\n{head}\r\n");
        let port = Some(self.listener.port());
        let new = row(&raw, ToolSource::Proxy, port, Duration::ZERO);
        insert(&self.engine.engine.handle(), vec![new]).await[0]
    }

    /// What the app is told to toast.
    async fn toasted(&mut self) -> Kept {
        let is = |n: &EngineNotice| matches!(n, EngineNotice::BrowserKept(_));
        match self.engine.wait_for("what was kept", is).await {
            EngineNotice::BrowserKept(k) => *k,
            other => panic!("{other:?}"),
        }
    }

    fn done(&self) {
        let handle = self.engine.engine.handle();
        handle.inner.browser.set_live_for_test(None);
    }
}

#[tokio::test]
async fn a_login_is_kept_for_its_origin_and_answers_in_counts() {
    let mut r = rig().await;
    let said = r.save(json!({})).await.unwrap();
    assert_eq!(
        said,
        json!({"name": "admin", "cookies": 2, "headers": 0, "replaced": false,
               "unused_tokens": 0, "skipped": 0})
    );
    let kept = r.kept();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].origins, ["https://shop.example"]);
    assert_eq!(kept[0].cookies[0].1.expose(), COOKIE);
    let login = Kept::Login {
        name: "admin".into(),
        host: "shop.example".into(),
    };
    assert_eq!(r.toasted().await, login);
    let seen = format!("{:?}", r.engine.seen);
    assert!(seen.contains("BrowserKept") && !seen.contains(COOKIE));
    r.done();
}

#[tokio::test]
async fn a_name_that_exists_changes_nothing_until_the_user_agrees() {
    let r = rig().await;
    let handle = r.engine.engine.handle();
    let old = Identity {
        name: "admin".into(),
        origins: vec!["https://shop.example".into(), "https://api.example".into()],
        hosts: Vec::new(),
        headers: Vec::new(),
        cookies: vec![("sid".into(), Secret::new("old"))],
        remove_headers: vec!["X-Debug".into()],
        remove_cookies: vec!["ab_test".into(), "theme".into()],
        cookie_paths: Default::default(),
    };
    handle.identity_put(old).unwrap();
    let no = r.save(json!({})).await.unwrap_err();
    assert_eq!(no.code, ErrorCode::Exists);
    assert_eq!(r.kept()[0].cookies[0].1.expose(), "old");

    let said = r.save(json!({"replace": true})).await.unwrap();
    assert_eq!(said["replaced"], true);
    let kept = r.kept();
    let at = |o: &str| kept.iter().find(|i| i.origins == [o]).unwrap();
    let new = at("https://shop.example");
    assert_eq!(new.cookies[0].1.expose(), COOKIE);
    assert_eq!(new.remove_headers, ["X-Debug"]);
    assert_eq!(new.remove_cookies, ["ab_test"], "theme is set now");
    // The new session goes to its own origin only.
    assert_eq!(at("https://api.example").cookies[0].1.expose(), "old");
    // `replace` with nothing to replace is a plain save.
    let said = r.save(json!({"name": "user", "replace": true})).await;
    assert_eq!(said.unwrap()["replaced"], false);
    r.done();
}

/// The user agreed to replace one login: no other name and no other site,
/// and not twice.
#[tokio::test]
async fn a_yes_to_replace_holds_for_the_login_that_was_asked_about() {
    let r = rig().await;
    let handle = r.engine.engine.handle();
    let hosts = ["shop.example", "b.example"];
    let scope = hosts
        .iter()
        .fold(Scope::new(), |s, h| s.include(ScopeRule::host(h).unwrap()));
    handle.set_scope(scope);
    let b = json!({"origin": "https://b.example", "page_url": "https://b.example/"});
    let with = |more: Value| {
        let mut body = b.clone();
        for (k, v) in more.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    };
    let old = json!([{"name": "sid", "value": "b-admin"}]);
    r.save(with(json!({ "cookies": old }))).await.unwrap();
    r.save(json!({})).await.unwrap();
    r.save(json!({"name": "user"})).await.unwrap();
    // Asked about admin on shop.example; the yes arrives for another.
    for other in [
        with(json!({"replace": true})),
        json!({"name": "user", "replace": true}),
    ] {
        assert_eq!(r.save(json!({})).await.unwrap_err().code, ErrorCode::Exists);
        assert_eq!(r.save(other).await.unwrap_err().code, ErrorCode::Exists);
    }
    let kept = r.kept();
    let of_b = kept.iter().find(|i| i.origins == ["https://b.example"]);
    assert_eq!(of_b.unwrap().cookies[0].1.expose(), "b-admin");
    // Asked and answered: once.
    assert_eq!(r.save(json!({})).await.unwrap_err().code, ErrorCode::Exists);
    let yes = json!({"replace": true});
    assert_eq!(r.save(yes.clone()).await.unwrap()["replaced"], true);
    assert_eq!(r.save(yes).await.unwrap_err().code, ErrorCode::Exists);
    r.done();
}

/// A row is tagged and opened for the page it belongs to only.
#[tokio::test]
async fn a_row_of_another_origin_than_the_page_is_refused() {
    let r = rig().await;
    let id = r.row("").await;
    for origin in [
        Value::Null,
        json!("https://b.example"),
        json!("http://shop.example"),
        json!("https://shop.example:8443"),
        json!("shop.example"),
    ] {
        for kind in [RequestType::ReplayOpen, RequestType::TagAdd] {
            let mut body = on_shop(id, "x");
            body["origin"] = origin.clone();
            let no = r.ask(kind, body).await.unwrap_err();
            assert_eq!(
                (no.code, &no.detail["field"]),
                (ErrorCode::BadBody, &json!("origin")),
                "{origin}"
            );
        }
    }
    let handle = r.engine.engine.handle();
    assert!(handle.known_tags(9).await.unwrap().is_empty());
    r.done();
}

/// Looking for a token's header reads heads, not the bodies behind them.
#[tokio::test]
async fn a_login_reads_only_the_heads_of_requests() {
    let r = rig().await;
    let handle = r.engine.engine.handle();
    let port = Some(r.listener.port());
    let big = "b".repeat(1024 * 1024);
    let long = "h".repeat(HEAD_CAP);
    let raws = [
        format!("POST /up HTTP/1.1\r\nHost: shop.example\r\nX-Key: {TOKEN}\r\n\r\n{big}"),
        format!("GET /long HTTP/1.1\r\nHost: shop.example\r\nX-Long: {long}\r\n\r\n"),
    ];
    let rows = raws.map(|raw| row(&raw, ToolSource::Proxy, port, Duration::ZERO));
    insert(&handle, rows.into()).await;
    let body = json!({
        "origin": "https://shop.example", "page_url": "https://shop.example/",
        "name": "admin", "tokens": [TOKEN],
    });
    let login = parse_login(body.as_object().unwrap()).unwrap();
    let heads = r.bridge.sent_to(&login).await;
    let sizes: Vec<usize> = heads.iter().map(|h| h.as_bytes().len()).collect();
    assert_eq!(sizes.len(), 2);
    assert!(sizes.iter().all(|n| *n < 200), "{sizes:?}");
    assert_eq!(token_headers(&heads, &login.tokens).0[0].0, "X-Key");
    r.done();
}

/// A page writes its own requests, so it could plant a header for every
/// replay: only the token itself or a scheme before it is taken, and no
/// header that changes the method, the path or the host.
#[tokio::test]
async fn a_page_cannot_plant_a_header_with_its_token() {
    let bad = [
        format!("X-HTTP-Method-Override: DELETE {TOKEN}"),
        format!("X-HTTP-Method-Override: {TOKEN}"),
        format!("X-Method: {TOKEN}"),
        format!("X-Forwarded-Host: {TOKEN}"),
        format!("X-Original-URL: {TOKEN}"),
        format!("X-Rewrite-Url: {TOKEN}"),
        format!("X-Request-URI: {TOKEN}"),
        format!("X-Real-IP: {TOKEN}"),
        format!("Forwarded: {TOKEN}"),
        format!("Proxy-Authorization: Bearer {TOKEN}"),
        format!("X-Role: admin {TOKEN}"),
        format!("Authorization: Bearer {TOKEN} admin"),
        format!("Authorization: Bearer  {TOKEN}"),
    ];
    let good = [
        format!("X-Auth-Token: {TOKEN}"),
        format!("X-Security-Token: {TOKEN}"),
        format!("authorization: bearer {TOKEN}"),
        format!("X-Key: Token {TOKEN}"),
    ];
    let tokens = [Secret::new(TOKEN)];
    let of = |line: &String| {
        let raw = format!("GET / HTTP/1.1\r\nHost: shop.example\r\n{line}\r\n\r\n");
        token_headers(&[HttpMessage::request(raw.into_bytes())], &tokens)
    };
    for line in &bad {
        let (found, unused) = of(line);
        assert!(found.is_empty() && unused == 1, "{line}");
    }
    for line in &good {
        assert_eq!(of(line).0.len(), 1, "{line}");
    }
}

/// A cookie's path is kept with the login.
#[tokio::test]
async fn a_cookie_keeps_its_path() {
    let r = rig().await;
    let cookies = json!([
        {"name": "sid", "value": COOKIE, "path": "/admin"},
        {"name": "theme", "value": "dark"},
        {"name": "tpl", "value": "{{x}}", "path": "/admin"},
    ]);
    let said = r.save(json!({ "cookies": cookies })).await.unwrap();
    assert_eq!((&said["cookies"], &said["skipped"]), (&json!(2), &json!(1)));
    let paths = &r.kept()[0].cookie_paths;
    assert_eq!(paths.len(), 1);
    assert_eq!(paths["sid"], "/admin");
    r.done();
}

#[tokio::test]
async fn a_token_goes_into_the_header_a_request_carried_it_in() {
    let r = rig().await;
    let ua = "Mozilla/5.0-and-some-more";
    r.row(&format!(
        "Authorization: Bearer {TOKEN}\r\nUser-Agent: {ua}\r\n"
    ))
    .await;
    let tokens = json!([TOKEN, ua, "a-token-nobody-ever-sent"]);
    let said = r.save(json!({ "tokens": tokens })).await.unwrap();
    assert_eq!(
        (&said["headers"], &said["unused_tokens"]),
        (&json!(1), &json!(2))
    );
    let (name, value) = &r.kept()[0].headers[0];
    assert_eq!(name, "Authorization");
    assert_eq!(value.expose(), format!("Bearer {TOKEN}"));
    r.done();
}

#[tokio::test]
async fn what_an_identity_cannot_carry_is_counted() {
    let r = rig().await;
    let cookies = json!([
        {"name": "sid", "value": COOKIE},
        {"name": "a b", "value": "x"},
        {"name": "tpl", "value": "{{token}}"},
    ]);
    let said = r.save(json!({ "cookies": cookies })).await.unwrap();
    assert_eq!((&said["cookies"], &said["skipped"]), (&json!(1), &json!(2)));
    // Nothing left to keep is no identity.
    let none = json!({"name": "user", "cookies": [], "tokens": [TOKEN]});
    let no = r.save(none).await.unwrap_err();
    assert_eq!(
        (no.code, &no.detail["field"]),
        (ErrorCode::BadBody, &json!("cookies"))
    );
    let no = r.save(json!({"name": "logged out"})).await.unwrap_err();
    assert_eq!(
        (no.code, &no.detail["field"]),
        (ErrorCode::BadBody, &json!("name"))
    );
    assert_eq!(r.kept().len(), 1);
    r.done();
}

/// All three hold to the strict scope: an empty one holds nothing, and a
/// path rule is checked on the page.
#[tokio::test]
async fn out_of_scope_keeps_tags_and_opens_nothing() {
    let r = rig().await;
    let id = r.row("").await;
    let handle = r.engine.engine.handle();
    let out = [
        Scope::new(),
        Scope::new().include(ScopeRule::host("other.example").unwrap()),
    ];
    for scope in out {
        handle.set_scope(scope);
        let no = r.save(json!({})).await.unwrap_err();
        assert_eq!(no.code, ErrorCode::OutOfScope);
        for (kind, body) in [
            (RequestType::ReplayOpen, on_shop(id, "")),
            (RequestType::TagAdd, on_shop(id, "x")),
        ] {
            assert_eq!(
                r.ask(kind, body).await.unwrap_err().code,
                ErrorCode::OutOfScope
            );
        }
    }
    assert!(r.kept().is_empty());
    assert!(handle.known_tags(9).await.unwrap().is_empty());
    r.done();
}

#[tokio::test]
async fn tags_are_added_by_the_stores_rules_and_known_after() {
    let mut r = rig().await;
    let id = r.row("").await;
    let add = |tag: Value| {
        let mut body = on_shop(id, "");
        body["tag"] = tag;
        r.ask(RequestType::TagAdd, body)
    };
    let (_, said) = add(json!(" #PDF  Generator, idor ,")).await.unwrap();
    assert_eq!(said, json!({"tags": ["idor", "pdf generator"]}));
    for bad in [
        json!(""),
        json!(","),
        json!(7),
        json!("a\u{202e}b"),
        json!("x".repeat(65)),
    ] {
        let no = add(bad).await.unwrap_err();
        assert_eq!(
            (no.code, &no.detail["field"]),
            (ErrorCode::BadBody, &json!("tag"))
        );
    }
    let (_, known) = r.ask(RequestType::TagKnown, json!({})).await.unwrap();
    assert_eq!(known["tags"].as_array().unwrap().len(), 2);
    let tagged = Kept::Tagged {
        id,
        tags: vec!["pdf generator".into(), "idor".into()],
    };
    assert_eq!(r.toasted().await, tagged);
    r.done();
}

/// A row of another listener or tool is none the browser may name.
#[tokio::test]
async fn a_row_that_is_not_the_browsers_is_refused() {
    let r = rig().await;
    let raw = "GET /cart HTTP/1.1\r\nHost: shop.example\r\n\r\n";
    let port = r.listener.port();
    let ids = insert(
        &r.engine.engine.handle(),
        vec![
            row(
                raw,
                ToolSource::Proxy,
                Some(port.wrapping_add(1)),
                Duration::ZERO,
            ),
            row(raw, ToolSource::Recast, Some(port), Duration::ZERO),
        ],
    )
    .await;
    for id in ids {
        for kind in [RequestType::ReplayOpen, RequestType::TagAdd] {
            let no = r.ask(kind, on_shop(id, "x")).await.unwrap_err();
            assert_eq!(
                (no.code, &no.detail["field"]),
                (ErrorCode::BadBody, &json!("history_id"))
            );
        }
    }
    r.done();
}

#[tokio::test]
async fn replay_open_asks_the_ui_and_sends_nothing() {
    let mut r = rig().await;
    let id = r.row("").await;
    for (answer, code) in [
        (SendAnswer::Opened("Replay as"), None),
        (SendAnswer::Busy, Some(ErrorCode::Busy)),
    ] {
        let bridge = r.bridge.clone();
        let body = on_shop(id, "").as_object().cloned().unwrap();
        let kind = RequestType::ReplayOpen;
        let call = tokio::spawn(async move { bridge.handle(Request { id: 1, kind, body }).await });
        let what = super::super::tests::answer_send(&mut r.engine, answer).await;
        assert_eq!(what, SendWhat::Replay(id));
        match (call.await.unwrap(), code) {
            (Ok((_, said)), None) => assert_eq!(said, json!({"place": "Replay as", "sent": false})),
            (Err(e), Some(c)) => assert_eq!(e.code, c),
            (other, _) => panic!("{other:?}"),
        }
    }
    r.done();
}
