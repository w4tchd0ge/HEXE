//! The tree watch: the snapshot is the tree snapshot format, the events of
//! a key, a click and a palette run, the socket's permissions and peer
//! check, read-only requests, off means no socket, cleanup on drop, and the
//! bounded ring.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::server::{self, peer_allowed, prepare_dir, socket_name};
use super::*;
use crate::action::Action;
use crate::testkit::App;
use crate::tools::ToolId;

/// An app with the watch on, its socket in `dir`.
fn watched(dir: &Path) -> App {
    let mut app = App::sized(120, 40);
    app.lens().settle();
    app.state.watch.dir = Some(dir.to_path_buf());
    app.state.watch_configure(true);
    assert!(app.state.watch.active(), "the watch starts");
    app.settle();
    app
}

/// One request on the socket; every answer line.
fn ask(path: &Path, request: &str) -> Vec<Value> {
    let mut s = UnixStream::connect(path).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    writeln!(s, "{request}").expect("send");
    BufReader::new(s)
        .lines()
        .map_while(Result::ok)
        .map(|l| serde_json::from_str(&l).expect("json line"))
        .collect()
}

fn events(app: &App) -> Vec<Event> {
    let shared = app.state.watch.shared().expect("on");
    let ring = shared.events.lock().expect("ring");
    ring.since_seq(1).1
}

#[test]
fn the_snapshot_is_the_tree_snapshot_of_the_view() {
    let tmp = tempfile::tempdir().expect("tmp");
    let mut app = watched(tmp.path());
    app.act(Action::SelectTab(ToolId::Settings.tab())).settle();
    let pinned = crate::tools::settings::tree::snapshot_of(&app.state).expect("settings tree");
    let path = app.state.watch.socket().expect("socket").to_path_buf();
    let answer = ask(&path, r#"{"req":"snapshot"}"#);
    assert_eq!(answer.len(), 1);
    let v = &answer[0];
    assert_eq!(v["ok"], true);
    assert_eq!(v["tree"].as_str(), Some(pinned.as_str()));
    assert_eq!(v["size"], serde_json::json!([120, 40]));
    assert!(v["view"]["line"]
        .as_str()
        .unwrap_or("")
        .contains("Settings"));
    assert!(v["focus"]["path"]
        .as_str()
        .unwrap_or("")
        .starts_with("root/"));
    assert!(
        !v["shell"].as_str().unwrap_or("").is_empty(),
        "the shell's nodes"
    );
    // `focus`: root first, the focused node last, each with its actions.
    let f = &ask(&path, r#"{"req":"focus"}"#)[0];
    let nodes = f["path"].as_array().expect("path");
    assert!(nodes.len() >= 2);
    assert_eq!(nodes[0]["path"], "root");
    assert_eq!(nodes.last().map(|n| &n["path"]), Some(&v["focus"]["path"]));
}

#[test]
fn redact_replaces_target_text_with_its_length() {
    use hexe_core::tree::{NodeKey, NodeSpec, Role, TreeText};
    let spec = NodeSpec::new(NodeKey::slot("root"), Role::Window, TreeText::hexe("HEXE")).child(
        NodeSpec::new(NodeKey::slot("v"), Role::Group, TreeText::hexe("View"))
            .value(TreeText::target("GET /secret")),
    );
    let tree = crate::tree::TreeBuilder::new().build(spec);
    let frame = Frame {
        tree,
        focus: Vec::new(),
        size: (1, 1),
        at_ms: 0,
        overlay: None,
    };
    let plain = frame.tree_text(false);
    assert!(plain.contains("«GET /secret»"), "{plain}");
    let red = frame.tree_text(true);
    assert!(!red.contains("secret"), "{red}");
    assert!(red.contains("‹11 bytes›"), "{red}");
    assert!(red.contains("\"View\""), "HEXE's own text stays: {red}");
}

#[test]
fn redact_covers_entity_refs_and_plugin_text_and_keys() {
    use hexe_core::tree::{NodeKey, NodeSpec, Role, TreeText};
    let entity = || "host:a.example".parse().expect("entity ref");
    let spec = NodeSpec::new(NodeKey::slot("root"), Role::Window, TreeText::hexe("HEXE")).child(
        NodeSpec::new(NodeKey::slot("v"), Role::Group, TreeText::hexe("View"))
            .child(
                NodeSpec::new(
                    NodeKey::plugin("rows", "a.example"),
                    Role::Group,
                    TreeText::plugin("rows", "a.example row"),
                )
                .entity(entity()),
            )
            .child(NodeSpec::new(
                NodeKey::Entity(entity()),
                Role::Group,
                TreeText::hexe("Host"),
            )),
    );
    let tree = crate::tree::TreeBuilder::new().build(spec);
    let frame = Frame {
        tree,
        focus: Vec::new(),
        size: (1, 1),
        at_ms: 0,
        overlay: None,
    };
    let plain = frame.tree_text(false);
    assert!(plain.contains("entity=host:a.example"), "{plain}");
    assert!(plain.contains("plugin(rows)«a.example row»"), "{plain}");
    let red = frame.tree_text(true);
    assert!(!red.contains("a.example"), "{red}");
    assert!(red.contains("entity=‹14 bytes›"), "{red}");
    assert!(red.contains("plugin(rows)‹13 bytes›"), "{red}");
    assert!(red.contains("#plugin:rows:‹9 bytes›"), "{red}");
    assert!(red.contains("#entity:‹14 bytes›"), "{red}");
    assert!(red.contains("\"Host\""), "HEXE's own text stays: {red}");
}

#[test]
fn the_cli_refuses_a_socket_served_by_another_uid() {
    let tmp = tempfile::tempdir().expect("tmp");
    let app = watched(tmp.path());
    let own = server::own_uid();
    assert!(super::client::connect_as(tmp.path(), None, own).is_ok());
    let other = own.wrapping_add(1);
    let newest = super::client::connect_as(tmp.path(), None, other);
    assert!(newest.is_err(), "discovery skips a foreign server");
    let by_pid = super::client::connect_as(tmp.path(), Some(std::process::id()), other)
        .expect_err("--pid refuses a foreign server");
    assert!(by_pid.to_string().contains("not "), "{by_pid}");
    drop(app);
}

#[test]
fn a_key_a_click_and_a_palette_run_are_events() {
    let tmp = tempfile::tempdir().expect("tmp");
    let mut app = watched(tmp.path());
    let before = events(&app).last().map_or(0, |e| e.seq);
    // A key: the help overlay opens (an action, then the overlay event).
    app.keys("?").settle();
    app.keys("esc").settle();
    // A click on a node of the tree.
    let (rect, _) = app
        .hits()
        .layout()
        .iter()
        .find(|(r, _, _)| r.width > 0 && r.height > 0)
        .map(|(r, n, _)| (*r, *n))
        .expect("a node on screen");
    let node = node_under(app.hits(), rect.x, rect.y).expect("a node under the pointer");
    app.click(rect.x, rect.y).settle();
    // The palette: open it, run its first row.
    app.keys("ctrl+shift+p").settle();
    app.keys("enter").settle();
    let new: Vec<Event> = events(&app)
        .into_iter()
        .filter(|e| e.seq > before)
        .collect();
    let actions: Vec<(&str, Source)> = new
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Action { id, source, .. } => Some((*id, *source)),
            _ => None,
        })
        .collect();
    assert!(
        actions.iter().any(|(_, s)| *s == Source::Key),
        "a key action: {actions:?}"
    );
    assert!(
        new.iter().any(|e| matches!(
            &e.kind,
            Kind::Action { source: Source::Mouse(Some(n)), target: Some(t), .. }
                if *n == node && t.id == node
        )),
        "the click names its node: {actions:?}"
    );
    assert!(
        actions.iter().any(|(_, s)| *s == Source::Palette),
        "the palette's run: {actions:?}"
    );
    assert!(new.iter().any(|e| matches!(e.kind, Kind::Open("help"))));
    assert!(new.iter().any(|e| matches!(e.kind, Kind::Close("help"))));
    assert!(new.iter().any(|e| matches!(e.kind, Kind::Open("palette"))));
    // Pointer motion is never an event.
    assert!(!actions.iter().any(|(id, _)| id.contains("pointer")));
}

#[test]
fn focus_and_view_changes_are_events_and_watch_streams_them() {
    let tmp = tempfile::tempdir().expect("tmp");
    let mut app = watched(tmp.path());
    let path = app.state.watch.socket().expect("socket").to_path_buf();
    app.act(Action::SelectTab(ToolId::Settings.tab())).settle();
    // `--since`: the replay holds the view change just made.
    let mut s = UnixStream::connect(&path).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    writeln!(s, r#"{{"req":"watch","since":60}}"#).expect("send");
    let mut lines = BufReader::new(s.try_clone().expect("clone")).lines();
    let mut kinds = Vec::new();
    let mut saw_settings = false;
    while let Some(Ok(l)) = lines.next() {
        let v: Value = serde_json::from_str(&l).expect("json");
        let k = v["kind"].as_str().unwrap_or("").to_owned();
        if k == "view"
            && v["node"]["line"]
                .as_str()
                .unwrap_or("")
                .contains("Settings")
        {
            saw_settings = true;
            break;
        }
        kinds.push(k);
    }
    assert!(saw_settings, "replayed: {kinds:?}");
    // A live event after the replay.
    app.act(Action::SelectTab(ToolId::Recast.tab())).settle();
    let mut live = false;
    while let Some(Ok(l)) = lines.next() {
        let v: Value = serde_json::from_str(&l).expect("json");
        if v["kind"] == "view" {
            live = true;
            break;
        }
    }
    assert!(live, "a live view change streams");
}

#[test]
fn the_socket_is_private_and_refuses_other_uids() {
    let tmp = tempfile::tempdir().expect("tmp");
    let app = watched(&tmp.path().join("hexe"));
    let path = app.state.watch.socket().expect("socket");
    assert_eq!(
        path.file_name().and_then(|n| n.to_str()),
        Some(socket_name(std::process::id()).as_str())
    );
    let mode = |p: &Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode(path), 0o600);
    assert_eq!(mode(&tmp.path().join("hexe")), 0o700);
    // Our own uid gets through (the socket answers); another is refused.
    assert_eq!(ask(path, r#"{"req":"focus"}"#)[0]["ok"], true);
    assert!(peer_allowed(1000, 1000));
    assert!(!peer_allowed(0, 1000));
    assert!(!peer_allowed(1001, 1000));
}

#[test]
fn a_loose_directory_is_tightened_and_a_file_is_refused() {
    let tmp = tempfile::tempdir().expect("tmp");
    let dir = tmp.path().join("loose");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    prepare_dir(&dir).expect("ours");
    let mode = std::fs::metadata(&dir).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
    let file = tmp.path().join("file");
    std::fs::write(&file, b"").expect("file");
    assert!(prepare_dir(&file).is_err());
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).expect("symlink");
    assert!(prepare_dir(&link).is_err(), "a symlink is not followed");
}

#[test]
fn the_default_directory_prefers_the_runtime_dir() {
    assert_eq!(
        server::dir_for_test(Some("/run/user/1000".into()), Some("/home/u".into())),
        Some("/run/user/1000/hexe".into())
    );
    assert_eq!(
        server::dir_for_test(None, Some("/home/u".into())),
        Some("/home/u/.local/state/hexe".into())
    );
    assert_eq!(
        server::dir_for_test(Some("relative".into()), None),
        None,
        "a relative runtime dir is not used"
    );
}

#[test]
fn nothing_on_the_socket_changes_state() {
    let tmp = tempfile::tempdir().expect("tmp");
    let mut app = watched(tmp.path());
    let path = app.state.watch.socket().expect("socket").to_path_buf();
    let active = app.state.active;
    let applied = app.state.applied.len();
    let refused = [
        r#"{"req":"act","node":"0","action":"recast.cast"}"#,
        r#"{"req":"ui_act"}"#,
        r#"{"req":"snapshot","action":"recast.cast"}"#,
        r#"{"req":"apply"}"#,
        r#"not json"#,
        r#"{"req":"snapshot","node":"0","redact":false}"#,
    ];
    for r in refused {
        let a = ask(&path, r);
        assert_eq!(a.len(), 1, "{r}");
        assert_eq!(a[0]["ok"], false, "{r}: {}", a[0]);
    }
    // An over-long line is refused too.
    let long = format!(r#"{{"req":"snapshot","x":"{}"}}"#, "a".repeat(8192));
    assert_eq!(ask(&path, &long)[0]["ok"], false);
    // The UI thread draws on; nothing reached `apply`.
    app.state.dirty = true;
    app.settle();
    assert_eq!(app.state.active, active);
    assert_eq!(app.state.applied.len(), applied, "no action ran");
    // The server holds only `Shared` (frames and events): no handle on
    // `AppState`, the engine or the keymap exists on its threads.
}

#[test]
fn off_means_no_socket_and_off_again_removes_it() {
    let tmp = tempfile::tempdir().expect("tmp");
    let mut app = App::sized(120, 40);
    app.lens().settle();
    app.state.watch.dir = Some(tmp.path().to_path_buf());
    assert!(!app.state.watch.active(), "off by default");
    app.state.dirty = true;
    app.settle();
    let entries = || std::fs::read_dir(tmp.path()).map_or(0, |d| d.count());
    assert_eq!(entries(), 0, "no socket while off");
    app.state.watch_configure(true);
    let path = app.state.watch.socket().expect("socket").to_path_buf();
    assert!(path.exists());
    app.state.watch_configure(false);
    assert!(!path.exists(), "turning it off removes the socket");
    assert!(UnixStream::connect(&path).is_err());
}

#[test]
fn dropping_the_app_removes_the_socket() {
    let tmp = tempfile::tempdir().expect("tmp");
    let app = watched(tmp.path());
    let path = app.state.watch.socket().expect("socket").to_path_buf();
    assert!(path.exists());
    drop(app);
    assert!(!path.exists());
}

#[test]
fn the_panic_hooks_cleanup_removes_the_live_socket() {
    let tmp = tempfile::tempdir().expect("tmp");
    let shared = std::sync::Arc::new(Shared::default());
    let s = server::Server::start(tmp.path(), shared).expect("start");
    let path = s.path().to_path_buf();
    assert!(path.exists());
    server::remove_live_socket();
    assert!(!path.exists());
    drop(s);
}

#[test]
fn the_ring_drops_oldest_first_and_counts_what_a_client_missed() {
    let mut ring = Ring::default();
    for _ in 0..EVENT_RING + 20 {
        ring.push(1, Kind::Open("menu"));
    }
    let (dropped, events) = ring.since_seq(1);
    assert_eq!(dropped, 20);
    assert_eq!(events.len(), EVENT_RING);
    assert_eq!(events.first().map(|e| e.seq), Some(21));
    let (dropped, events) = ring.since_seq(30);
    assert_eq!(dropped, 0);
    assert_eq!(events.first().map(|e| e.seq), Some(30));
    assert_eq!(ring.next_seq() as usize, EVENT_RING + 21);
    assert!(ring.since_seq(ring.next_seq()).1.is_empty());
}

#[test]
fn a_watcher_behind_the_ring_gets_a_dropped_marker() {
    let mut ring = Ring::default();
    for _ in 0..EVENT_RING + 5 {
        ring.push(1, Kind::Close("menu"));
    }
    // A cursor the ring no longer holds: the marker, then what is left.
    let (dropped, batch) = ring.since_seq(1);
    let text = server::batch_text(dropped, &batch, false);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(r#"{"kind":"dropped","n":5}"#));
    let next: Value = serde_json::from_str(lines.next().expect("event")).expect("json");
    assert_eq!(next["seq"], 6);
    assert_eq!(text.lines().count(), EVENT_RING + 1);
}

#[test]
fn since_replays_from_the_oldest_kept_event() {
    let tmp = tempfile::tempdir().expect("tmp");
    let shared = std::sync::Arc::new(Shared::default());
    let s = server::Server::start(tmp.path(), std::sync::Arc::clone(&shared)).expect("start");
    shared.push(Kind::Open("menu"));
    for _ in 0..EVENT_RING + 5 {
        shared.push(Kind::Close("menu"));
    }
    let mut c = UnixStream::connect(s.path()).expect("connect");
    c.set_read_timeout(Some(Duration::from_secs(5))).ok();
    writeln!(c, r#"{{"req":"watch","since":60}}"#).expect("send");
    let mut lines = BufReader::new(c).lines();
    let first: Value =
        serde_json::from_str(&lines.next().expect("line").expect("ok")).expect("json");
    assert_eq!(first["seq"], 7, "the 506 events less the 6 the ring let go");
    assert_eq!(first["kind"], "close");
}

#[test]
fn the_cli_prints_a_snapshot_and_events() {
    use crate::cli::{UiCommand, UiOptions};
    let tmp = tempfile::tempdir().expect("tmp");
    let app = watched(tmp.path());
    let opts = UiOptions {
        command: UiCommand::Snapshot,
        pid: None,
        redact: false,
        since: None,
    };
    let mut out = Vec::new();
    super::client::query(tmp.path(), &opts, &mut out).expect("query");
    let text = String::from_utf8(out).expect("utf8");
    assert!(text.starts_with("# hexe pid "), "{text}");
    assert!(text.contains("Window \"HEXE\" #root"), "{text}");
    let opts = UiOptions {
        command: UiCommand::Focus,
        pid: Some(std::process::id()),
        ..opts
    };
    let mut out = Vec::new();
    super::client::query(tmp.path(), &opts, &mut out).expect("query");
    assert!(String::from_utf8_lossy(&out).contains("# path: root"));
    // No HEXE for another pid.
    let opts = UiOptions {
        pid: Some(1),
        ..opts
    };
    assert!(super::client::query(tmp.path(), &opts, &mut Vec::new()).is_err());
    drop(app);
    let line = super::client::event_line(&serde_json::json!({
        "kind": "action", "action": "recast.cast", "source": "key", "at": 0,
        "node": { "line": "Button \"Cast\" #cast", "path": "root/recast/bar/cast" }
    }));
    assert_eq!(
        line,
        "00:00:00.000Z action  recast.cast [key] → Button \"Cast\" #cast  (root/recast/bar/cast)"
    );
}

#[test]
fn a_key_under_an_overlay_names_no_node() {
    let tmp = tempfile::tempdir().expect("tmp");
    let mut app = watched(tmp.path());
    app.keys("ctrl+shift+p").settle();
    let before = events(&app).last().map_or(0, |e| e.seq);
    app.keys("esc").settle();
    let esc = events(&app)
        .into_iter()
        .find(|e| e.seq > before && matches!(e.kind, Kind::Action { .. }))
        .expect("the key");
    assert!(
        matches!(
            esc.kind,
            Kind::Action {
                target: None,
                source: Source::Key,
                ..
            }
        ),
        "{esc:?}"
    );
}
