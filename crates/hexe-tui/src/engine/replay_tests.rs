//! The identities' file and the engine's replay calls, over a real engine
//! and a loopback server with three roles.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::Mutex;

use hexe_core::creds::Secret;
use hexe_core::graph::world::components as comp;
use hexe_core::history::{HistoryQuery, NewEntry, ToolSource};
use hexe_core::net::Scheme;
use hexe_core::replay::LOGGED_OUT;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::super::DataPaths;
use super::*;
use crate::action::{Action, ReplayCmd};
use crate::app::Overlay;
use crate::testkit::driver::App;
use crate::testkit::engine::RealEngine;
use crate::tools::{AppRequest, ToolId};

/// A value that must never turn up anywhere but in the file and on the wire.
const CANARY: &str = "canary-9f3c-secret";

fn secret(name: &str, value: &str) -> Vec<(String, Secret)> {
    vec![(name.to_owned(), Secret::new(value))]
}

async fn engine_on(project: &Path) -> RealEngine {
    let paths = DataPaths::under(project);
    RealEngine::start_with(super::super::notice::UI_CHANNEL_CAPACITY, |o| {
        o.paths = Some(paths);
    })
    .await
}

/// Waits for `ReplayNotice::Identities`.
async fn changed(rig: &mut RealEngine) {
    let is = |n: &EngineNotice| matches!(n, EngineNotice::Replay(r) if matches!(**r, ReplayNotice::Identities));
    rig.wait_for("the identities", is).await;
}

fn file_of(rig: &RealEngine) -> PathBuf {
    let handle = rig.engine.handle();
    handle.inner.identities.path.clone().expect("a project")
}

fn stored(handle: &EngineHandle) -> Vec<String> {
    let all = handle.identities();
    all.list().iter().map(|i| i.name.clone()).collect()
}

#[tokio::test]
async fn identities_are_kept_owner_only_and_never_overwritten_by_create() {
    let dir = tempfile::tempdir().unwrap();
    let mut rig = engine_on(dir.path()).await;
    let handle = rig.engine.handle();
    drop(handle.inner.identities.io.lock().await); // the load
    let origin = "https://shop.test";
    // Hexglass's way in: no history row needed.
    handle
        .identity_create(
            "admin",
            origin,
            Vec::new(),
            secret("sid", CANARY),
            Default::default(),
            false,
        )
        .unwrap();
    changed(&mut rig).await;
    let path = file_of(&rig);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(CANARY), "kept for the next start");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // A second one of that name is refused, and says no value.
    let again = handle.identity_create(
        "admin",
        origin,
        Vec::new(),
        secret("sid", "other"),
        Default::default(),
        false,
    );
    assert!(matches!(again, Err(IdentityError::Taken(_))), "{again:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    // Neither is one without an origin, or one that would break the request.
    for (origin, value) in [("shop.test", "x"), (origin, "x\r\nHost: evil.test")] {
        let bad = handle.identity_create(
            "user",
            origin,
            secret("X-Key", value),
            Vec::new(),
            Default::default(),
            false,
        );
        let why = bad.unwrap_err().to_string();
        assert!(!why.contains("evil"), "{why}");
    }
    assert_eq!(stored(&handle), ["admin"]);
    // Nothing the UI, a log or an agent reads from the notices holds it.
    assert!(!format!("{:?}", rig.seen).contains(CANARY));
    rig.shutdown(crate::testkit::engine::WAIT).await;

    // The next start reads it back; removing it empties the file.
    let mut rig = engine_on(dir.path()).await;
    let handle = rig.engine.handle();
    drop(handle.inner.identities.io.lock().await); // the load
    assert_eq!(stored(&handle), ["admin"]);
    handle.identity_remove("admin", origin, &[]).unwrap();
    changed(&mut rig).await;
    assert!(!std::fs::read_to_string(&path).unwrap().contains(CANARY));
    rig.shutdown(crate::testkit::engine::WAIT).await;
}

#[tokio::test]
async fn a_file_that_does_not_load_is_never_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let rig = engine_on(dir.path()).await;
    let path = file_of(&rig);
    rig.shutdown(crate::testkit::engine::WAIT).await;
    let broken = format!("[[identity]]\nname = \"admin\"\nvalue = \"{CANARY}");
    std::fs::write(&path, &broken).unwrap();
    let mut rig = engine_on(dir.path()).await;
    let is =
        |n: &EngineNotice| matches!(n, EngineNotice::Warning(w) if w.contains("identities.toml"));
    let warned = rig.wait_for("the warning", is).await;
    assert!(!format!("{warned:?}").contains(CANARY), "{warned:?}");
    let made = rig.engine.handle().identity_create(
        "user",
        "https://shop.test",
        Vec::new(),
        secret("sid", "x"),
        Default::default(),
        false,
    );
    assert!(matches!(made, Err(IdentityError::NotLoaded)), "{made:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    rig.shutdown(crate::testkit::engine::WAIT).await;
}

// ---- the whole way, in the app -------------------------------------------------

type Log = Arc<Mutex<Vec<String>>>;

/// `/admin/export` answers any session; without one it is a redirect.
async fn shop() -> (SocketAddr, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let log = Log::default();
    let seen = log.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match tcp.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let out: &[u8] = if text.contains("sid=") {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\nall invoices"
                } else {
                    b"HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\n\r\n"
                };
                seen.lock().unwrap().push(text);
                let _ = tcp.write_all(out).await;
            });
        }
    });
    (addr, log)
}

fn source(addr: SocketAddr, method: &str) -> Box<ReplaySource> {
    let request = format!(
        "{method} /admin/export HTTP/1.1\r\nHost: {addr}\r\nCookie: theme=dark; sid=admin-{CANARY}\r\n\r\n"
    );
    Box::new(ReplaySource::Message {
        request: HttpMessage::request(request.into_bytes()),
        target: Target::new(Scheme::Http, "127.0.0.1", addr.port()),
        answer: Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\nall invoices".to_vec(),
        )),
        cut: false,
        elapsed: Some(Duration::from_millis(12)),
        row: None,
        sent: None,
    })
}

/// The app with `user` made and the request's rows on screen.
async fn app_on(rig: &mut RealEngine, addr: SocketAddr, method: &str) -> App {
    let handle = rig.engine.handle();
    let origin = format!("http://127.0.0.1:{}", addr.port());
    let value = format!("user-{CANARY}");
    handle
        .identity_create(
            "user",
            &origin,
            Vec::new(),
            secret("sid", &value),
            Default::default(),
            false,
        )
        .unwrap();
    let mut app = App::sized(160, 45);
    app.attach(rig);
    app.request(AppRequest::ReplayAs {
        source: source(addr, method),
        identity: false,
        from: Some("the browser · page #12".to_owned()),
    });
    app.wait_for_screen(rig, "Send 2…").await;
    app
}

#[tokio::test]
async fn nothing_goes_out_before_the_answer_and_the_grid_shows_who_got_what() {
    let (addr, log) = shop().await;
    let mut rig = RealEngine::start().await;
    let mut app = app_on(&mut rig, addr, "POST").await;
    assert_eq!(app.active(), ToolId::Replay);
    let screen = app.screen();
    // Who asked is said; opening it sent nothing.
    assert!(screen.contains("from the browser · page #12"), "{screen}");
    assert!(!screen.contains(CANARY), "{screen}");
    // Loopback is in scope of an empty scope here: only the one question.
    app.act(Action::Replay(ReplayCmd::Send)).settle();
    let screen = app.screen();
    assert!(screen.contains("Send 2 requests?"), "{screen}");
    assert!(
        screen.contains("POST can change data: 2 requests"),
        "{screen}"
    );
    assert!(screen.contains("As user and logged out"), "{screen}");
    // The first Enter is Cancel's.
    app.keys("enter").settle();
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert!(log.lock().unwrap().is_empty(), "sent without a yes");

    app.act(Action::Replay(ReplayCmd::Send)).settle();
    app.keys("tab enter").settle();
    app.wait_for_screen(&mut rig, "same as original").await;
    app.wait_for_screen(&mut rig, "differs · status, location, body")
        .await;
    let sent = log.lock().unwrap().clone();
    assert_eq!(sent.len(), 2, "{sent:?}");
    // Byte for byte the request, but for the session.
    let head = format!("POST /admin/export HTTP/1.1\r\nHost: {addr}\r\nCookie: theme=dark");
    assert_eq!(sent[0], format!("{head}; sid=user-{CANARY}\r\n\r\n"));
    assert_eq!(sent[1], format!("{head}\r\n\r\n"));
    let screen = app.screen();
    assert!(!screen.contains(CANARY), "{screen}");
    for word in ["vulnerable", "safe", "bypass"] {
        assert!(!screen.to_lowercase().contains(word), "{word}: {screen}");
    }

    // The endpoint's node knows who got what.
    let world = rig.engine.handle().inner.world.shared();
    let deadline = std::time::Instant::now() + crate::testkit::engine::WAIT;
    let by = loop {
        let found = world.read(|w, _| w.iter::<comp::Reach>().next().map(|(_, r)| r.by.clone()));
        match found {
            Some(by) if by.len() == 2 => break by,
            _ => assert!(std::time::Instant::now() < deadline, "never noted"),
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!((by["user"].status, by["user"].same), (200, Some(true)));
    let out = by[LOGGED_OUT];
    assert_eq!((out.status, out.same), (302, Some(false)));

    // Enter on the user's answer opens that exchange in Recast.
    app.keys("enter").settle();
    assert_eq!(app.active(), ToolId::Recast);
    app.wait_for_screen(&mut rig, "all invoices").await;
    assert_eq!(log.lock().unwrap().len(), 2, "opening sends nothing");
    rig.shutdown(crate::testkit::engine::WAIT).await;
}

/// Agents and plugins read the tree, never the screen: no value is in it,
/// shown or not, and no action is offered.
#[tokio::test]
async fn the_tree_holds_no_credential_even_while_they_are_shown() {
    let (addr, _log) = shop().await;
    let mut rig = RealEngine::start().await;
    let mut app = app_on(&mut rig, addr, "GET").await;
    app.act(Action::Replay(ReplayCmd::Reveal)).settle();
    assert!(app.screen().contains(CANARY), "asked for: shown");
    let tree = |app: &App| {
        let tool = app.state.tools.get(ToolId::Replay.index()).expect("tab");
        format!("{:?}", tool.tree().spec)
    };
    assert!(!tree(&app).contains(CANARY));
    app.act(Action::Replay(ReplayCmd::New)).settle();
    let open = tree(&app);
    assert!(open.contains("cookie sid"), "{open}");
    assert!(!open.contains(CANARY));
    assert!(
        !open.contains("agent: Free") && !open.contains("agent: Confirm"),
        "{open}"
    );
    // Leaving the view masks them again.
    app.keys("esc").settle();
    app.act(Action::SelectTab(ToolId::Recast.tab())).settle();
    app.act(Action::SelectTab(ToolId::Replay.tab())).settle();
    assert!(!app.screen().contains(CANARY));
    rig.shutdown(crate::testkit::engine::WAIT).await;
}

/// The whole way at every log level: made, sent, answered, opened, removed.
#[tokio::test]
async fn no_log_line_holds_a_credential() {
    use super::super::creds_tests::{pin_a_second_dispatcher, LogBuf};
    pin_a_second_dispatcher();
    let logs = LogBuf::default();
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let (addr, log) = shop().await;
    let mut rig = RealEngine::start().await;
    let mut app = app_on(&mut rig, addr, "GET").await;
    app.act(Action::Replay(ReplayCmd::Send)).settle();
    app.keys("enter").settle();
    app.wait_for_screen(&mut rig, "same as original").await;
    app.wait_for_screen(&mut rig, "differs · status, location, body")
        .await;
    assert_eq!(log.lock().unwrap().len(), 2);
    app.keys("enter").settle();
    let origin = format!("http://127.0.0.1:{}", addr.port());
    rig.engine
        .handle()
        .identity_remove("user", &origin, &[])
        .unwrap();
    rig.shutdown(crate::testkit::engine::WAIT).await;
    let text = String::from_utf8_lossy(&logs.0.lock().unwrap()).into_owned();
    assert!(!text.is_empty(), "the capture works");
    let leak = text.lines().find(|l| l.contains(CANARY));
    assert_eq!(leak, None);
}

/// Every file below `dir`.
fn files_below(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            out.extend(files_below(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// A Coven sync takes project settings, `[coven]` and credential
/// references, never this file: an identity stands in nothing else.
#[tokio::test]
async fn an_identity_is_in_its_own_file_only_so_coven_has_nothing_of_it() {
    use hexe_core::project::{OpenMode, Project};
    let dir = tempfile::tempdir().unwrap();
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate).unwrap();
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let mut rig = RealEngine::start_with(super::super::notice::UI_CHANNEL_CAPACITY, |o| {
        o.paths = Some(paths);
    })
    .await;
    rig.engine
        .handle()
        .identity_create(
            "admin",
            "https://shop.test",
            Vec::new(),
            secret("sid", CANARY),
            Default::default(),
            false,
        )
        .unwrap();
    changed(&mut rig).await;
    let own = file_of(&rig);
    assert_eq!(own, project.dir().path().join(IDENTITIES_FILE));
    rig.shutdown(crate::testkit::engine::WAIT).await;
    let holds = |p: &PathBuf| {
        let bytes = std::fs::read(p).unwrap();
        bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes())
    };
    let with: Vec<PathBuf> = files_below(dir.path()).into_iter().filter(holds).collect();
    assert_eq!(with, [own]);
}

/// The file is owner-only from the moment it exists, the temporary one it
/// is written to included, also over one the user had opened up.
#[cfg(unix)]
#[test]
fn the_file_is_never_open_to_others_not_even_while_it_is_written() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(IDENTITIES_FILE);
    std::fs::write(&path, "").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut file = IdentityFile::default();
    let cookies = secret("sid", CANARY);
    let who = Identity::from_session(
        "admin",
        "https://shop.test",
        Vec::new(),
        cookies,
        Default::default(),
    )
    .unwrap();
    file.add(who).unwrap();
    write_file(&path, &file).unwrap();
    let done = AtomicBool::new(false);
    std::thread::scope(|s| {
        let watch = s.spawn(|| {
            let mut seen = 0;
            while !done.load(Ordering::SeqCst) {
                for e in std::fs::read_dir(dir.path()).unwrap().flatten() {
                    if let Ok(m) = e.metadata() {
                        assert_eq!(m.permissions().mode() & 0o077, 0, "{:?}", e.path());
                        seen += 1;
                    }
                }
            }
            seen
        });
        for _ in 0..40 {
            write_file(&path, &file).unwrap();
        }
        done.store(true, Ordering::SeqCst);
        assert!(watch.join().unwrap() > 0);
    });
}

// ---- the key -------------------------------------------------------------------

/// `alt+y` in Recast, while its request is being edited, and in Traffic.
#[tokio::test]
async fn alt_y_opens_the_view_from_recast_and_traffic_and_sends_nothing() {
    let (addr, log) = shop().await;
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(160, 45);
    app.attach(&rig);
    let ReplaySource::Message {
        request, target, ..
    } = *source(addr, "GET")
    else {
        unreachable!()
    };
    app.request(AppRequest::SendToRecast { request, target });
    app.act(Action::SelectTab(ToolId::Recast.tab())).settle();
    app.act(Action::CastRequest).settle();
    app.wait_for_screen(&mut rig, "all invoices").await;
    let sent = log.lock().unwrap().len();
    app.keys("ctrl+end").type_text("zz");
    app.keys("alt+y").settle();
    assert_eq!(app.active(), ToolId::Replay, "{}", app.screen());
    app.wait_for_screen(&mut rig, "Send 1…").await;
    // Here it has nothing to add, and says so.
    app.keys("alt+y").settle();
    assert_eq!(app.toast(), "This is Replay as already");

    app.act(Action::SelectTab(ToolId::Proxy.tab())).settle();
    // Recast's rows are under `all`.
    let (x, y) = app.find_text("all  proxy");
    app.click(x, y).settle();
    app.wait_for_screen(&mut rig, "/admin/export").await;
    app.keys("alt+y").settle();
    assert_eq!(app.active(), ToolId::Logger, "no row is selected yet");
    assert_eq!(app.toast(), "Select a request first");
    app.keys("down").settle();
    app.keys("alt+y").settle();
    assert_eq!(app.active(), ToolId::Replay, "{}", app.screen());
    app.wait_for_screen(&mut rig, "Send 1…").await;
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(log.lock().unwrap().len(), sent, "the key sends nothing");
    rig.shutdown(crate::testkit::engine::WAIT).await;
}

#[test]
fn alt_y_without_a_request_says_why_and_stays() {
    for (tool, says) in [
        (ToolId::Proxy, "Select a request first"),
        (ToolId::Recast, "Nothing to send"),
        (ToolId::Target, "Select a request first"),
    ] {
        let mut app = App::sized(100, 30);
        app.act(Action::SelectTab(tool.tab())).settle();
        app.keys("alt+y").settle();
        assert_eq!(app.active(), tool);
        assert!(app.toast().contains(says), "{tool:?}: {}", app.toast());
    }
}

// ---- with tags (TAGS) ----------------------------------------------------------

async fn tags_of(rig: &RealEngine) -> Vec<(ToolSource, String, Vec<String>)> {
    let engine = rig.engine.handle();
    let history = engine.history().unwrap();
    let rows = history.query(HistoryQuery::default()).await.unwrap();
    rows.into_iter()
        .map(|r| (r.source, r.url, r.tags))
        .collect()
}

async fn until(app: &mut App, rig: &mut RealEngine, what: &str, ok: impl Fn(&App) -> bool) {
    for _ in 0..crate::testkit::engine::polls(40) {
        if ok(app) {
            return;
        }
        app.pump(rig, Duration::from_millis(40)).await;
        app.tick(200);
    }
    panic!("{what}\n{}", app.screen());
}

fn tag_window(app: &App) -> bool {
    matches!(&app.state.overlay, Some(Overlay::EntityEdit(d)) if d.loaded && d.waiting.is_none())
}

/// The replays of a tagged request start without its tags, as Ritual's do;
/// each is a row of its own in Traffic and can be tagged, from the view
/// (over which the window opens and closes) and from Traffic.
#[tokio::test]
async fn a_replay_is_tagged_on_its_own_and_takes_no_tag_of_the_original() {
    let (addr, log) = shop().await;
    let mut rig = RealEngine::start().await;
    let ReplaySource::Message {
        request, target, ..
    } = *source(addr, "GET")
    else {
        unreachable!()
    };
    let engine = rig.engine.handle();
    let history = engine.history().unwrap();
    let answer = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\nall invoices".to_vec());
    let entry = NewEntry::new(ToolSource::Proxy, target, request, Some(answer));
    let id = history.insert(vec![entry]).await.unwrap()[0].id;
    history.tag(vec![id], vec!["lead".into()]).await.unwrap();
    let mut app = app_on(&mut rig, addr, "GET").await;
    app.request(AppRequest::ReplayAs {
        source: Box::new(ReplaySource::Row(id)),
        identity: false,
        from: None,
    });
    until(&mut app, &mut rig, "not shown", |a| {
        let s = a.screen();
        // Not the view `app_on` opened, which names who asked.
        s.contains("as recorded") && s.contains("Send 2…") && !s.contains("from the browser")
    })
    .await;
    // Nothing sent yet: `#` says what to do.
    app.keys("#").settle();
    assert!(app.state.overlay.is_none());
    assert_eq!(app.toast(), "Send it first · a sent request takes tags");
    app.act(Action::Replay(ReplayCmd::Send)).settle();
    app.keys("enter").settle();
    app.wait_for_screen(&mut rig, "same as original").await;
    app.wait_for_screen(&mut rig, "differs · status, location")
        .await;
    let tagged = |rows: &[(ToolSource, String, Vec<String>)], tool| -> Vec<Vec<String>> {
        let of = rows.iter().filter(|r| r.0 == tool);
        of.map(|r| r.2.clone()).collect()
    };
    let rows = tags_of(&rig).await;
    assert_eq!(tagged(&rows, ToolSource::Proxy), [["lead"]]);
    let none: [Vec<String>; 2] = [Vec::new(), Vec::new()];
    assert_eq!(tagged(&rows, ToolSource::Recast), none, "{rows:?}");

    // The window over the view: it takes the keys, and gives them back.
    app.keys("#");
    until(&mut app, &mut rig, "no tags window", tag_window).await;
    let screen = app.screen();
    assert!(
        screen.contains("Tags · #") && screen.contains("user"),
        "{screen}"
    );
    assert!(!screen.contains(CANARY), "{screen}");
    app.type_text("idor");
    app.keys("enter");
    until(&mut app, &mut rig, "still open", |a| {
        a.state.overlay.is_none()
    })
    .await;
    assert_eq!(app.active(), ToolId::Replay);
    assert!(
        app.screen().contains("same as original"),
        "{}",
        app.screen()
    );
    app.keys("#");
    until(&mut app, &mut rig, "no tags window", tag_window).await;
    assert!(app.screen().contains("idor"), "{}", app.screen());
    app.keys("esc").settle();
    app.keys("up").settle();
    assert!(app.state.overlay.is_none());

    // Now on the original: its own tag, not the replay's.
    app.keys("#");
    until(&mut app, &mut rig, "no tags window", tag_window).await;
    let shown = match &app.state.overlay {
        Some(Overlay::EntityEdit(d)) => format!("{:?}", d.tags),
        _ => String::new(),
    };
    assert!(shown.contains("lead") && !shown.contains("idor"), "{shown}");
    app.keys("esc").settle();

    // In Traffic the replay is a row like any other.
    app.act(Action::SelectTab(ToolId::Logger.tab())).settle();
    app.wait_for_screen(&mut rig, "#idor").await;
    app.keys("down");
    until(&mut app, &mut rig, "no row selected", |a| {
        let tool = a.state.active_tool().map(crate::tools::sources_of);
        tool.is_some_and(|t| t.tag_target().is_some())
    })
    .await;
    app.keys("#");
    until(&mut app, &mut rig, "no tags window", tag_window).await;
    app.type_text("checked");
    app.keys("enter");
    until(&mut app, &mut rig, "still open", |a| {
        a.state.overlay.is_none()
    })
    .await;
    let rows = tags_of(&rig).await;
    let replays = tagged(&rows, ToolSource::Recast).concat();
    assert!(replays.contains(&"idor".to_owned()), "{rows:?}");
    assert!(replays.contains(&"checked".to_owned()), "{rows:?}");
    assert_eq!(tagged(&rows, ToolSource::Proxy), [["lead"]]);
    assert_eq!(log.lock().unwrap().len(), 2, "tagging sends nothing");
    rig.shutdown(crate::testkit::engine::WAIT).await;
}

/// Enforcement switched on after the first answer holds for the second
/// request: it is read before each send, not once per run.
#[tokio::test]
async fn enforcement_switched_on_during_a_run_holds() {
    use hexe_core::scope::{Scope, ScopeRule};
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let scope = Scope::new().include(ScopeRule::host("other.test").unwrap());
    handle.inner.scope.set(scope);
    let (switch, count) = (handle.clone(), Arc::new(Mutex::new(0)));
    let seen = count.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = tcp.read(&mut buf).await;
            *seen.lock().unwrap() += 1;
            switch.set_manual_enforcement(true);
            let out = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = tcp.write_all(out).await;
        }
    });
    let mut app = app_on(&mut rig, addr, "GET").await;
    // Off for the question and the first request.
    handle.set_manual_enforcement(false);
    app.act(Action::Replay(ReplayCmd::Send)).settle();
    app.keys("enter").settle();
    app.wait_for_screen(&mut rig, "differs").await;
    // The run is over when the button sends again.
    app.wait_for_screen(&mut rig, "Send 2…").await;
    assert!(app.screen().contains("] logged out"), "{}", app.screen());
    assert_eq!(*count.lock().unwrap(), 1);
    rig.shutdown(crate::testkit::engine::WAIT).await;
}
