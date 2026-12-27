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

/// Full control (`--fully-controlled`): a request runs on the UI thread as
/// the event loop runs it, each answered by what it did.
mod control {
    use super::*;
    use crate::hit::{self, ClickTracker, HitMap};
    use crate::watch::control::{Answer, Input};

    fn run(app: &mut App, input: &Input) -> Answer {
        app.settle();
        let mut hits: HitMap = app.hits().clone();
        let config = hit::click_config(&app.state.mouse);
        let mut clicks = ClickTracker::new(hit::SystemClock, config);
        let shown = hits.clone();
        let answer = app
            .state
            .control_run(input, &mut hits, &mut clicks, &mut |_| Ok(shown.clone()))
            .expect("drawn");
        app.settle();
        answer
    }

    fn keys(s: &str) -> Input {
        Input::Key { keys: s.into() }
    }

    /// The id of the first shown node that offers `action`.
    fn offering(app: &App, action: &str) -> String {
        let view = app.state.window_view().expect("view");
        let id = view
            .tree()
            .preorder()
            .find(|n| crate::a11y::allow::resolve_any(&view, n.id, action).is_ok())
            .map(|n| n.id.to_string());
        id.unwrap_or_else(|| panic!("no node offers {action}"))
    }

    #[test]
    fn an_action_the_agent_allowlist_refuses_runs_here_and_is_marked() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut app = watched(tmp.path());
        app.act(Action::SwitchToRecast).settle();
        let node = offering(&app, "recast.tab_new");
        let args = hexe_core::apprentice::ui_tools::UiActArgs {
            node: node.clone(),
            action: "recast.tab_new".into(),
        };
        assert!(
            app.state.ui_act(&args).is_err(),
            "the MCP port still refuses"
        );
        let applied = app.state.applied.len();
        let act = Input::Act {
            node,
            action: "recast.tab_new".into(),
        };
        assert_eq!(run(&mut app, &act), Ok(None));
        assert!(app.state.applied.len() > applied, "it ran");
        assert!(events(&app).iter().any(|e| matches!(
            e.kind,
            Kind::Action {
                id: "recast.tab_new",
                agent: true,
                ..
            }
        )));
        assert!(!app.state.watch.agent, "the person's next key is theirs");
        // A stale or made-up node, and an action the node does not offer.
        for (node, action) in [("1", "recast.tab_new"), ("zz", "x"), ("0", "")] {
            let bad = Input::Act {
                node: node.into(),
                action: action.into(),
            };
            assert!(run(&mut app, &bad).is_err(), "{node} {action}");
        }
    }

    #[test]
    fn a_dialog_is_read_and_answered() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut app = watched(tmp.path());
        let node = offering(&app, "app.palette");
        app.act(Action::CommandPalette).settle();
        assert!(app.state.overlay.is_some(), "the palette is open");
        // What is behind it cannot be acted on; it says what to do.
        let act = Input::Act {
            node,
            action: "app.palette".into(),
        };
        assert!(run(&mut app, &act).is_err_and(|e| e.contains("screen")));
        let typed = Input::Type {
            text: "zqxj".into(),
        };
        assert_eq!(run(&mut app, &typed), Ok(None));
        let screen = run(&mut app, &Input::Screen {});
        assert!(
            matches!(&screen, Ok(Some(s)) if s.contains("zqxj")),
            "{screen:?}"
        );
        assert_eq!(run(&mut app, &keys("esc")), Ok(None));
        assert!(app.state.overlay.is_none(), "esc closed it");
    }

    #[test]
    fn a_click_lands_on_its_cell_and_bad_input_is_refused() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut app = watched(tmp.path());
        let applied = app.state.applied.len();
        assert!(run(&mut app, &keys("ctrl+nope")).is_err());
        assert!(run(&mut app, &keys(" ")).is_err());
        let off = Input::Click {
            x: 120,
            y: 0,
            right: false,
        };
        assert!(run(&mut app, &off).is_err(), "past the last column");
        assert_eq!(app.state.applied.len(), applied, "nothing ran");
        let (x, y) = app
            .hits()
            .regions()
            .iter()
            .find_map(|(r, t)| match t {
                crate::hit::HitTarget::Button(_) => Some((r.x, r.y)),
                _ => None,
            })
            .expect("a button on screen");
        let click = Input::Click { x, y, right: false };
        assert_eq!(run(&mut app, &click), Ok(None));
        assert!(app.state.applied.len() > applied, "the button ran");
    }

    /// The last row of the whole screen, `w` cells wide.
    fn last_row(app: &App, w: u16) -> String {
        use ratatui::{backend::TestBackend, Terminal};
        let mut term = Terminal::new(TestBackend::new(w, 24)).expect("terminal");
        term.draw(|f| drop(crate::ui::render(&app.state, f)))
            .expect("draw");
        let buf = term.backend().buffer();
        (0..w).map(|x| buf[(x, 23)].symbol()).collect()
    }

    /// AGENT-1: whatever takes the last row over, it says that an agent has
    /// control, at every width; without the flag it never does.
    #[test]
    fn the_last_row_says_agent_control_in_every_state() {
        use crate::app::Overlay;
        use crate::dialog::Dialog;
        use crate::shell::quick_menu::ShellMode;
        use crate::toast::ToastLevel;
        use crate::tutorial::{Card, CardKind, TutorialCmd};

        fn dialog() -> Dialog {
            Dialog::confirm(
                ToolId::Target,
                "Already imported",
                vec!["Import again".to_owned()],
                "Enter imports again".to_owned(),
                "Import again",
                false,
            )
        }
        type Setup = fn(&mut App);
        let states: [(&str, Setup); 12] = [
            ("plain", |_| {}),
            ("long toast", |app| {
                let text = "The proxy could not listen on that address, ".repeat(6);
                app.state.toast(text, ToastLevel::Error);
            }),
            ("insertion mode", |app| {
                let msg = hexe_core::http::HttpMessage::request(
                    b"GET /a?x=1&y=2 HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec(),
                );
                app.state.insertion =
                    crate::tools::insertion::InsertionView::discover(app.state.active, 0, &msg);
                assert!(app.state.insertion.is_some());
            }),
            ("Mark rows", |app| {
                app.state.mode = Some(ShellMode::MarkRows);
            }),
            ("Resize panes", |app| {
                app.state.mode = Some(ShellMode::Resize {
                    boundary: 0,
                    changed: false,
                    at_limit: true,
                });
            }),
            ("dialog", |app| {
                app.state.overlay = Some(Overlay::Dialog(dialog()));
            }),
            ("dialog with a status", |app| {
                let status = "R import again · Esc close · ".repeat(8);
                app.state.overlay = Some(Overlay::Dialog(dialog().with_status(status)));
            }),
            ("held requests", |app| {
                app.state.proxy.intercept = true;
                app.state.proxy.pending = 12_345;
            }),
            ("palette", |app| {
                app.act(Action::CommandPalette);
            }),
            ("tutorial step", |app| {
                app.state.start_example(None, false);
                app.act(Action::Tutorial(TutorialCmd::Start));
                assert!(app.state.tutorial.running());
            }),
            ("tutorial question", |app| {
                let kind = CardKind::Question;
                app.state.overlay = Some(Overlay::Tutorial(Card { kind, row: 0 }));
            }),
            ("tutorial last card", |app| {
                let kind = CardKind::Last;
                app.state.overlay = Some(Overlay::Tutorial(Card { kind, row: 0 }));
            }),
        ];
        for (name, setup) in states {
            let tmp = tempfile::tempdir().expect("tmp");
            let mut app = watched(tmp.path());
            setup(&mut app);
            for w in [60, 80, 100, 120, 160] {
                let row = last_row(&app, w);
                assert!(!row.contains("ontrol"), "{name} at {w}, no flag: {row:?}");
            }
            let _requests = app.state.watch.allow_control();
            app.state.watch_configure(true);
            assert!(app.state.watch.active() && app.state.watch.controlled());
            for w in [60, 80, 100, 120, 160] {
                let row = last_row(&app, w);
                let want = if w >= 100 {
                    " Agent control on "
                } else {
                    " Controlled "
                };
                assert!(row.ends_with(want), "{name} at {w}: {row:?}");
            }
            // Too small for the layout: the notice, and still the word.
            assert!(last_row(&app, 40).ends_with(" Controlled "), "{name}");
        }
    }

    #[test]
    fn the_socket_takes_requests_only_with_the_flag() {
        let tmp = tempfile::tempdir().expect("tmp");
        let mut app = watched(tmp.path());
        let path = app.state.watch.socket().expect("socket").to_path_buf();
        for r in [
            r#"{"req":"key","keys":"esc"}"#,
            r#"{"req":"screen"}"#,
            r#"{"req":"type","text":"x"}"#,
            r#"{"req":"click","x":0,"y":0}"#,
        ] {
            let why = ask(&path, r)[0]["error"].to_string();
            assert!(why.contains("--fully-controlled"), "{r}: {why}");
        }
        assert_eq!(ask(&path, r#"{"req":"nodes"}"#)[0]["ok"], true);

        let mut requests = app.state.watch.allow_control();
        app.state.watch_configure(true);
        app.state.dirty = true;
        app.settle();
        // The setting (a config reload) cannot take the flag's socket away.
        app.state.watch_configure(false);
        assert!(app.state.watch.active() && app.state.watch.controlled());
        let path = app.state.watch.socket().expect("socket").to_path_buf();
        assert_eq!(ask(&path, r#"{"req":"key","chord":"esc"}"#)[0]["ok"], false);
        let client = std::thread::spawn({
            let path = path.clone();
            move || ask(&path, r#"{"req":"key","keys":"ctrl+s"}"#)
        });
        let request = requests.blocking_recv().expect("queued");
        assert_eq!(request.input, keys("ctrl+s"));
        request.reply.send(Ok(None)).expect("the client waits");
        let answer = client.join().expect("client");
        assert_eq!(answer[0]["ok"], true, "{}", answer[0]);
        assert!(answer[0]["path"].is_array(), "the focus path after it");
        // The loop ended with the request in hand.
        let client = std::thread::spawn(move || ask(&path, r#"{"req":"screen"}"#));
        drop(requests.blocking_recv());
        assert_eq!(client.join().expect("client")[0]["error"], "HEXE closed");
    }
}
