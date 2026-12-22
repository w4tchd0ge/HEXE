//! P0.3 hook points end to end against in-process loopback origins: a
//! pre-send hook on a Recast cast (the origin gets the header, the attempt
//! and the history row record it, the tab's request does not gain it;
//! disabled, nothing), a post-receive hook flagging the recorded row, the
//! `tools` filter, hooked redirect hops, Canary still observing beside the
//! hooks, and a scan's requests hooked with the scope gate still refusing.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use hexe_core::history::{HistoryId, HistoryStore, InsertObservers, StoreOptions, ToolSource};
use hexe_core::hooks::{HookFile, HookObserver, HookOrigin, HookReport, HookSet, SharedHooks};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::recast::{RecastEngine, RecastSet, RedirectPolicy, SendOutcome, TabId};
use hexe_core::scanner::{Check, InsertionTarget, NoFileResolver, ScanRunner};
use hexe_core::send::SendEngine;

/// An origin that records each request; `/r` redirects to `/done`, every
/// other path echoes the request back as the body.
struct Origin {
    addr: std::net::SocketAddr,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Origin {
    fn seen(&self) -> Vec<Vec<u8>> {
        self.seen.lock().unwrap().clone()
    }

    fn target(&self) -> Target {
        Target::new(Scheme::Http, "127.0.0.1", self.addr.port())
    }
}

async fn spawn_origin() -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream, seen2.clone()));
        }
    });
    Origin { addr, seen }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle).is_some()
}

async fn serve(mut stream: TcpStream, seen: Arc<Mutex<Vec<Vec<u8>>>>) {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let head_end = loop {
            if let Some(p) = find(&buf, b"\r\n\r\n") {
                break p + 4;
            }
            let mut tmp = [0u8; 4096];
            match stream.read(&mut tmp).await {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        };
        let request: Vec<u8> = buf.drain(..head_end).collect();
        seen.lock().unwrap().push(request.clone());
        let reply = if request.starts_with(b"GET /r ") {
            b"HTTP/1.1 302 Found\r\nLocation: /done\r\nContent-Length: 0\r\n\r\n".to_vec()
        } else if request.starts_with(b"GET /away ") {
            b"HTTP/1.1 302 Found\r\nLocation: http://other.invalid/done\r\nContent-Length: 0\r\n\r\n"
                .to_vec()
        } else {
            let mut out = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n",
                request.len()
            )
            .into_bytes();
            out.extend_from_slice(&request);
            out
        };
        if stream.write_all(&reply).await.is_err() {
            return;
        }
    }
}

fn client() -> Client {
    Client::new(ClientConfig::default()).unwrap()
}

async fn store() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

fn hooks(text: &str) -> SharedHooks {
    SharedHooks::new(HookSet {
        global: HookFile::from_toml(text).unwrap(),
        project: HookFile::default(),
        ..HookSet::default()
    })
}

/// A sink collecting every report.
fn collect(hooks: &SharedHooks) -> Arc<Mutex<Vec<HookReport>>> {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    hooks.set_sink(Arc::new(move |r| sink.lock().unwrap().push(r)));
    got
}

fn flagged(reports: &Mutex<Vec<HookReport>>, hook: &str) -> Vec<HistoryId> {
    reports
        .lock()
        .unwrap()
        .iter()
        .filter_map(|r| match r {
            HookReport::Flagged { row, flag } if flag.hook == hook => Some(*row),
            _ => None,
        })
        .collect()
}

fn finish(set: &mut RecastSet, id: TabId, out: &SendOutcome) {
    let tab = set.tab_mut(id).unwrap();
    let send = tab.sending().unwrap();
    assert!(tab.finish_send(send, out.item().cloned()));
}

const HOOKS: &str = "\
[[hook]]
id = \"pentest\"
on = \"pre-send\"
tools = [\"recast\", \"scanner\"]
set_header = { name = \"X-Pentest\", value = \"elisa\" }

[[hook]]
id = \"echoed\"
on = \"post-receive\"
match = \"X-Pentest: elisa\"
finding = { title = \"Header echoed\", severity = \"low\" }
";

/// The "done when": a pre-send add-header hook and a post-receive regex
/// hook run, and both are toggleable.
#[tokio::test]
async fn a_pre_send_header_and_a_post_receive_flag_run_and_toggle() {
    let origin = spawn_origin().await;
    let history = store().await;
    let hooks = hooks(HOOKS);
    let reports = collect(&hooks);
    history.set_insert_observer(Arc::new(HookObserver::new(hooks.clone())));
    let engine = RecastEngine::new(client())
        .with_history(history.clone())
        .with_hooks(hooks.clone());
    let raw: &[u8] = b"GET /h HTTP/1.1\r\nHost: x\r\n\r\n";
    let sent: &[u8] = b"GET /h HTTP/1.1\r\nHost: x\r\nX-Pentest: elisa\r\n\r\n";
    let mut set = RecastSet::new();
    let id = set.open_message(HttpMessage::request(raw.to_vec()), origin.target());

    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    assert_eq!(origin.seen(), vec![sent.to_vec()], "the origin got it");
    let tab = set.tab(id).unwrap();
    let item = tab.shown_item().unwrap();
    assert_eq!(item.request.as_bytes(), sent, "the attempt records it");
    assert_eq!(item.hooks, ["pentest"]);
    assert_eq!(tab.request().as_bytes(), raw, "the pane does not gain it");
    assert_eq!(tab.draft().as_bytes(), raw, "the draft does not gain it");
    let SendOutcome::Completed { history_ids, .. } = &out else {
        panic!("{out:?}");
    };
    let row = history.get(history_ids[0]).await.unwrap().unwrap();
    assert_eq!(row.request.as_bytes(), sent, "the history row records it");
    assert_eq!(flagged(&reports, "echoed"), vec![history_ids[0]]);

    // Both off: the origin gets the request as written, nothing is flagged.
    hooks.update(|s| {
        s.set_enabled(HookOrigin::Global, "pentest", false);
        s.set_enabled(HookOrigin::Global, "echoed", false);
    });
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    assert_eq!(origin.seen()[1], raw);
    let item = set.tab(id).unwrap().shown_item().unwrap();
    assert!(item.hooks.is_empty());
    assert!(item.written.is_none());
    assert_eq!(reports.lock().unwrap().len(), 1, "no new flag");

    // The post-receive hook alone back on: a response carrying the header
    // (sent by hand this time) is flagged again.
    hooks.update(|s| {
        s.set_enabled(HookOrigin::Global, "echoed", true);
    });
    set.tab_mut(id)
        .unwrap()
        .set_request(HttpMessage::request(sent.to_vec()));
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let SendOutcome::Completed { history_ids, .. } = &out else {
        panic!("{out:?}");
    };
    assert_eq!(flagged(&reports, "echoed").last(), Some(&history_ids[0]));
}

/// A hook whose `tools` names another tool does not touch a cast; a
/// followed redirect hop is hooked like the first request.
#[tokio::test]
async fn the_tool_filter_holds_and_redirect_hops_are_hooked() {
    let origin = spawn_origin().await;
    let hooks = hooks(
        "[[hook]]\nid = \"scan-only\"\non = \"pre-send\"\ntools = [\"scanner\"]\n\
         set_header = { name = \"X-Scan\", value = \"1\" }\n\
         [[hook]]\nid = \"all\"\non = \"pre-send\"\n\
         set_header = { name = \"X-All\", value = \"1\" }\n",
    );
    let engine = RecastEngine::new(client()).with_hooks(hooks);
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request(b"GET /r HTTP/1.1\r\nHost: x\r\n\r\n".to_vec()),
        origin.target(),
    );
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::SameOrigin;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let seen = origin.seen();
    assert_eq!(seen.len(), 2, "the redirect was followed");
    for req in &seen {
        assert!(contains(req, b"\r\nX-All: 1\r\n"), "{req:?}");
        assert!(!contains(req, b"X-Scan"), "{req:?}");
    }
}

/// QA-2444: a redirect followed by hand to another host is built from the
/// bytes sent; a `host`-filtered hook's header (a token) must not ride
/// along to the host the hook does not name, even once the hook is off.
/// A hook for every host and the user's own headers stay.
#[tokio::test]
async fn a_hand_followed_hop_to_another_host_drops_a_host_filtered_hooks_header() {
    let origin = spawn_origin().await;
    let hooks = hooks(
        "[[hook]]\nid = \"key\"\non = \"pre-send\"\nhost = \"127.0.0.1\"\n\
         set_header = { name = \"X-Key\", value = \"s3cret\" }\n\
         [[hook]]\nid = \"all\"\non = \"pre-send\"\n\
         set_header = { name = \"X-All\", value = \"1\" }\n",
    );
    let engine = RecastEngine::new(client()).with_hooks(hooks.clone());
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request(b"GET /away HTTP/1.1\r\nHost: x\r\nX-Mine: 1\r\n\r\n".to_vec()),
        origin.target(),
    );
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    assert!(contains(&origin.seen()[0], b"\r\nX-Key: s3cret\r\n"));
    hooks.update(|s| {
        s.set_enabled(HookOrigin::Global, "key", false);
    });
    let mut hop: Option<(Target, Vec<u8>)> = None;
    let refused = engine.follow_redirect(
        &mut set,
        id,
        |t, r| {
            hop = Some((t.clone(), r.as_bytes().to_vec()));
            false
        },
        None,
    );
    assert!(refused.is_err(), "nothing is sent");
    let (to, bytes) = hop.expect("the scope check saw the hop");
    assert_eq!(to.host, "other.invalid");
    assert!(!contains(&bytes, b"s3cret"), "{bytes:?}");
    assert!(contains(&bytes, b"\r\nX-All: 1\r\n"), "{bytes:?}");
    assert!(contains(&bytes, b"\r\nX-Mine: 1\r\n"), "{bytes:?}");
    assert_eq!(origin.seen().len(), 1);
}

/// A non-idempotent `replace` (`foo` → `foo-bar`) and one moving the
/// redirect's path: hooks run once per request sent.
const ONCE: &str = "[[hook]]\nid = \"tag\"\non = \"pre-send\"\n\
    replace = { pattern = \"foo\", with = \"foo-bar\" }\n\
    [[hook]]\nid = \"move\"\non = \"pre-send\"\n\
    replace = { pattern = \"GET /done \", with = \"GET /moved \" }\n";

/// QA-2448 (a): an automatically followed hop is built from the request
/// before its hooks and hooked once, by its own send.
#[tokio::test]
async fn an_auto_followed_hop_is_hooked_once() {
    let origin = spawn_origin().await;
    let engine = RecastEngine::new(client()).with_hooks(hooks(ONCE));
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request(b"GET /r HTTP/1.1\r\nHost: x\r\nX-Tag: foo\r\n\r\n".to_vec()),
        origin.target(),
    );
    set.tab_mut(id).unwrap().options_mut().follow_redirects = RedirectPolicy::SameOrigin;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let seen = origin.seen();
    assert_eq!(seen.len(), 2, "the redirect was followed");
    for req in &seen {
        assert!(contains(req, b"\r\nX-Tag: foo-bar\r\n"), "{req:?}");
        assert!(!contains(req, b"foo-bar-bar"), "{req:?}");
    }
    assert!(seen[1].starts_with(b"GET /moved "), "{:?}", seen[1]);
    let item = set.tab(id).unwrap().shown_item().unwrap();
    let hop = &item.redirects[0];
    assert_eq!(
        hop.request.as_bytes(),
        &seen[1][..],
        "the hop records the bytes sent"
    );
    let before = hop
        .unhooked
        .as_ref()
        .expect("the hop keeps its request before hooks");
    assert!(contains(before.as_bytes(), b"\r\nX-Tag: foo\r\n"));
}

/// QA-2448 (a) and (b): a hop followed by hand is hooked once, and the
/// scope check sees exactly the bytes then sent (its hooks applied).
#[tokio::test]
async fn a_hand_followed_hop_is_hooked_once_and_gated_after_its_hooks() {
    let origin = spawn_origin().await;
    let engine = RecastEngine::new(client()).with_hooks(hooks(ONCE));
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request(b"GET /r HTTP/1.1\r\nHost: x\r\nX-Tag: foo\r\n\r\n".to_vec()),
        origin.target(),
    );
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    assert_eq!(origin.seen().len(), 1, "not followed by itself");

    // Refused: the check saw the hooked hop, and nothing is sent.
    let mut checked: Vec<Vec<u8>> = Vec::new();
    let refused = engine.follow_redirect(
        &mut set,
        id,
        |_, r| {
            checked.push(r.as_bytes().to_vec());
            false
        },
        None,
    );
    assert!(refused.is_err());
    assert!(
        !set.tab(id).unwrap().is_sending(),
        "the refusal ends the send"
    );
    assert!(checked[0].starts_with(b"GET /moved "), "{:?}", checked[0]);

    let out = engine
        .follow_redirect(
            &mut set,
            id,
            |_, r| {
                checked.push(r.as_bytes().to_vec());
                true
            },
            None,
        )
        .unwrap()
        .wait()
        .await;
    finish(&mut set, id, &out);
    let seen = origin.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(checked[1], seen[1], "the check saw exactly the bytes sent");
    assert!(
        contains(&seen[1], b"\r\nX-Tag: foo-bar\r\n"),
        "{:?}",
        seen[1]
    );
    assert!(!contains(&seen[1], b"foo-bar-bar"), "{:?}", seen[1]);
}

/// Canary keeps observing inserts with the hooks beside it in the store's
/// one observer slot (and a panicking observer does not stop the others).
#[tokio::test]
async fn canary_and_hooks_both_observe_through_the_composite() {
    use hexe_core::canary::{Canary, CanaryEngine};
    use hexe_core::history::{InsertObserver, NewEntry};

    struct Panics;
    impl InsertObserver for Panics {
        fn observe_insert(
            &self,
            _: HistoryId,
            _: &ToolSource,
            _: &Target,
            _: &[u8],
            _: Option<&[u8]>,
        ) {
            panic!("a broken observer");
        }
    }

    let history = store().await;
    let token = Canary::create("tok").unwrap();
    let tok = token.id.as_str().to_owned();
    let canary = Arc::new(CanaryEngine::with_canaries(vec![token]));
    let hooks = hooks(
        "[[hook]]\nid = \"seen\"\non = \"post-receive\"\nin = \"request\"\nmatch = \"cnry_\"\n",
    );
    let reports = collect(&hooks);
    history.set_insert_observer(Arc::new(
        InsertObservers::new()
            .with(Arc::new(Panics))
            .with(canary.clone())
            .with(Arc::new(HookObserver::new(hooks))),
    ));
    let target = Target::new(Scheme::Http, "127.0.0.1", 9);
    let entry = NewEntry::new(
        ToolSource::Proxy,
        target,
        HttpMessage::request(format!("GET /?q={tok} HTTP/1.1\r\nHost: a\r\n\r\n").into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(),
        )),
    );
    let ids = history.insert(vec![entry]).await.unwrap();
    assert_eq!(canary.hit_count(), 1, "Canary still observes");
    assert_eq!(flagged(&reports, "seen"), vec![ids[0].id]);
}

const SIG_CHECK: &str = r#"
    [check]
    id = "reflect-sig"
    name = "Marker"
    kind = "single"
    severity = "low"
    payloads = ["VULNMARK"]
    [check.detect]
    mode = "any"
      [[check.detect.of]]
      type = "signature"
      patterns = ["VULNMARK"]
    [check.run]
    calibrate = false
"#;

/// A scan's requests get the scanner's pre-send hooks; the scope gate still
/// refuses an out-of-scope target, and it sees the hooked bytes: a hook
/// that moves the path out of scope gets nothing sent.
#[tokio::test]
async fn scan_requests_are_hooked_and_the_scope_gate_still_refuses() {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};

    let origin = spawn_origin().await;
    let check = Check::from_toml(SIG_CHECK.as_bytes(), &NoFileResolver).unwrap();
    let it = || {
        InsertionTarget::template(
            origin.target(),
            HttpMessage::request(
                b"GET /app/?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(),
            ),
        )
    };
    let in_scope = SharedScope::new(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .unwrap()
                .with_path("/app/")
                .unwrap(),
        ),
    );
    let hooks = hooks(HOOKS);
    let runner =
        ScanRunner::new(SendEngine::new(client()).with_hooks(hooks.clone(), ToolSource::Scanner))
            .with_scope(in_scope.clone());
    let report = runner
        .run(&check, &it(), "scan-1", &CancellationToken::new())
        .await
        .unwrap();
    assert!(report.issue().is_some(), "the scan ran");
    let seen = origin.seen();
    assert!(!seen.is_empty());
    for req in &seen {
        assert!(contains(req, b"\r\nX-Pentest: elisa\r\n"), "{req:?}");
    }

    // Out of scope: refused, nothing sent.
    let elsewhere = SharedScope::new(Scope::new().include(ScopeRule::host("example.com").unwrap()));
    let runner =
        ScanRunner::new(SendEngine::new(client()).with_hooks(hooks.clone(), ToolSource::Scanner))
            .with_scope(elsewhere);
    let before = origin.seen().len();
    let err = runner
        .run(&check, &it(), "scan-2", &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not in scope"), "{err}");
    assert_eq!(origin.seen().len(), before, "nothing was sent");

    // A hook that rewrites the path out of the in-scope prefix: the gate
    // sees the hooked bytes and refuses them.
    let moving = self::hooks(
        "[[hook]]\nid = \"move\"\non = \"pre-send\"\nreplace = { pattern = \"^GET /app/\", with = \"GET /admin/\" }\n",
    );
    let runner = ScanRunner::new(SendEngine::new(client()).with_hooks(moving, ToolSource::Scanner))
        .with_scope(in_scope);
    let err = runner
        .run(&check, &it(), "scan-3", &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not in scope"), "{err}");
    assert_eq!(origin.seen().len(), before, "nothing was sent");
}

/// QA-2450: with the tab's "Fix Content-Length on cast" on, a single cast
/// fixes the length after the pre-send hooks (as a group cast does), so a
/// body `replace` goes out with the length of the hooked body.
#[tokio::test]
async fn a_single_cast_fixes_the_length_after_the_hooks() {
    let origin = spawn_origin().await;
    let hooks = hooks(
        "[[hook]]\nid = \"grow\"\non = \"pre-send\"\n\
         replace = { pattern = \"hello\", with = \"hello-hello-hello\" }\n",
    );
    let engine = RecastEngine::new(client()).with_hooks(hooks);
    let mut set = RecastSet::new();
    let id = set.open_message(
        HttpMessage::request(
            b"POST /p HTTP/1.1\r\nHost: x\r\nContent-Length: 11\r\n\r\nhello world".to_vec(),
        ),
        origin.target(),
    );
    set.tab_mut(id).unwrap().options_mut().update_content_length = true;
    let out = engine.send(&mut set, id).unwrap().wait().await;
    finish(&mut set, id, &out);
    let item = set.tab(id).unwrap().shown_item().unwrap();
    assert_eq!(item.hooks, ["grow"]);
    assert_eq!(
        item.request.as_bytes(),
        b"POST /p HTTP/1.1\r\nHost: x\r\nContent-Length: 23\r\n\r\nhello-hello-hello world",
        "{}",
        item.request.to_text_lossy()
    );
    assert!(contains(&origin.seen()[0], b"Content-Length: 23\r\n"));
}
