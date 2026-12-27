//! Oracle payloads in Ritual (K6): the payload type and its
//! disabled state, interaction counts on result rows (live notices, early
//! hits, store recounts without double counting), the `hits` filter, the
//! jump to the Oracle tab by key, menu and mouse, snapshots, and an
//! attack through the real engine with the in-memory OAST backend (never
//! a real server).

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::oast::{
    InteractionId, InteractionKind, InteractionSummary, MemoryBackend, OastSeq, PayloadHit,
    PayloadId, PollerConfig, ServerLocation,
};
use hexe_core::ritual::{AttackProgress, AttackResult, OracleData};

use super::actions::{ResultColumn, ResultFilter, RitualCmd, RitualView};
use super::form::Field;
use super::results::MAX_EARLY_HITS;
use super::setup::SetKind;
use super::*;
use crate::engine::{OastBackendChoice, OastOptions};
use crate::testkit::{assert_screen, echo_origin, App, RealEngine};
use crate::tools::tab::TabId;

const RAW: &str = "GET /?q=abc HTTP/1.1\r\nHost: a.test\r\n\r\n";

fn cx() -> ToolCx {
    ToolCx::new(None)
}

fn requests(cx: &mut ToolCx) -> Vec<AppRequest> {
    cx.take_requests()
}

fn toasts(cx: &mut ToolCx) -> Vec<String> {
    cx.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t),
            _ => None,
        })
        .collect()
}

/// A fixed, valid payload id (`n` in the last chars).
fn pid(n: u32) -> PayloadId {
    let s = format!("{:a>33}", format!("k6{n}"));
    PayloadId::parse(&s).unwrap_or_else(|e| panic!("{e}"))
}

/// The payload string sent for `pid(n)` with the request number as custom
/// data.
fn shown(n: u32, index: u64) -> String {
    format!("{}{}.oast.test", pid(n).as_str(), index + 1)
}

/// A Ritual with one tab over [`RAW`], one point on `abc`, and a
/// Oracle payload set of `count`.
fn oracle_tab(count: u64) -> Ritual {
    let mut i = Ritual::default();
    let start = RAW.find("abc").unwrap_or(0);
    let req = AppRequest::SendToRitual {
        request: HttpMessage::request(RAW.as_bytes().to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
        positions: std::iter::once(start..start + 3).collect(),
    };
    assert!(i.receive(&req, &mut cx()));
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.setup.sets[0].kind = SetKind::Oracle;
    t.setup.sets[0].oracle_count = count;
    t.setup.sets[0].oracle_data = OracleData::RequestNumber;
    i
}

fn result(index: u64, payload: u32) -> AttackResult {
    AttackResult {
        index,
        position: Some(0),
        payloads: vec![shown(payload, index).into_bytes()],
        status: Some(200),
        length: Some(120 + index as usize),
        time_ms: Some(5 + index),
        error: None,
        timed_out: false,
        matched_grep: vec![],
        extracted: vec![],
        history_id: None,
        redirects: 0,
        retries: 0,
        oracle: vec![pid(payload)],
        ..AttackResult::new(index)
    }
}

/// Marks the tab's attack as running with Oracle payloads (as
/// Start does) and feeds `results`.
fn feed(i: &mut Ritual, results: Vec<AttackResult>, total: u64) {
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.results.set_oracle(true);
    t.attack = AttackState::Running {
        id: 77,
        total,
        progress: AttackProgress::default(),
        paused: false,
        login_refused: false,
        may_have_arrived: false,
    };
    let done = results.len() as u64;
    let notice = EngineNotice::ritual(
        77,
        RitualUpdate::Batch {
            results,
            skipped: vec![],
            progress: Some(AttackProgress {
                total,
                done,
                ..AttackProgress::default()
            }),
        },
    );
    i.on_engine(&notice, &mut cx());
}

fn hit(seq: i64, payload: u32, kind: InteractionKind) -> EngineNotice {
    EngineNotice::OastInteraction(Box::new(InteractionSummary {
        no_server_time: false,
        seq: OastSeq(seq),
        id: InteractionId::new(format!("hit{seq}")),
        kind,
        payload_id: pid(payload),
        custom_data: None,
        client_ip: IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)),
        client_port: 5353,
        server_at: SystemTime::UNIX_EPOCH,
        received_at: SystemTime::UNIX_EPOCH,
        server: None,
        detail: "A query".to_owned(),
    }))
}

/// Hit labels by request number (1-based, as shown).
fn labels(i: &Ritual) -> Vec<(u64, String)> {
    let t = i.tab().unwrap_or_else(|| panic!("tab"));
    (0..t.results.shown())
        .filter_map(|p| {
            t.results
                .row(p)
                .map(|r| (r.index + 1, t.results.hits_at(p).label()))
        })
        .collect()
}

// ---- payload type and its disabled state -------------------------------------

#[test]
fn the_type_picker_offers_oracle_payloads_with_its_options() {
    let mut i = oracle_tab(5);
    i.set_oast(OastHealth::Ok);
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.view = RitualView::Payloads;
    let rows = t.rows();
    let text = |f: Field| {
        rows.iter()
            .find(|r| r.field == f)
            .map(|r| r.value.clone())
            .unwrap_or_default()
    };
    assert_eq!(text(Field::Type), "‹ Oracle payloads ›");
    assert_eq!(text(Field::OracleCount), "5");
    assert_eq!(text(Field::OracleData), "‹ request number ›");
    assert!(rows.iter().all(|r| !r.value.starts_with('✗')));
    // Custom data cycles off and on; the count is edited like any number.
    let mut f = t.form();
    assert!(f.cycle(Field::OracleData, 1));
    assert_eq!(f.setup.sets[0].oracle_data, OracleData::None);
    assert!(f.commit(Field::OracleCount, "12").is_ok());
    assert!(f.commit(Field::OracleCount, "x").is_err());
    assert_eq!(t.setup.sets[0].oracle_count, 12);
    assert_eq!(t.setup.estimate(1), setup::Estimate::Exact(12));
    // Every type is reachable by cycling.
    let mut k = SetKind::SimpleList;
    let mut seen = vec![k];
    for _ in 0..SetKind::ALL.len() {
        k = k.step(1);
        seen.push(k);
    }
    assert!(seen.contains(&SetKind::Oracle));
}

/// Without Oracle (off, or the privacy notice not agreed to) the type
/// is disabled with the reason and the next step, and Start refuses before
/// asking the engine with a short `what · next step` toast.
#[test]
fn without_oracle_or_consent_the_type_is_disabled_with_a_reason() {
    for (health, why, next, toast) in [
        (
            OastHealth::Off,
            "Oracle is off · not configured or not agreed to",
            "{oast.show} shows how to turn it on",
            "Oracle is off · {oast.show} shows how",
        ),
        (
            OastHealth::Starting,
            "Oracle is starting · or waiting for your consent",
            "{oast.show} · answer the privacy notice there",
            "Oracle not ready · answer its notice",
        ),
        (
            OastHealth::Stopped {
                reason: "saved client mismatch".to_owned(),
                new_client: true,
            },
            "Oracle stopped · saved client mismatch",
            "{oast.show} shows why",
            "Oracle stopped · {oast.show} shows why",
        ),
        // QA-110: unreachable before any client registered.
        (
            OastHealth::Unreachable {
                since: SystemTime::UNIX_EPOCH,
                error: "connection refused".to_owned(),
                client: false,
            },
            "Oracle not registered · server unreachable",
            "Start works once the server answers",
            "Oracle not ready · server unreachable",
        ),
    ] {
        let mut i = oracle_tab(5);
        i.set_oast(OastHealth::Ok);
        i.set_oast(health);
        let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
        t.view = RitualView::Payloads;
        let rows = t.rows();
        let at = rows
            .iter()
            .position(|r| r.value == format!("✗ {why}"))
            .unwrap_or_else(|| panic!("{rows:#?}"));
        // The muted next step right under the reason.
        assert_eq!(rows.get(at + 1).map(|r| r.value.as_str()), Some(next));
        assert_eq!(rows.get(at + 1).map(|r| r.look), Some(form::Look::Keys));
        assert!(rows.iter().all(|r| !r.value.starts_with('⚠')));
        assert!(rows.iter().any(|r| r.value == format!("Payloads: {why}")));
        t.view = RitualView::Positions;
        let mut c = cx();
        i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
        let t = i.tab().unwrap_or_else(|| panic!("tab"));
        assert_eq!(t.attack, AttackState::Idle, "nothing started");
        assert_eq!(t.view, RitualView::Payloads, "shows why");
        assert_eq!(toasts(&mut c), [toast]);
    }
    // A new tab starts from the health already known.
    let mut i = Ritual::default();
    i.set_oast(OastHealth::Ok);
    i.open(HttpMessage::request(Vec::new()), None);
    assert_eq!(i.tab().map(|t| t.oracle.block.clone()), Some(None));
}

#[test]
fn an_unreachable_server_warns_but_does_not_block() {
    let mut i = oracle_tab(5);
    i.set_oast(OastHealth::Unreachable {
        since: SystemTime::UNIX_EPOCH,
        error: "timeout".to_owned(),
        client: true,
    });
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.view = RitualView::Payloads;
    let rows = t.rows();
    assert!(rows
        .iter()
        .any(|r| r.value == "⚠ Server unreachable · hits arrive once it is back"));
    assert!(t.config().is_ok());
    let c = t.config().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(c.oracle_note.as_deref(), Some("Ritual #1"));
}

// ---- correlation ----------------------------------------------------------------

/// The K6 acceptance case at state level: 5 requests, interactions for 2
/// of their payloads, and those rows show count and type.
#[test]
fn interactions_mark_their_rows_with_count_and_type() {
    let mut i = oracle_tab(5);
    feed(&mut i, (0..5).map(|n| result(n, n as u32)).collect(), 5);
    let mut c = cx();
    i.on_engine(&hit(1, 1, InteractionKind::Dns), &mut c);
    i.on_engine(&hit(2, 1, InteractionKind::Http), &mut c);
    i.on_engine(&hit(3, 4, InteractionKind::Dns), &mut c);
    // Someone else's payload: ignored.
    i.on_engine(&hit(4, 99, InteractionKind::Smtp), &mut c);
    // The same interaction again (a recount): not counted twice.
    i.on_engine(&hit(2, 1, InteractionKind::Http), &mut c);
    assert_eq!(
        labels(&i),
        [
            (1, String::new()),
            (2, "2 DNS HTTP".to_owned()),
            (3, String::new()),
            (4, String::new()),
            (5, "1 DNS".to_owned()),
        ]
    );
    // The filter keeps the rows with hits; the sort puts most first.
    i.handle(
        &Action::Ritual(RitualCmd::Filter(ResultFilter::Interactions)),
        &mut c,
    );
    assert_eq!(
        labels(&i).iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        [2, 5]
    );
    i.handle(&Action::Ritual(RitualCmd::FilterClear), &mut c);
    i.handle(
        &Action::Ritual(RitualCmd::SortBy(ResultColumn::Interactions)),
        &mut c,
    );
    assert_eq!(
        labels(&i)
            .iter()
            .map(|(n, _)| *n)
            .take(2)
            .collect::<Vec<_>>(),
        [2, 5]
    );
    // A hit after the attack ended still counts, and moves its row.
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.attack = AttackState::Ended {
        end: hexe_core::ritual::AttackEnd::Finished,
        progress: AttackProgress::default(),
    };
    i.on_engine(&hit(5, 3, InteractionKind::Smtp), &mut c);
    i.on_engine(&hit(6, 3, InteractionKind::Smtp), &mut c);
    i.on_engine(&hit(7, 3, InteractionKind::Dns), &mut c);
    assert_eq!(labels(&i)[0], (4, "3 DNS SMTP".to_owned()));
}

#[test]
fn a_hit_before_its_row_and_a_store_recount_count_once() {
    let mut i = oracle_tab(3);
    feed(&mut i, vec![result(0, 0)], 3);
    let mut c = cx();
    // Polled while request 2's response was still on its way.
    i.on_engine(&hit(10, 1, InteractionKind::Dns), &mut c);
    feed(&mut i, vec![result(1, 1), result(2, 2)], 3);
    assert_eq!(labels(&i)[1], (2, "1 DNS".to_owned()));
    // A recount (after a flood, or at the end) brings the missed ones and
    // never double counts.
    let t = i.tab().unwrap_or_else(|| panic!("tab"));
    assert_eq!(t.results.payload_ids().len(), 3);
    let generation = t.results.generation();
    i.recounts.insert(500, (1, generation));
    let recount = EngineNotice::OastHits {
        request: 500,
        result: Ok(vec![
            (
                pid(1),
                PayloadHit {
                    seq: OastSeq(10),
                    kind: InteractionKind::Dns,
                },
            ),
            (
                pid(2),
                PayloadHit {
                    seq: OastSeq(11),
                    kind: InteractionKind::Http,
                },
            ),
        ]),
    };
    i.on_engine(&recount, &mut c);
    // An answer nobody asked for changes nothing.
    i.on_engine(&recount, &mut c);
    assert_eq!(
        labels(&i),
        [
            (1, String::new()),
            (2, "1 DNS".to_owned()),
            (3, "1 HTTP".to_owned())
        ]
    );
    // A new attack forgets the old payloads.
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.results.clear();
    assert!(t.results.payload_ids().is_empty());
}

#[test]
fn a_row_jumps_to_its_interactions_by_key_menu_and_mouse() {
    let mut i = oracle_tab(3);
    feed(
        &mut i,
        (0..3).map(|n| result(n, n as u32 + 20)).collect(),
        3,
    );
    let mut c = cx();
    i.handle(
        &Action::Ritual(RitualCmd::Show(RitualView::Results)),
        &mut c,
    );
    // Nothing selected yet.
    i.handle(&Action::Ritual(RitualCmd::ShowInteractions), &mut c);
    assert_eq!(toasts(&mut c), ["Select a result first"]);
    // The mouse target selects the row it is on, then jumps.
    i.handle(&Action::Ritual(RitualCmd::ShowInteractionsAt(2)), &mut c);
    assert_eq!(i.tab().and_then(|t| t.results.selected()), Some(2));
    let jumped: Vec<PayloadId> = requests(&mut c)
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::ShowOastPayload(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(jumped, [pid(22)]);
    // The menu row is there for Oracle attacks only.
    let menu = i.results_menu();
    assert!(format!("{menu:?}").contains("Show Oracle interactions"));
    let mut plain = Ritual::default();
    plain.open(HttpMessage::request(Vec::new()), None);
    assert!(!format!("{:?}", plain.results_menu()).contains("Oracle"));
    // A row without an Oracle payload says so.
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    let mut r = result(3, 0);
    r.oracle.clear();
    t.results.push(r);
    t.results.select(3, 10);
    i.handle(&Action::Ritual(RitualCmd::ShowInteractions), &mut c);
    assert_eq!(toasts(&mut c), ["No Oracle payload in this result"]);
}

// ---- rendering ------------------------------------------------------------------

/// A finished 5-request Oracle attack with hits on rows 2 and 5.
fn finished() -> Ritual {
    let mut i = oracle_tab(5);
    i.set_oast(OastHealth::Ok);
    feed(&mut i, (0..5).map(|n| result(n, n as u32)).collect(), 5);
    let mut c = cx();
    i.on_engine(&hit(1, 1, InteractionKind::Dns), &mut c);
    i.on_engine(&hit(2, 1, InteractionKind::Http), &mut c);
    i.on_engine(&hit(3, 4, InteractionKind::Dns), &mut c);
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.attack = AttackState::Ended {
        end: hexe_core::ritual::AttackEnd::Finished,
        progress: AttackProgress {
            total: 5,
            done: 5,
            ..AttackProgress::default()
        },
    };
    i
}

/// The status bar line of `app`.
fn status_bar(app: &App) -> String {
    app.screen().lines().last().unwrap_or_default().to_owned()
}

#[test]
fn results_show_the_interactions_column_and_the_picks() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.install(Box::new(finished()));
        app.act(Action::SelectTab(TabId(3)));
        app.act(Action::Ritual(RitualCmd::Show(RitualView::Results)));
        app.keys("down");
        // Row 1 (no hits) keeps the usual hints.
        assert!(
            !status_bar(&app).contains("interactions"),
            "{}",
            status_bar(&app)
        );
        // Row 2 has hits: `i interactions` leads (K6 review request 1).
        app.keys("down");
        let screen = app.screen();
        assert!(screen.contains("Interactions"), "{screen}");
        assert!(screen.contains("2 DNS HTTP"), "{screen}");
        if w > 80 {
            assert!(screen.contains("Oracle interactions"), "{screen}");
        }
        // `▸`, the (empty) Scry mark cell, then the row number (QC3).
        assert!(screen.contains("▸  2"), "{screen}");
        // Lens (QA-2757): the pane's hints before `F8 mode`; at 80 cells
        // `^G go to` gives way first (ST0 ruling), so `s sort` fits too
        // (`^R recast` needs 12 cells more).
        let bar = status_bar(&app);
        let want = if w > 80 {
            "i interactions · s sort · ^R recast"
        } else {
            "i interactions · s sort"
        };
        assert!(bar.contains(want), "{bar}");
        assert!(w > 80 || !bar.contains("^G go to"), "{bar}");
        assert!(bar.contains("^P palette"), "{bar}");
        // The payload cell keeps the tail: rows differ (request 2).
        for n in 1..=5 {
            assert!(screen.contains(&format!("{}.oast.test", n)), "{screen}");
        }
        assert!(w > 80 || screen.contains("…"), "{screen}");
        assert!(
            w > 80 || !screen.contains("aaaaaaaaaaaaaaaaaaaa"),
            "{screen}"
        );
        assert_screen!(app, "ritual_oracle_results");
        // A click on a count opens the Oracle tab on that payload.
        let (x, y) = app.find_text("2 DNS HTTP");
        app.click(x, y);
        assert_eq!(app.active(), ToolId::Oast);
    }
}

/// K6 review request 4: a three-kind label renders whole at 80×24.
#[test]
fn a_three_kind_interaction_label_fits_at_80_columns() {
    let mut i = finished();
    i.on_engine(&hit(4, 1, InteractionKind::Smtp), &mut cx());
    let mut app = App::sized(80, 24);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Results)));
    let screen = app.screen();
    assert!(screen.contains("3 DNS HTTP SMTP"), "{screen}");
    assert_eq!(render::INTERACTIONS_W, 16);
}

/// K6 review request 2 (unit): the left cut keeps the distinguishing
/// tail; other attacks keep the right cut.
#[test]
fn the_payload_cell_is_cut_from_the_left_in_oracle_attacks() {
    let r = result(36, 7);
    let tail = results::payloads_tail_text(&r, 16);
    assert_eq!(tail, "…k6737.oast.test");
    assert_eq!(crate::ui::width(&tail), 16);
    assert_eq!(results::payloads_tail_text(&r, 80), shown(7, 36));
    let head = results::payloads_text(&r, 16);
    assert!(head.starts_with("aaaa"), "{head}");
}

/// K6 review request 3: the off / starting / stopped (and QA-110 no
/// client) next step uses the live `Alt+Shift+C`, and the refusal toasts
/// stay within 48 cells with it filled in.
#[test]
fn the_off_states_name_the_next_step_and_toast_within_48_cells() {
    for (health, line, toast) in [
        (
            OastHealth::Off,
            "Alt+Shift+C shows how to turn it on",
            "Oracle is off · Alt+Shift+C shows how",
        ),
        (
            OastHealth::Starting,
            "Alt+Shift+C · answer the privacy notice there",
            "Oracle not ready · answer its notice",
        ),
        (
            OastHealth::Stopped {
                reason: "disabled".to_owned(),
                new_client: false,
            },
            "Alt+Shift+C shows why",
            "Oracle stopped · Alt+Shift+C shows why",
        ),
        (
            OastHealth::Unreachable {
                since: SystemTime::UNIX_EPOCH,
                error: "refused".to_owned(),
                client: false,
            },
            "Start works once the server answers",
            "Oracle not ready · server unreachable",
        ),
    ] {
        let mut i = oracle_tab(5);
        i.set_oast(OastHealth::Ok);
        i.set_oast(health);
        let mut app = App::sized(80, 24);
        app.install(Box::new(i));
        app.act(Action::SelectTab(TabId(3)));
        app.act(Action::Ritual(RitualCmd::Show(RitualView::Payloads)));
        let screen = app.screen();
        assert!(screen.contains(line), "{screen}");
        app.act(Action::Ritual(RitualCmd::Start));
        assert_eq!(app.toast(), toast);
        assert!(crate::ui::width(toast) <= 48, "{toast}");
    }
}

/// QA-110: with a registered client an unreachable server only warns, and
/// the warning fits the value column at 80×24 (fold 7).
#[test]
fn the_unreachable_warning_fits_at_80_columns() {
    let mut i = oracle_tab(5);
    i.set_oast(OastHealth::Unreachable {
        since: SystemTime::UNIX_EPOCH,
        error: "timeout".to_owned(),
        client: true,
    });
    let mut app = App::sized(80, 24);
    app.install(Box::new(i));
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Payloads)));
    let screen = app.screen();
    assert!(
        screen.contains("⚠ Server unreachable · hits arrive once it is back"),
        "{screen}"
    );
    assert!(!screen.contains("✗"), "{screen}");
    assert_screen!(app, "ritual_oracle_payloads_unreachable");
}

/// QA-112: Count 0 is a problem like an empty list; an absurd count is
/// refused at the field, with the ceiling named.
#[test]
fn qa_oracle_count_must_be_between_1_and_the_ceiling() {
    let mut i = oracle_tab(0);
    i.set_oast(OastHealth::Ok);
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.view = RitualView::Payloads;
    assert!(t
        .rows()
        .iter()
        .any(|r| r.value == "Payloads: Count must be at least 1"));
    assert_eq!(
        t.config().err().as_deref(),
        Some("Set 1: Count must be at least 1")
    );
    let mut f = t.form();
    assert_eq!(
        f.commit(Field::OracleCount, "4294967296"),
        Err("At most 1,000,000 · each records a payload".to_owned())
    );
    assert_eq!(f.setup.sets[0].oracle_count, 0, "unchanged");
    assert!(f.commit(Field::OracleCount, "1000000").is_ok());
    assert!(t.config().is_ok());
    // Start refuses a zero count and shows Payloads.
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.setup.sets[0].oracle_count = 0;
    t.view = RitualView::Positions;
    let mut c = cx();
    i.handle(&Action::Ritual(RitualCmd::Start), &mut c);
    assert_eq!(toasts(&mut c), ["Count must be at least 1"]);
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    assert_eq!(t.view, RitualView::Payloads);
    // Null payloads: the same rule.
    t.setup.sets[0].kind = SetKind::Null;
    t.setup.sets[0].nulls = 0;
    assert_eq!(
        t.config().err().as_deref(),
        Some("Set 1: Count must be at least 1")
    );
}

/// Fold 5: with two Oracle sets the jump prefers the payload that
/// has hits, and the menu has a row per set.
#[test]
fn two_oracle_sets_jump_to_the_payload_with_hits() {
    // Paired over `abc` and `HTTP`, an Oracle set for each.
    let mut i = Ritual::default();
    let a = RAW.find("abc").unwrap_or(0);
    let b = RAW.find("HTTP").unwrap_or(0);
    let req = AppRequest::SendToRitual {
        request: HttpMessage::request(RAW.as_bytes().to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
        positions: [a..a + 3, b..b + 4].into_iter().collect(),
    };
    assert!(i.receive(&req, &mut cx()));
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.setup.attack_type = hexe_core::ritual::AttackType::Paired;
    let mut set = t.setup.sets[0].clone();
    set.kind = SetKind::Oracle;
    set.oracle_count = 1;
    t.setup.sets = vec![set.clone(), set];
    assert_eq!(t.setup.used_sets(t.points.len()).len(), 2);
    let mut r = result(0, 30);
    r.oracle.push(pid(31));
    r.payloads.push(shown(31, 0).into_bytes());
    feed(&mut i, vec![r], 1);
    let mut c = cx();
    i.on_engine(&hit(1, 31, InteractionKind::Dns), &mut c);
    i.handle(
        &Action::Ritual(RitualCmd::Show(RitualView::Results)),
        &mut c,
    );
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.results.select(0, 10);
    i.handle(&Action::Ritual(RitualCmd::ShowInteractions), &mut c);
    let jumped: Vec<PayloadId> = requests(&mut c)
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::ShowOastPayload(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(jumped, [pid(31)], "the one with hits");
    let menu = format!("{:?}", i.results_menu());
    assert!(menu.contains("Show Oracle interactions · set 1"), "{menu}");
    assert!(menu.contains("Show Oracle interactions · set 2"), "{menu}");
    i.handle(&Action::Ritual(RitualCmd::ShowInteractionsOf(0)), &mut c);
    i.handle(&Action::Ritual(RitualCmd::ShowInteractionsOf(1)), &mut c);
    i.handle(&Action::Ritual(RitualCmd::ShowInteractionsOf(2)), &mut c);
    let all: Vec<String> = c
        .take_requests()
        .into_iter()
        .map(|r| match r {
            AppRequest::ShowOastPayload(id) => id.as_str().to_owned(),
            AppRequest::Toast(t, _) => t,
            _ => String::new(),
        })
        .collect();
    assert_eq!(
        all,
        [
            pid(30).as_str().to_owned(),
            pid(31).as_str().to_owned(),
            "No Oracle payload in this result".to_owned()
        ]
    );
}

#[test]
fn the_payloads_view_shows_the_type_and_why_it_is_off() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.install(Box::new(oracle_tab(5)));
        app.act(Action::SelectTab(TabId(3)));
        app.act(Action::Ritual(RitualCmd::Show(RitualView::Payloads)));
        let screen = app.screen();
        assert!(screen.contains("Oracle payloads"), "{screen}");
        assert!(screen.contains("✗ Oracle is off"), "{screen}");
        assert_screen!(app, "ritual_oracle_payloads_off");
    }
}

// ---- the real engine --------------------------------------------------------------

fn memory(backend: &MemoryBackend) -> OastOptions {
    OastOptions {
        backend: OastBackendChoice::Custom(Arc::new(backend.clone())),
        poll: PollerConfig {
            interval: Duration::from_secs(3600),
            max_backoff: Duration::from_secs(3600),
        },
        consent: None,
    }
}

/// End to end: an attack of 5 Oracle payloads against a loopback
/// echo origin, interactions injected for 2 of them through the
/// in-memory backend, the rows show the counts, `i` opens the Oracle
/// tab filtered to the selected row's payload.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_attack_of_five_correlates_two_payloads_through_the_engine() {
    let backend = MemoryBackend::new(Some(ServerLocation::new("oast.test")));
    let opts = memory(&backend);
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.oracle = Some(opts);
    })
    .await;
    rig.wait_for("oracle ready", |n| {
        matches!(n, EngineNotice::OastStatus(OastHealth::Ok))
    })
    .await;
    let origin = echo_origin().await;
    let mut i = oracle_tab(5);
    if let Some(t) = i.tab_mut() {
        t.target = Some(Target::new(Scheme::Http, "127.0.0.1", origin.port()));
    }
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    app.attach(&rig);
    app.notice(EngineNotice::OastStatus(OastHealth::Ok));
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Payloads)));
    let screen = app.screen();
    assert!(screen.contains("‹ Oracle payloads ›"), "{screen}");
    assert!(screen.contains("5 requests"), "{screen}");
    app.keys("f4");
    app.wait_for_screen(&mut rig, "Attack a host out of scope?")
        .await;
    app.tick(u64::try_from(SCOPE_GRACE.as_millis()).unwrap_or(1_000) + 10);
    app.keys("tab enter");
    app.wait_for_screen(&mut rig, "✓ 5 of 5").await;
    assert!(app.screen().contains("Interactions"), "{}", app.screen());

    // The payloads as recorded, each noted with the row it went to.
    let h = rig.engine.handle();
    let mut by_request = std::collections::HashMap::new();
    for _ in 0..crate::testkit::engine::polls(20) {
        let req = h.oast_payloads(0, 0);
        let n = rig
            .wait_for(
                "payloads",
                |n| matches!(n, EngineNotice::OastPayloads { request, .. } if *request == req),
            )
            .await;
        if let EngineNotice::OastPayloads {
            result: Ok(list), ..
        } = n
        {
            by_request = list
                .into_iter()
                .filter_map(|p| Some((p.record.note.clone()?, p.record.payload)))
                .collect();
        }
        if by_request.len() == 5 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let row = |n: u32| {
        by_request
            .get(&format!("Ritual #1 · request {n}"))
            .cloned()
            .unwrap_or_else(|| panic!("{by_request:?}"))
    };
    let (two, four) = (row(2), row(4));
    assert_eq!(
        two.custom_data(),
        Some("2"),
        "request number as custom data"
    );
    // The payload cell keeps the tail, which tells rows apart (`ritual.md`
    // §8.1); QC3's W / L / Δ / ◆ columns leave it ~38 cells at 120.
    let shown = two.to_string();
    let tail = shown
        .get(shown.len().saturating_sub(30)..)
        .unwrap_or(&shown);
    assert!(app.screen().contains(tail), "{}", app.screen());

    // The target calls back for requests 2 and 4.
    backend.simulate(&two, InteractionKind::Dns);
    backend.simulate(&two, InteractionKind::Http);
    backend.simulate(&four, InteractionKind::Dns);
    h.oast_poll_now();
    app.wait_for_screen(&mut rig, "2 DNS HTTP").await;
    app.wait_for_screen(&mut rig, "1 DNS").await;
    let screen = app.screen();
    assert_eq!(
        screen.matches(" DNS").count(),
        2,
        "two rows have hits: {screen}"
    );

    // `i` on row 2 opens the Oracle tab filtered to its payload (row 0,
    // at the top, is the baseline: QC3).
    app.keys("home down down i");
    assert_eq!(app.active(), ToolId::Oast);
    app.wait_for_screen(&mut rig, "one token").await;
    app.wait_for_screen(&mut rig, "1 of ").await;
    // The hit stands beside the request that carried the payload.
    app.wait_for_screen(&mut rig, "Planted · #").await;
    app.wait_for_screen(&mut rig, "Ritual ·").await;
    app.wait_for_screen(&mut rig, "Host: a.test").await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// "Open Oracle" on a scan issue: the scan's payload and its hit are shown,
/// though Signals does not list scan payloads by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scans_payload_is_shown_when_it_is_asked_for() {
    let backend = MemoryBackend::new(Some(ServerLocation::new("oast.test")));
    let opts = memory(&backend);
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.oracle = Some(opts);
    })
    .await;
    rig.wait_for("oracle ready", |n| {
        matches!(n, EngineNotice::OastStatus(OastHealth::Ok))
    })
    .await;
    let h = rig.engine.handle();
    let note = "Scan 1 · ssrf · url · payload 1".to_owned();
    let p = h
        .oast_generate_payload_noted(None, Some(note))
        .unwrap_or_else(|e| panic!("{e}"));
    backend.simulate(&p, InteractionKind::Dns);
    h.oast_poll_now();
    rig.wait_for("the hit", |n| matches!(n, EngineNotice::OastInteraction(_)))
        .await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.notice(EngineNotice::OastStatus(OastHealth::Ok));
    app.request(AppRequest::ShowOastPayload(p.id().clone()));
    assert_eq!(app.active(), ToolId::Oast);
    app.wait_for_screen(&mut rig, "192.0.2.10").await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The engine refuses an Oracle attack while the privacy notice is
/// unanswered, before anything is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_engine_refuses_oracle_attacks_without_consent() {
    let backend = MemoryBackend::new(Some(ServerLocation::new("oast.test")));
    let mut opts = memory(&backend);
    opts.consent = Some("oast.test".to_owned());
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.oracle = Some(opts);
    })
    .await;
    rig.wait_for("consent asked", |n| {
        matches!(n, EngineNotice::OastConsent { .. })
    })
    .await;
    let origin = counting_origin_port().await;
    let mut i = oracle_tab(5);
    // Pretend the UI thought it was fine: the engine still refuses.
    i.set_oast(OastHealth::Ok);
    let config = i
        .tab()
        .map(|t| t.config())
        .unwrap_or_else(|| panic!("tab"))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut config = config;
    config.target = Target::new(Scheme::Http, "127.0.0.1", origin.0);
    let id = rig.engine.handle().ritual_start(config);
    let n = rig
        .wait_for("rejected", |n| {
            matches!(n, EngineNotice::Ritual { attack, update: RitualUpdate::Rejected(_), .. } if *attack == id)
        })
        .await;
    match n {
        EngineNotice::Ritual {
            update: RitualUpdate::Rejected(why),
            ..
        } => assert_eq!(why, "Oracle is starting · or waiting for your consent"),
        other => panic!("{other:?}"),
    }
    assert_eq!(origin.1.load(std::sync::atomic::Ordering::SeqCst), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A loopback listener that only counts connections.
async fn counting_origin_port() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n2 = n.clone();
    tokio::spawn(async move {
        while let Ok((_s, _)) = listener.accept().await {
            n2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    (port, n)
}

/// QA K6: the early buffer is bounded and indexed; once the attack ends it
/// stops buffering hits for payloads that will never get a row (another
/// tab's, Recast's, rows past the table's cap).
#[test]
fn the_early_buffer_drops_the_oldest_and_stops_when_the_attack_ends() {
    let mut i = oracle_tab(3);
    feed(&mut i, vec![result(0, 0)], 3);
    let mut c = cx();
    // Request 2's first hit, then a flood of unrelated hits, then request
    // 3's hit: the first falls out, the last stays.
    i.on_engine(&hit(1, 1, InteractionKind::Dns), &mut c);
    for n in 0..MAX_EARLY_HITS as u32 {
        i.on_engine(
            &hit(100 + i64::from(n), 1000 + n, InteractionKind::Dns),
            &mut c,
        );
    }
    i.on_engine(&hit(9_000, 2, InteractionKind::Http), &mut c);
    // The same hit again (live and recount) is buffered once.
    i.on_engine(&hit(9_000, 2, InteractionKind::Http), &mut c);
    let t = i.tab().unwrap_or_else(|| panic!("tab"));
    assert_eq!(t.results.early_len(), MAX_EARLY_HITS);
    feed(&mut i, vec![result(1, 1), result(2, 2)], 3);
    assert_eq!(
        labels(&i),
        [
            (1, String::new()),
            (2, String::new()),
            (3, "1 HTTP".to_owned())
        ]
    );
    let t = i.tab().unwrap_or_else(|| panic!("tab"));
    assert_eq!(t.results.early_len(), MAX_EARLY_HITS - 1);
    // The attack ends: the buffer empties and stays empty; hits for the
    // rows still count live.
    let end = EngineNotice::ritual(
        77,
        RitualUpdate::Ended {
            end: AttackEnd::Finished,
            progress: AttackProgress::default(),
        },
    );
    i.on_engine(&end, &mut c);
    i.on_engine(&hit(9_001, 4242, InteractionKind::Dns), &mut c);
    i.on_engine(&hit(9_002, 0, InteractionKind::Smtp), &mut c);
    let t = i.tab().unwrap_or_else(|| panic!("tab"));
    assert_eq!(t.results.early_len(), 0);
    assert_eq!(labels(&i)[0], (1, "1 SMTP".to_owned()));
}

/// QA K6: a recount answered after the tab started a new attack belongs to
/// the old one and is ignored; a flood while a recount is out waits for it
/// instead of stacking another full recount.
#[test]
fn recounts_of_an_earlier_attack_are_ignored_and_floods_coalesce() {
    let mut i = oracle_tab(3);
    feed(&mut i, vec![result(0, 0), result(1, 1)], 3);
    let mut c = cx();
    let old = i
        .tab()
        .unwrap_or_else(|| panic!("tab"))
        .results
        .generation();
    i.recounts.insert(600, (1, old));
    // A flood while that recount is out: queued, not re-sent.
    i.on_engine(&EngineNotice::OastResync { missed: 3 }, &mut c);
    assert_eq!(i.recounts.len(), 1);
    assert!(i.recount_again.contains(&1));
    // The tab starts a new attack, reusing payload 0 by chance.
    let t = i.tab_mut().unwrap_or_else(|| panic!("tab"));
    t.results.clear();
    feed(&mut i, vec![result(0, 0)], 3);
    let answer = EngineNotice::OastHits {
        request: 600,
        result: Ok(vec![(
            pid(0),
            PayloadHit {
                seq: OastSeq(5),
                kind: InteractionKind::Dns,
            },
        )]),
    };
    i.on_engine(&answer, &mut c);
    assert_eq!(labels(&i), [(1, String::new())]);
    assert!(i.recounts.is_empty());
    assert!(!i.recount_again.contains(&1), "the queued recount ran");
}
