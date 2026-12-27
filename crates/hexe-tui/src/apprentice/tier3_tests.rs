//! AT9 — snapshot + hit-test coverage for the Tier-3 run views
//! (`crate::apprentice::tier3`). Pure render over a built [`Tier3Snapshot`];
//! no engine, no AppState, no I/O.

use super::*;
use crate::testkit::style::plain_text;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

use crate::engine::apprentice::Tier3Snapshot;
use hexe_core::apprentice::tier3::{
    Activity, ActivityKind, ApprovalRequest, AutonomyPosture, Confidence, Coverage,
    EndpointPosture, Fact, FactSource, Goal, GoalAuthor, GoalKind, GoalStatus, Intent,
    IntentStatus, Provenance, RunOutcome, RunReport, UploadDisclosure,
};
use hexe_core::apprentice::tools::DetailLine;
use hexe_core::matcher::TransactionId;

fn goal(id: u64, text: &str, status: GoalStatus) -> Goal {
    Goal {
        id,
        created_unix_ms: 0,
        text: text.into(),
        kind: GoalKind::Qualitative,
        target_count: 1,
        status,
        set_by: GoalAuthor::Operator,
    }
}

fn intent(id: u64, text: &str, status: IntentStatus, result: Option<&str>) -> Intent {
    Intent {
        id,
        created_unix_ms: 0,
        goal_id: Some(1),
        text: text.into(),
        status,
        claimed_by: None,
        claim_heartbeat_ms: None,
        result: result.map(|s| s.to_owned()),
    }
}

fn fact(id: u64, text: &str, prov: Provenance, finding: Option<i64>) -> Fact {
    Fact {
        id,
        created_unix_ms: 0,
        intent_id: Some(2),
        text: text.into(),
        source: FactSource::Observation,
        confidence: Confidence::High,
        evidence: vec![TransactionId(10), TransactionId(11)],
        provenance: prov,
        finding_ref: finding,
        severity: None,
    }
}

fn activity(id: u64, kind: ActivityKind, summary: &str) -> Activity {
    Activity {
        id,
        created_unix_ms: 0,
        kind,
        summary: summary.into(),
        txns: Vec::new(),
    }
}

fn approval(id: u64, summary: &str, mutating: bool, method: Option<&str>) -> ApprovalRequest {
    // A send names a host/url; a check / tool run leaves them `None` here.
    let send = method.is_some();
    let line = |label: &str, value: &str| DetailLine {
        label: label.into(),
        value: value.into(),
    };
    ApprovalRequest {
        id,
        summary: summary.into(),
        method: method.map(|m| m.to_owned()),
        url: send.then(|| "http://shop.example/cart".to_owned()),
        host: send.then(|| "shop.example".to_owned()),
        target: send.then(|| "shop.example:80".to_owned()),
        // The query-free label the engine builds (`POST host:port /path`);
        // a check / tool run names itself.
        label: match method {
            Some(m) => format!("{m} shop.example:80 /cart"),
            None => summary
                .replace("run_check", "check")
                .replace("run_tool", "tool"),
        },
        detail: match method {
            Some(m) => vec![
                line("method", m),
                line("url", "http://shop.example/cart"),
                line("header", "Host: shop.example"),
            ],
            None => vec![line("request", summary)],
        },
        truncated: false,
        mutating,
        at: std::time::SystemTime::UNIX_EPOCH,
    }
}

/// A rich running run against a **local** endpoint.
fn running_local() -> Tier3Snapshot {
    Tier3Snapshot {
        running: true,
        starting: false,
        endpoint_configured: true,
        endpoint_plaintext: false,
        allow_remote: false,
        paused: false,
        ended: false,
        paused_secs: None,
        rules: Vec::new(),
        planner_note: None,
        posture: Some(AutonomyPosture::FreeSafeConfirmMutations),
        upload_disclosure: Some(UploadDisclosure::for_run(&EndpointPosture::local(
            "127.0.0.1:11434",
        ))),
        planned_disclosure: None,
        elapsed_secs: Some(42),
        goals: vec![
            goal(1, "find an IDOR in the cart", GoalStatus::Open),
            goal(2, "find a stored XSS", GoalStatus::Proven),
        ],
        intents: vec![
            intent(
                3,
                "probe /api/cart?id= with a sibling id",
                IntentStatus::Observed,
                Some("200, other user's cart"),
            ),
            intent(
                4,
                "replay the order with a swapped token",
                IntentStatus::Claimed,
                None,
            ),
            intent(
                5,
                "fuzz the search box for reflection",
                IntentStatus::Pending,
                None,
            ),
        ],
        facts: 2,
        findings: 1,
        coverage: 3,
        approvals: vec![],
        last_report: None,
        activity: vec![
            activity(20, ActivityKind::Planned, "planner emitted 3 intents"),
            activity(21, ActivityKind::Worked, "worker ran intent #3"),
            activity(22, ActivityKind::FactWritten, "fact #6 written (verified)"),
        ],
        recent_facts: vec![
            fact(
                6,
                "GET /api/cart?id=2 returns another user's cart",
                Provenance::Verified,
                Some(41),
            ),
            fact(
                7,
                "the search box reflects `q` unencoded",
                Provenance::Unverified,
                None,
            ),
        ],
        coverage_markers: vec![
            Coverage {
                key: "GET /api/cart?id".into(),
                first_seen_unix_ms: 0,
                hits: 4,
            },
            Coverage {
                key: "POST /checkout".into(),
                first_seen_unix_ms: 0,
                hits: 1,
            },
        ],
    }
}

/// A run against a **remote** endpoint, with two parked approvals.
fn running_remote_with_approvals() -> Tier3Snapshot {
    let mut s = running_local();
    s.upload_disclosure = Some(UploadDisclosure::for_run(&EndpointPosture::remote(
        "api.example.com:443",
    )));
    let mut tool = approval(32, "run_tool nmap on 10.0.0.5:445", true, None);
    tool.host = Some("10.0.0.5".into());
    tool.target = Some("10.0.0.5:445".into());
    s.approvals = vec![
        approval(30, "POST http://shop.example/cart", true, Some("POST")),
        approval(31, "run_check sqli-probe on request #12", true, None),
        tool,
    ];
    s
}

fn window() -> Placement {
    Placement::Window(Rect::new(0, 0, 68, 20))
}

fn sheet() -> Placement {
    Placement::Sheet(Rect::new(0, 0, 90, 12))
}

/// Renders a panel into a backend sized to `place`, returning the plain text
/// and the recorded hit map.
fn draw(place: Placement, snap: &Tier3Snapshot, panel: &Tier3Panel) -> (String, HitMap) {
    let r = place.rect();
    let backend = TestBackend::new(r.x + r.width, r.y + r.height);
    let mut term = Terminal::new(backend).expect("terminal");
    let mut hits = HitMap::new();
    let theme = crate::theme::Theme::dark();
    term.draw(|f| render_panel(&theme, snap, panel, place, f, &mut hits))
        .expect("draw");
    (plain_text(term.backend().buffer()), hits)
}

fn panel_on(tab: Tier3Tab) -> Tier3Panel {
    Tier3Panel {
        tab,
        ..Tier3Panel::new()
    }
}

/// Whether a press/release control carrying `cmd` was recorded.
fn has_action(hits: &HitMap, cmd: ApprenticeCmd) -> bool {
    hits.regions().iter().any(|(_, t)| match t {
        HitTarget::Button(a) | HitTarget::ReleaseButton(a) => **a == Action::Apprentice(cmd),
        _ => false,
    })
}

/// Whether a *release* control carrying `cmd` was recorded (fail-closed
/// controls like Deny act on release).
fn has_release(hits: &HitMap, cmd: ApprenticeCmd) -> bool {
    hits.regions().iter().any(|(_, t)| match t {
        HitTarget::ReleaseButton(a) => **a == Action::Apprentice(cmd),
        _ => false,
    })
}

#[test]
fn run_view_window() {
    let (text, hits) = draw(window(), &running_local(), &panel_on(Tier3Tab::Run));
    insta::assert_snapshot!(text);
    // Every tab is a clickable control.
    for tab in Tier3Tab::ALL {
        assert!(
            has_action(&hits, ApprenticeCmd::Tier3Tab(tab)),
            "tab {tab:?}"
        );
    }
    // A running run offers Pause / Stop / Message / Goal.
    assert!(has_action(&hits, ApprenticeCmd::Tier3Pause));
    assert!(has_release(&hits, ApprenticeCmd::Tier3Stop));
    assert!(has_action(
        &hits,
        ApprenticeCmd::Tier3Compose(ComposeKind::Message)
    ));
    assert!(has_action(
        &hits,
        ApprenticeCmd::Tier3Compose(ComposeKind::Goal)
    ));
}

#[test]
fn approvals_badge_shows_from_another_view() {
    // The "N waiting" badge on the Approvals switcher entry is visible while
    // the Run view is shown, so a parked mutation can't sit unseen (must-fix 2).
    let snap = running_remote_with_approvals();
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("Approvals 3"), "switcher badge:\n{text}");
}

#[test]
fn plan_view_window() {
    let (text, hits) = draw(window(), &running_local(), &panel_on(Tier3Tab::Plan));
    insta::assert_snapshot!(text);
    // Each intent row is selectable.
    assert!(has_action(&hits, ApprenticeCmd::Tier3SelectAt(0)));
    assert!(has_action(&hits, ApprenticeCmd::Tier3SelectAt(2)));
    // Cancel-item is offered on the plan view (release control).
    assert!(has_release(&hits, ApprenticeCmd::Tier3CancelItem));
}

#[test]
fn activity_view_window() {
    let (text, _) = draw(window(), &running_local(), &panel_on(Tier3Tab::Activity));
    insta::assert_snapshot!(text);
}

#[test]
fn findings_view_window() {
    let (text, _) = draw(window(), &running_local(), &panel_on(Tier3Tab::Findings));
    insta::assert_snapshot!(text);
}

#[test]
fn coverage_view_window() {
    let (text, _) = draw(window(), &running_local(), &panel_on(Tier3Tab::Coverage));
    insta::assert_snapshot!(text);
}

#[test]
fn approvals_view_parked_send_and_tool_run() {
    let snap = running_remote_with_approvals();
    let (text, hits) = draw(window(), &snap, &panel_on(Tier3Tab::Approvals));
    insta::assert_snapshot!(text);
    // Deny / Deny-all act on release (fail-closed). "Allow always" is kept
    // apart from the Approve / Deny bar and armed on release (UX must-fix 1).
    // Every approve / deny control carries the id of the request it was
    // drawn for: the bar's pair the selected row's (30), each row its own.
    assert!(has_release(&hits, ApprenticeCmd::Tier3ApproveAt(30)));
    assert!(has_release(&hits, ApprenticeCmd::Tier3DenyAt(30)));
    for id in [30, 31, 32] {
        assert!(has_action(&hits, ApprenticeCmd::Tier3ApproveAt(id)), "{id}");
        assert!(has_release(&hits, ApprenticeCmd::Tier3DenyAt(id)), "{id}");
    }
    assert!(!has_action(&hits, ApprenticeCmd::Tier3Approve));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3Deny));
    assert!(has_release(&hits, ApprenticeCmd::Tier3DenyAll));
    assert!(has_release(&hits, ApprenticeCmd::Tier3AllowAlways));
    // Each parked row is selectable (a send, a check and a tool-run alike).
    assert!(has_action(&hits, ApprenticeCmd::Tier3SelectAt(2)));
    // The target host is on the send row and the tool row, and the fail-closed
    // footer is present (UX must-fix 2 / 4).
    assert!(text.contains("shop.example"), "send host:\n{text}");
    assert!(text.contains("10.0.0.5"), "tool host:\n{text}");
    assert!(text.contains("denied if you hide, open the lens, stop or quit"));
    // Reading the whole request is offered beside the answers.
    assert!(has_action(&hits, ApprenticeCmd::Tier3Detail));
}

#[test]
fn idle_run_offers_start() {
    // The idle Start offer still discloses where a run would upload (AT10 /
    // UX must-fix 3): the configured endpoint's `planned_disclosure`.
    let snap = Tier3Snapshot {
        endpoint_configured: true,
        planned_disclosure: Some(UploadDisclosure::for_run(&EndpointPosture::local(
            "127.0.0.1:11434",
        ))),
        ..Tier3Snapshot::default()
    };
    let (text, hits) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    insta::assert_snapshot!(text);
    assert!(has_action(&hits, ApprenticeCmd::Tier3Start));
    // Nothing to pause / stop on an idle run.
    assert!(!has_action(&hits, ApprenticeCmd::Tier3Pause));
    // The operator sees where data would go before starting.
    assert!(
        text.contains("stays on this box"),
        "idle disclosure:\n{text}"
    );
}

#[test]
fn idle_remote_endpoint_discloses_before_start() {
    // A remote configured endpoint warns that a run would leave the box,
    // before anything starts (never a dishonest "stays").
    let snap = Tier3Snapshot {
        endpoint_configured: true,
        planned_disclosure: Some(UploadDisclosure::for_run(&EndpointPosture::remote(
            "api.example.com:443",
        ))),
        ..Tier3Snapshot::default()
    };
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("leaves this box"), "idle remote:\n{text}");
    assert!(!text.contains("stays on this box"));
}

#[test]
fn idle_with_queued_goals_offers_start_goal_and_clear() {
    // Before a run: the goals Start will seed it with, the goal entry, a way
    // to drop them, and (remote endpoint, `allow_remote` off) why Start is
    // refused. The frame is titled.
    let snap = Tier3Snapshot {
        endpoint_configured: true,
        planned_disclosure: Some(UploadDisclosure::for_run(&EndpointPosture::remote(
            "api.example.com:443",
        ))),
        ..Tier3Snapshot::default()
    };
    let mut panel = panel_on(Tier3Tab::Run);
    assert!(panel.queue_goal("find an IDOR in the cart"));
    assert!(panel.queue_goal("map the admin API"));
    let (text, hits) = draw(window(), &snap, &panel);
    insta::assert_snapshot!(text);
    assert!(has_action(&hits, ApprenticeCmd::Tier3Start));
    assert!(has_action(
        &hits,
        ApprenticeCmd::Tier3Compose(ComposeKind::Goal)
    ));
    assert!(has_release(&hits, ApprenticeCmd::Tier3ClearGoals));
    // No Message before a run: there is nothing to message.
    assert!(!has_action(
        &hits,
        ApprenticeCmd::Tier3Compose(ComposeKind::Message)
    ));
}

#[test]
fn starting_run_offers_no_second_start() {
    let snap = Tier3Snapshot {
        starting: true,
        endpoint_configured: true,
        planned_disclosure: Some(UploadDisclosure::for_run(&EndpointPosture::local(
            "127.0.0.1:11434",
        ))),
        ..Tier3Snapshot::default()
    };
    let (text, hits) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("Tier 3 · starting…"), "{text}");
    assert!(!has_action(&hits, ApprenticeCmd::Tier3Start));
}

#[test]
fn queued_goals_are_bounded() {
    let mut panel = Tier3Panel::new();
    for i in 0..MAX_DRAFT_GOALS {
        assert!(panel.queue_goal(&format!("goal {i}")));
    }
    assert!(!panel.queue_goal("one too many"), "the ninth is refused");
    assert_eq!(panel.goals.len(), MAX_DRAFT_GOALS);
    // A huge goal is cut on a char boundary, never a panic.
    let mut panel = Tier3Panel::new();
    assert!(panel.queue_goal(&"é".repeat(MAX_GOAL_BYTES)));
    assert!(panel.goals[0].len() <= MAX_GOAL_BYTES);
}

/// Every keyboard-bindable `apprentice.tier3_*` action is reachable from the
/// command palette (UX must-fix 12: the discoverability gap). Mouse-only
/// variants are correctly excluded from `ApprenticeCmd::all`.
#[test]
fn every_tier3_action_is_in_the_palette() {
    let palette = Action::all();
    for cmd in ApprenticeCmd::all() {
        if !cmd.is_tier3() {
            continue;
        }
        let action = Action::Apprentice(cmd);
        assert!(
            palette.contains(&action),
            "{} ({}) is missing from the command palette",
            cmd.meta().0,
            cmd.meta().1,
        );
    }
}

#[test]
fn terminal_run_shows_outcome() {
    let snap = Tier3Snapshot {
        last_report: Some(RunReport {
            outcome: RunOutcome::AllGoalsMet,
            steps: 7,
            planner_rounds: 3,
            facts_written: 2,
            findings_reported: 1,
            reclaimed: 0,
        }),
        goals: vec![goal(1, "find an IDOR", GoalStatus::Proven)],
        ended: true,
        elapsed_secs: Some(42),
        facts: 2,
        findings: 1,
        endpoint_configured: true,
        planned_disclosure: Some(UploadDisclosure::for_run(&EndpointPosture::local(
            "127.0.0.1:11434",
        ))),
        ..Tier3Snapshot::default()
    };
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    insta::assert_snapshot!(text);
    assert!(text.contains("all goals met"));
}

#[test]
fn paused_run_offers_resume() {
    let mut snap = running_local();
    snap.paused = true;
    let (text, hits) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    insta::assert_snapshot!(text);
    assert!(has_action(&hits, ApprenticeCmd::Tier3Resume));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3Pause));
}

#[test]
fn sheet_under_100_cols() {
    let (text, _) = draw(
        sheet(),
        &running_remote_with_approvals(),
        &panel_on(Tier3Tab::Approvals),
    );
    insta::assert_snapshot!(text);
}

#[test]
fn compose_line_message() {
    let mut panel = panel_on(Tier3Tab::Run);
    panel.compose = Some(Compose {
        kind: ComposeKind::Message,
        input: PromptInput::new("look at the login form"),
    });
    let (text, hits) = draw(window(), &running_local(), &panel);
    insta::assert_snapshot!(text);
    assert!(text.contains("message>"));
    assert!(has_action(&hits, ApprenticeCmd::Tier3Submit));
    assert!(has_release(&hits, ApprenticeCmd::Tier3ComposeCancel));
}

// --- AT10 banner honesty -------------------------------------------------

#[test]
fn banner_is_honest_remote_leaves_the_box() {
    // A posture built with `from_endpoint` from a REMOTE endpoint renders a
    // banner that says the data leaves the box — never "stays".
    let snap = running_remote_with_approvals();
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("leaves this box"), "remote banner:\n{text}");
    assert!(!text.contains("stays on this box"));
}

#[test]
fn banner_is_honest_local_stays_on_the_box() {
    let snap = running_local();
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("stays on this box"), "local banner:\n{text}");
    assert!(!text.contains("leaves this box"));
}

#[test]
fn banner_posture_from_endpoint_classifies_remote() {
    // Pin the end-to-end honesty path at the EndpointPosture seam AT9 uses:
    // `from_endpoint` on a remote Endpoint → the disclosure leaves the box.
    use hexe_core::apprentice::driver::endpoint::Endpoint;
    let remote = Endpoint::parse("https://api.example.com").expect("parse");
    let d = UploadDisclosure::for_run(&EndpointPosture::from_endpoint(&remote));
    assert!(d.leaves_box());
    let local = Endpoint::parse("http://127.0.0.1:11434").expect("parse");
    let d = UploadDisclosure::for_run(&EndpointPosture::from_endpoint(&local));
    assert!(!d.leaves_box());
}

// --- panel navigation ----------------------------------------------------

#[test]
fn selection_clamps_to_the_list() {
    let snap = running_local();
    let mut panel = panel_on(Tier3Tab::Plan);
    panel.sel = 99;
    panel.clamp(&snap);
    assert_eq!(panel.sel, snap.intents.len() - 1);
    // Stepping tabs resets the selection.
    panel.step_tab(true);
    assert_eq!(panel.sel, 0);
}

#[test]
fn move_sel_is_bounded() {
    let snap = running_local();
    let mut panel = panel_on(Tier3Tab::Plan);
    for _ in 0..50 {
        panel.move_sel(&snap, true);
    }
    assert_eq!(panel.sel, snap.intents.len() - 1);
    for _ in 0..50 {
        panel.move_sel(&snap, false);
    }
    assert_eq!(panel.sel, 0);
}

#[test]
fn selected_ids_are_resolved_per_view() {
    let snap = running_remote_with_approvals();
    let mut panel = panel_on(Tier3Tab::Approvals);
    panel.sel = 1;
    assert_eq!(panel.selected_approval(&snap), Some(31));
    assert_eq!(panel.selected_intent(&snap), None);
    let mut panel = panel_on(Tier3Tab::Plan);
    panel.sel = 0;
    assert_eq!(panel.selected_intent(&snap), Some(3));
}

// ---------------------------------------------------------------------------
// AT9 second fix round: readable approvals, the ended run, rules, honesty
// ---------------------------------------------------------------------------

/// A wide window, as the panel gets on a 200-column terminal.
fn wide() -> Placement {
    Placement::Window(Rect::new(0, 0, 100, 26))
}

/// A parked send with headers and a body, as the engine's pre-flight builds
/// it (credential values masked, a cut body marked).
fn rich_send(id: u64, port: u16, truncated: bool) -> ApprovalRequest {
    let line = |label: &str, value: &str| DetailLine {
        label: label.into(),
        value: value.into(),
    };
    ApprovalRequest {
        id,
        summary: format!("POST http://shop.example:{port}/cart/add?item=7"),
        method: Some("POST".into()),
        url: Some(format!("http://shop.example:{port}/cart/add?item=7")),
        host: Some("shop.example".into()),
        target: Some(format!("shop.example:{port}")),
        label: format!("POST shop.example:{port} /cart/add"),
        detail: vec![
            line("method", "POST"),
            line(
                "url",
                &format!("http://shop.example:{port}/cart/add?item=7"),
            ),
            line("header", &format!("Host: shop.example:{port}")),
            line("header", "Content-Type: application/json"),
            line("header", "Authorization: «redacted»"),
            line("header", "Content-Length: 38"),
            line("body", "38 bytes"),
            line("", "{\"item\":7,\"qty\":1,"),
            line("", "\"note\":\"x\u{202e}evil\u{1b}[31m\"}"),
        ],
        truncated,
        mutating: true,
        at: std::time::SystemTime::UNIX_EPOCH,
    }
}

/// The panel with waiting request `id` open in full.
fn detail_panel(id: u64) -> Tier3Panel {
    Tier3Panel {
        tab: Tier3Tab::Approvals,
        detail: Some(id),
        ..Tier3Panel::new()
    }
}

#[test]
fn approval_detail_view() {
    // The operator can read what they approve: method, the full URL with
    // its port and query, every header and the body, with a visible mark
    // when HEXE holds only the first part.
    let mut snap = running_local();
    snap.approvals = vec![rich_send(30, 8443, true), rich_send(31, 8080, false)];
    let (text, hits) = draw(wide(), &snap, &detail_panel(30));
    insta::assert_snapshot!(text);
    assert!(text.contains("Request 1 of 2"));
    assert!(text.contains("http://shop.example:8443/cart/add?item=7"));
    assert!(text.contains("Content-Type: application/json"));
    assert!(text.contains("{\"item\":7,\"qty\":1,"));
    assert!(text.contains("truncated"), "the cut is said:\n{text}");
    // Untrusted text goes through the escape model: no raw control or bidi
    // character reaches the screen.
    assert!(
        !text.contains('\u{202e}') && !text.contains('\u{1b}'),
        "{text:?}"
    );
    assert!(text.contains("\\u{202e}"), "shown as its escape:\n{text}");
    // Its own answers, and the way back; no bulk action from one request.
    // They carry this request's id, and no other request's control is drawn.
    assert!(has_release(&hits, ApprenticeCmd::Tier3ApproveAt(30)));
    assert!(has_release(&hits, ApprenticeCmd::Tier3DenyAt(30)));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3ApproveAt(31)));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3DenyAt(31)));
    assert!(has_action(&hits, ApprenticeCmd::Tier3Detail));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3DenyAll));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3AllowAlways));
    // The header names the request with its query.
    assert!(
        text.contains("POST shop.example:8443 /cart/add?item=7"),
        "{text}"
    );
    // The second request is not marked cut.
    let (text, _) = draw(wide(), &snap, &detail_panel(31));
    assert!(text.contains("Request 2 of 2") && !text.contains("truncated"));
    // A detail of a request that no longer waits draws no other request.
    let (text, hits) = draw(wide(), &snap, &detail_panel(99));
    assert!(
        !text.contains("Request ") && !text.contains("/cart/add"),
        "{text}"
    );
    assert!(!has_action(&hits, ApprenticeCmd::Tier3ApproveAt(30)));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3ApproveAt(31)));
}

#[test]
fn rows_name_host_and_port_so_two_ports_never_look_the_same() {
    let mut snap = running_local();
    snap.approvals = vec![rich_send(30, 18432, false), rich_send(31, 18433, false)];
    let (text, hits) = draw(window(), &snap, &panel_on(Tier3Tab::Approvals));
    let rows: Vec<&str> = text.lines().filter(|l| l.contains("[mutating]")).collect();
    assert_eq!(rows.len(), 2, "{text}");
    assert!(
        rows[0].contains("POST shop.example:18432 /cart/add?item=7"),
        "{text}"
    );
    assert!(
        rows[1].contains("POST shop.example:18433 /cart/add?item=7"),
        "{text}"
    );
    assert_ne!(rows[0], rows[1]);
    // The selected row offers the whole request.
    assert!(text.contains("[ Read all ] 9 lines"), "{text}");
    assert!(has_action(&hits, ApprenticeCmd::Tier3Detail));
}

#[test]
fn a_long_detail_scrolls_and_says_what_is_below() {
    let mut snap = running_local();
    let mut big = rich_send(30, 8443, false);
    for i in 0..40 {
        big.detail.push(DetailLine {
            label: String::new(),
            value: format!("line {i}"),
        });
    }
    snap.approvals = vec![big];
    let mut panel = detail_panel(30);
    let (text, _) = draw(window(), &snap, &panel);
    assert!(
        text.contains("more rows"),
        "what is below is named:\n{text}"
    );
    assert!(!text.contains("line 39"));
    let theme = crate::theme::Theme::dark();
    let max = detail_scroll_max(&theme, &snap, &panel, window());
    assert!(max > 0);
    // Scrolling stops at the end (and never runs past it).
    for _ in 0..200 {
        panel.scroll_detail(true, max);
    }
    assert_eq!(panel.scroll, max);
    let (text, _) = draw(window(), &snap, &panel);
    assert!(
        text.contains("line 39"),
        "the last line is reachable:\n{text}"
    );
    assert!(!text.contains("more rows"));
    panel.scroll_detail(false, max);
    assert_eq!(panel.scroll, max - 1);
    // A detail with nothing left to show closes with the list.
    let mut gone = running_local();
    gone.approvals.clear();
    panel.clamp(&gone);
    assert_eq!(panel.detail, None);
}

// ---------------------------------------------------------------------------
// AT9 third fix round (the third live playtest)
// ---------------------------------------------------------------------------

/// A waiting send to `path_and_query` on one host.
fn send_to(id: u64, path_and_query: &str) -> ApprovalRequest {
    let mut a = rich_send(id, 18432, false);
    let url = format!("http://shop.example:18432{path_and_query}");
    a.summary = format!("POST {url}");
    a.url = Some(url);
    // The engine's label never carries the query.
    let path = path_and_query.split('?').next().unwrap_or("/");
    a.label = format!("POST shop.example:18432 {path}");
    a
}

/// Must-fix 3: requests to one path differ by their query in the rows and
/// in the detail header; a long query is cut in the middle (its end stays),
/// and the model's text is escaped.
#[test]
fn rows_show_the_query_so_requests_to_one_path_differ() {
    let mut snap = running_local();
    snap.approvals = (1..=4)
        .map(|n| send_to(n, &format!("/cart/add?n={n}")))
        .collect();
    snap.approvals
        .push(send_to(5, "/login;jsessionid=abc?next=/admin#frag"));
    let (text, _) = draw(wide(), &snap, &panel_on(Tier3Tab::Approvals));
    let rows: Vec<&str> = text.lines().filter(|l| l.contains("[mutating]")).collect();
    assert_eq!(rows.len(), 5, "{text}");
    for (i, row) in rows.iter().take(4).enumerate() {
        assert!(
            row.contains(&format!("POST shop.example:18432 /cart/add?n={}", i + 1)),
            "{text}"
        );
    }
    assert!(
        rows[4].contains("/login;jsessionid=abc?next=/admin") && !rows[4].contains("frag"),
        "{text}"
    );
    let (text, _) = draw(wide(), &snap, &detail_panel(3));
    assert!(text.contains("Request 3 of 5"), "{text}");
    assert!(
        text.contains("POST shop.example:18432 /cart/add?n=3"),
        "{text}"
    );

    // A long query: the row keeps its head and the query's end, in the
    // room left of the `[y] [n]` controls; nothing raw reaches the screen.
    let long = format!("/search?q={}&last=TAIL\u{1b}", "a".repeat(400));
    let mut snap = running_local();
    snap.approvals = vec![send_to(9, &long)];
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Approvals));
    let row = text
        .lines()
        .find(|l| l.contains("[mutating]"))
        .unwrap_or_default();
    assert!(row.contains("POST shop.example"), "{text}");
    assert!(row.contains('…') && row.contains("last=TAIL"), "{text}");
    assert!(row.contains("[y] [n]"), "{text}");
    assert!(!text.contains('\u{1b}'), "{text:?}");
}

/// Must-fix 1 and 2, the panel's own part: the detail is of one id and
/// closes (with a note) when that request leaves, and the settle table
/// only keeps a row's time when the list merely grew at its end.
#[test]
fn the_detail_is_bound_to_one_id_and_rows_settle() {
    use std::time::{Duration, Instant};
    let t0 = Instant::now();
    let mut snap = running_local();
    snap.approvals = vec![send_to(1, "/a"), send_to(2, "/b"), send_to(3, "/c")];
    let mut panel = panel_on(Tier3Tab::Approvals);
    assert_eq!(panel.observe(&snap, t0), None);
    // Nothing is approvable before the settle time, everything after it.
    assert!(!panel.settled(1, t0));
    assert!(!panel.settled(1, t0 + APPROVE_SETTLE - Duration::from_millis(1)));
    let t1 = t0 + APPROVE_SETTLE;
    assert!(panel.settled(1, t1) && panel.settled(3, t1));
    assert!(!panel.settled(99, t1), "a request never shown");

    // A row added at the end moves nothing: the old rows keep their time.
    snap.approvals.push(send_to(4, "/d"));
    panel.observe(&snap, t1);
    assert!(panel.settled(1, t1) && panel.settled(3, t1));
    assert!(!panel.settled(4, t1), "the new row has just appeared");

    // The selection follows its request when an earlier row leaves, and
    // every row starts anew (they all moved on screen).
    panel.sel = 1;
    snap.approvals.remove(0);
    let t2 = t1 + Duration::from_secs(5);
    panel.observe(&snap, t2);
    assert_eq!(panel.selected_approval(&snap), Some(2), "still request 2");
    assert_eq!(panel.sel, 0);
    for id in [2, 3, 4] {
        assert!(!panel.settled(id, t2), "{id} moved");
        assert!(panel.settled(id, t2 + APPROVE_SETTLE), "{id}");
    }

    // The detail: opened on request 2, it is request 2's whatever the
    // selection index says, and the list's rows are not "shown" meanwhile.
    panel.toggle_detail(&snap);
    assert_eq!(panel.detail, Some(2));
    panel.observe(&snap, t2);
    assert!(panel.shown.is_empty());
    panel.sel = 2;
    assert_eq!(panel.selected_approval(&snap), Some(2));
    // Request 2 leaves (answered, cancelled, evicted): the detail closes
    // and says so; it never shows request 3.
    snap.approvals.remove(0);
    let closed = panel.observe(&snap, t2);
    assert_eq!(closed, Some(PanelNote::DetailGone { run_over: false }));
    assert_eq!(panel.detail, None);
    assert_eq!(panel.note, closed);
    let (text, _) = draw(wide(), &snap, &panel);
    assert!(!text.contains("Request 1 of"), "back on the list:\n{text}");
    assert!(text.contains("request you were reading is gone"), "{text}");
    // Back on the list, its rows start their settle time now.
    assert!(!panel.settled(3, t2));

    // The run stopping under an open detail says that.
    panel.toggle_detail(&snap);
    assert!(panel.detail.is_some());
    let mut over = ended_run();
    over.approvals.clear();
    assert_eq!(
        panel.observe(&over, t2),
        Some(PanelNote::DetailGone { run_over: true })
    );
    let (text, _) = draw(wide(), &over, &panel);
    assert!(text.contains("the run stopped"), "{text}");

    // Leaving the view forgets what was shown.
    let mut panel = panel_on(Tier3Tab::Approvals);
    panel.observe(&snap, t0);
    panel.step_tab(true);
    panel.step_tab(false);
    panel.observe(&snap, t1);
    assert!(!panel.settled(3, t1), "shown again only now");
}

/// The muted line that says an approve was ignored takes the footer.
#[test]
fn an_ignored_approve_is_said_in_a_muted_line() {
    let snap = running_remote_with_approvals();
    let mut panel = panel_on(Tier3Tab::Approvals);
    let (text, _) = draw(window(), &snap, &panel);
    assert!(
        text.contains("waiting rows are denied if you hide"),
        "{text}"
    );
    panel.note = Some(PanelNote::ApproveIgnored);
    let (text, _) = draw(window(), &snap, &panel);
    assert!(
        text.contains("approve ignored · rows just changed"),
        "{text}"
    );
}

/// The `sent` tag is not followed by the summary's own `sent`.
#[test]
fn a_sent_row_says_sent_once() {
    let mut snap = running_local();
    snap.activity = vec![activity(
        1,
        ActivityKind::Worked,
        "sent POST 127.0.0.1:18432 /cart/add → 200",
    )];
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Activity));
    assert!(
        text.contains("sent POST 127.0.0.1:18432 /cart/add"),
        "{text}"
    );
    assert!(!text.contains("sent sent"), "{text}");
}

#[test]
fn the_panel_grows_with_the_terminal() {
    let at = |w: u16, h: u16| placement(Rect::new(0, 0, w, h)).expect("a placement");
    // The ordinary window's size where there is no more room.
    assert_eq!(at(100, 24).rect().width, 68);
    assert_eq!(at(130, 24).rect().height, 20);
    // Wider and taller with the terminal, up to the caps.
    let big = at(200, 50).rect();
    assert_eq!((big.width, big.height), (100, 32));
    assert_eq!(at(400, 100).rect().width, PANEL_MAX_WIDTH);
    assert!(matches!(at(200, 50), Placement::Window(_)));
    // Bottom-right, one cell from the edge, above the status line.
    assert_eq!(big.x + big.width + 1, 200);
    assert_eq!(big.y + big.height, 49);
    // Under 100 columns it is the sheet, as before.
    assert!(matches!(at(90, 30), Placement::Sheet(_)));
}

/// The last run's snapshot, as the engine keeps it once the run ended.
fn ended_run() -> Tier3Snapshot {
    let mut s = running_local();
    s.running = false;
    s.ended = true;
    s.upload_disclosure = None;
    s.planned_disclosure = Some(UploadDisclosure::for_run(&EndpointPosture::local(
        "127.0.0.1:11434",
    )));
    s.elapsed_secs = Some(65);
    s.last_report = Some(RunReport {
        outcome: RunOutcome::IntentsExhausted,
        steps: 2,
        planner_rounds: 2,
        facts_written: 2,
        findings_reported: 1,
        reclaimed: 0,
    });
    s
}

#[test]
fn an_ended_run_stays_readable_and_is_labelled_ended() {
    // Plan, Activity, Facts and Coverage keep the last run's rows, the
    // counters keep their numbers, and every view says the run ended.
    let snap = ended_run();
    let (text, hits) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    insta::assert_snapshot!("ended_run_view", text);
    assert!(text.contains("last run ended · no further intents"));
    assert!(text.contains("worked 1m 05s"), "its working time:\n{text}");
    assert!(text.contains("facts 2  ·  findings 1  ·  coverage 3"));
    assert!(text.contains("[not proven] find an IDOR in the cart"));
    assert!(text.contains("Next run"), "the next run is apart:\n{text}");
    assert!(has_action(&hits, ApprenticeCmd::Tier3Start));
    assert!(!text.contains("running"));

    let (text, hits) = draw(window(), &snap, &panel_on(Tier3Tab::Plan));
    insta::assert_snapshot!("ended_plan_view", text);
    assert!(text.contains("[observed] probe /api/cart"));
    // Nothing is pending or claimed once the run ended, and nothing can be
    // cancelled.
    assert!(
        text.contains("[stopped]") && text.contains("[not run]"),
        "{text}"
    );
    assert!(!text.contains("[cancel]"));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3CancelItemAt(4)));

    for (tab, row) in [
        (Tier3Tab::Activity, "planner emitted 3 intents"),
        (Tier3Tab::Findings, "GET /api/cart?id=2"),
        (Tier3Tab::Coverage, "GET /api/cart?id"),
    ] {
        let (text, _) = draw(window(), &snap, &panel_on(tab));
        assert!(text.contains(row), "{tab:?} kept its rows:\n{text}");
        assert!(
            text.contains("last run ended"),
            "{tab:?} is labelled:\n{text}"
        );
    }
}

#[test]
fn a_running_run_never_shows_an_outcome_line() {
    // A live run has no outcome: the panel shows none (the previous run's
    // went with its views when this one started).
    let (text, _) = draw(window(), &running_local(), &panel_on(Tier3Tab::Run));
    assert!(
        !text.contains("outcome") && !text.contains("ended"),
        "{text}"
    );
}

#[test]
fn an_allow_always_rule_is_shown_and_can_be_cleared() {
    let mut snap = running_remote_with_approvals();
    snap.rules = vec!["every send, check and tool run".into()];
    // The header no longer says "mutations ask you".
    let (text, hits) = draw(wide(), &snap, &panel_on(Tier3Tab::Approvals));
    insta::assert_snapshot!("allow_always_set_with_rows_waiting", text);
    assert!(text.contains("allow always ON"), "{text}");
    assert!(!text.contains("mutations ask you"), "{text}");
    // The rows that already waited still wait, and the screen says so.
    assert!(text.contains("these rows still ask you"), "{text}");
    assert!(text.contains("[mutating] POST shop.example:80 /cart"));
    // The way back, armed on release; no second "Allow always".
    assert!(has_release(&hits, ApprenticeCmd::Tier3ClearRules));
    assert!(!has_action(&hits, ApprenticeCmd::Tier3AllowAlways));

    // With nothing waiting the rule is still on screen, in two views.
    snap.approvals.clear();
    let (text, hits) = draw(wide(), &snap, &panel_on(Tier3Tab::Approvals));
    assert!(text.contains("allow always ON · every send, check and tool run"));
    assert!(text.contains("go out without asking"), "{text}");
    assert!(has_release(&hits, ApprenticeCmd::Tier3ClearRules));
    let (text, hits) = draw(wide(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("allow always ON"), "{text}");
    assert!(has_release(&hits, ApprenticeCmd::Tier3ClearRules));
}

#[test]
fn an_unreachable_model_is_named_instead_of_thinking() {
    let mut snap = running_local();
    snap.intents.clear();
    snap.planner_note =
        Some("model endpoint not answering (connection refused) · retry 2 of 3 in 4s".into());
    let (text, _) = draw(wide(), &snap, &panel_on(Tier3Tab::Plan));
    assert!(text.contains("retry 2 of 3 in 4s"), "{text}");
    assert!(text.contains("waiting for the model endpoint"), "{text}");
    assert!(!text.contains("thinking"), "{text}");
    let (text, _) = draw(wide(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("model endpoint not answering"), "{text}");
    // All well: the planner is thinking.
    snap.planner_note = None;
    let (text, _) = draw(wide(), &snap, &panel_on(Tier3Tab::Plan));
    assert!(text.contains("the planner is thinking"), "{text}");
}

#[test]
fn the_facts_view_and_the_counters_agree() {
    // The tab lists facts and says how many became findings: the same two
    // numbers as the Run view's counters.
    let snap = running_local();
    let (run, _) = draw(window(), &snap, &panel_on(Tier3Tab::Run));
    assert!(run.contains("facts 2  ·  findings 1"), "{run}");
    assert!(run.contains("  Facts  "), "the tab is named for its rows");
    let (facts, _) = draw(window(), &snap, &panel_on(Tier3Tab::Findings));
    assert!(facts.contains("2 facts · 1 became findings"), "{facts}");
    assert!(facts.contains("finding #41"), "the one that did is marked");
    assert_eq!(facts.matches("finding #").count(), 1, "{facts}");
}

#[test]
fn a_pause_is_shown_as_a_pause_not_as_work() {
    let mut snap = running_local();
    snap.paused = true;
    snap.paused_secs = Some(75);
    let (text, _) = draw(wide(), &snap, &panel_on(Tier3Tab::Run));
    assert!(text.contains("paused 1m 15s · worked 42s"), "{text}");
}

#[test]
fn activity_marks_what_was_sent_and_what_was_not() {
    let mut snap = running_local();
    snap.activity = vec![
        activity(
            30,
            ActivityKind::Operator,
            "approved POST shop.example:80 /cart",
        ),
        activity(
            29,
            ActivityKind::Worked,
            "sent POST shop.example:80 /cart → 200",
        ),
        activity(
            28,
            ActivityKind::Note,
            "not sent POST evil.example:80 /x · scope cage: out of scope",
        ),
        activity(
            27,
            ActivityKind::Operator,
            "message to the planner: try the cart",
        ),
    ];
    let (text, _) = draw(wide(), &snap, &panel_on(Tier3Tab::Activity));
    assert!(
        text.contains("oper approved POST shop.example:80 /cart"),
        "{text}"
    );
    assert!(
        text.contains("sent POST shop.example:80 /cart → 200") && !text.contains("sent sent"),
        "{text}"
    );
    assert!(
        text.contains("drop not sent POST evil.example:80 /x"),
        "{text}"
    );
    assert!(text.contains("oper message to the planner"), "{text}");
}

/// QA-3094: the Findings view says how severe the worker judged a finding.
#[test]
fn the_findings_view_shows_a_reported_severity() {
    let mut snap = running_local();
    snap.recent_facts[0].severity = Some(hexe_core::findings::Severity::High);
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Findings));
    assert_eq!(text.matches("severity high · ").count(), 1, "{text}");
}

/// QA-3082: a step whose every send was dropped is not shown as observed.
#[test]
fn a_step_that_sent_nothing_says_so_in_the_plan() {
    let mut snap = running_local();
    snap.intents = vec![intent(
        7,
        "GET the other host",
        IntentStatus::Observed,
        Some("nothing sent · 1 action(s) dropped or denied · 1 fact(s), 0 finding(s)"),
    )];
    let (text, _) = draw(window(), &snap, &panel_on(Tier3Tab::Plan));
    assert!(text.contains("[not sent] GET the other host"), "{text}");
    assert!(!text.contains("[observed]"), "{text}");
}
