//! A project opened again, driven through the app: where it opens, when
//! the waiting line shows, and the messages kept from the toasts.

use hexe_core::project::left::LeftOff;
use hexe_core::waiting::{Stopped, Waiting, Waits};

use super::{place_action, view_key};
use crate::action::Action;
use crate::app::Overlay;
use crate::engine::EngineNotice;
use crate::messages::MessagesCmd;
use crate::project::ProjectInfo;
use crate::shell::lens::Lens;
use crate::shell::waiting::{sample, WaitingCmd};
use crate::testkit::App;
use crate::toast::ToastLevel;
use crate::tools::ToolId;

const SIZES: [(u16, u16); 4] = [(173, 53), (100, 30), (80, 24), (60, 16)];

fn opened(view: &str, w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app.state.start_project(
        ProjectInfo {
            name: "acme".to_owned(),
            left: Some(LeftOff {
                view: view.to_owned(),
                opened_ms: 1,
                closed_ms: 2,
                hits_seen: Some(0),
            }),
            ..Default::default()
        },
        false,
    );
    app.settle();
    app
}

#[test]
fn a_project_opens_where_it_was_left_and_shows_nothing_else() {
    for (view, tool) in [
        ("recast", ToolId::Recast),
        ("findings", ToolId::Findings),
        ("settings", ToolId::Settings),
        ("held", ToolId::Proxy),
        ("dashboard", ToolId::Proxy),
        ("no such view", ToolId::Proxy),
        ("", ToolId::Proxy),
    ] {
        let app = opened(view, 120, 40);
        assert_eq!(app.active(), tool, "{view}");
        assert!(app.state.overlay.is_none(), "{view}");
        assert!(app.state.messages.is_empty(), "{view}");
    }
}

#[test]
fn the_line_takes_a_row_only_while_something_waits() {
    for (w, h) in SIZES {
        let mut app = opened("", w, h);
        assert_eq!(app.state.waiting_rows(), 0);
        app.state.waiting.counts = sample();
        app.state.dirty = true;
        app.settle();
        let screen = app.screen();
        let row = screen
            .lines()
            .find(|l| l.contains("new finding"))
            .unwrap_or_default()
            .to_owned();
        assert_eq!(app.state.waiting_rows(), 1);
        for word in ["new finding", "called back", "stopped"] {
            assert!(screen.contains(word), "{w}x{h}: {word}\n{screen}");
        }
        assert!(row.trim_end().ends_with('✕'), "{w}x{h}: {row}\n{screen}");
        app.act(Action::Waiting(WaitingCmd::Close)).settle();
        assert!(!app.screen().contains("called back"), "{w}x{h}");
        app.act(Action::Waiting(WaitingCmd::Show)).settle();
        assert!(app.screen().contains("called back"), "{w}x{h}");
    }
}

#[test]
fn a_word_leads_there_and_back_and_leaves_once_seen() {
    let mut app = opened("recast", 120, 40);
    app.state.waiting.counts = sample();
    app.act(Action::Waiting(WaitingCmd::Signals)).settle();
    assert_eq!(app.active(), ToolId::Oast);
    assert!(app.state.waiting.back.is_some());
    app.act(Action::Waiting(WaitingCmd::Back)).settle();
    assert_eq!(app.active(), ToolId::Recast);
    assert_eq!(app.state.waiting.counts.hits, Waits::default());
    // A finding waits until it is decided, wherever the user has been.
    app.act(Action::Waiting(WaitingCmd::Findings)).settle();
    app.act(Action::Waiting(WaitingCmd::Back)).settle();
    assert_eq!(app.state.waiting.counts.findings.count, 1);
}

#[test]
fn the_line_stays_away_from_the_first_starts_cards() {
    let mut app = opened("", 120, 40);
    app.state.waiting.counts = sample();
    app.act(Action::Help).settle();
    assert_eq!(app.state.waiting_rows(), 1, "help is no start card");
    app.keys("esc").settle();
    // Run here, not in the example (which keeps the line away by itself).
    app.state.tutorial.here = true;
    app.act(Action::Tutorial(crate::tutorial::TutorialCmd::Start))
        .settle();
    assert!(app.state.tutorial.running() && !app.state.in_example());
    assert_eq!(app.state.waiting_rows(), 0, "not in the tutorial");
}

/// "Your setup" keeps the line away at the first start, also under the
/// card it opened; reopened later it does not.
#[test]
fn the_line_waits_for_the_setup_card_of_the_first_start_only() {
    use crate::setup::{Row, SetupCmd};

    let mut app = opened("", 120, 40);
    app.state.waiting.counts = sample();
    app.state.open_setup(false);
    assert!(matches!(app.state.overlay, Some(Overlay::Setup(_))));
    assert_eq!(app.state.waiting_rows(), 1, "reopened");

    app.state.overlay = None;
    app.state.open_setup(true);
    assert_eq!(app.state.waiting_rows(), 0, "first start");
    app.act(Action::Setup(SetupCmd::Toggle(Row::Terminal)));
    assert!(matches!(app.state.overlay, Some(Overlay::Terminal(_))));
    assert_eq!(app.state.waiting_rows(), 0, "opened from the card");
}

/// The first start, as HEXE begins it on an empty config folder.
fn at_the_statement(dir: &std::path::Path) -> App {
    std::fs::write(dir.join(crate::config::CONFIG_FILE), "").unwrap();
    let config = crate::config::load(dir).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::with_state(crate::app::AppState::from_config(&config), 120, 40);
    app.state.waiting.counts = sample();
    assert_eq!(app.state.waiting_rows(), 1);
    app.state.start_walkthrough(true);
    app.settle();
    assert_eq!(app.state.waiting_rows(), 0, "the statement");
    app.keys("enter").tick(500);
    assert!(matches!(app.state.overlay, Some(Overlay::Setup(_))));
    assert_eq!(app.state.waiting_rows(), 0, "the setup card");
    app
}

#[test]
fn the_line_stays_away_through_the_whole_first_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = at_the_statement(dir.path());
    app.act(Action::Cancel).settle();
    assert!(matches!(app.state.overlay, Some(Overlay::Tutorial(_))));
    assert_eq!(app.state.waiting_rows(), 0, "the tutorial question");
}

/// Leaving the cards through the palette ends the first start for the
/// line: it shows in that session.
#[test]
fn leaving_the_setup_card_for_the_palette_brings_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = at_the_statement(dir.path());
    app.act(Action::CommandPalette).settle();
    assert!(!matches!(app.state.overlay, Some(Overlay::Setup(_))));
    app.keys("esc").settle();
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(app.state.waiting_rows(), 1);
}

#[test]
fn an_error_is_read_again_from_any_view() {
    for (w, h) in SIZES {
        let mut app = opened("", w, h);
        let t = "Cannot send: Authorization: Bearer abcdef0123456789";
        app.state.toast(t, ToastLevel::Error);
        app.state.toast("Copied", ToastLevel::Success);
        app.state.toast = None;
        for tool in [ToolId::Proxy, ToolId::Recast, ToolId::Findings] {
            app.act(Action::SelectTab(tool.tab())).settle();
            let screen = app.screen();
            let status = screen.lines().last().unwrap_or_default().to_owned();
            assert!(status.contains("✗ 1"), "{w}x{h} {tool:?}: {status}");
        }
        app.act(Action::Messages(MessagesCmd::Show)).settle();
        assert!(matches!(app.state.overlay, Some(Overlay::Messages(_))));
        let screen = app.screen();
        assert!(screen.contains("Cannot send"), "{w}x{h}: {screen}");
        assert!(!screen.contains("abcdef0123456789"), "{w}x{h}: {screen}");
        app.keys("esc").settle();
        assert!(app.state.messages.unread().is_none());
        assert_eq!(app.active(), ToolId::Findings);
    }
}

/// The list stays bounded and the panel still opens on the newest.
#[test]
fn a_flood_of_errors_is_bounded() {
    let mut app = opened("", 100, 30);
    for i in 0..5000 {
        app.state
            .toast(format!("error {i} {}", "x".repeat(2000)), ToastLevel::Error);
    }
    assert_eq!(app.state.messages.len(), crate::messages::MAX_MESSAGES);
    app.act(Action::Messages(MessagesCmd::Show)).settle();
    assert!(app.screen().contains("error 4999"), "{}", app.screen());
}

/// Every place `left.json` can name, by its name there.
fn places() -> Vec<String> {
    let views = Lens::ALL
        .into_iter()
        .flat_map(|l| l.views().iter().map(move |v| view_key(l, *v)));
    let tools = ToolId::ALL.into_iter().map(|t| t.config_id().to_owned());
    let all: Vec<String> = views
        .chain(tools)
        .filter(|k| place_action(k).is_some())
        .collect();
    assert!(all.len() > 15, "{all:?}");
    all
}

/// Architecture rule 9: opening any last view with a running engine sends
/// no request and starts no job and no scan.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_where_it_was_left_sends_and_starts_nothing() {
    use crate::engine::jobs::JobsReply;
    use crate::testkit::RealEngine;
    use std::time::Duration;

    let mut rig = RealEngine::start().await;
    for view in places() {
        let mut app = opened(&view, 120, 40);
        app.attach(&rig);
        app.pump(&mut rig, Duration::from_millis(100)).await;
        assert!(app.state.overlay.is_none(), "{view}");
        let handle = rig.engine.handle();
        let Some(history) = handle.history() else {
            panic!("no history store")
        };
        let sent = history
            .count(hexe_core::history::HistoryQuery::default())
            .await;
        assert_eq!(sent.ok(), Some(0), "{view}: something was sent");
        assert!(handle.scan_tasks().is_empty(), "{view}: a scan started");
        let asked = handle.jobs().list();
        let reply = rig
            .wait_for(
                "the jobs",
                |n| matches!(n, EngineNotice::Jobs { request, .. } if *request == asked),
            )
            .await;
        let EngineNotice::Jobs {
            result: Ok(JobsReply::List(jobs)),
            ..
        } = reply
        else {
            panic!("{view}: {reply:?}")
        };
        assert!(jobs.is_empty(), "{view}: a job ran");
    }
    rig.shutdown(Duration::from_secs(10)).await;
}

/// Rule 9, Oracle: with a server configured and the user not asked yet,
/// opening any last view registers no client and polls nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn opening_where_it_was_left_reaches_no_oracle_server() {
    use crate::engine::notice::OastHealth;
    use crate::engine::{OastBackendChoice, OastOptions};
    use crate::testkit::RealEngine;
    use hexe_core::oast::{store::CLIENT_FILE, MemoryBackend, PollerConfig};
    use std::time::Duration;

    let mut rig = RealEngine::start_with(256, |o| {
        o.oracle = Some(OastOptions {
            backend: OastBackendChoice::Custom(std::sync::Arc::new(MemoryBackend::default())),
            poll: PollerConfig {
                interval: Duration::from_millis(20),
                max_backoff: Duration::from_millis(20),
            },
            consent: Some("memory".to_owned()),
        });
    })
    .await;
    // The question is the engine's own, whatever view opens.
    rig.wait_for("the question", |n| {
        matches!(n, EngineNotice::OastConsent { .. })
    })
    .await;
    let client = crate::engine::DataPaths::under(rig.dir.path())
        .oast_dir
        .join(CLIENT_FILE);
    for view in places() {
        let mut app = opened(&view, 120, 40);
        app.attach(&rig);
        app.pump(&mut rig, Duration::from_millis(100)).await;
        // A client is made and polled only once the question is answered.
        let status = rig.engine.handle().oast_status();
        assert_eq!(status, OastHealth::Starting, "{view}");
        assert!(!client.exists(), "{view}: a client was registered");
        assert!(!app.state.waiting.after_poll, "{view}: polled");
    }
    rig.shutdown(Duration::from_secs(10)).await;
}

/// NODASHBOARD-3: opening the last view is not the user's action, and a
/// tour already seen does not come back.
#[test]
fn a_tour_already_seen_does_not_show_at_the_next_start() {
    use crate::app::{start_state, SessionStart};
    use crate::tutorial::progress::{Progress, FILE};

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(crate::config::CONFIG_FILE), "").unwrap();
    let config = crate::config::load(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let seen = Progress {
        tours_seen: vec!["jobs".to_owned()],
        ..Progress::default()
    };
    std::fs::write(dir.path().join(FILE), seen.to_toml()).unwrap();
    let start = SessionStart {
        info: ProjectInfo {
            left: Some(LeftOff {
                view: "jobs.tools".to_owned(),
                ..LeftOff::default()
            }),
            ..ProjectInfo::default()
        },
        state_dir: Some(dir.path().to_owned()),
        ..SessionStart::default()
    };
    let state = start_state(&config, &start, true);
    assert_eq!(state.active_builtin(), Some(ToolId::Tools));
    assert!(state.live_on(), "tours are on");
    assert!(state.tutorial.progress.toured("jobs"));
    assert_eq!(state.tutorial.tour, None);
    assert!(!state.tutorial.user_acted);
}

fn polled(ok: bool) -> EngineNotice {
    let at = std::time::UNIX_EPOCH;
    EngineNotice::OastPolled(hexe_core::oast::PollReport {
        at,
        ok,
        last_ok: ok.then_some(at),
        next: at,
        new: 0,
        requested: false,
        error: None,
    })
}

/// The engine's answer to the count asked for last.
fn answer(app: &mut App, hits: u64, newest_hit: i64) {
    app.state.waiting.request = Some(7);
    let result = Waiting {
        hits: Waits::new(hits, None),
        newest_hit: Some(newest_hit),
        ..Waiting::default()
    };
    app.notice(EngineNotice::Waiting { request: 7, result });
}

/// NODASHBOARD-4: a first poll that fails brought no hits, so it must not
/// close the count.
#[test]
fn a_failed_first_poll_does_not_hide_the_hits_of_the_next() {
    let mut app = opened("", 120, 40);
    answer(&mut app, 0, 0);
    app.notice(polled(false));
    answer(&mut app, 0, 0);
    assert_eq!(app.state.waiting.hits_upto, None);
    app.notice(polled(true));
    answer(&mut app, 2, 3);
    assert_eq!(app.state.waiting.hits_upto, Some(3));
    assert_eq!(app.state.waiting.counts.hits.count, 2);
    assert!(app.screen().contains("2 payloads called back"));
}

/// NODASHBOARD-7: a stream of changes asks one question at a time, and
/// every answer counts.
#[test]
fn changes_wait_for_the_answer_on_its_way() {
    let mut app = opened("", 120, 40);
    app.state.waiting.counts = sample();
    app.state.waiting.request = Some(7);
    for _ in 0..50 {
        app.notice(EngineNotice::FindingsResync);
    }
    assert_eq!(app.state.waiting.request, Some(7), "no second question");
    assert!(app.state.waiting.again);
    answer(&mut app, 1, 1);
    assert_eq!(app.state.waiting.counts.hits.count, 1, "the answer is used");
    assert!(!app.state.waiting.again, "asked again");
}

/// NODASHBOARD-7: a count asked for before the user went to the hits does
/// not bring them back.
#[test]
fn hits_seen_meanwhile_stay_off_the_line() {
    let mut app = opened("recast", 120, 40);
    app.state.waiting.counts = sample();
    app.state.waiting.request = Some(7);
    app.act(Action::Waiting(WaitingCmd::Signals)).settle();
    app.act(Action::Waiting(WaitingCmd::Back)).settle();
    answer(&mut app, 1, 5);
    assert_eq!(app.state.waiting.counts.hits, Waits::default());
    // The next count starts after them, and so does the next session.
    assert_eq!(app.state.waiting.left.hits_seen, Some(5));
}

/// NODASHBOARD-8: a `hits_seen` above every stored hit (deleted hits, a
/// file from elsewhere) does not silence the line for good.
#[test]
fn a_hits_seen_beyond_the_newest_hit_comes_down() {
    let mut app = opened("", 120, 40);
    app.state.waiting.left.hits_seen = Some(i64::MAX);
    answer(&mut app, 0, 3);
    assert_eq!(app.state.waiting.left.hits_seen, Some(3));
}

/// NODASHBOARD-14: the stopped tools and scans are seen apart.
#[test]
fn a_stopped_scan_waits_until_the_scans_were_seen() {
    let one = |name: &str| Waits::new(1, Some(name.to_owned()));
    let mut app = opened("recast", 120, 40);
    app.state.waiting.counts = Waiting {
        jobs: Waits::new(2, None),
        stopped: Stopped {
            all: Waits::new(2, None),
            tools: one("nmap"),
            scans: one("reflected"),
            newest_tool: None,
        },
        ..Waiting::default()
    };
    app.act(Action::Waiting(WaitingCmd::Jobs)).settle();
    assert_eq!(app.active(), ToolId::Tools);
    app.act(Action::Waiting(WaitingCmd::Back)).settle();
    assert_eq!(app.state.waiting.counts.jobs, one("reflected"));
    app.act(Action::Waiting(WaitingCmd::Jobs)).settle();
    assert_eq!(app.active(), ToolId::Scanner);
    app.act(Action::Waiting(WaitingCmd::Back)).settle();
    assert_eq!(app.state.waiting.counts.jobs, Waits::default());
}

/// NODASHBOARD-10: from the palette, which replaces the panel, the log
/// file is still named.
#[test]
fn the_log_file_is_named_without_the_panel_open() {
    let mut app = opened("", 120, 40);
    app.act(Action::Messages(MessagesCmd::ShowLog)).settle();
    let Some(Overlay::Messages(p)) = &app.state.overlay else {
        panic!("{}", app.screen())
    };
    let log = p.log.clone().unwrap_or_default();
    assert!(log.to_lowercase().contains("log file"), "{log}");
}

/// NODASHBOARD-11: a message that comes in while the panel is open neither
/// changes what Copy copies nor counts as read unseen.
#[test]
fn a_new_message_leaves_the_selected_one_selected() {
    let mut app = opened("", 100, 30);
    for i in 0..40 {
        app.state.toast(format!("error {i}"), ToastLevel::Error);
    }
    app.act(Action::Messages(MessagesCmd::Show));
    app.act(Action::ScrollDown).act(Action::ScrollDown);
    app.state.toast("one more", ToastLevel::Error);
    app.act(Action::Copy);
    assert_eq!(app.state.clipboard.internal(), Some("error 37"));
    assert!(app.state.messages.unread().is_none(), "it is on screen");
    app.act(Action::ScrollBottom);
    app.state.toast("and another", ToastLevel::Error);
    assert_eq!(app.state.messages.unread().map(|(n, _)| n), Some(1));
    app.act(Action::ScrollTop);
    assert!(app.state.messages.unread().is_none());
}

/// NODASHBOARD-13: the status line's keys of the panel are buttons too.
#[test]
fn a_click_on_close_in_the_status_line_closes_the_panel() {
    let mut app = opened("", 120, 40);
    app.state.toast("down", ToastLevel::Error);
    // Its toast covers the hints while it shows.
    app.state.toast = None;
    app.act(Action::Messages(MessagesCmd::Show)).settle();
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default();
    let Some(at) = status.find("close") else {
        panic!("{status}")
    };
    let x = crate::ui::width(&status[..at]);
    app.click(x, 39).settle();
    assert!(app.state.overlay.is_none(), "{}", app.screen());
}

/// NODASHBOARD-6: the CA file is named where a new user looks, with the
/// proxy running and stopped.
#[test]
fn the_empty_traffic_list_names_the_ca_file() {
    use crate::testkit::engine::notices;
    for (w, h) in SIZES {
        let mut app = opened("", w, h);
        app.notice(EngineNotice::CaReady {
            cert_path: "/srv/hexe/ca/hexe-ca-cert.pem".into(),
        });
        app.notice(notices::running("127.0.0.1:8080")).settle();
        let screen = app.screen();
        let want = "CA file: /srv/hexe/ca/hexe-ca-cert.pem";
        assert!(screen.contains(want), "{w}x{h}: {screen}");
        app.notice(notices::stopped("127.0.0.1:8080", "port in use"))
            .settle();
        let screen = app.screen();
        assert!(screen.contains("Proxy stopped"), "{w}x{h}: {screen}");
        assert!(screen.contains(want), "{w}x{h}: {screen}");
    }
}
