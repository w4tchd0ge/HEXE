//! Tests of the Hexglass bridge handler (BX1 `status`, BX3 `status.menu` and
//! `hexe.go`, BX4 `scope.check`, `scope.add_host`, `intercept.set` and the
//! pushes, BX5 `history.find`, `traffic.show`, `recast.open`, `ritual.open`).

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use super::*;
use crate::testkit::engine::RealEngine;
use hexe_core::scope::Scope;

fn req(kind: RequestType, body: Value) -> Request {
    Request {
        id: 1,
        kind,
        body: body.as_object().cloned().unwrap_or_default(),
    }
}

#[tokio::test]
async fn status_reflects_the_engine() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let s = bridge.status().await;
    assert_eq!(s["project"], "demo");
    assert_eq!(s["intercept"]["on"], false);
    assert_eq!(s["intercept"]["pending"], 0);
    handle.intercept().set_enabled(true);
    assert_eq!(bridge.status().await["intercept"]["on"], true);
}

/// `status.menu` is what the app last gave, and the capabilities name
/// `hexe.go` (the popup enables its lens rows on it).
#[tokio::test]
async fn status_carries_the_menu_and_the_capabilities() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    assert_eq!(bridge.status().await["menu"], json!({}));
    let body = json!({
        "letters": { "traffic": "t" },
        "keys": { "menu": "Alt+G" },
        "theme": { "accent": "#aabbcc" },
        "counts": { "held": 2 },
    });
    let told = handle.bridge_menu(BridgeMenu {
        shortcuts: Shortcuts::default(),
        body: body.clone(),
    });
    assert!(!told, "no browser runs: nothing to say");
    let s = bridge.status().await;
    assert_eq!(s["menu"], body);
    let caps: Vec<&str> = s["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert_eq!(
        caps,
        [
            "ping",
            "status",
            "hexe.go",
            "scope.check",
            "scope.add_host",
            "intercept.set",
            "history.find",
            "traffic.show",
            "recast.open",
            "ritual.open",
            "capture.state",
            "credential.offer",
            "canary.watchlist",
            "canary.sighting",
            "replay.open",
            "identity.save",
            "tag.known",
            "tag.add"
        ]
    );
}

/// §3.4: a `[browser]` change while a browser runs with other shortcuts is
/// reported once (the toast), and the next plan writes the new ones.
#[tokio::test]
async fn a_shortcut_change_while_the_browser_runs_is_told_once() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .inner
        .bridge
        .launched("demo", Some(Shortcuts::default()));
    let mut changed = Shortcuts::default();
    changed.0[1] = Some("Alt+Y".into());
    let menu = BridgeMenu {
        shortcuts: changed.clone(),
        body: json!({}),
    };
    assert!(handle.bridge_menu(menu.clone()));
    assert!(!handle.bridge_menu(menu), "said once");
    assert_eq!(handle.inner.bridge.shortcuts(), changed);
    // Back to what the browser has: nothing to say.
    assert!(!handle.bridge_menu(BridgeMenu::default()));
    handle.inner.bridge.launched("", None);
}

/// Answers the next `BrowserGo` the engine sends with `answer`; returns the
/// request it carried.
async fn answer_next(rig: &mut RealEngine, answer: GoAnswer) -> GoRequest {
    loop {
        let n = tokio::time::timeout(crate::testkit::engine::WAIT, rig.rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let EngineNotice::BrowserGo(g) = n {
            g.reply.send(answer);
            return *g;
        }
    }
}

/// `hexe.go` for every place: the UI is asked with the place and (for
/// Traffic and Map only) the checked host, and its answer is relayed.
#[tokio::test]
async fn hexe_go_asks_the_ui_for_every_place() {
    let mut rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    for to in GoTo::ALL {
        let b = bridge.clone();
        let call = tokio::spawn(async move {
            b.handle(req(
                RequestType::HexeGo,
                json!({ "to": to.as_str(), "context": { "host": "Shop.Example", "url": "x" } }),
            ))
            .await
        });
        let asked = answer_next(&mut rig, GoAnswer::Moved(to.title())).await;
        assert_eq!(asked.to, to);
        let want = to.takes_host().then(|| "shop.example".to_owned());
        assert_eq!(asked.host, want, "{}", to.as_str());
        let (kind, body) = call.await.unwrap().unwrap();
        assert_eq!(kind, "ok");
        assert_eq!(body["place"], to.title());
    }
}

/// §2.3: a dialog open in HEXE answers `busy`; no answer in time is `busy`
/// too (nothing moved).
#[tokio::test]
async fn hexe_go_is_busy_while_a_dialog_is_open() {
    let mut rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    let b = bridge.clone();
    let call = tokio::spawn(async move {
        b.handle(req(RequestType::HexeGo, json!({ "to": "held" })))
            .await
    });
    answer_next(&mut rig, GoAnswer::Busy).await;
    let f = call.await.unwrap().unwrap_err();
    assert_eq!(f.code, ErrorCode::Busy);
    assert_eq!(f.message, "HEXE is busy · close its dialog first");
    // A UI that never answers (the request is dropped).
    let b = bridge.clone();
    let call = tokio::spawn(async move {
        b.handle(req(RequestType::HexeGo, json!({ "to": "map" })))
            .await
    });
    loop {
        if let Some(EngineNotice::BrowserGo(g)) = rig.rx.recv().await {
            drop(g);
            break;
        }
    }
    let f = call.await.unwrap().unwrap_err();
    assert_eq!(f.code, ErrorCode::Busy);
}

/// A bad body is `bad_body` naming the field; Recast and Ritual name the
/// verb that opens them with the page (BX5); nothing reaches the UI.
#[tokio::test]
async fn hexe_go_checks_its_body() {
    let mut rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    for (body, field) in [
        (json!({}), "to"),
        (json!({ "to": 3 }), "to"),
        (json!({ "to": "nowhere" }), "to"),
        (json!({ "to": "traffic", "context": "x" }), "context"),
        (
            json!({ "to": "traffic", "context": { "host": 7 } }),
            "context.host",
        ),
        (
            json!({ "to": "traffic", "context": { "host": "a b" } }),
            "context.host",
        ),
        (
            json!({ "to": "map", "context": { "host": "<script>" } }),
            "context.host",
        ),
        (
            json!({ "to": "map", "context": { "host": "x".repeat(300) } }),
            "context.host",
        ),
    ] {
        let f = bridge
            .handle(req(RequestType::HexeGo, body.clone()))
            .await
            .unwrap_err();
        assert_eq!(f.code, ErrorCode::BadBody, "{body}");
        assert_eq!(f.detail["field"], field, "{body}");
    }
    for (to, verb) in [("recast", "recast.open"), ("ritual", "ritual.open")] {
        let f = bridge
            .handle(req(RequestType::HexeGo, json!({ "to": to })))
            .await
            .unwrap_err();
        assert_eq!(f.code, ErrorCode::BadBody);
        assert_eq!(f.detail["field"], "to");
        assert_eq!(f.detail["use"], verb);
    }
    while let Ok(n) = rig.rx.try_recv() {
        assert!(
            !matches!(n, EngineNotice::BrowserGo(_)),
            "nothing was asked"
        );
    }
}

/// No project open: `no_project`, and the UI is not asked.
#[tokio::test]
async fn hexe_go_without_a_project_says_so() {
    let rig = RealEngine::start_with(64, |o| o.paths = None).await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    let f = bridge
        .handle(req(RequestType::HexeGo, json!({ "to": "held" })))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::NoProject);
}

#[test]
fn hosts_are_checked_and_lowercased() {
    assert_eq!(clean_host("Shop.Example").as_deref(), Some("shop.example"));
    assert_eq!(clean_host("127.0.0.1").as_deref(), Some("127.0.0.1"));
    assert_eq!(clean_host("[::1]").as_deref(), Some("[::1]"));
    assert_eq!(clean_host("web_app").as_deref(), Some("web_app"));
    assert_eq!(
        clean_host("xn--bcher-kva.example").as_deref(),
        Some("xn--bcher-kva.example")
    );
    for bad in [
        "",
        "a b",
        "a/b",
        ".x",
        "[]",
        "[zz]",
        "é.example",
        "a\u{202e}b",
        "x:80",
    ] {
        assert_eq!(clean_host(bad), None, "{bad:?}");
    }
}

/// "No message is a silent no-op" (design §5): every type gets an answer;
/// a built one with an empty body says which field is wrong, an unbuilt one
/// names its phase.
#[tokio::test]
async fn every_type_gets_a_reply() {
    let rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    for kind in RequestType::ALL {
        if matches!(kind, RequestType::Hello | RequestType::Ping) {
            continue; // answered by the session itself (core tests)
        }
        let got = tokio::time::timeout(
            Duration::from_secs(5),
            bridge.handle(Request {
                id: 1,
                kind,
                body: Default::default(),
            }),
        )
        .await
        .unwrap_or_else(|_| panic!("{} got no answer", kind.as_str()));
        match kind {
            RequestType::Status => assert_eq!(got.unwrap().1["project"], "demo"),
            // BX7: the watchlist needs no body.
            RequestType::CanaryWatchlist => assert_eq!(got.unwrap().1["ids"], json!([])),
            // BX9: the known tags need no body either.
            RequestType::TagKnown => assert_eq!(got.unwrap().1["tags"], json!([])),
            RequestType::HexeGo
            | RequestType::ScopeCheck
            | RequestType::ScopeAddHost
            | RequestType::InterceptSet
            | RequestType::HistoryFind
            | RequestType::TrafficShow
            | RequestType::RecastOpen
            | RequestType::RitualOpen
            | RequestType::CaptureState
            | RequestType::CredentialOffer
            | RequestType::ReplayOpen
            | RequestType::IdentitySave
            | RequestType::TagAdd
            | RequestType::CanarySighting => {
                let f = got.unwrap_err();
                assert_eq!(f.code, ErrorCode::BadBody, "{}", kind.as_str());
                assert!(f.detail["field"].is_string(), "{}", kind.as_str());
            }
            _ => {
                let f = got.unwrap_err();
                assert_eq!(f.code, ErrorCode::Internal);
                assert!(
                    f.detail["phase"].as_str().unwrap().starts_with("BX"),
                    "{}",
                    kind.as_str()
                );
            }
        }
    }
}

/// Every capability `status` names is a type the handler answers (the
/// popup enables a row on it).
#[test]
fn capabilities_are_built_types() {
    for c in CAPABILITIES {
        assert!(RequestType::parse(c).is_some(), "{c}");
    }
}

// ---- BX4: scope.check -----------------------------------------------------------

fn include(host: &str) -> hexe_core::scope::ScopeRule {
    hexe_core::scope::ScopeRule::host(host).unwrap()
}

fn statuses(body: &Value) -> Vec<(String, String)> {
    body["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["status"].as_str().unwrap().to_owned(),
                r["why"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

/// `in`, `out` and `excluded` from the project scope; the URL is echoed.
#[tokio::test]
async fn scope_check_classifies_each_url() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle.set_scope(
        Scope::new()
            .include(include("shop.example"))
            .exclude(include("admin.shop.example")),
    );
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (kind, body) = bridge
        .handle(req(
            RequestType::ScopeCheck,
            json!({ "urls": [
                "https://shop.example/cart?x=1",
                "http://cdn.example/a.js",
                "https://admin.shop.example/",
            ] }),
        ))
        .await
        .unwrap();
    assert_eq!(kind, "ok");
    assert_eq!(body["results"][0]["url"], "https://shop.example/cart?x=1");
    assert_eq!(
        statuses(&body),
        [
            ("in".to_owned(), String::new()),
            ("out".to_owned(), String::new()),
            ("excluded".to_owned(), String::new()),
        ]
    );
    assert!(body["generation"].as_u64().unwrap() >= 1);
}

/// With the managed listener live, what it would refuse is `refused` and
/// says why (`out-of-scope` is the one adding the host fixes).
#[tokio::test]
async fn scope_check_says_what_this_browser_refuses() {
    use hexe_core::browser::listener::{ListenerOptions, ManagedListener, FIRST_EXCHANGE_ID};
    use hexe_core::browser::policy::{LandingInfo, OwnListeners};
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle.set_scope(Scope::new().include(include("shop.example")));
    let tmp = tempfile::tempdir().unwrap();
    let ca = Arc::new(hexe_core::cert::CertAuthority::load_or_create_private(tmp.path()).unwrap());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let listener = ManagedListener::start(
        ca,
        handle.scope().clone(),
        Arc::new(hexe_core::proxy::PassThrough),
        tx,
        ListenerOptions {
            listen: "127.0.0.1:0".parse().unwrap(),
            block_out_of_scope: true,
            landing: LandingInfo {
                project: "p".into(),
                ca_name: "c".into(),
                ca_pem: String::new(),
            },
            client: hexe_core::net::ClientConfig::default(),
            first_exchange_id: FIRST_EXCHANGE_ID,
            own_listeners: OwnListeners::default(),
            pages: hexe_core::page::SharedPageStyle::default(),
            rewriter: Default::default(),
        },
    )
    .await
    .unwrap();
    let own = listener.local_addr().unwrap();
    handle
        .inner
        .browser
        .set_live_for_test(Some(Arc::new(listener)));
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (_, body) = bridge
        .handle(req(
            RequestType::ScopeCheck,
            json!({ "urls": [
                "https://shop.example/",
                "https://cdn.example/",
                format!("http://{own}/"),
                "http://169.254.169.254/latest",
                "https://[::1]:8443/x",
            ] }),
        ))
        .await
        .unwrap();
    assert_eq!(
        statuses(&body),
        [
            ("in".to_owned(), String::new()),
            ("refused".to_owned(), "out-of-scope".to_owned()),
            ("refused".to_owned(), "own-port".to_owned()),
            ("refused".to_owned(), "link-local".to_owned()),
            ("refused".to_owned(), "out-of-scope".to_owned()),
        ]
    );
    handle.inner.browser.set_live_for_test(None);
}

/// A bad `urls` is `bad_body` naming it: missing, empty, over 64, not a
/// string, not http(s), too long.
#[tokio::test]
async fn scope_check_checks_its_urls() {
    let rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    let many: Vec<String> = (0..65).map(|i| format!("https://h{i}.example/")).collect();
    for body in [
        json!({}),
        json!({ "urls": "https://a.example/" }),
        json!({ "urls": [] }),
        json!({ "urls": many }),
        json!({ "urls": [7] }),
        json!({ "urls": ["javascript:alert(1)"] }),
        json!({ "urls": ["file:///etc/passwd"] }),
        json!({ "urls": ["https://a b/"] }),
        json!({ "urls": [format!("https://a.example/{}", "x".repeat(9000))] }),
    ] {
        let f = bridge
            .handle(req(RequestType::ScopeCheck, body.clone()))
            .await
            .unwrap_err();
        assert_eq!(f.code, ErrorCode::BadBody, "{body}");
        assert_eq!(f.detail["field"], "urls", "{body}");
    }
    // 64 is fine.
    let ok: Vec<String> = (0..64).map(|i| format!("https://h{i}.example/")).collect();
    assert!(bridge
        .handle(req(RequestType::ScopeCheck, json!({ "urls": ok })))
        .await
        .is_ok());
}

/// The generation grows when the scope changes, whoever changed it, and
/// only then; `status` carries it.
#[tokio::test]
async fn the_scope_generation_follows_the_scope() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let g0 = bridge.status().await["scope_generation"].as_u64().unwrap();
    assert_eq!(
        bridge.status().await["scope_generation"].as_u64().unwrap(),
        g0
    );
    handle.set_scope(Scope::new().include(include("a.example")));
    let g1 = bridge.status().await["scope_generation"].as_u64().unwrap();
    assert_eq!(g1, g0 + 1);
    // The same rules again: no change.
    handle.set_scope(Scope::new().include(include("a.example")));
    assert_eq!(
        bridge.status().await["scope_generation"].as_u64().unwrap(),
        g1
    );
}

/// The tick's pushes: `event.intercept` and `event.scope_changed` only when
/// their part moved, then `event.status`; nothing when nothing moved.
#[test]
fn changes_push_what_moved() {
    let a =
        json!({ "intercept": { "on": false, "pending": 0 }, "scope_generation": 1, "menu": {} });
    assert!(changes(Some(&a), &a).is_empty());
    let mut b = a.clone();
    b["intercept"] = json!({ "on": true, "pending": 1 });
    let kinds: Vec<_> = changes(Some(&a), &b).into_iter().map(|c| c.0).collect();
    assert_eq!(kinds, ["event.intercept", "event.status"]);
    assert_eq!(
        changes(Some(&a), &b)[0].1,
        json!({ "on": true, "pending": 1 })
    );
    let mut c = a.clone();
    c["scope_generation"] = json!(2);
    let got = changes(Some(&a), &c);
    assert_eq!(got[0], ("event.scope_changed", json!({ "generation": 2 })));
    assert_eq!(got.len(), 2);
    let mut d = a.clone();
    d["menu"] = json!({ "counts": {} });
    let kinds: Vec<_> = changes(Some(&a), &d).into_iter().map(|c| c.0).collect();
    assert_eq!(kinds, ["event.status"]);
    // BX7: the watchlist's generation.
    let mut e = a.clone();
    e["canary_generation"] = json!(3);
    let got = changes(Some(&a), &e);
    assert_eq!(got[0], ("event.canary_changed", json!({ "generation": 3 })));
    assert_eq!(got.len(), 2);
}

// ---- BX4: intercept.set ---------------------------------------------------------

/// Answers the next `BrowserIntercept` with `answer`; returns what it asked.
async fn answer_intercept(rig: &mut RealEngine, answer: InterceptAnswer) -> bool {
    loop {
        let n = tokio::time::timeout(crate::testkit::engine::WAIT, rig.rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let EngineNotice::BrowserIntercept(a) = n {
            a.reply.send(answer);
            return a.on;
        }
    }
}

/// The UI is asked (it runs the `Ctrl+T` path) and its answer is the reply:
/// `{on, forwarded}`, or `busy`.
#[tokio::test]
async fn intercept_set_asks_the_ui() {
    let mut rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    let b = bridge.clone();
    let call = tokio::spawn(async move {
        b.handle(req(RequestType::InterceptSet, json!({ "on": false })))
            .await
    });
    let asked = answer_intercept(
        &mut rig,
        InterceptAnswer::Done {
            on: false,
            forwarded: 3,
        },
    )
    .await;
    assert!(!asked);
    let (kind, body) = call.await.unwrap().unwrap();
    assert_eq!(kind, "ok");
    assert_eq!(body, json!({ "on": false, "forwarded": 3 }));
    let b = bridge.clone();
    let call = tokio::spawn(async move {
        b.handle(req(RequestType::InterceptSet, json!({ "on": true })))
            .await
    });
    assert!(answer_intercept(&mut rig, InterceptAnswer::Busy).await);
    assert_eq!(call.await.unwrap().unwrap_err().code, ErrorCode::Busy);
    for body in [json!({}), json!({ "on": "yes" }), json!({ "on": 1 })] {
        let f = bridge
            .handle(req(RequestType::InterceptSet, body))
            .await
            .unwrap_err();
        assert_eq!(f.detail["field"], "on");
    }
}

// ---- BX4: scope.add_host ---------------------------------------------------------

/// Answers the next `BrowserScope` with `answer`; returns the ask.
async fn answer_scope(rig: &mut RealEngine, answer: ScopeAnswer) -> ScopeAsk {
    loop {
        let n = tokio::time::timeout(crate::testkit::engine::WAIT, rig.rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let EngineNotice::BrowserScope(a) = n {
            a.reply.send(answer);
            return *a;
        }
    }
}

/// Waits (bounded) for the decision push.
async fn decision(handle: &EngineHandle) -> Value {
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let got = handle.inner.bridge.take_pushed();
        if let Some((_, body)) = got.into_iter().find(|(k, _)| k == "event.scope_decision") {
            return body;
        }
        assert!(
            tokio::time::Instant::now() < end,
            "no event.scope_decision in 5 s"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// `pending_operator` as soon as the question is on screen; the operator's
/// yes or no follows as `event.scope_decision`, and a withdrawn question
/// reads as no.
#[tokio::test]
async fn scope_add_host_replies_pending_then_pushes_the_decision() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    for (answer, accepted) in [(Some(true), true), (Some(false), false), (None, false)] {
        let b = bridge.clone();
        let call = tokio::spawn(async move {
            b.handle(req(
                RequestType::ScopeAddHost,
                json!({ "host": "Shop.Example", "subdomains": true }),
            ))
            .await
        });
        let ask = answer_scope(&mut rig, ScopeAnswer::Asking).await;
        assert_eq!((ask.host.as_str(), ask.subdomains), ("shop.example", true));
        let (kind, body) = call.await.unwrap().unwrap();
        assert_eq!(kind, "pending_operator");
        assert_eq!(body, json!({ "host": "shop.example", "subdomains": true }));
        match answer {
            Some(a) => ask.decided.send(a),
            None => drop(ask),
        }
        assert_eq!(
            decision(&handle).await,
            json!({ "host": "shop.example", "subdomains": true, "accepted": accepted })
        );
    }
}

/// The immediate answers that are not a question: already in, excluded,
/// not a rule, busy.
#[tokio::test]
async fn scope_add_host_says_why_it_did_not_ask() {
    let mut rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    for (answer, want) in [
        (ScopeAnswer::AlreadyIn, Ok("ok")),
        (ScopeAnswer::Excluded, Err(ErrorCode::Denied)),
        (ScopeAnswer::NotARule, Err(ErrorCode::BadBody)),
        (ScopeAnswer::Busy, Err(ErrorCode::Busy)),
    ] {
        let b = bridge.clone();
        let call = tokio::spawn(async move {
            b.handle(req(
                RequestType::ScopeAddHost,
                json!({ "host": "a.example" }),
            ))
            .await
        });
        answer_scope(&mut rig, answer).await;
        let got = call.await.unwrap();
        match want {
            Ok(kind) => {
                let (k, body) = got.unwrap();
                assert_eq!(k, kind);
                assert_eq!(body["status"], "in");
            }
            Err(code) => assert_eq!(got.unwrap_err().code, code, "{answer:?}"),
        }
    }
}

/// D9: a wildcard needs a DNS name of two labels or more; the host is
/// checked like `hexe.go`'s; nothing reaches the UI.
#[tokio::test]
async fn scope_add_host_checks_its_body() {
    let mut rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    for (body, field) in [
        (json!({}), "host"),
        (json!({ "host": 3 }), "host"),
        (json!({ "host": "a b" }), "host"),
        (
            json!({ "host": "a.example", "subdomains": "yes" }),
            "subdomains",
        ),
        (
            json!({ "host": "localhost", "subdomains": true }),
            "subdomains",
        ),
        (
            json!({ "host": "10.0.0.5", "subdomains": true }),
            "subdomains",
        ),
        (json!({ "host": "[::1]", "subdomains": true }), "subdomains"),
    ] {
        let f = bridge
            .handle(req(RequestType::ScopeAddHost, body.clone()))
            .await
            .unwrap_err();
        assert_eq!(f.code, ErrorCode::BadBody, "{body}");
        assert_eq!(f.detail["field"], field, "{body}");
    }
    while let Ok(n) = rig.rx.try_recv() {
        assert!(!matches!(n, EngineNotice::BrowserScope(_)), "nothing asked");
    }
    assert!(takes_subdomains("shop.example"));
    assert!(!takes_subdomains("example"));
    assert!(!takes_subdomains("127.0.0.1"));
    assert!(
        !takes_subdomains("1.2.3"),
        "not an IP, but no DNS name either"
    );
}

/// No project: neither control verb reaches the UI for scope.
#[tokio::test]
async fn scope_add_host_without_a_project_says_so() {
    let rig = RealEngine::start_with(64, |o| o.paths = None).await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    let f = bridge
        .handle(req(
            RequestType::ScopeAddHost,
            json!({ "host": "a.example" }),
        ))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::NoProject);
}

#[tokio::test]
async fn starts_on_loopback() {
    let rig = RealEngine::start().await;
    let config = BridgeConfig {
        secret: hexe_core::bridge::auth::Secret::generate().unwrap(),
        extension_id: "abcdefghijklmnopabcdefghijklmnop".into(),
    };
    let l = start(rig.engine.handle(), "demo".into(), config)
        .await
        .unwrap();
    assert!(l.local_addr().ip().is_loopback());
    assert!(!l.connected());
    l.shutdown().await;
}

// ---- BX5: send to HEXE ---------------------------------------------------------------

use hexe_core::browser::listener::ManagedListener;
use hexe_core::history::{HistoryId, NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;
use std::time::SystemTime;

/// A live managed listener for `handle` (this browser's rows carry its
/// port); `block` refuses out-of-scope hosts.
pub(super) async fn live_listener(
    handle: &EngineHandle,
    block: bool,
) -> (Arc<ManagedListener>, tempfile::TempDir) {
    use hexe_core::browser::listener::{ListenerOptions, FIRST_EXCHANGE_ID};
    use hexe_core::browser::policy::{LandingInfo, OwnListeners};
    let tmp = tempfile::tempdir().unwrap();
    let ca = Arc::new(hexe_core::cert::CertAuthority::load_or_create_private(tmp.path()).unwrap());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let listener = Arc::new(
        ManagedListener::start(
            ca,
            handle.scope().clone(),
            Arc::new(hexe_core::proxy::PassThrough),
            tx,
            ListenerOptions {
                listen: "127.0.0.1:0".parse().unwrap(),
                block_out_of_scope: block,
                landing: LandingInfo {
                    project: "p".into(),
                    ca_name: "c".into(),
                    ca_pem: String::new(),
                },
                client: hexe_core::net::ClientConfig::default(),
                first_exchange_id: FIRST_EXCHANGE_ID,
                own_listeners: OwnListeners::default(),
                pages: hexe_core::page::SharedPageStyle::default(),
                rewriter: Default::default(),
            },
        )
        .await
        .unwrap(),
    );
    handle
        .inner
        .browser
        .set_live_for_test(Some(listener.clone()));
    (listener, tmp)
}

/// A history row `raw` to `https://shop.example`, from `source` through
/// `port`, started `ago` before now.
pub(super) fn row(raw: &str, source: ToolSource, port: Option<u16>, ago: Duration) -> NewEntry {
    let mut e = NewEntry::new(
        source,
        Target::new(Scheme::Https, "shop.example", 443),
        HttpMessage::request(raw.as_bytes().to_vec()),
        Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
    );
    e.listener_port = port;
    e.started = SystemTime::now() - ago;
    e
}

pub(super) async fn insert(handle: &EngineHandle, rows: Vec<NewEntry>) -> Vec<HistoryId> {
    let h = handle.history().unwrap();
    h.insert(rows).await.unwrap().iter().map(|s| s.id).collect()
}

async fn count(handle: &EngineHandle) -> u64 {
    handle
        .history()
        .unwrap()
        .count(hexe_core::history::HistoryQuery::default())
        .await
        .unwrap()
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// Answers the next `BrowserSend` with `answer`; returns what it asked.
pub(super) async fn answer_send(rig: &mut RealEngine, answer: SendAnswer) -> SendWhat {
    loop {
        let n = tokio::time::timeout(crate::testkit::engine::WAIT, rig.rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let EngineNotice::BrowserSend(a) = n {
            a.reply.send(answer);
            return a.what;
        }
    }
}

/// Runs `kind` with `body` while the UI answers `answer`; returns the
/// reply and what the UI was asked.
async fn sent(
    rig: &mut RealEngine,
    bridge: &EngineBridge,
    kind: RequestType,
    body: Value,
    answer: SendAnswer,
) -> (Result<Answer, Failure>, SendWhat) {
    let b = bridge.clone();
    let call = tokio::spawn(async move { b.handle(req(kind, body)).await });
    let what = answer_send(rig, answer).await;
    (call.await.unwrap(), what)
}

/// `history.find`: this browser's rows (its listener's port, Proxy) for
/// exactly that method and URL, inside the window, closest in time first.
#[tokio::test]
async fn history_find_finds_this_browsers_rows_closest_first() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let (l, _tmp) = live_listener(&handle, false).await;
    let port = l.port();
    let get = "GET /cart HTTP/1.1\r\nHost: shop.example\r\n\r\n";
    let ids = insert(
        &handle,
        vec![
            row(
                get,
                ToolSource::Proxy,
                Some(port),
                Duration::from_millis(2000),
            ),
            row(
                get,
                ToolSource::Proxy,
                Some(port),
                Duration::from_millis(100),
            ),
            row(
                get,
                ToolSource::Proxy,
                Some(port.wrapping_add(1)),
                Duration::ZERO,
            ),
            row(get, ToolSource::Proxy, None, Duration::ZERO),
            row(get, ToolSource::Recast, Some(port), Duration::ZERO),
            row(
                "POST /cart HTTP/1.1\r\nHost: shop.example\r\n\r\n",
                ToolSource::Proxy,
                Some(port),
                Duration::ZERO,
            ),
            row(
                "GET /cart?x=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n",
                ToolSource::Proxy,
                Some(port),
                Duration::ZERO,
            ),
            row(get, ToolSource::Proxy, Some(port), Duration::from_secs(30)),
        ],
    )
    .await;
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let find = |window: Option<u64>| {
        let mut body = json!({ "method": "GET", "url": "https://shop.example/cart#frag", "started_ms": now_ms() });
        if let Some(w) = window {
            body["window_ms"] = json!(w);
        }
        req(RequestType::HistoryFind, body)
    };
    let (kind, body) = bridge.handle(find(None)).await.unwrap();
    assert_eq!(kind, "ok");
    let got: Vec<i64> = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["history_id"].as_i64().unwrap())
        .collect();
    assert_eq!(
        got,
        [ids[1].0, ids[0].0],
        "closest first; others are not this request"
    );
    assert_eq!(body["total"], 2);
    assert_eq!(body["rows"][0]["status"], 200);
    assert!(body["rows"][0]["started_ms"].as_u64().unwrap() > 0);
    // A narrower window keeps only the close one.
    let (_, body) = bridge.handle(find(Some(1000))).await.unwrap();
    assert_eq!(body["total"], 1);
    handle.inner.browser.set_live_for_test(None);
}

/// BX5 review: a page at `/` that made hundreds of calls after it loaded
/// (`/` prefixes them all) is still found, past the first page of rows.
#[tokio::test]
async fn history_find_sees_a_root_page_past_its_own_calls() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let (l, _tmp) = live_listener(&handle, false).await;
    let port = l.port();
    let mut rows = vec![row(
        "GET / HTTP/1.1\r\nHost: shop.example\r\n\r\n",
        ToolSource::Proxy,
        Some(port),
        Duration::from_millis(500),
    )];
    for i in 0..450 {
        rows.push(row(
            &format!("GET /api/{i} HTTP/1.1\r\nHost: shop.example\r\n\r\n"),
            ToolSource::Proxy,
            Some(port),
            Duration::from_millis(100),
        ));
    }
    let ids = insert(&handle, rows).await;
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let body = json!({ "method": "GET", "url": "https://shop.example/", "started_ms": now_ms() });
    let (_, body) = bridge
        .handle(req(RequestType::HistoryFind, body))
        .await
        .unwrap();
    assert_eq!(body["total"], 1, "{body}");
    assert_eq!(body["rows"][0]["history_id"].as_i64(), Some(ids[0].0));
    handle.inner.browser.set_live_for_test(None);
}

/// No row in the window: an empty answer, not an error (the menu says
/// `not recorded · reload the page`); at most five rows.
#[tokio::test]
async fn history_find_is_bounded() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let (l, _tmp) = live_listener(&handle, false).await;
    let get = "GET /a HTTP/1.1\r\nHost: shop.example\r\n\r\n";
    insert(
        &handle,
        (0..8)
            .map(|i| {
                row(
                    get,
                    ToolSource::Proxy,
                    Some(l.port()),
                    Duration::from_millis(i * 10),
                )
            })
            .collect(),
    )
    .await;
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (_, body) = bridge
        .handle(req(
            RequestType::HistoryFind,
            json!({ "method": "GET", "url": "https://shop.example/a", "started_ms": now_ms() }),
        ))
        .await
        .unwrap();
    assert_eq!(body["rows"].as_array().unwrap().len(), MAX_FOUND);
    assert_eq!(body["total"], 8);
    let (_, body) = bridge
        .handle(req(
            RequestType::HistoryFind,
            json!({ "method": "GET", "url": "https://shop.example/none", "started_ms": now_ms() }),
        ))
        .await
        .unwrap();
    assert_eq!(body, json!({ "rows": [], "total": 0 }));
    handle.inner.browser.set_live_for_test(None);
}

/// What the listener refuses is `not_recorded` with its `why` (the popup's
/// `refused · not recorded`); an excluded URL is `out_of_scope`; no live
/// browser is `not_recorded`.
#[tokio::test]
async fn history_find_says_refused_and_out_of_scope() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let find = |url: String| {
        req(
            RequestType::HistoryFind,
            json!({ "method": "GET", "url": url, "started_ms": now_ms() }),
        )
    };
    let f = bridge
        .handle(find("https://shop.example/".into()))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::NotRecorded, "no browser runs");
    handle.set_scope(
        Scope::new()
            .include(include("shop.example"))
            .exclude(include("admin.shop.example")),
    );
    let (l, _tmp) = live_listener(&handle, true).await;
    let own = l.local_addr().unwrap();
    for (url, why) in [
        ("https://cdn.example/".to_owned(), "out-of-scope"),
        (format!("http://{own}/"), "own-port"),
    ] {
        let f = bridge.handle(find(url.clone())).await.unwrap_err();
        assert_eq!(f.code, ErrorCode::NotRecorded, "{url}");
        assert_eq!(f.detail["why"], why, "{url}");
    }
    let f = bridge
        .handle(find("https://admin.shop.example/".into()))
        .await
        .unwrap_err();
    assert_eq!(f.code, ErrorCode::OutOfScope);
    handle.inner.browser.set_live_for_test(None);
}

/// A bad body names its field; nothing is read.
#[tokio::test]
async fn history_find_checks_its_body() {
    let rig = RealEngine::start().await;
    let bridge = EngineBridge::new(rig.engine.handle(), "demo".into());
    let ok = json!({ "method": "GET", "url": "https://a.example/", "started_ms": 1 });
    let with = |k: &str, v: Value| {
        let mut b = ok.clone();
        b[k] = v;
        b
    };
    for (body, field) in [
        (with("method", json!(null)), "method"),
        (with("method", json!("GE T")), "method"),
        (with("method", json!("G".repeat(17))), "method"),
        (with("url", json!(7)), "url"),
        (with("url", json!("javascript:alert(1)")), "url"),
        (
            with(
                "url",
                json!(format!("https://a.example/{}", "x".repeat(3000))),
            ),
            "url",
        ),
        (with("started_ms", json!("now")), "started_ms"),
        (with("started_ms", json!(-1)), "started_ms"),
        (with("window_ms", json!(10_001)), "window_ms"),
        (with("window_ms", json!("1")), "window_ms"),
    ] {
        let f = bridge
            .handle(req(RequestType::HistoryFind, body.clone()))
            .await
            .unwrap_err();
        assert_eq!(f.code, ErrorCode::BadBody, "{body}");
        assert_eq!(f.detail["field"], field, "{body}");
    }
}

/// `recast.open {history_id}`: the UI gets the row's **exact** wire bytes
/// and target, the provenance names the page and the row; the reply says
/// `sent: false`. History does not grow (nothing was sent).
#[tokio::test]
async fn recast_open_gives_the_exact_wire_bytes_and_sends_nothing() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let (l, _tmp) = live_listener(&handle, false).await;
    let raw = "GET /cart?b=2&a=1 HTTP/1.1\r\nhOsT: shop.example\r\nX-Odd:   spaced  \r\nCookie: s=1; t=2\r\n\r\n";
    let id = insert(
        &handle,
        vec![row(raw, ToolSource::Proxy, Some(l.port()), Duration::ZERO)],
    )
    .await[0];
    let before = count(&handle).await;
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    for (kind, tool) in [
        (RequestType::RecastOpen, SendTool::Recast),
        (RequestType::RitualOpen, SendTool::Ritual),
    ] {
        let (got, what) = sent(
            &mut rig,
            &bridge,
            kind,
            json!({ "history_id": id.0, "provenance": { "page_url": "https://shop.example/cart?b=2&a=1#x" } }),
            SendAnswer::Opened(tool.title()),
        )
        .await;
        let (k, body) = got.unwrap();
        assert_eq!(k, "ok");
        assert_eq!(body, json!({ "place": tool.title(), "sent": false }));
        let SendWhat::Open { tool: t, prepared } = what else {
            panic!("not an open")
        };
        assert_eq!(t, tool);
        assert_eq!(prepared.request.as_bytes(), raw.as_bytes(), "byte-exact");
        assert_eq!(
            prepared.target,
            Target::new(Scheme::Https, "shop.example", 443)
        );
        assert_eq!(prepared.provenance.kind, SendKind::Page(id));
        assert_eq!(
            prepared.provenance.request,
            "GET https://shop.example/cart?b=2&a=1"
        );
        assert_eq!(prepared.provenance.how(), "wire bytes, not sent");
    }
    assert_eq!(count(&handle).await, before, "nothing was sent");
    handle.inner.browser.set_live_for_test(None);
}

/// A link builds a GET carrying the origin's session (the newest in-scope
/// same-origin row's `Cookie`), never sent.
#[tokio::test]
async fn a_link_builds_a_get_with_the_session() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle.set_scope(Scope::new().include(include("shop.example")));
    let (l, _tmp) = live_listener(&handle, false).await;
    insert(
        &handle,
        vec![row(
            "GET /home HTTP/1.1\r\nHost: shop.example\r\nCookie: s=1\r\nUser-Agent: UA\r\n\r\n",
            ToolSource::Proxy,
            Some(l.port()),
            Duration::ZERO,
        )],
    )
    .await;
    let before = count(&handle).await;
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (got, what) = sent(
        &mut rig,
        &bridge,
        RequestType::RitualOpen,
        json!({ "link": { "url": "https://shop.example/next?p=1" }, "provenance": { "page_url": "https://shop.example/home" } }),
        SendAnswer::Opened("Ritual"),
    )
    .await;
    assert_eq!(got.unwrap().0, "ok");
    let SendWhat::Open { prepared, .. } = what else {
        panic!("not an open")
    };
    let text = String::from_utf8_lossy(prepared.request.as_bytes()).into_owned();
    assert!(
        text.starts_with("GET /next?p=1 HTTP/1.1\r\nHost: shop.example\r\n"),
        "{text}"
    );
    assert!(text.contains("Cookie: s=1\r\n"), "{text}");
    assert_eq!(prepared.provenance.kind, SendKind::Link);
    assert_eq!(prepared.provenance.carried, ["Cookie"]);
    assert_eq!(
        prepared.provenance.page.as_deref(),
        Some("https://shop.example/home")
    );
    assert_eq!(count(&handle).await, before, "nothing was sent");
    handle.inner.browser.set_live_for_test(None);
}

/// A form builds its request as the browser would: POST multipart with
/// `Origin` from the page, GET with the query replaced.
#[tokio::test]
async fn a_form_builds_the_browsers_request() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (got, what) = sent(
        &mut rig,
        &bridge,
        RequestType::RecastOpen,
        json!({
            "form": {
                "action": "https://shop.example/login?next=/a#f",
                "method": "post",
                "enctype": "multipart/form-data",
                "fields": [
                    { "name": "user", "value": "ann" },
                    { "name": "avatar", "file": { "name": "me.png", "type": "image/png" } },
                ],
            },
            "provenance": { "page_url": "https://shop.example/signin" },
        }),
        SendAnswer::Opened("Recast"),
    )
    .await;
    assert_eq!(got.unwrap().0, "ok");
    let SendWhat::Open { prepared, .. } = what else {
        panic!("not an open")
    };
    let text = String::from_utf8_lossy(prepared.request.as_bytes()).into_owned();
    assert!(
        text.starts_with("POST /login?next=/a HTTP/1.1\r\nHost: shop.example\r\n"),
        "{text}"
    );
    assert!(
        text.contains("\r\nOrigin: https://shop.example\r\n"),
        "{text}"
    );
    assert!(
        text.contains("\r\nContent-Type: multipart/form-data; boundary=----HexeFormBoundary"),
        "{text}"
    );
    assert!(text.contains("name=\"user\"\r\n\r\nann\r\n"), "{text}");
    assert!(
        text.contains("filename=\"me.png\"\r\nContent-Type: image/png\r\n\r\n\r\n"),
        "{text}"
    );
    assert_eq!(
        prepared.provenance.kind,
        SendKind::Form(
            hexe_core::bridge::template::FormMethod::Post,
            hexe_core::bridge::template::Enctype::Multipart
        )
    );
    assert_eq!(prepared.provenance.files_left_out, 1);
    assert_eq!(
        prepared.provenance.how(),
        "built, 1 file left out, not sent"
    );
    // GET: the action's query is replaced, no body, no Origin.
    let (_, what) = sent(
        &mut rig,
        &bridge,
        RequestType::RecastOpen,
        json!({ "form": {
            "action": "https://shop.example/search?old=1",
            "method": "GET",
            "fields": [{ "name": "q", "value": "a b" }],
        } }),
        SendAnswer::Opened("Recast"),
    )
    .await;
    let SendWhat::Open { prepared, .. } = what else {
        panic!("not an open")
    };
    let text = String::from_utf8_lossy(prepared.request.as_bytes()).into_owned();
    assert!(text.starts_with("GET /search?q=a+b HTTP/1.1\r\n"), "{text}");
    assert!(
        !text.contains("Origin:") && !text.contains("Content-"),
        "{text}"
    );
    assert!(text.ends_with("\r\n\r\n"), "{text}");
}

/// The open bodies: exactly one source; each checked; scope and this
/// browser's rows only; the UI's `busy`; nothing reaches the UI on an error.
#[tokio::test]
async fn open_checks_its_body() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle.set_scope(Scope::new().exclude(include("admin.shop.example")));
    let (l, _tmp) = live_listener(&handle, false).await;
    let raw = "GET / HTTP/1.1\r\nHost: shop.example\r\n\r\n";
    let ids = insert(
        &handle,
        vec![
            row(raw, ToolSource::Proxy, Some(l.port()), Duration::ZERO),
            row(
                raw,
                ToolSource::Proxy,
                Some(l.port().wrapping_add(1)),
                Duration::ZERO,
            ),
            row(raw, ToolSource::Recast, Some(l.port()), Duration::ZERO),
        ],
    )
    .await;
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let form = json!({ "action": "https://shop.example/x", "fields": [] });
    for (body, code, field) in [
        (json!({}), ErrorCode::BadBody, "history_id"),
        (
            json!({ "history_id": ids[0].0, "link": { "url": "https://a/" } }),
            ErrorCode::BadBody,
            "history_id",
        ),
        (json!({ "history_id": 0 }), ErrorCode::BadBody, "history_id"),
        (
            json!({ "history_id": "1" }),
            ErrorCode::BadBody,
            "history_id",
        ),
        (
            json!({ "history_id": 999_999 }),
            ErrorCode::BadBody,
            "history_id",
        ),
        (
            json!({ "history_id": ids[1].0 }),
            ErrorCode::BadBody,
            "history_id",
        ),
        (
            json!({ "history_id": ids[2].0 }),
            ErrorCode::BadBody,
            "history_id",
        ),
        (json!({ "link": "https://a/" }), ErrorCode::BadBody, "link"),
        (
            json!({ "link": { "url": "javascript:alert(1)" } }),
            ErrorCode::BadBody,
            "link.url",
        ),
        (
            json!({ "link": { "url": "https://admin.shop.example/" } }),
            ErrorCode::OutOfScope,
            "",
        ),
        (
            json!({ "form": { "action": "ftp://x/" } }),
            ErrorCode::BadBody,
            "form.action",
        ),
        (
            json!({ "form": { "action": "https://a/", "method": "dialog" } }),
            ErrorCode::BadBody,
            "form.method",
        ),
        (
            json!({ "form": form.clone(), "provenance": "x" }),
            ErrorCode::BadBody,
            "provenance",
        ),
        (
            json!({ "form": form.clone(), "provenance": { "page_url": "javascript:x" } }),
            ErrorCode::BadBody,
            "provenance.page_url",
        ),
        (
            json!({ "form": { "action": "https://a/", "method": "post", "fields": (0..20).map(|_| json!({ "name": "v", "value": "x".repeat(60_000) })).collect::<Vec<_>>() } }),
            ErrorCode::TooLarge,
            "",
        ),
        (json!({ "history_id": ids[0].0 }), ErrorCode::Busy, ""),
    ] {
        let busy = code == ErrorCode::Busy;
        let b = bridge.clone();
        let body2 = body.clone();
        let call = tokio::spawn(async move { b.handle(req(RequestType::RecastOpen, body2)).await });
        if busy {
            answer_send(&mut rig, SendAnswer::Busy).await;
        }
        let f = call.await.unwrap().unwrap_err();
        assert_eq!(f.code, code, "{body}");
        if !field.is_empty() {
            assert_eq!(f.detail["field"], field, "{body}");
        }
    }
    while let Ok(n) = rig.rx.try_recv() {
        assert!(!matches!(n, EngineNotice::BrowserSend(_)), "nothing asked");
    }
    handle.inner.browser.set_live_for_test(None);
}

/// `traffic.show`: this browser's row goes to the UI; `busy` relayed.
#[tokio::test]
async fn traffic_show_asks_the_ui() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let (l, _tmp) = live_listener(&handle, false).await;
    let id = insert(
        &handle,
        vec![row(
            "GET / HTTP/1.1\r\nHost: shop.example\r\n\r\n",
            ToolSource::Proxy,
            Some(l.port()),
            Duration::ZERO,
        )],
    )
    .await[0];
    let bridge = EngineBridge::new(handle.clone(), "demo".into());
    let (got, what) = sent(
        &mut rig,
        &bridge,
        RequestType::TrafficShow,
        json!({ "history_id": id.0 }),
        SendAnswer::Opened("Traffic"),
    )
    .await;
    assert_eq!(got.unwrap().1["place"], "Traffic");
    assert_eq!(what, SendWhat::Traffic(id));
    let (got, _) = sent(
        &mut rig,
        &bridge,
        RequestType::TrafficShow,
        json!({ "history_id": id.0 }),
        SendAnswer::Busy,
    )
    .await;
    assert_eq!(got.unwrap_err().code, ErrorCode::Busy);
    handle.inner.browser.set_live_for_test(None);
}

/// The send-to verbs are bridge types that never send (the bridge
/// invariant, as `exposes_no_target_send`), and the acting ones are control
/// verbs (only the popup, a command or a context menu sends them, R3-1).
#[test]
fn the_send_verbs_never_send_and_are_control_verbs() {
    for t in [
        RequestType::HistoryFind,
        RequestType::TrafficShow,
        RequestType::RecastOpen,
        RequestType::RitualOpen,
    ] {
        assert!(!t.sends_to_target(), "{}", t.as_str());
        assert_eq!(
            t.is_control(),
            t != RequestType::HistoryFind,
            "{}",
            t.as_str()
        );
    }
}
