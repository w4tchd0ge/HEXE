//! The upstream proxy setting in a running engine, with a keychain in
//! memory. Traffic: 127.0.0.1 only.

use std::sync::Arc;

use hexe_core::creds::{MemoryBackend, Secret, SecretBackend};
use hexe_core::net::upstream::{ProxyAddr, UpstreamConfig};
use hexe_core::net::{Scheme, Target, Upstream};

use super::UpstreamNotice;
use crate::engine::creds::KeychainChoice;
use crate::engine::{example, EngineNotice};
use crate::testkit::engine::RealEngine;

fn config(http: &str) -> UpstreamConfig {
    UpstreamConfig::read(http, "", &[], false)
}

fn upstream(n: &EngineNotice) -> Option<&UpstreamNotice> {
    match n {
        EngineNotice::Upstream(n) => Some(n),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn passwords_come_from_the_keychain_and_go_back_to_it() {
    let backend = Arc::new(MemoryBackend::default());
    let proxy: ProxyAddr = "http://me@127.0.0.1:9".parse().unwrap();
    let account = proxy.account().unwrap();
    backend.set(&account, &Secret::new("CANARY-1")).unwrap();
    let mut rig = RealEngine::start_with(64, |o| {
        o.keychain = KeychainChoice::Custom(backend.clone());
        o.upstream = Upstream::new(config("http://me@127.0.0.1:9"));
    })
    .await;
    let e = rig.engine.handle().clone();
    // Read at the start.
    if e.upstream_passwords()[0].set != Some(true) {
        rig.wait_for("the password", |n| {
            upstream(n) == Some(&UpstreamNotice::Changed)
        })
        .await;
    }
    assert_eq!(e.upstream_passwords()[0].set, Some(true));
    // Removed, then a new one saved.
    for (set, want) in [(None, false), (Some(Secret::new("CANARY-2")), true)] {
        let r = e.upstream_set_password(&proxy, set);
        rig.wait_for("the save", |n| {
            matches!(upstream(n), Some(UpstreamNotice::PasswordSaved { request, set, result: Ok(()) })
                if *request == r && *set == want)
        })
        .await;
        assert_eq!(e.upstream_passwords()[0].set, Some(want));
        assert_eq!(backend.get(&account).is_ok(), want);
    }
    assert!(!format!("{:?}{:?}", rig.seen, e.upstream_passwords()).contains("CANARY"));
    // A change applies at once; another proxy has its own password.
    e.upstream_configure(config("socks5://me@127.0.0.1:9"));
    rig.wait_for("the change", |n| {
        upstream(n) == Some(&UpstreamNotice::Changed)
    })
    .await;
    let label = e.upstream_passwords()[0].proxy.label();
    assert_eq!(label, "socks5://127.0.0.1:9");
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_test_names_each_proxy_and_a_loop_is_refused() {
    let mut rig = RealEngine::start_with(64, |_| {}).await;
    let own = rig.proxy_addr().await;
    let e = rig.engine.handle().clone();
    assert!(!e.upstream_test(), "nothing to test");
    let gone = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .unwrap();
    let up = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let up_addr = up.local_addr().unwrap();
    e.upstream_configure(UpstreamConfig::read(
        &format!("http://{own}"),
        &format!("http://{gone}"),
        &[format!("a.test http://{up_addr}")],
        false,
    ));
    assert!(e.upstream_test());
    let n = rig
        .wait_for("the test", |n| {
            matches!(upstream(n), Some(UpstreamNotice::Tested(_)))
        })
        .await;
    let Some(UpstreamNotice::Tested(lines)) = upstream(&n) else {
        panic!("{n:?}");
    };
    let ok: Vec<bool> = lines.iter().map(|l| l.ok).collect();
    assert_eq!(ok, [false, false, true], "{lines:?}");
    assert!(lines[0].text.contains("HEXE's own listener"), "{lines:?}");
    assert!(lines[1].text.contains(&gone.to_string()), "{lines:?}");
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

/// Tests one proxy; true if it passed.
async fn passes(rig: &mut RealEngine, proxy: std::net::SocketAddr) -> bool {
    let e = rig.engine.handle().clone();
    e.upstream_configure(config(&format!("http://{proxy}")));
    assert!(e.upstream_test());
    let n = rig
        .wait_for("the test", |n| {
            matches!(upstream(n), Some(UpstreamNotice::Tested(_)))
        })
        .await;
    match upstream(&n) {
        Some(UpstreamNotice::Tested(lines)) => lines.iter().all(|l| l.ok),
        other => panic!("{other:?}"),
    }
}

/// UPSTREAM-2: the port HEXE wanted belongs to another proxy, which the
/// user then sets; and so does the port HEXE had before it moved.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_address_hexe_listens_on_now_is_its_own() {
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let wanted = other.local_addr().unwrap();
    let mut rig = RealEngine::start_with(256, |o| o.listen = wanted).await;
    rig.wait_for(
        "the taken port",
        |n| matches!(n, EngineNotice::ProxyPortInUse { addr, .. } if *addr == wanted),
    )
    .await;
    let any = "127.0.0.1:0".parse().unwrap();
    rig.engine.handle().restart_proxy_on(Some(any));
    let first = rig.proxy_addr().await;
    assert!(passes(&mut rig, wanted).await, "it is not HEXE's");
    assert!(!passes(&mut rig, first).await, "this one is");
    rig.engine.handle().restart_proxy_on(Some(any));
    let second = rig.proxy_addr().await;
    let _taken = std::net::TcpListener::bind(first).unwrap();
    assert!(passes(&mut rig, first).await, "HEXE left it");
    assert!(!passes(&mut rig, second).await);
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_example_project_never_uses_it() {
    let rig = RealEngine::start_with(256, |o| {
        o.example = Some(example::ExampleOptions::default());
        o.upstream = Upstream::new(config("http://127.0.0.1:9"));
    })
    .await;
    let e = rig.engine.handle().clone();
    e.upstream_configure(config("http://127.0.0.1:9"));
    assert!(!e.upstream().is_active());
    let t = Target::new(Scheme::Http, "a.test", 80);
    assert!(e.upstream().route(&t, None).unwrap().is_none());
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

/// UPSTREAM-6: the running app reloads a `config.toml` that is gone or
/// empty; the proxy in use does not turn into direct connections.
#[tokio::test(flavor = "multi_thread")]
async fn a_reloaded_config_that_is_gone_or_empty_does_not_go_direct() {
    use crate::config::watch::ConfigEvent;
    use crate::config::{from_sources, Sources};

    let load = |text: Option<&str>| {
        let sources = Sources {
            config: text.map(str::to_owned),
            ..Sources::default()
        };
        Arc::new(from_sources(std::path::Path::new("/cfg"), &sources).unwrap())
    };
    let on = load(Some("[upstream_proxy]\nhttp = \"http://127.0.0.1:9\"\n"));
    let rig = RealEngine::start_with(256, |_| {}).await;
    let e = rig.engine.handle().clone();
    // Not `on`: a reload of the config in effect changes nothing.
    let mut state = crate::app::AppState::from_config(&load(None));
    state.engine = Some(e.clone());
    let t = Target::new(Scheme::Http, "a.test", 80);
    let mut way = |config: &Arc<crate::config::Config>| {
        let _ = state.handle_config_event(ConfigEvent::Reloaded(config.clone()));
        e.upstream().route(&t, None).map(|hop| hop.is_some())
    };
    for text in [None, Some(""), Some("\n")] {
        assert!(matches!(way(&on), Ok(true)));
        assert!(way(&load(text)).is_err(), "{text:?} is refused");
    }
    // Other settings and no proxy: the user took it out.
    assert!(matches!(way(&load(Some("[ui]\n"))), Ok(false)));
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}
