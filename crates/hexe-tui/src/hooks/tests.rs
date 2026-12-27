//! App-level tests of the hook points (P0.3): the Hooks menu (rows in run
//! order, toggles that re-open the menu on the same row, the empty state, a
//! file that did not load), and the "done when" end to end against a
//! loopback origin through the real engine: a pre-send hook adds a header
//! to a Recast cast and a post-receive hook flags the recorded row, both
//! toggled off from the menu by key and by mouse.

use std::time::Duration;

use hexe_core::hooks::{HookFile, HookOrigin, HookSet};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::{hooks_menu, toggled_toast};
use crate::action::Action;
use crate::app::Overlay;
use crate::menu::Entry;
use crate::testkit::assert_screen;
use crate::testkit::driver::App;
use crate::testkit::engine::RealEngine;
use crate::tools::{AppRequest, ToolId};

fn set(global: &str, project: &str) -> HookSet {
    HookSet {
        global: HookFile::from_toml(global).expect("global"),
        project: HookFile::from_toml(project).expect("project"),
        ..HookSet::default()
    }
}

fn menu(app: &App) -> &crate::menu::Menu {
    match &app.state.overlay {
        Some(Overlay::Menu(m)) => m,
        _ => panic!("no menu:\n{}", app.screen()),
    }
}

/// The highlighted row's action.
fn selected(app: &App) -> Action {
    let m = menu(app);
    let level = m.levels().first().expect("root");
    match level.selected.and_then(|i| level.entries.get(i)) {
        Some(Entry::Item(i)) => i.action.clone(),
        other => panic!("{other:?}"),
    }
}

const TWO: &str = "\
[[hook]]
id = \"pentest\"
on = \"pre-send\"
host = \"127.0.0.1\"
set_header = { name = \"X-Pentest\", value = \"elisa\" }

[[hook]]
id = \"echoed\"
on = \"post-receive\"
match = \"X-Pentest: elisa\"
finding = { title = \"Header echoed\", severity = \"low\" }
";

#[test]
fn the_menu_lists_hooks_in_run_order_each_a_toggle() {
    let s = set(
        "[[hook]]\nid = \"g\"\non = \"pre-send\"\nenabled = false\nremove_header = \"X-Forwarded-For\"\n",
        TWO,
    );
    let m = hooks_menu(&s, &[], 0, 0);
    assert_eq!(m.title.as_deref(), Some("Hooks"));
    assert_eq!(m.title_note, None, "no unseen flags, no chip");
    let rows: Vec<(String, Option<bool>)> = m
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some((i.label.clone(), i.checked)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "g · pre-send · remove X-Forwarded-For".to_owned(),
                Some(false)
            ),
            (
                "pentest · pre-send · 127.0.0.1 · set X-Pentest".to_owned(),
                Some(true)
            ),
            (
                "echoed · post-receive · /X-Pentest: elisa/".to_owned(),
                Some(true)
            ),
            ("Reload hooks".to_owned(), None),
        ]
    );
    let headers: Vec<&str> = m
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Header(h) => Some(h.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        headers,
        [
            "global · runs in this order",
            "project · runs in this order"
        ]
    );
    // UX 6: an off hook says so in words beside its label.
    let notes: Vec<Option<&str>> = m
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) if matches!(i.action, Action::HookToggle { .. }) => {
                Some(i.note.as_deref())
            }
            _ => None,
        })
        .collect();
    assert_eq!(notes, [Some("off"), None, None]);
    crate::menu::tests::assert_in_palette(&m);
}

/// The hook rows' labels.
fn row_labels(m: &crate::menu::Menu) -> Vec<String> {
    m.entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) if matches!(i.action, Action::HookToggle { .. }) => {
                Some(i.label.clone())
            }
            _ => None,
        })
        .collect()
}

/// UX 5: the host filter comes before the summary, and a long summary is
/// cut first, so the host is never what a narrow menu loses.
#[test]
fn a_row_keeps_its_host_and_cuts_the_summary() {
    let long = "X-A-Very-Long-Header-Name-That-Goes-On-And-On-And-On";
    let global = format!(
        "[[hook]]\nid = \"key\"\non = \"pre-send\"\nhost = \"api.example.com\"\n\
         set_header = {{ name = \"{long}\", value = \"v\" }}\n\
         [[hook]]\nid = \"off\"\non = \"pre-send\"\nenabled = false\n\
         host = \"api.example.com\"\nremove_header = \"{long}\"\n"
    );
    let m = hooks_menu(&set(&global, ""), &[], 0, 0);
    let labels = row_labels(&m);
    assert!(
        labels[0].starts_with("key · pre-send · api.example.com · set X-A-"),
        "{labels:?}"
    );
    assert!(labels[0].ends_with('…'), "{labels:?}");
    assert!(crate::ui::width(&labels[0]) <= 49, "{labels:?}");
    // The off row leaves room for its `off`.
    assert!(
        labels[1].starts_with("off · pre-send · api.example.com · remove"),
        "{labels:?}"
    );
    assert!(crate::ui::width(&labels[1]) <= 44, "{labels:?}");
    // Drawn at 80 columns: the host is on screen whole, then `off`.
    let mut app = App::sized(80, 24);
    app.state.overlay = Some(Overlay::Menu(m));
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("key · pre-send · api.example.com · set"),
        "{screen}"
    );
    let off = screen
        .lines()
        .find(|l| l.contains("api.example.com · remove"))
        .unwrap_or_default();
    assert!(off.contains("…  off"), "{screen}");
}

#[test]
fn the_empty_menu_says_where_hooks_go_and_a_broken_file_says_why() {
    let m = hooks_menu(&HookSet::default(), &[], 0, 0);
    let text: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert_eq!(
        text.get(..2),
        Some(
            &[
                "No hooks yet. Create hooks.toml in the project",
                "folder or next to config.toml · docs/CONFIG.md",
            ][..]
        ),
        "{text:?}"
    );
    let broken = vec![(
        HookOrigin::Project,
        "TOML parse error at line 7, column 1: a pre-send hook needs exactly one of \
         set_header, remove_header or replace"
            .to_owned(),
    )];
    let m = hooks_menu(&HookSet::default(), &broken, 0, 0);
    let text: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert_eq!(text[0], "! project hooks.toml did not load", "{text:?}");
    assert_eq!(text[1], "  none of its hooks run until it is fixed");
    assert_eq!(text[2], "  then Reload hooks");
    assert!(
        text[3].starts_with("  line 7, column 1: a pre-send"),
        "{text:?}"
    );
    // QA-2451: the whole reason, over as many rows as it needs.
    let reason: Vec<&str> = text
        .iter()
        .skip(3)
        .take_while(|l| l.starts_with("  "))
        .map(|l| l.trim())
        .collect();
    assert_eq!(
        reason.join(" "),
        "line 7, column 1: a pre-send hook needs exactly one of set_header, \
         remove_header or replace",
        "{text:?}"
    );
    assert!(text.iter().all(|l| !l.ends_with('…')), "{text:?}");
    assert!(text.iter().all(|l| crate::ui::width(l) <= 51), "{text:?}");
    assert!(!text.iter().any(|l| l.contains("No hooks yet")), "{text:?}");
    // Several bad hooks: each starts a row, line number first.
    let broken = vec![(
        HookOrigin::Global,
        "line 3, hook `a`: `match` is not a valid regex: unclosed group; \
         line 9, hook `b`: a post-receive hook needs `match`"
            .to_owned(),
    )];
    let m = hooks_menu(&HookSet::default(), &broken, 0, 0);
    let text: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert!(
        text.contains(&"  line 9, hook `b`: a post-receive hook needs"),
        "{text:?}"
    );
}

/// QA-2451: a `toml` error's multi-line excerpt becomes one line (position
/// first) in the status line and in the menu.
#[test]
fn a_toml_error_reason_is_one_line() {
    let err = HookFile::from_toml("[[hook]]\nid = \"a\"\nbogus = 1\n")
        .expect_err("unknown key")
        .to_string();
    assert!(err.contains('\n'), "the raw error has an excerpt: {err}");
    let line = crate::ui::one_line_reason(&err);
    assert!(!line.contains('\n') && !line.contains('|'), "{line}");
    assert!(line.starts_with("TOML parse error at line 3"), "{line}");
    let m = hooks_menu(&HookSet::default(), &[(HookOrigin::Project, err)], 0, 0);
    let text: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert!(text[3].starts_with("  line 3, column 1"), "{text:?}");
    assert!(text.iter().any(|l| l.contains("bogus")), "{text:?}");
}

/// A hook flag notice for history row `row`.
fn flag(row: i64) -> crate::engine::EngineNotice {
    crate::engine::EngineNotice::PluginActivity(Box::new(crate::engine::plugins::PluginActivity {
        source: "hook",
        notes: Vec::new(),
        annotations: 0,
        findings: Vec::new(),
        hook: Some("echoed".to_owned()),
        row: Some(hexe_core::history::HistoryId(row)),
    }))
}

/// UX 2 (QA-2446): a flag leaves a count that outlives any toast: the
/// Hooks menu's `flags N` chip and the Extensions tab's, until the
/// activity log is shown; flags that never arrived say so there.
#[test]
fn unseen_flags_leave_a_chip_until_the_activity_log_is_shown() {
    let mut app = App::sized(200, 40);
    app.state.toast(
        "an error the flags must not hide",
        crate::toast::ToastLevel::Warn,
    );
    app.state.handle_notice(flag(7));
    app.state.handle_notice(flag(8));
    assert_eq!(app.state.hook_flags_unseen, 2);
    assert_eq!(app.toast(), "an error the flags must not hide");
    // In the Hooks menu's top border, after its title.
    let mut menu = hooks_menu(&HookSet::default(), &[], app.state.hook_flags_unseen, 0);
    assert_eq!(menu.title_note.as_deref(), Some("flags 2"));
    menu.select_first();
    app.state.overlay = Some(Overlay::Menu(menu));
    app.state.dirty = true;
    app.settle();
    assert!(app.screen().contains(" Hooks flags 2 "), "{}", app.screen());
    app.state.overlay = None;

    // Flags that never arrived: the engine's running total.
    app.state
        .handle_notice(crate::engine::EngineNotice::HookFlagsDropped(5));
    assert_eq!(app.state.hook_flags_dropped, 5);
    let m = hooks_menu(&HookSet::default(), &[], 0, 5);
    assert_eq!(
        m.entries().first().map(Entry::label),
        Some("5 flags not shown")
    );

    // Viewing the activity log clears the chip; the drop count stays.
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    assert_eq!(app.state.hook_flags_unseen, 0);
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(!screen.contains("flags 2"), "{screen}");
    assert!(screen.contains("Activity · 5 flags not shown"), "{screen}");
    // A flag while the log is shown is seen at once.
    app.state.handle_notice(flag(9));
    assert_eq!(app.state.hook_flags_unseen, 0);
}

/// UX 2, lens shell: the navigation menu's Extensions row has the chip.
#[test]
fn the_lens_navigation_menu_shows_the_flags_chip() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.state.handle_notice(flag(1));
    app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::GoMenu));
    let screen = app.screen();
    let line = screen
        .lines()
        .find(|l| l.contains("Extensions"))
        .unwrap_or_default();
    assert!(line.contains("flags 1"), "{screen}");
}

#[test]
fn a_hostile_pattern_is_drawn_escaped_and_cut() {
    let s = set(
        "[[hook]]\nid = \"x\"\non = \"post-receive\"\nmatch = \"a\u{202e}b\\\\tc{1,9999}xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"\n",
        "",
    );
    let m = hooks_menu(&s, &[], 0, 0);
    let Some(Entry::Item(row)) = m.entries().iter().find(|e| matches!(e, Entry::Item(_))) else {
        panic!("a row");
    };
    assert!(!row.label.contains('\u{202e}'), "{}", row.label);
    assert!(crate::ui::width(&row.label) <= 49, "{}", row.label);
}

#[test]
fn the_toggle_toast_fits() {
    assert_eq!(toggled_toast("pentest", false, true), "Hook pentest off");
    assert_eq!(toggled_toast("pentest", true, true), "Hook pentest on");
    let long = "a".repeat(64);
    for (on, persists) in [(true, true), (false, false)] {
        let t = toggled_toast(&long, on, persists);
        assert!(crate::ui::width(&t) <= 48, "{t}");
    }
    assert!(toggled_toast("x", true, false).ends_with("on · this session only"));
}

#[test]
fn hooks_without_an_engine_says_it_is_starting() {
    let mut app = App::sized(120, 40);
    app.act(Action::HooksShow);
    assert_eq!(app.toast(), "The engine is still starting");
    assert!(app.state.overlay.is_none());
}

/// An origin that answers each request with its own bytes as the body
/// (so the post-receive hook can see the header) and records it.
async fn echo_origin() -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let keep = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let keep = keep.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = buf.get(..n).unwrap_or_default().to_vec();
                keep.lock()
                    .expect("lock")
                    .push(String::from_utf8_lossy(&req).into_owned());
                let mut out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    req.len()
                )
                .into_bytes();
                out.extend_from_slice(&req);
                let _ = s.write_all(&out).await;
            });
        }
    });
    (port, seen)
}

/// The Extensions tool's activity log, as summaries.
fn activity(app: &App) -> Vec<String> {
    app.state
        .tools
        .get(ToolId::Extensions.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::extensions::Extensions>())
        .map(|e| e.activity().iter().map(|a| a.summary.clone()).collect())
        .unwrap_or_default()
}

/// How many casts the Recast tab has recorded.
fn recorded(app: &App) -> usize {
    app.state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::recast::Recast>())
        .and_then(|r| r.set().active())
        .map_or(0, |t| t.history().len())
}

/// Casts the Recast tab and waits until the origin saw request `n` (1-based)
/// and the tab recorded it.
async fn cast(
    app: &mut App,
    rig: &mut RealEngine,
    seen: &std::sync::Mutex<Vec<String>>,
    n: usize,
) -> String {
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    app.act(Action::CastRequest);
    for _ in 0..crate::testkit::engine::polls(25) {
        if seen.lock().expect("lock").len() >= n && recorded(app) >= n {
            break;
        }
        app.pump(rig, Duration::from_millis(25)).await;
    }
    // Let a hook's flag arrive.
    app.pump(rig, Duration::from_millis(300)).await;
    seen.lock()
        .expect("lock")
        .get(n - 1)
        .cloned()
        .unwrap_or_else(|| panic!("request {n} not seen:\n{}", app.screen()))
}

/// The P0.3 "done when", end to end through the real engine: a pre-send
/// add-header hook and a post-receive regex hook run on a Recast cast, the
/// draft does not gain the header, the flag names the recorded row; both
/// are toggled off from the Hooks menu (by key, then by mouse), the menu
/// re-opening on the same row; then neither runs; the file keeps its text
/// except the two `enabled` values.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hooks_run_on_a_cast_and_toggle_from_the_menu() {
    let (port, seen) = echo_origin().await;
    let mut rig = RealEngine::start().await;
    let path = rig
        .engine
        .handle()
        .hooks_path(HookOrigin::Project)
        .expect("a project file");
    let file = format!("# my hooks\n{TWO}");
    std::fs::write(&path, &file).expect("write");
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let raw = format!("GET /x HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()),
        target: Target::new(Scheme::Http, "127.0.0.1", port),
    });
    app.pump(&mut rig, Duration::from_millis(100)).await;

    // Reload from the menu: it re-opens with the file's hooks.
    app.act(Action::HooksShow);
    assert!(app.screen().contains("No hooks yet"), "{}", app.screen());
    // The empty menu's one row is `Reload hooks`: Enter runs it.
    assert_eq!(selected(&app), Action::HooksReload);
    app.keys("enter");
    assert_eq!(app.toast(), "Reloading hooks…");
    for _ in 0..crate::testkit::engine::polls(25) {
        if matches!(app.state.overlay, Some(Overlay::Menu(_))) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    assert_eq!(app.toast(), "Hooks reloaded");
    let screen = app.screen();
    assert!(
        screen.contains("pentest · pre-send · 127.0.0.1 · set X-Pentest"),
        "{screen}"
    );
    assert!(screen.contains("echoed · post-receive"), "{screen}");
    app.keys("esc");

    // Cast: the origin gets the header; the flag names the row.
    let sent = cast(&mut app, &mut rig, &seen, 1).await;
    assert!(sent.contains("\r\nX-Pentest: elisa\r\n"), "{sent}");
    for _ in 0..crate::testkit::engine::polls(25) {
        if !activity(&app).is_empty() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let log = activity(&app);
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(
        log[0].starts_with("echoed · Low · Header echoed · #"),
        "{log:?}"
    );
    let recast = app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::recast::Recast>())
        .and_then(|r| r.set().active())
        .expect("the tab");
    assert!(
        !recast.draft().to_text_lossy().contains("X-Pentest"),
        "the draft does not gain it"
    );
    assert!(recast.history()[0]
        .request
        .to_text_lossy()
        .contains("X-Pentest: elisa"));
    // The pane shows the request as written and says a hook changed it.
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    // The lens says so on the Request rule.
    assert!(
        screen.contains("hooks applied")
            || screen.contains("hook applied")
            || screen.contains("hook pentest applied"),
        "{screen}"
    );
    assert!(!screen.contains(" 3 X-Pentest"), "{screen}");

    // Off by key: Enter on the highlighted row; the menu re-opens there.
    app.act(Action::HooksShow);
    let first = Action::HookToggle {
        origin: HookOrigin::Project,
        id: "pentest".into(),
    };
    assert_eq!(selected(&app), first);
    app.keys("enter");
    assert_eq!(app.toast(), "Hook pentest off");
    assert_eq!(selected(&app), first, "the same row, menu open again");
    assert_eq!(menu(&app).item(&first).and_then(|i| i.checked), Some(false));
    // Off by mouse: a click on the other row.
    let (x, y) = app.find_text("echoed · post-receive");
    app.click(x, y);
    assert_eq!(app.toast(), "Hook echoed off");
    let second = Action::HookToggle {
        origin: HookOrigin::Project,
        id: "echoed".into(),
    };
    assert_eq!(selected(&app), second);
    app.keys("esc");
    let handle = rig.engine.handle();
    assert!(handle.hooks().iter().all(|(_, h)| !h.enabled));

    // Neither runs now.
    let sent = cast(&mut app, &mut rig, &seen, 2).await;
    assert!(!sent.contains("X-Pentest"), "{sent}");
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(activity(&app).len(), 1, "no new flag");

    // The file: only the two `enabled` values were added.
    let mut text = String::new();
    for _ in 0..crate::testkit::engine::polls(25) {
        text = std::fs::read_to_string(&path).unwrap_or_default();
        if text.matches("enabled = false").count() == 2 {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    assert!(
        text.starts_with("# my hooks\n[[hook]]\nid = \"pentest\""),
        "{text}"
    );
    assert_eq!(text.matches("enabled = false").count(), 2, "{text}");
    assert_eq!(
        text.replace("enabled = false\n", ""),
        file,
        "nothing else changed"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The Hooks menu as drawn: a broken global file named with why (UX 3:
/// only its hooks are off; the reason on its own row, line first), the
/// project's hooks in order with their toggles (one off, UX 6), the
/// `flags 2` chip, `Reload hooks`; at 80x24 and 120x40. And the empty
/// state (UX 4).
#[test]
fn hooks_menu_snapshots() {
    let off = TWO.replace("finding = ", "enabled = false\nfinding = ");
    let s = set("", &off);
    let broken = vec![(
        HookOrigin::Global,
        "line 3, hook `x`: `match` is not a valid regex: unclosed group".to_owned(),
    )];
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        let mut m = hooks_menu(&s, &broken, 2, 0);
        m.select_first();
        app.state.overlay = Some(Overlay::Menu(m));
        app.state.dirty = true;
        app.settle();
        assert_screen!(app, "hooks_menu");
    }
    let mut app = App::sized(80, 24);
    let mut m = hooks_menu(&HookSet::default(), &[], 0, 0);
    m.select_first();
    app.state.overlay = Some(Overlay::Menu(m));
    app.state.dirty = true;
    app.settle();
    assert_screen!(app, "hooks_menu_empty");
}

// ---- P0.5: script hooks ------------------------------------------------------

/// A post-receive script that flags a response echoing `X-Mark`.
const MARK_SCRIPT: &str = r#"
fn post_receive(ex) {
    if ex.response == () { return []; }
    let at = ex.response.body.index_of("X-Mark");
    if at < 0 { return []; }
    finding("Mark echoed by " + ex.host, "high")
}
"#;

const SCRIPT_HOOK: &str = "\
[[hook]]
id = \"mark\"
on = \"post-receive\"
script = \"mark.rhai\"
";

/// Reloads the hooks from the menu and waits for it to open again.
async fn reload_from_menu(app: &mut App, rig: &mut RealEngine) {
    app.state.overlay = None;
    app.act(Action::HooksReload);
    assert_eq!(app.toast(), "Reloading hooks…");
    for _ in 0..crate::testkit::engine::polls(25) {
        if matches!(app.state.overlay, Some(Overlay::Menu(_))) {
            break;
        }
        app.pump(rig, Duration::from_millis(25)).await;
    }
}

/// The P0.5 "done when", end to end through the real engine against a
/// loopback origin: a user script registered as a post-receive hook emits
/// a finding on a Recast cast, shown as a flag with the hook id and the
/// history row (only for an in-scope host); off from the menu, nothing;
/// edited and reloaded, it does what it now says; a script that faults is
/// reported and, after three faults, stopped, as the menu says.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_script_hook_flags_a_cast_toggles_and_reloads() {
    let (port, seen) = echo_origin().await;
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = handle
        .hooks_path(HookOrigin::Project)
        .expect("a project file");
    let scripts = path.parent().expect("a folder").join("scripts");
    std::fs::create_dir_all(&scripts).expect("scripts/");
    std::fs::write(scripts.join("mark.rhai"), MARK_SCRIPT).expect("write");
    std::fs::write(&path, SCRIPT_HOOK).expect("write");
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let raw = format!("GET /x HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Mark: 1\r\n\r\n");
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()),
        target: Target::new(Scheme::Http, "127.0.0.1", port),
    });
    app.pump(&mut rig, Duration::from_millis(100)).await;
    reload_from_menu(&mut app, &mut rig).await;
    let screen = app.screen();
    assert!(
        screen.contains("mark · post-receive · script mark.rhai"),
        "the row says it is a script:\n{screen}"
    );
    app.keys("esc");

    // Out of scope (the scope is empty): the script never sees the cast.
    cast(&mut app, &mut rig, &seen, 1).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert!(activity(&app).is_empty(), "{:?}", activity(&app));

    // In scope: the flag names the hook and the recorded row.
    handle.set_scope(
        hexe_core::scope::Scope::new()
            .include(hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule")),
    );
    cast(&mut app, &mut rig, &seen, 2).await;
    for _ in 0..crate::testkit::engine::polls(25) {
        if !activity(&app).is_empty() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let log = activity(&app);
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(
        log[0].starts_with("mark · High · Mark echoed by 127.0.0.1 · #"),
        "{log:?}"
    );
    // The row is the cast's: the newest Recast row of the history.
    let rows = handle
        .history()
        .expect("a store")
        .query(hexe_core::history::HistoryQuery {
            sources: vec![hexe_core::history::ToolSource::Recast],
            limit: 10,
            ..hexe_core::history::HistoryQuery::default()
        })
        .await
        .expect("query");
    let newest = rows.iter().map(|r| r.id.0).max().expect("recorded");
    assert_eq!(rows.len(), 2, "two casts recorded");
    assert!(
        log[0].ends_with(&format!("#{newest}")),
        "{log:?} vs {newest}"
    );

    // Off from the menu (by click): nothing more.
    app.act(Action::HooksShow);
    let (x, y) = app.find_text("mark · post-receive");
    app.click(x, y);
    assert_eq!(app.toast(), "Hook mark off");
    app.keys("esc");
    cast(&mut app, &mut rig, &seen, 3).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(activity(&app).len(), 1, "off: no new flag");

    // Back on, the script edited (now it throws) and reloaded: it faults,
    // is reported, and after three faults the menu says it stopped.
    app.act(Action::HooksShow);
    let (x, y) = app.find_text("mark · post-receive");
    app.click(x, y);
    app.keys("esc");
    std::fs::write(
        scripts.join("mark.rhai"),
        "fn post_receive(ex) { throw \"no good\"; }",
    )
    .expect("write");
    reload_from_menu(&mut app, &mut rig).await;
    app.keys("esc");
    for n in 4..=6 {
        cast(&mut app, &mut rig, &seen, n).await;
    }
    for _ in 0..crate::testkit::engine::polls(25) {
        if activity(&app).len() >= 4 {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let log = activity(&app);
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(
        log[1].starts_with("mark · ! script failed · Runtime error: no good"),
        "{log:?}"
    );
    assert!(
        log[3].starts_with("mark · ! script stopped after 3 faults"),
        "{log:?}"
    );
    app.act(Action::HooksShow);
    let screen = app.screen();
    assert!(screen.contains("stopped"), "{screen}");
    assert!(
        screen.contains("! stopped · choose \"Reload hooks\" below to retry"),
        "{screen}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A script hook with a fault, a stopped one and the busy count, as the
/// Hooks menu draws them.
#[test]
fn script_hook_states_in_the_menu() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hooks.toml");
    std::fs::create_dir(dir.path().join("scripts")).expect("dir");
    std::fs::write(
        dir.path().join("scripts/a.rhai"),
        "fn post_receive(ex) { [] }",
    )
    .expect("w");
    let text = "[[hook]]\nid = \"fine\"\non = \"post-receive\"\nscript = \"a.rhai\"\n\
                [[hook]]\nid = \"stopped\"\non = \"post-receive\"\nhost = \"api.example.com\"\nscript = \"a.rhai\"\n";
    let file =
        HookFile::from_toml_in(text, &hexe_core::hooks::ScriptDir::beside(&path)).expect("loads");
    let script = |id: &str| match &file.hooks.iter().find(|h| h.id == id).expect("hook").action {
        hexe_core::hooks::HookAction::Script { script } => std::sync::Arc::clone(script),
        _ => panic!("a script hook"),
    };
    script("fine").record_fault("Too many operations");
    for _ in 0..3 {
        script("stopped").record_fault("Runtime error: boom (line 1, position 23)");
    }
    let s = HookSet {
        global: HookFile::default(),
        project: file,
        ..HookSet::default()
    };
    let m = super::hooks_menu_with(&s, &[], &[], 0, 0, 7);
    let text: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    // UX review: the busy count, whole, then what it means.
    assert_eq!(
        text.get(..3),
        Some(
            &[
                "7 exchanges skipped this session ·",
                "  script hooks were busy",
                "no script saw them, so flags may be missing",
            ][..]
        ),
        "{text:?}"
    );
    assert_eq!(
        super::not_scripted(1),
        "1 exchange skipped this session · script hooks were busy"
    );
    assert!(
        text.contains(&"fine · post-receive · script a.rhai"),
        "{text:?}"
    );
    assert!(
        text.contains(&"    ! 1 fault · Too many operations"),
        "{text:?}"
    );
    let notes: Vec<Option<&str>> = m
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) if matches!(i.action, Action::HookToggle { .. }) => {
                Some(i.note.as_deref())
            }
            _ => None,
        })
        .collect();
    assert_eq!(notes, [None, Some("stopped")]);
    // UX review: the stopped row's state line, exactly, within the menu.
    let stopped = "    ! stopped · choose \"Reload hooks\" below to retry";
    assert!(text.contains(&stopped), "{text:?}");
    assert!(
        crate::ui::width(stopped) + crate::ui::width(crate::tools::FOCUS_MARKER)
            <= crate::ui::menu::MAX_WIDTH - 2
    );
    // It keeps its tick (Enter turns it off).
    let ticks: Vec<Option<bool>> = m
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) if matches!(i.action, Action::HookToggle { .. }) => Some(i.checked),
            _ => None,
        })
        .collect();
    assert_eq!(ticks, [Some(true), Some(true)]);
    assert!(
        text.contains(&"      Runtime error: boom (line 1, position 23)"),
        "{text:?}"
    );
    let mut app = App::sized(80, 24);
    let mut m = m;
    m.select_first();
    app.state.overlay = Some(Overlay::Menu(m));
    app.state.dirty = true;
    app.settle();
    assert_screen!(app, "hooks_menu_scripts");
}

// ---- P0.5 UX review ----------------------------------------------------------

/// A script hook's activity note for history row 1.
fn script_note(note: &str) -> crate::engine::plugins::PluginActivity {
    crate::engine::plugins::PluginActivity {
        source: "hook",
        notes: vec![note.to_owned()],
        annotations: 0,
        findings: Vec::new(),
        hook: Some("mark".to_owned()),
        row: Some(hexe_core::history::HistoryId(1)),
    }
}

/// The note that a hook stopped is always announced, even over the first
/// fault's toast; the first and second faults wait for an empty status
/// line, and an error toast is never replaced.
#[test]
fn a_stopped_hook_is_always_announced() {
    let mut app = App::sized(80, 24);
    app.state
        .hook_flagged(&script_note("script failed · Runtime error: one"));
    assert_eq!(
        app.toast(),
        "Hook mark · script failed · Runtime error: one"
    );
    app.state
        .hook_flagged(&script_note("script failed · Runtime error: two"));
    assert_eq!(
        app.toast(),
        "Hook mark · script failed · Runtime error: one",
        "a second fault waits"
    );
    app.state.hook_flagged(&script_note(
        "script stopped after 3 faults · Runtime error: three",
    ));
    assert!(
        app.toast()
            .starts_with("Hook mark · script stopped after 3"),
        "{}",
        app.toast()
    );
    assert!(crate::ui::width(&app.toast()) <= 48);
    app.state
        .toast("Something failed", crate::toast::ToastLevel::Error);
    app.state
        .hook_flagged(&script_note("script stopped after 3 faults · x"));
    assert_eq!(app.toast(), "Something failed", "an error stays");
}

/// A broken file's banner names its folder on one row (shortened from the
/// left when long) and says what to do.
#[test]
fn a_broken_file_names_its_folder() {
    let broken = vec![(HookOrigin::Project, "line 2, hook `a`: bad".to_owned())];
    let dirs = vec![(HookOrigin::Project, "/home/me/eng".to_owned())];
    let m = super::hooks_menu_with(&HookSet::default(), &broken, &dirs, 0, 0, 0);
    let text: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert_eq!(text[0], "! project hooks.toml (/home/me/eng) did not load");
    assert_eq!(text[1], "  none of its hooks run until it is fixed");
    assert_eq!(text[2], "  then Reload hooks");
    let long = format!("/home/me/{}/engagement-acme", "x".repeat(60));
    let dirs = vec![(HookOrigin::Project, long)];
    let m = super::hooks_menu_with(&HookSet::default(), &broken, &dirs, 0, 0, 0);
    let head = m.entries()[0].label().to_owned();
    assert!(head.starts_with("! project hooks.toml (…"), "{head}");
    assert!(head.ends_with("acme) did not load"), "{head}");
    assert!(crate::ui::width(&head) <= 51, "{head}");
}

/// A script hook's row cuts its host before the script's name.
#[test]
fn a_script_row_keeps_the_script_name() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hooks.toml");
    std::fs::create_dir(dir.path().join("scripts")).expect("dir");
    std::fs::write(
        dir.path().join("scripts/flag-debug.rhai"),
        "fn post_receive(ex) { [] }",
    )
    .expect("w");
    let text = "[[hook]]\nid = \"dbg\"\non = \"post-receive\"\n\
                host = \"a-very-long-host-name.staging.internal.example.com\"\n\
                script = \"flag-debug.rhai\"\n";
    let file =
        HookFile::from_toml_in(text, &hexe_core::hooks::ScriptDir::beside(&path)).expect("loads");
    let s = HookSet {
        global: HookFile::default(),
        project: file,
        ..HookSet::default()
    };
    let labels = row_labels(&hooks_menu(&s, &[], 0, 0));
    assert!(
        labels[0].starts_with("dbg · post-receive · a-"),
        "{labels:?}"
    );
    assert!(
        labels[0].ends_with("… · script flag-debug.rhai"),
        "{labels:?}"
    );
    assert!(crate::ui::width(&labels[0]) <= 49, "{labels:?}");
}

/// QA-2459: a script hook's row kept its `script name.rhai` only while the
/// id and the state note left room; a long id or a stopped hook fell back
/// to cutting the whole label and the name was lost. The host now gives way
/// whole, then the head is cut, and the name stays.
#[test]
fn a_script_row_keeps_the_script_name_when_the_id_is_long_or_it_stopped() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hooks.toml");
    std::fs::create_dir(dir.path().join("scripts")).expect("dir");
    std::fs::write(
        dir.path().join("scripts/boom.rhai"),
        "fn post_receive(ex) { [] }",
    )
    .expect("w");
    let text = "[[hook]]\nid = \"hook-number-0\"\non = \"post-receive\"\n\
                host = \"127.0.0.1\"\nscript = \"boom.rhai\"\n\
                [[hook]]\nid = \"a-very-long-hook-identifier\"\non = \"post-receive\"\n\
                host = \"long-host-name.example.com\"\nscript = \"boom.rhai\"\n\
                [[hook]]\nid = \"another-very-long-hook-identifier-here\"\non = \"post-receive\"\n\
                script = \"boom.rhai\"\n";
    let file =
        HookFile::from_toml_in(text, &hexe_core::hooks::ScriptDir::beside(&path)).expect("loads");
    let script = |id: &str| match &file.hooks.iter().find(|h| h.id == id).expect("hook").action {
        hexe_core::hooks::HookAction::Script { script } => std::sync::Arc::clone(script),
        _ => panic!("a script hook"),
    };
    for _ in 0..3 {
        script("hook-number-0").record_fault("Runtime error: boom");
    }
    let s = HookSet {
        global: HookFile::default(),
        project: file,
        ..HookSet::default()
    };
    let labels = row_labels(&hooks_menu(&s, &[], 0, 0));
    assert_eq!(labels.len(), 3, "{labels:?}");
    // The stopped row (its `stopped` note takes 9 cells) and the two long-id
    // rows all keep the script's name whole.
    for (label, cells) in labels.iter().zip([40u16, 49, 49]) {
        assert!(
            label.ends_with("script boom.rhai"),
            "the script's name is lost: {labels:?}"
        );
        assert!(crate::ui::width(label) <= cells, "{labels:?}");
    }
}
