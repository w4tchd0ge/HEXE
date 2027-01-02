//! Only text the user wrote is a template (QA-CAP-3): a `{{password}}` that
//! a page put into a recorded request, or an answer into a cookie or a
//! redirect, is sent as those very bytes by every sender, while one the
//! user wrote fills as it always did.
//!
//! The user's request comes in through [`parse_pasted`], a recorded one as
//! plain bytes, as from the history.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::sync::{Arc, Mutex};

use hexe_core::hooks::{HookFile, HookSet, SharedHooks};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover, InsertionPoint, InsertionPoints};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::project::recast_file;
use hexe_core::recast::{
    parse_pasted, CastGate, GroupMode, HistoryItem, RecastEngine, RecastSet, RedirectPolicy, TabId,
};
use hexe_core::replay::{Identity, Replayer};
use hexe_core::ritual::{
    Attack, AttackConfig, AttackEvent, AttackStart, AttackType, NumberRange, PayloadSet,
};
use hexe_core::scanner::{Check, InsertionTarget, NoFileResolver, ScanRunner};
use hexe_core::scope::SharedScope;
use hexe_core::send::{SendEngine, Throttle};
use hexe_core::tools::AlwaysAllow;
use hexe_core::vars::{SharedVars, UserVars, VarFile, VarStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

const PASSWORD: &str = "hunter2-own";
const NAME: &str = "{{password}}";

/// Every sender, and whether it fills the user's variables at all.
const SENDERS: [(&str, bool); 8] = [
    ("recast", true),
    ("hook", true),
    ("group", true),
    ("redirect", true),
    ("redirect by hand", true),
    ("ritual", false),
    ("scanner", true),
    ("replay as", true),
];

const PLACES: [(&str, &str); 5] = [
    (
        "query",
        "GET /p?q={{password}}&z=1 HTTP/1.1\r\nHost: shop.test\r\n\r\n",
    ),
    (
        "path",
        "GET /p/{{password}}?z=1 HTTP/1.1\r\nHost: shop.test\r\n\r\n",
    ),
    (
        "header",
        "GET /p?z=1 HTTP/1.1\r\nHost: shop.test\r\nX-T: {{password}}\r\n\r\n",
    ),
    (
        "form",
        "POST /p?z=1 HTTP/1.1\r\nHost: shop.test\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 14\r\n\r\nt={{password}}",
    ),
    (
        "json",
        "POST /p?z=1 HTTP/1.1\r\nHost: shop.test\r\nContent-Type: application/json\r\nContent-Length: 20\r\n\r\n{\"t\":\"{{password}}\"}",
    ),
];

struct Origin {
    target: Target,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Origin {
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// Logs every request. `/go…` answers `307` to a `Location` with the name,
/// `/login` sets a cookie with it.
async fn origin() -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .map_or(0, |n| n.parse::<usize>().unwrap());
                        body.len() >= len
                    });
                    if whole {
                        break;
                    }
                    match tcp.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => break,
                    }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let path = text.split(' ').nth(1).unwrap_or("").to_owned();
                log.lock().unwrap().push(text);
                let first = if path.starts_with("/go") {
                    format!("307 Temporary Redirect\r\nLocation: /end/{NAME}?p={NAME}")
                } else if path.starts_with("/login") {
                    format!("200 OK\r\nSet-Cookie: sid={NAME}; Path=/")
                } else {
                    "200 OK".to_owned()
                };
                let out =
                    format!("HTTP/1.1 {first}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = tcp.write_all(out.as_bytes()).await;
            });
        }
    });
    Origin {
        target: Target::new(Scheme::Http, "127.0.0.1", port),
        seen,
    }
}

/// The user's `password`, bound to this origin: it fills there whatever the
/// scope is.
fn user(to: &Origin) -> UserVars {
    let mut global = VarFile::default();
    global.set(Some(&to.target), "password", PASSWORD).unwrap();
    let store = SharedVars::new(VarStore {
        global,
        project: VarFile::default(),
    });
    UserVars::new(store, SharedScope::default())
}

fn client() -> Client {
    Client::new(ClientConfig::default()).unwrap()
}

fn recorded(text: &str) -> HttpMessage {
    HttpMessage::request(text.as_bytes().to_vec())
}

fn written(text: &str) -> HttpMessage {
    parse_pasted(text).unwrap().request
}

fn point(request: &HttpMessage) -> InsertionPoint {
    let points = discover(request).points;
    points.into_iter().find(|p| p.name == "z").unwrap()
}

/// Casts tab `id`; the attempt is then shown.
async fn cast(engine: &RecastEngine, set: &mut RecastSet, id: TabId) -> HistoryItem {
    let out = engine.send(set, id).unwrap().wait().await;
    let item = out.item().unwrap().clone();
    let tab = set.tab_mut(id).unwrap();
    let sending = tab.sending().unwrap();
    assert!(tab.finish_send(sending, Some(item.clone())));
    item
}

/// Casts a group of `ids` once.
async fn cast_group(engine: &RecastEngine, set: &mut RecastSet, ids: &[TabId]) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let engine = engine.clone().with_events(tx);
    let mode = GroupMode::SequenceSeparateConnections;
    let g = match set.group_of(ids[0]) {
        Some(g) => g.id(),
        None => {
            let g = set.new_group(Some("g"), mode).unwrap();
            for id in ids {
                set.add_to_group(g, *id).unwrap();
            }
            g
        }
    };
    engine
        .send_group(set, g, ids[0], |_, _, _| true)
        .expect("the group is cast");
    while ids.iter().any(|id| set.tab(*id).unwrap().is_sending()) {
        set.apply(&rx.recv().await.unwrap());
    }
}

/// Sends `request` the way `sender` does.
async fn send(sender: &str, request: HttpMessage, to: &Origin) {
    let bare = SendEngine::new(client()).with_vars(user(to));
    let mut recast = RecastEngine::new(client()).with_vars(user(to));
    let mut set = RecastSet::new();
    match sender {
        "ritual" => {
            let points = InsertionPoints::new(&request, vec![point(&request)]).unwrap();
            let numbers = PayloadSet::Numbers(NumberRange::new(7, 7));
            let mut c = AttackConfig::new(
                to.target.clone(),
                request,
                points,
                AttackType::Single,
                vec![numbers.into()],
            );
            c.options.retries = 0;
            let start = Attack::start(c, client(), None, Arc::new(AlwaysAllow)).await;
            let Ok(AttackStart::Running(mut h)) = start else {
                panic!("it runs")
            };
            while let Some(e) = h.next_event().await {
                if matches!(e, AttackEvent::Ended { .. }) {
                    break;
                }
            }
            return;
        }
        "scanner" => {
            let check = "[check]\nid = 'c'\nname = 'C'\nkind = 'single'\nseverity = 'low'\n\
                 payloads = ['MARK']\n[check.detect]\nmode = 'any'\n[[check.detect.of]]\n\
                 type = 'signature'\npatterns = ['never-there']\n[check.run]\ncalibrate = false\n";
            let check = Check::from_toml(check.as_bytes(), &NoFileResolver).unwrap();
            let at = InsertionTarget::at_point(to.target.clone(), request.clone(), point(&request));
            let runner = ScanRunner::new(bare);
            let cancel = CancellationToken::new();
            runner.run(&check, &at, "s", &cancel).await.unwrap();
            return;
        }
        "replay as" => {
            let r = Replayer::new(bare).with_throttle(Throttle::off());
            let who = [Identity::logged_out()];
            let plan = r.plan(&to.target, &request, &who, &who).unwrap();
            let gate = || CastGate::Unchecked;
            r.run(&plan, &gate, &CancellationToken::new(), &mut |_| ())
                .await;
            return;
        }
        "group" => {
            let id = set.open_message(request, to.target.clone());
            cast_group(&recast, &mut set, &[id]).await;
            return;
        }
        "hook" => {
            let file = HookFile::from_toml(
                "[[hook]]\nid = 'h'\non = 'pre-send'\nhost = '127.0.0.1'\n\
                 set_header = { name = 'X-Mine', value = '{{password}}' }\n",
            );
            recast = recast.with_hooks(SharedHooks::new(HookSet {
                global: file.unwrap(),
                ..HookSet::default()
            }));
        }
        _ => {}
    }
    let id = set.open_message(request, to.target.clone());
    set.tab_mut(id).unwrap().options_mut().follow_redirects = match sender {
        "redirect" => RedirectPolicy::Always,
        _ => RedirectPolicy::Never,
    };
    cast(&recast, &mut set, id).await;
    if sender == "redirect by hand" {
        let hop = recast.follow_redirect(&mut set, id, |_, _| true, None);
        hop.unwrap().wait().await;
    }
}

/// `template` as `sender` needs it: a redirect starts at `/go`.
fn placed(sender: &str, template: &str) -> String {
    if sender.starts_with("redirect") {
        template.replace(" /p", " /go")
    } else {
        template.to_owned()
    }
}

#[tokio::test]
async fn a_recorded_name_is_sent_as_text_by_every_sender() {
    let mut filled = Vec::new();
    for (sender, _) in SENDERS {
        for (place, template) in PLACES {
            let to = origin().await;
            send(sender, recorded(&placed(sender, template)), &to).await;
            let seen = to.seen();
            let hops = if sender.starts_with("redirect") { 2 } else { 1 };
            assert!(seen.len() >= hops, "{sender}, {place}: {seen:?}");
            for text in seen {
                // What the user wrote into the hook itself is theirs.
                let text = text.replace(&format!("X-Mine: {PASSWORD}\r\n"), "");
                if text.contains(PASSWORD) || !text.contains(NAME) {
                    filled.push((sender, place, text));
                }
            }
        }
    }
    assert!(filled.is_empty(), "{filled:#?}");
}

#[tokio::test]
async fn a_name_the_user_wrote_fills_as_before() {
    for (sender, fills) in SENDERS {
        for (place, template) in PLACES {
            let to = origin().await;
            send(sender, written(&placed(sender, template)), &to).await;
            let first = to.seen()[0].clone();
            let first = first.replace(&format!("X-Mine: {PASSWORD}\r\n"), "");
            assert_eq!(
                first.contains(PASSWORD),
                fills,
                "{sender}, {place}: {first}"
            );
        }
    }
}

/// The user's header goes along a redirect, filled; the names in the
/// `Location` stay text.
#[tokio::test]
async fn a_redirect_fills_the_users_name_and_not_the_answers() {
    for sender in ["redirect", "redirect by hand"] {
        let to = origin().await;
        let text = "GET /go HTTP/1.1\r\nHost: shop.test\r\nX-T: {{password}}\r\n\r\n";
        send(sender, written(text), &to).await;
        let hop = to.seen()[1].clone();
        assert!(
            hop.starts_with(&format!("GET /end/{NAME}?p={NAME} ")),
            "{hop}"
        );
        assert!(hop.contains(&format!("X-T: {PASSWORD}")), "{sender}: {hop}");
    }
}

/// `Set-Cookie: sid={{password}}` enters the group's jar: neither the cast
/// that reads the jar nor any later cast of what it recorded fills it.
#[tokio::test]
async fn a_jar_cookie_is_text_in_the_cast_and_when_it_is_resent() {
    let to = origin().await;
    let engine = RecastEngine::new(client()).with_vars(user(&to));
    let mut set = RecastSet::new();
    let login = "GET /login HTTP/1.1\r\nHost: shop.test\r\n\r\n";
    let page = "GET /page HTTP/1.1\r\nHost: shop.test\r\nX-T: {{password}}\r\n\r\n";
    let a = set.open_message(recorded(login), to.target.clone());
    let b = set.open_message(written(page), to.target.clone());
    cast_group(&engine, &mut set, &[a, b]).await;
    let sent = to.seen()[1].clone();
    assert!(sent.contains(&format!("sid={NAME}")), "{sent}");
    assert!(sent.contains(&format!("X-T: {PASSWORD}")), "{sent}");

    // The attempt itself, sent again on its own and with its group.
    cast(&engine, &mut set, b).await;
    cast_group(&engine, &mut set, &[a, b]).await;
    // The recorded row, opened from the history.
    let row = HttpMessage::request(sent.clone().into_bytes());
    let again = set.open_message(row, to.target.clone());
    cast(&engine, &mut set, again).await;
    let seen = to.seen();
    assert_eq!(seen.last(), Some(&sent));
    for text in seen {
        assert!(!text.contains(&format!("sid={PASSWORD}")), "{text}");
    }
}

/// A recorded request with the user's own name typed next to the recorded
/// one: the user's fills, in every later cast too, also after a restart.
#[tokio::test]
async fn the_users_name_fills_beside_a_recorded_one_after_a_restart() {
    let to = origin().await;
    let engine = RecastEngine::new(client()).with_vars(user(&to));
    let mut set = RecastSet::new();
    let text = "GET /a?q={{password}} HTTP/1.1\r\nHost: shop.test\r\nX-T: old\r\n\r\n";
    let id = set.open_message(recorded(text), to.target.clone());
    let mine = "GET /b HTTP/1.1\r\nHost: shop.test\r\nX-T: {{password}}\r\n\r\n";
    let other = set.open_message(written(mine), to.target.clone());
    cast(&engine, &mut set, id).await;
    cast(&engine, &mut set, other).await;
    let file = recast_file::encode(&set).unwrap();
    let mut set = recast_file::decode(&file).unwrap();
    for id in set.tabs().iter().map(|t| t.id()).collect::<Vec<_>>() {
        cast(&engine, &mut set, id).await;
    }
    let seen = to.seen();
    for i in [0, 2] {
        assert!(seen[i].contains(NAME), "{}", seen[i]);
        assert!(!seen[i].contains(PASSWORD), "{}", seen[i]);
        assert!(seen[i + 1].contains(PASSWORD), "{}", seen[i + 1]);
    }
}
