//! PC7: a Rhai Oracle provider against an in-process loopback OAST server,
//! through the scripted adapter and the host-performed fetch. No test
//! leaves the machine: every URL is loopback.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use hexe_core::oast::{BackendStatus, OastBackend, PayloadOptions};
use hexe_core::plugin::fetch::{
    FetchError, FetchLog, FetchPolicy, FetchRequest, FetchResolver, Fetcher, OwnListeners,
    ScopeCheck,
};
use hexe_core::plugin::rhai_bridge::{load_rhai_with, Budget};
use hexe_core::plugin::{
    ApiVersion, Capability, PluginAccess, PluginHost, PluginMeta, PluginRegistry,
};

const ID: &str = "acme.loop";

/// What the server answers to `/poll`.
#[derive(Clone)]
enum Poll {
    /// Lines `id|protocol|remote|at|raw`; `{id}` becomes the poll's id.
    Lines(Vec<String>),
    /// A body this many bytes long.
    Huge(usize),
    /// No answer for this long.
    Slow(Duration),
    /// A `302` to this URL.
    Redirect(String),
    /// These lines, then this many bytes that are not UTF-8.
    LinesThenJunk(Vec<String>, usize),
}

struct Server {
    url: String,
    seen: Arc<Mutex<Vec<String>>>,
}

async fn server(poll: Poll) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let poll = poll.clone();
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                let line = head.lines().next().unwrap_or_default().to_owned();
                log.lock().unwrap().push(head.clone());
                if let Poll::Redirect(to) = &poll {
                    let reply = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(reply.as_bytes()).await;
                    return;
                }
                let lines_of = |lines: &[String], id: &str| {
                    lines
                        .iter()
                        .map(|l| l.replace("{id}", id))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let body: Vec<u8> = if line.starts_with("POST /register") {
                    b"ok".to_vec()
                } else if let Some(rest) = line.strip_prefix("GET /poll?id=") {
                    let id = rest.split(' ').next().unwrap_or_default().to_owned();
                    match poll {
                        Poll::Lines(lines) => lines_of(&lines, &id).into_bytes(),
                        Poll::Huge(n) => vec![b'x'; n],
                        Poll::Slow(d) => {
                            tokio::time::sleep(d).await;
                            Vec::new()
                        }
                        Poll::Redirect(_) => Vec::new(),
                        Poll::LinesThenJunk(lines, n) => {
                            let mut b = lines_of(&lines, &id).into_bytes();
                            b.push(b'\n');
                            b.extend(std::iter::repeat_n(0xff, n));
                            b
                        }
                    }
                } else {
                    Vec::new()
                };
                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = sock.write_all(&reply).await;
            });
        }
    });
    Server { url, seen }
}

fn script(url: &str) -> String {
    format!(
        r#"
fn oracle_providers() {{ [#{{ name: "loop", title: "Loopback OAST" }}] }}
fn oracle_register(name, cfg, session) {{
    #{{ method: "POST", url: "{url}/register", headers: #{{ authorization: "t" }}, body: session.public_id }}
}}
fn oracle_payload(name, cfg, session, id) {{ id + ".oast.test" }}
fn oracle_poll(name, cfg, session) {{ #{{ url: "{url}/poll?id=" + session.public_id }} }}
fn oracle_parse(name, cfg, session, response) {{
    let out = [];
    for line in response.body.split("\n") {{
        if line == "" {{ continue; }}
        let f = line.split("|");
        if f.len() < 5 {{ continue; }}
        out.push(#{{ id: f[0], protocol: f[1], remote: f[2], at: parse_int(f[3]), raw: f[4] }});
    }}
    out
}}
"#
    )
}

fn meta() -> PluginMeta {
    PluginMeta {
        id: ID.to_owned(),
        name: "Loop".to_owned(),
        version: "1".to_owned(),
        api_version: ApiVersion::new(1, 7),
        description: String::new(),
    }
}

/// Loads the provider plugin with these grants.
fn loaded(url: &str, granted: Vec<Capability>) -> (PluginRegistry, PluginHost) {
    let registry = PluginRegistry::new();
    registry.set_access(
        ID,
        PluginAccess::manifest(
            vec![
                Capability::OracleProvider,
                Capability::Net("127.0.0.1".to_owned()),
            ],
            granted,
            None,
            vec!["loop".to_owned()],
        ),
    );
    // Time to spare: a busy machine must not stop a call that is about
    // something else.
    let budget = Budget {
        max_time: Duration::from_secs(20),
        ..Budget::default()
    };
    let plugin = load_rhai_with(meta(), &script(url), budget, None).unwrap();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).unwrap();
    (registry, host)
}

fn all() -> Vec<Capability> {
    vec![
        Capability::OracleProvider,
        Capability::Net("127.0.0.1".to_owned()),
    ]
}

fn out_of_scope() -> ScopeCheck {
    Arc::new(|_| false)
}

fn backend(registry: &PluginRegistry) -> Arc<dyn OastBackend> {
    registry
        .oracle_backend(ID, "loop", out_of_scope(), None, None)
        .unwrap()
}

#[tokio::test]
async fn register_payload_poll_and_parse_through_the_script() {
    let srv = server(Poll::Lines(vec![
        // Ours, twice in one answer: one interaction.
        "{id}aaaaaaaaaaaaa.oast.test|http|203.0.113.5:999|1700000000|GET /x HTTP/1.1".into(),
        "{id}aaaaaaaaaaaaa.oast.test|http|203.0.113.5:999|1700000000|GET /x HTTP/1.1".into(),
        // Forged: another client's correlation id.
        "abcdefghijklmnopqrstaaaaaaaaaaaaa.oast.test|dns|203.0.113.5|1700000000|q".into(),
        // Unreadable remote.
        "{id}bbbbbbbbbbbbb|dns|nowhere|1|q".into(),
    ]))
    .await;
    let (registry, _host) = loaded(&srv.url, all());
    let listed = registry.oracle_providers();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "Loopback OAST");
    assert_eq!(listed[0].backend_value(), "plugin:acme.loop/loop");
    let client = backend(&registry).create_client().await.unwrap();
    let payload = client
        .generate_payload(None, PayloadOptions::default())
        .unwrap();
    assert!(payload.to_string().ends_with(".oast.test"), "{payload}");
    let hits = client.poll().await.unwrap();
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert_eq!(hits[0].id, hits[1].id, "same entry, same id");
    assert_eq!(hits[0].provider.as_deref(), Some(ID));
    assert_eq!(client.status(), BackendStatus::Ok);
    let seen = srv.seen.lock().unwrap().clone();
    assert!(
        seen[0].starts_with("POST /register HTTP/1.1"),
        "{}",
        seen[0]
    );
    // The script never saw the key: only the correlation id travelled.
    let key = client.secret_key().to_base64();
    assert!(seen.iter().all(|r| !r.contains(key.as_str())));
}

#[tokio::test]
async fn a_host_without_the_grant_or_in_scope_is_refused() {
    let srv = server(Poll::Lines(Vec::new())).await;
    let (registry, _host) = loaded(&srv.url, vec![Capability::OracleProvider]);
    let err = backend(&registry).create_client().await.unwrap_err();
    assert!(err.to_string().contains("not granted"), "{err}");
    assert!(srv.seen.lock().unwrap().is_empty(), "nothing was sent");

    let (registry, _host) = loaded(&srv.url, all());
    let in_scope: ScopeCheck = Arc::new(|h| h == "127.0.0.1");
    let b = registry
        .oracle_backend(ID, "loop", in_scope, None, None)
        .unwrap();
    let err = b.create_client().await.unwrap_err();
    assert!(err.to_string().contains("in scope · use send"), "{err}");
    assert!(srv.seen.lock().unwrap().is_empty(), "nothing was sent");
}

#[tokio::test]
async fn a_missing_or_ungranted_provider_is_off_with_the_reason() {
    let registry = PluginRegistry::new();
    let err = registry
        .oracle_backend("acme.none", "x", out_of_scope(), None, None)
        .unwrap_err();
    assert_eq!(err, "◇ acme.none is not loaded");

    let (registry, _host) = loaded("http://127.0.0.1:9", vec![]);
    assert!(registry.oracle_providers().is_empty());
    let err = registry
        .oracle_backend(ID, "loop", out_of_scope(), None, None)
        .unwrap_err();
    assert_eq!(
        err,
        "provider refused · needs oracle.provider · not granted"
    );
}

#[tokio::test]
async fn unload_and_revoke_stop_a_running_client() {
    let srv = server(Poll::Lines(Vec::new())).await;
    let (registry, mut host) = loaded(&srv.url, all());
    let client = backend(&registry).create_client().await.unwrap();
    assert!(client.poll().await.is_ok());
    registry.revoke(ID, &Capability::OracleProvider);
    let err = client.poll().await.unwrap_err();
    assert!(err.to_string().contains("provider not granted"), "{err}");
    registry.grant(ID, &[Capability::OracleProvider]);
    assert!(client.poll().await.is_ok());
    assert!(host.unload(ID));
    let err = client.poll().await.unwrap_err();
    assert!(err.to_string().contains("was unloaded"), "{err}");
}

#[tokio::test]
async fn an_oversized_answer_is_refused_without_a_panic() {
    let srv = server(Poll::Huge(3 << 20)).await;
    let (registry, _host) = loaded(&srv.url, all());
    let client = backend(&registry).create_client().await.unwrap();
    let hits = client.poll().await.unwrap();
    assert!(hits.is_empty());
    match client.status() {
        BackendStatus::Unreachable { error, .. } => {
            assert!(error.contains("larger than 2 MiB"), "{error}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_slow_server_times_out_host_side() {
    let srv = server(Poll::Slow(Duration::from_secs(30))).await;
    let registry = PluginRegistry::new();
    registry.set_access(ID, PluginAccess::manifest(all(), all(), None, Vec::new()));
    let fetcher = Fetcher::new(ID, registry, out_of_scope())
        .unwrap()
        .with_timeout(Duration::from_millis(300));
    let req =
        FetchRequest::from_parts("GET", &format!("{}/poll?id=x", srv.url), vec![], vec![]).unwrap();
    let started = std::time::Instant::now();
    assert_eq!(fetcher.fetch(&req).await.unwrap_err(), FetchError::Timeout);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn the_rate_cap_holds_per_plugin() {
    let registry = PluginRegistry::new();
    registry.set_access(ID, PluginAccess::manifest(all(), all(), None, Vec::new()));
    let fetcher = Fetcher::new(ID, registry, out_of_scope()).unwrap();
    let req = FetchRequest::from_parts("GET", "http://127.0.0.1:9/", vec![], vec![]).unwrap();
    for _ in 0..hexe_core::plugin::fetch::FETCH_PER_MINUTE {
        fetcher.check(&req).unwrap();
    }
    assert_eq!(fetcher.check(&req), Err(FetchError::RateLimited));
    // Another host name is never reached around the grant.
    let other = FetchRequest::from_parts("GET", "https://localhost:9/", vec![], vec![]).unwrap();
    assert!(matches!(
        fetcher.check(&other),
        Err(FetchError::NotGranted { .. })
    ));
}

#[tokio::test]
async fn a_redirect_is_handed_back_and_never_followed() {
    let elsewhere = server(Poll::Lines(Vec::new())).await;
    let srv = server(Poll::Redirect(format!("{}/poll?id=x", elsewhere.url))).await;
    let registry = PluginRegistry::new();
    registry.set_access(ID, PluginAccess::manifest(all(), all(), None, Vec::new()));
    let fetcher = Fetcher::new(ID, registry, out_of_scope()).unwrap();
    let req =
        FetchRequest::from_parts("GET", &format!("{}/poll?id=x", srv.url), vec![], vec![]).unwrap();
    let reply = fetcher.fetch(&req).await.unwrap();
    assert_eq!(reply.status, 302);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(srv.seen.lock().unwrap().len(), 1);
    assert!(
        elsewhere.seen.lock().unwrap().is_empty(),
        "the redirect was followed"
    );
}

/// QA-3018: a granted host is not reached over plain `http://`, not even a
/// name that resolves to loopback; nothing is sent and the log says why.
#[tokio::test]
async fn plain_http_to_a_granted_name_is_refused_before_anything_is_sent() {
    let srv = server(Poll::Lines(Vec::new())).await;
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&log);
    let fetcher =
        named_fetcher(FetchPolicy::new(out_of_scope()).with_resolver(resolving_to(&["127.0.0.1"])))
            .with_observer(Some(Arc::new(move |l: &FetchLog| {
                sink.lock().unwrap().push(l.outcome.clone());
            })));
    let req = FetchRequest::from_parts(
        "GET",
        &format!("http://oast.test:{}/poll?id=x", port_of(&srv.url)),
        vec![("Authorization".into(), "Bearer t".into())],
        vec![],
    )
    .unwrap();
    let err = fetcher.fetch(&req).await.unwrap_err();
    assert_eq!(err, FetchError::PlainHttp("oast.test".to_owned()));
    assert!(err.is_refusal());
    assert!(srv.seen.lock().unwrap().is_empty(), "nothing was sent");
    let said = log.lock().unwrap().clone();
    assert!(
        matches!(&said[..], [Err(why)] if why.contains("https only")),
        "{said:?}"
    );
}

/// QA-3017: a granted host the user has not agreed to is refused, and
/// nothing is sent, until the agreement covers it.
#[tokio::test]
async fn a_granted_host_waits_for_the_users_agreement() {
    let srv = server(Poll::Lines(Vec::new())).await;
    let agreed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = Arc::clone(&agreed);
    let fetcher = named_fetcher(FetchPolicy::new(out_of_scope()).with_agreed_hosts(Arc::new(
        move |_| seen.load(std::sync::atomic::Ordering::SeqCst),
    )));
    let req =
        FetchRequest::from_parts("GET", &format!("{}/poll?id=x", srv.url), vec![], vec![]).unwrap();
    let err = fetcher.fetch(&req).await.unwrap_err();
    assert_eq!(err, FetchError::NotAgreed("127.0.0.1".to_owned()));
    assert!(err.is_refusal());
    assert!(srv.seen.lock().unwrap().is_empty(), "nothing was sent");
    agreed.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(fetcher.fetch(&req).await.unwrap().status, 200);
}

/// QA-3018: a redirect to `http://` is handed back, and the request a script
/// would build from it is refused like any other.
#[tokio::test]
async fn a_redirect_down_to_http_is_neither_followed_nor_fetchable() {
    let srv = server(Poll::Redirect("http://oast.test/poll?id=x".into())).await;
    let fetcher = named_fetcher(FetchPolicy::new(out_of_scope()));
    let first =
        FetchRequest::from_parts("GET", &format!("{}/poll?id=x", srv.url), vec![], vec![]).unwrap();
    let reply = fetcher.fetch(&first).await.unwrap();
    assert_eq!(reply.status, 302);
    let to = &reply
        .headers
        .iter()
        .find(|(n, _)| n == "location")
        .unwrap()
        .1;
    let next = FetchRequest::from_parts("GET", to, vec![], vec![]).unwrap();
    assert!(matches!(
        fetcher.fetch(&next).await,
        Err(FetchError::PlainHttp(_))
    ));
}

#[tokio::test]
async fn revoking_the_host_grant_refuses_the_next_poll_and_a_grant_resumes() {
    let srv = server(Poll::Lines(Vec::new())).await;
    let (registry, _host) = loaded(&srv.url, all());
    let client = backend(&registry).create_client().await.unwrap();
    assert!(client.poll().await.is_ok());
    let sent = srv.seen.lock().unwrap().len();
    let net = Capability::Net("127.0.0.1".to_owned());
    assert!(registry.revoke(ID, &net));
    let err = client.poll().await.unwrap_err();
    assert!(err.to_string().contains("not granted"), "{err}");
    assert_eq!(srv.seen.lock().unwrap().len(), sent, "nothing was sent");
    registry.grant(ID, std::slice::from_ref(&net));
    assert!(client.poll().await.is_ok());
    assert_eq!(srv.seen.lock().unwrap().len(), sent + 1);
}

/// A resolver answering `addrs` (with the asked port) for every name.
fn resolving_to(addrs: &[&str]) -> FetchResolver {
    let ips: Vec<std::net::IpAddr> = addrs.iter().map(|a| a.parse().unwrap()).collect();
    Arc::new(move |_host, port| {
        let out = ips
            .iter()
            .map(|ip| std::net::SocketAddr::new(*ip, port))
            .collect();
        Box::pin(async move { Ok(out) })
    })
}

/// A fetcher of plugin `ID` granted `net:oast.test` and `net:127.0.0.1`.
fn named_fetcher(policy: FetchPolicy) -> Fetcher {
    let mut caps = all();
    caps.push(Capability::Net("oast.test".to_owned()));
    let registry = PluginRegistry::new();
    registry.set_access(
        ID,
        PluginAccess::manifest(caps.clone(), caps, None, Vec::new()),
    );
    Fetcher::new(ID, registry, policy).unwrap()
}

fn port_of(url: &str) -> u16 {
    url.rsplit(':').next().unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_granted_name_resolving_to_this_machine_or_a_private_net_is_refused() {
    let srv = server(Poll::Lines(Vec::new())).await;
    let port = port_of(&srv.url);
    let named = FetchRequest::from_parts(
        "GET",
        &format!("https://oast.test:{port}/poll?id=x"),
        vec![],
        vec![],
    )
    .unwrap();
    for answer in [
        &["127.0.0.1"][..],
        &["::1"],
        &["::ffff:127.0.0.1"],
        &["169.254.169.254"],
        &["10.1.2.3"],
        &["192.168.0.1"],
        &["fd00::1"],
        &["fe80::1"],
        &["0.0.0.0"],
        &["224.0.0.1"],
        &["255.255.255.255"],
        // One bad answer among good ones refuses the name.
        &["203.0.113.9", "127.0.0.1"],
    ] {
        let fetcher =
            named_fetcher(FetchPolicy::new(out_of_scope()).with_resolver(resolving_to(answer)));
        let err = fetcher.fetch(&named).await.unwrap_err();
        assert!(
            matches!(err, FetchError::Refused { .. }) && err.is_refusal(),
            "{answer:?}: {err}"
        );
    }
    assert!(srv.seen.lock().unwrap().is_empty(), "nothing was sent");

    // The grant naming the IP literally still reaches a local server.
    let fetcher = named_fetcher(FetchPolicy::new(out_of_scope()));
    let literal =
        FetchRequest::from_parts("GET", &format!("{}/poll?id=x", srv.url), vec![], vec![]).unwrap();
    assert_eq!(fetcher.fetch(&literal).await.unwrap().status, 200);
    assert_eq!(srv.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_in_scope_ip_behind_a_granted_name_is_refused() {
    let in_scope: ScopeCheck = Arc::new(|h| h == "203.0.113.9");
    let fetcher =
        named_fetcher(FetchPolicy::new(in_scope).with_resolver(resolving_to(&["203.0.113.9"])));
    let req = FetchRequest::from_parts("GET", "https://oast.test/", vec![], vec![]).unwrap();
    let err = fetcher.fetch(&req).await.unwrap_err();
    assert!(err.to_string().contains("in scope · use send"), "{err}");
}

#[tokio::test]
async fn hexes_own_listener_is_refused_even_by_its_literal_ip() {
    let srv = server(Poll::Lines(Vec::new())).await;
    let addr: std::net::SocketAddr = srv.url.trim_start_matches("http://").parse().unwrap();
    let own: OwnListeners = Arc::new(move || vec![addr]);
    let fetcher = named_fetcher(FetchPolicy::new(out_of_scope()).with_own_listeners(own));
    let req =
        FetchRequest::from_parts("GET", &format!("{}/poll?id=x", srv.url), vec![], vec![]).unwrap();
    let err = fetcher.fetch(&req).await.unwrap_err();
    assert!(err.to_string().contains("own listener"), "{err}");
    assert!(srv.seen.lock().unwrap().is_empty(), "nothing was sent");
}

#[tokio::test]
async fn an_answer_over_the_string_budget_is_cut_reported_and_still_read() {
    let hit = "{id}aaaaaaaaaaaaa.oast.test|http|203.0.113.5:999|1700000000|GET /x HTTP/1.1";
    // Invalid UTF-8 from the cap on: lossy text triples it.
    let cap = Budget::default().max_string_size;
    let srv = server(Poll::LinesThenJunk(vec![hit.into()], cap)).await;
    let (registry, _host) = loaded(&srv.url, all());
    let told = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&told);
    let notice: hexe_core::oast::ProviderNotice =
        Arc::new(move |t: &str| sink.lock().unwrap().push(t.to_owned()));
    let b = registry
        .oracle_backend(ID, "loop", out_of_scope(), None, Some(notice))
        .unwrap();
    let client = b.create_client().await.unwrap();
    for _ in 0..2 {
        let hits = client.poll().await.unwrap();
        assert_eq!(hits.len(), 1, "the head of the answer is read");
        assert_eq!(client.status(), BackendStatus::Ok);
    }
    let told = told.lock().unwrap().clone();
    assert_eq!(
        told,
        vec![format!(
            "◇ {ID}: provider answer over {} KiB, interactions may be missing",
            cap / 1024
        )],
        "told once, not every poll"
    );
}
