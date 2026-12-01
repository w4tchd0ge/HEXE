//! K2: opt-in live test of the interactsh backend against a real server.
//!
//! Skipped unless **both** `--ignored` is passed and `HEXE_LIVE_INTERACTSH`
//! names a server, so CI and the normal suite never touch the network:
//!
//! ```text
//! HEXE_LIVE_INTERACTSH=https://oast.fun \
//!   cargo test -p hexe-core --test oast_interactsh_live -- --ignored --nocapture
//! ```
//!
//! The test registers one client, makes the interactions itself (a DNS
//! lookup and a plain-HTTP GET of its own payload hostnames), polls until
//! they arrive, checks the mapping, then persists / restores the client and
//! checks the restored client still decrypts. It deregisters at the end,
//! also when an assertion fails.
//!
//! Privacy: the server operator sees every interaction (your resolver's and
//! your own public IP, the HTTP request). Only point it at a server you are
//! willing to share that with.
//!
//! The transcript on stderr never prints the poll secret, the RSA key or the
//! AES key; raw poll responses are shown with every value replaced by its
//! type and length.
#![allow(clippy::unwrap_used, clippy::expect_used)] // a failing live test should fail loudly

use std::time::{Duration, Instant};

use serde_json::Value;

use hexe_core::http::HttpMessage;
use hexe_core::net::{self, Client, ClientConfig, Scheme, SendOptions, Target};
use hexe_core::oast::interactsh::{InteractshBackend, InteractshClient, InteractshConfig};
use hexe_core::oast::{
    BackendState, ClientState, Interaction, InteractionKind, OastBackend, OastClient, Payload,
    PayloadOptions,
};

const ENV: &str = "HEXE_LIVE_INTERACTSH";
const POLL_EVERY: Duration = Duration::from_secs(2);
const POLL_FOR: Duration = Duration::from_secs(60);
const HTTP_PATH: &str = "/hexe-live-test";
/// 16 chars, the most custom data allowed.
const CUSTOM: &str = "hexetest0123456";

fn log(msg: impl AsRef<str>) {
    eprintln!("[live-interactsh] {}", msg.as_ref());
}

/// A JSON value with every scalar replaced by its type and length.
fn redact(v: &Value) -> Value {
    match v {
        Value::Null => Value::String("null".into()),
        Value::Bool(_) => Value::String("bool".into()),
        Value::Number(_) => Value::String("number".into()),
        Value::String(s) => Value::String(format!("string({})", s.len())),
        Value::Array(a) => {
            let mut out: Vec<Value> = a.iter().take(3).map(redact).collect();
            if a.len() > 3 {
                out.push(Value::String(format!("… {} more", a.len() - 3)));
            }
            Value::Array(out)
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), redact(v))).collect()),
    }
}

/// `scheme://host[:port]` of the configured URL (path ignored).
fn target_of(url: &str) -> Target {
    let (scheme, rest) = match url.split_once("://") {
        Some(("http", r)) => (Scheme::Http, r),
        Some((_, r)) => (Scheme::Https, r),
        None => (Scheme::Https, url),
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let (host, port) =
        net::parse_authority(authority.as_bytes(), scheme.default_port()).expect("bad server URL");
    Target::new(scheme, host, port)
}

fn http_client() -> Client {
    Client::new(ClientConfig {
        connect_timeout: Duration::from_secs(10),
        read_timeout: Duration::from_secs(15),
        ..ClientConfig::default()
    })
    .unwrap()
}

/// Sends `GET <path>` to `target`; returns (status, body).
async fn get(target: &Target, path: &str) -> Result<(u16, Vec<u8>), String> {
    let raw = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe-live-test\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        target.authority()
    );
    let request = HttpMessage::request(raw.into_bytes());
    let ex = http_client()
        .send(target, &request, &SendOptions::default())
        .await
        .map_err(|e| e.to_string())?;
    let status = ex.response.status_code().unwrap_or(0);
    Ok((status, net::h1::decoded_body(&ex.response)))
}

/// Logs the shape of one raw poll response (values redacted). Note that a
/// poll consumes whatever the server holds, so this only runs before any
/// interaction is triggered, or after the test already gave up.
async fn probe_poll(server: &str, state: &ClientState) {
    let BackendState::Interactsh { secret_uuid, .. } = &state.backend else {
        return;
    };
    let path = format!(
        "/poll?id={}&secret={secret_uuid}",
        state.key.correlation_id().as_str()
    );
    match get(&target_of(server), &path).await {
        Ok((status, body)) => {
            let shape = serde_json::from_slice::<Value>(&body)
                .map(|v| redact(&v).to_string())
                .unwrap_or_else(|_| format!("<{} bytes, not JSON>", body.len()));
            log(format!("raw poll: status {status}, body {shape}"));
        }
        Err(e) => log(format!("raw poll failed: {e}")),
    }
}

fn describe(i: &Interaction, since: Instant) -> String {
    let detail = match i.kind {
        InteractionKind::Dns => i
            .dns
            .as_ref()
            .map(|d| format!("qtype {}", d.qtype.mnemonic()))
            .unwrap_or_default(),
        InteractionKind::Http => i
            .http
            .as_ref()
            .and_then(|h| {
                let raw = h.request.as_bytes();
                let line = raw.split(|&b| b == b'\r' || b == b'\n').next()?;
                Some(String::from_utf8_lossy(line).into_owned())
            })
            .unwrap_or_default(),
        InteractionKind::Smtp => "smtp".into(),
    };
    format!(
        "{:?} payload={} custom={:?} from={} +{:.1}s {detail}",
        i.kind,
        i.payload_id.as_str(),
        i.custom_data,
        i.client_ip,
        since.elapsed().as_secs_f64()
    )
}

async fn resolve(host: &str) {
    match tokio::net::lookup_host((host, 80)).await {
        Ok(addrs) => log(format!(
            "dns lookup ok: {:?}",
            addrs.map(|a| a.ip()).collect::<Vec<_>>()
        )),
        Err(e) => log(format!("dns lookup error (a query still went out): {e}")),
    }
}

/// Polls until `done(collected)` or [`POLL_FOR`] passes.
async fn poll_until(
    client: &dyn OastClient,
    since: Instant,
    collected: &mut Vec<Interaction>,
    done: impl Fn(&[Interaction]) -> bool,
) -> bool {
    let deadline = Instant::now() + POLL_FOR;
    loop {
        match client.poll().await {
            Ok(batch) => {
                for i in batch {
                    log(format!("  got {}", describe(&i, since)));
                    collected.push(i);
                }
            }
            Err(e) => log(format!("  poll error: {e} (status {:?})", client.status())),
        }
        if done(collected) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(POLL_EVERY).await;
    }
}

/// The test body; the caller deregisters whatever happens here.
async fn run(backend: InteractshBackend, client: InteractshClient, server: String) {
    let state = client.state();
    probe_poll(&server, &state).await;

    let plain = client
        .generate_payload(None, PayloadOptions::default())
        .unwrap();
    let tagged = client
        .generate_payload(Some(CUSTOM), PayloadOptions::default())
        .unwrap();
    log(format!("payloads: {plain} and {tagged}"));

    // Trigger: DNS for the tagged payload, HTTP for the plain one (which
    // also resolves it, so the plain one gets DNS hits too).
    let start = Instant::now();
    resolve(&tagged.to_string()).await;
    let http_target = Target::new(Scheme::Http, plain.to_string(), 80);
    match get(&http_target, HTTP_PATH).await {
        Ok((status, body)) => log(format!(
            "http GET {HTTP_PATH} -> {status} ({} bytes)",
            body.len()
        )),
        Err(e) => log(format!("http GET failed: {e}")),
    }

    let is = |i: &Interaction, kind: InteractionKind, p: &Payload| {
        i.kind == kind && &i.payload_id == p.id()
    };
    let mut got = Vec::new();
    let ok = poll_until(&client, start, &mut got, |all| {
        all.iter()
            .any(|i| is(i, InteractionKind::Dns, &tagged) && i.custom_data.is_some())
            && all.iter().any(|i| is(i, InteractionKind::Http, &plain))
    })
    .await;
    if !ok {
        probe_poll(&server, &state).await;
    }
    assert!(
        ok,
        "no DNS+HTTP interactions within {POLL_FOR:?}; stats {:?}",
        client.stats()
    );

    // Resolvers using QNAME minimisation also ask for `<id>.<domain>` (NS),
    // which carries no custom label; every hit with one must carry ours.
    let dns = got
        .iter()
        .find(|i| is(i, InteractionKind::Dns, &tagged) && i.custom_data.is_some())
        .unwrap();
    assert_eq!(dns.custom_data.as_deref(), Some(CUSTOM));
    for i in got.iter().filter(|i| i.payload_id == *tagged.id()) {
        assert!(
            matches!(i.custom_data.as_deref(), None | Some(CUSTOM)),
            "{i:?}"
        );
    }
    for i in got.iter().filter(|i| i.payload_id == *plain.id()) {
        assert_eq!(i.custom_data, None);
    }
    assert!(!dns.client_ip.is_unspecified(), "DNS client IP missing");
    assert!(dns.dns.is_some());
    assert!(dns.server.is_some());

    let http = got
        .iter()
        .find(|i| is(i, InteractionKind::Http, &plain))
        .unwrap();
    assert_eq!(http.custom_data, None);
    assert!(!http.client_ip.is_unspecified(), "HTTP client IP missing");
    let req = &http.http.as_ref().expect("http details").request;
    let text = String::from_utf8_lossy(req.as_bytes());
    assert!(
        text.contains(HTTP_PATH),
        "request lacks our path: {:?}",
        text.lines().next()
    );
    for i in &got {
        assert!(i.payload_id.belongs_to(&state.key.correlation_id()));
    }
    log(format!(
        "first phase ok: {} interactions in {:.1}s, stats {:?}",
        got.len(),
        start.elapsed().as_secs_f64(),
        client.stats()
    ));

    // Persist, drop, restore through the trait, and hit a fresh payload.
    let persisted = serde_json::to_string(&client.state()).unwrap();
    drop(client);
    let restored_state: ClientState = serde_json::from_str(&persisted).unwrap();
    let restored = backend.restore_client(restored_state).await.unwrap();
    let again = restored
        .generate_payload(Some("restored"), PayloadOptions::default())
        .unwrap();
    let start = Instant::now();
    resolve(&again.to_string()).await;
    let mut got = Vec::new();
    let ok = poll_until(restored.as_ref(), start, &mut got, |all| {
        all.iter()
            .any(|i| i.kind == InteractionKind::Dns && i.custom_data.as_deref() == Some("restored"))
    })
    .await;
    assert!(ok, "restored client got no DNS interaction");
    log(format!(
        "restore phase ok: {} interactions in {:.1}s, status {:?}",
        got.len(),
        start.elapsed().as_secs_f64(),
        restored.status()
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "contacts a public interactsh server; set HEXE_LIVE_INTERACTSH"]
async fn live_interactsh_round_trip() {
    let Some(server) = std::env::var(ENV).ok().filter(|s| !s.trim().is_empty()) else {
        log(format!("{ENV} not set; skipping"));
        return;
    };
    let backend = InteractshBackend::new(InteractshConfig {
        server_url: Some(server.clone()),
        ..InteractshConfig::default()
    })
    .unwrap();
    log(format!(
        "server {} (payload domain {})",
        backend.server_url(),
        backend.domain().address
    ));
    let t = Instant::now();
    let client = backend.create().await.expect("registration");
    log(format!("registered in {:.1}s", t.elapsed().as_secs_f64()));
    let state = client.state();

    // Run the body on its own task so a failed assertion still reaches the
    // deregistration below.
    let outcome = tokio::spawn(run(backend.clone(), client, server)).await;

    match backend.restore(state).await {
        Ok(c) => match c.deregister().await {
            Ok(()) => log("deregistered"),
            Err(e) => log(format!("deregister failed: {e}")),
        },
        Err(e) => log(format!("could not restore for deregistration: {e}")),
    }
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}
