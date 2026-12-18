//! WebSockets history view tests (B5): the mirror against a fake engine,
//! plus rendering snapshots.

use std::cell::RefCell;
use std::time::{Duration, UNIX_EPOCH};

use bytes::Bytes;
use hexe_core::history::{HistoryId, WsKinds, WsMessageId, WsQuery, WsRecord, WsSummary};
use hexe_core::websocket::{Opcode, WsDirection};

use super::actions::InterceptCmd;
use super::websockets::{WsApi, WsView, MESSAGE, ROW_LIMIT, TABLE};
use super::*;
use crate::app::AppState;
use crate::engine::EngineNotice;
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::tools::tab::TabId;

#[derive(Debug, Default)]
struct Fake {
    next: RefCell<RequestId>,
    queries: RefCell<Vec<(RequestId, WsQuery)>>,
    loads: RefCell<Vec<(RequestId, WsMessageId)>>,
}

impl Fake {
    fn id(&self) -> RequestId {
        let mut n = self.next.borrow_mut();
        *n += 1;
        *n
    }

    fn last_query(&self) -> (RequestId, WsQuery) {
        self.queries.borrow().last().cloned().expect("no query")
    }
}

impl WsApi for Fake {
    fn query(&self, query: WsQuery) -> RequestId {
        let id = self.id();
        self.queries.borrow_mut().push((id, query));
        id
    }

    fn load(&self, ws: WsMessageId) -> RequestId {
        let id = self.id();
        self.loads.borrow_mut().push((id, ws));
        id
    }
}

fn msg(id: i64) -> WsSummary {
    let direction = if id % 2 == 1 {
        WsDirection::ToServer
    } else {
        WsDirection::ToClient
    };
    let opcode = match id % 7 {
        0 => Opcode::Ping,
        3 => Opcode::Binary,
        _ => Opcode::Text,
    };
    WsSummary {
        id: WsMessageId(id),
        entry: HistoryId(3 + id / 10),
        seq: u64::try_from(id).unwrap_or(0),
        direction,
        time: UNIX_EPOCH + Duration::from_secs(1_700_000_000 + u64::try_from(id).unwrap_or(0)),
        opcode,
        length: 20 + u64::try_from(id).unwrap_or(0),
        wire_len: 20,
        url: "wss://chat.example.com/socket?room=1".into(),
        compressed: id == 4,
        decoded: id == 4,
        truncated: false,
        edited: id == 5,
        dropped: id == 6,
        note: (id == 7).then(|| "unmasked client frame".to_owned()),
    }
}

/// Answers the last query with `rows` (newest first, as the store does).
fn answer(v: &mut WsView, fake: &Fake, rows: &[WsSummary]) {
    let (request, q) = fake.last_query();
    let mut matching: Vec<WsSummary> = rows
        .iter()
        .filter(|r| q.direction.is_none_or(|d| d == r.direction))
        .filter(|r| match q.kinds {
            WsKinds::All => true,
            WsKinds::Data => !r.opcode.is_control(),
            WsKinds::Control => r.opcode.is_control(),
        })
        .cloned()
        .collect();
    matching.reverse();
    v.on_notice(
        &EngineNotice::WsPage {
            request,
            result: Ok(matching),
        },
        Some(fake),
    );
}

fn record(s: &WsSummary, payload: &[u8]) -> Box<WsRecord> {
    Box::new(WsRecord {
        summary: s.clone(),
        raw: Bytes::new(),
        payload: Bytes::copy_from_slice(payload),
        original: s.edited.then(|| Bytes::from_static(b"original")),
    })
}

fn rows(n: i64) -> Vec<WsSummary> {
    (1..=n).map(msg).collect()
}

#[test]
fn mirrors_follows_filters_and_loads() {
    let fake = Fake::default();
    let mut v = WsView::default();
    let mut cx = ToolCx::default();
    v.sync(Some(&fake));
    assert_eq!(fake.queries.borrow().len(), 1);
    v.sync(Some(&fake));
    assert_eq!(fake.queries.borrow().len(), 1, "sync queries once");
    let all = rows(12);
    answer(&mut v, &fake, &all);
    assert_eq!(v.rows().len(), 12);
    assert_eq!(v.rows()[0].id, WsMessageId(1), "oldest first");

    // A new matching message is appended.
    v.on_notice(&EngineNotice::WsAdded(Box::new(msg(13))), Some(&fake));
    assert_eq!(v.rows().last().map(|r| r.id), Some(WsMessageId(13)));

    // Selecting loads the record.
    assert!(v.handle(&Action::ScrollBottom, Some(&fake), &mut cx));
    let (rid, wid) = *fake.loads.borrow().last().expect("load");
    assert_eq!(wid, WsMessageId(13));
    v.on_notice(
        &EngineNotice::WsRecord {
            request: rid,
            result: Ok(Some(record(&msg(13), b"{\"hello\":1}"))),
        },
        Some(&fake),
    );
    assert!(v.editor().is_some());

    // Direction filter: a new query; non-matching arrivals are skipped.
    v.command(InterceptCmd::WsDirection, Some(&fake), &mut cx);
    let (_, q) = fake.last_query();
    assert_eq!(q.direction, Some(WsDirection::ToServer));
    answer(&mut v, &fake, &all);
    assert!(v
        .rows()
        .iter()
        .all(|r| r.direction == WsDirection::ToServer));
    let before = v.rows().len();
    v.on_notice(&EngineNotice::WsAdded(Box::new(msg(14))), Some(&fake));
    assert_eq!(v.rows().len(), before, "to-client row filtered out");

    // A text filter cannot be judged locally: arrivals re-query.
    v.command(InterceptCmd::WsClearFilters, Some(&fake), &mut cx);
    answer(&mut v, &fake, &all);
    assert!(v.handle(&Action::Search, Some(&fake), &mut cx));
    for c in "hello".chars() {
        v.handle(
            &Action::Key(KeyChord::new(Mods::NONE, Key::Char(c))),
            Some(&fake),
            &mut cx,
        );
    }
    let n = fake.queries.borrow().len();
    v.handle(&Action::Confirm, Some(&fake), &mut cx);
    assert_eq!(fake.queries.borrow().len(), n + 1, "Enter queries now");
    let (_, q) = fake.last_query();
    assert_eq!(q.text.as_deref(), Some("hello"));
    answer(&mut v, &fake, &all);
    let n = fake.queries.borrow().len();
    v.on_notice(&EngineNotice::WsAdded(Box::new(msg(15))), Some(&fake));
    assert_eq!(fake.queries.borrow().len(), n + 1);
}

#[test]
fn row_limit_drops_the_oldest() {
    let fake = Fake::default();
    let mut v = WsView::default();
    v.sync(Some(&fake));
    answer(&mut v, &fake, &[]);
    for i in 1..=i64::try_from(ROW_LIMIT).unwrap_or(0) + 3 {
        v.on_notice(&EngineNotice::WsAdded(Box::new(msg(i))), Some(&fake));
    }
    assert_eq!(v.rows().len(), ROW_LIMIT);
    assert_eq!(v.rows()[0].id, WsMessageId(4));
}

/// Regression (QA-121): notices and query pages travel on separate paths,
/// so during a flood a page could land after notices for rows newer than
/// its snapshot. Replacing the mirror with the page lost those rows: the
/// view showed a contiguous gap with no marker.
#[test]
fn rows_announced_while_a_query_is_in_flight_survive_its_page() {
    let fake = Fake::default();
    let mut v = WsView::default();
    v.sync(Some(&fake));
    answer(&mut v, &fake, &rows(10));
    // Lost notices: the view re-queries; the store has rows 1..=20 then.
    v.on_notice(&EngineNotice::Resync(Default::default()), Some(&fake));
    let queries = fake.queries.borrow().len();
    assert_eq!(queries, 2);
    // Rows 21..=25 are announced before the page (snapshot 1..=20) lands.
    for i in 21..=25 {
        v.on_notice(&EngineNotice::WsAdded(Box::new(msg(i))), Some(&fake));
    }
    answer(&mut v, &fake, &rows(20));
    v.on_notice(&EngineNotice::WsAdded(Box::new(msg(26))), Some(&fake));
    let ids: Vec<i64> = v.rows().iter().map(|r| r.id.0).collect();
    assert_eq!(ids, (1..=26).collect::<Vec<_>>(), "no gap");

    // Still bounded by the row limit, and a page that already holds the
    // announced rows does not duplicate them.
    let limit = i64::try_from(ROW_LIMIT).unwrap_or(0);
    v.on_notice(&EngineNotice::Resync(Default::default()), Some(&fake));
    for i in 27..=limit + 10 {
        v.on_notice(&EngineNotice::WsAdded(Box::new(msg(i))), Some(&fake));
    }
    answer(&mut v, &fake, &rows(limit + 5));
    let ids: Vec<i64> = v.rows().iter().map(|r| r.id.0).collect();
    assert_eq!(ids, (11..=limit + 10).collect::<Vec<_>>());
}

#[test]
fn clicks_select_and_focus() {
    let fake = Fake::default();
    let mut v = WsView::default();
    let mut cx = ToolCx::default();
    v.sync(Some(&fake));
    answer(&mut v, &fake, &rows(5));
    let at = |target| crate::action::MouseAt {
        column: 3,
        row: 3,
        target: Some(target),
        mods: Mods::NONE,
    };
    let row = HitTarget::Row {
        tool: TabId(0),
        pane: TABLE,
        row: 2,
    };
    assert!(v.handle(&Action::DoubleClick(at(row)), Some(&fake), &mut cx));
    assert_eq!(v.selected_index(), Some(2));
    assert_eq!(v.panes().focus(), MESSAGE);
    v.command(InterceptCmd::WsHex, Some(&fake), &mut cx);
    assert!(v.hex());
}

// ---- rendering ----------------------------------------------------------------

fn state_with(p: Proxy) -> AppState {
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    s.tools[ToolId::Proxy.index()] = Box::new(p);
    s
}

/// A Proxy showing twelve messages, the fifth (edited) selected and loaded.
fn shown() -> Proxy {
    let fake = Fake::default();
    let mut p = Proxy {
        view: View::WebSockets,
        ..Proxy::default()
    };
    let mut cx = ToolCx::default();
    p.ws.sync(Some(&fake));
    answer(&mut p.ws, &fake, &rows(12));
    p.ws.handle(&Action::ScrollTop, Some(&fake), &mut cx);
    for _ in 0..4 {
        p.ws.handle(&Action::ScrollDown, Some(&fake), &mut cx);
    }
    let (rid, _) = *fake.loads.borrow().last().expect("load");
    p.ws.on_notice(
        &EngineNotice::WsRecord {
            request: rid,
            result: Ok(Some(record(
                &msg(5),
                b"{\"type\":\"chat\",\"text\":\"hi there\"}",
            ))),
        },
        Some(&fake),
    );
    p
}

/// E6: an app state with the WebSockets view showing a loaded message.
pub(crate) fn shown_state() -> AppState {
    state_with(shown())
}

/// The Sockets line under the lens (row 1, the context line).
fn sockets_line(app: &App) -> String {
    app.screen()
        .lines()
        .find(|l| l.contains("Traffic ▾"))
        .unwrap_or_default()
        .to_owned()
}

/// QA-2753: under the lens the list takes the body; Enter opens the
/// selected message under it (the count is on the context line).
#[test]
fn websockets_view_snapshots() {
    let mut app = App::with_state(state_with(shown()), 120, 40);
    app.settle();
    assert!(
        sockets_line(&app).contains("12 messages"),
        "{}",
        app.screen()
    );
    app.keys("enter").settle();
    let screen = app.screen();
    assert!(screen.contains("→ server"), "{screen}");
    assert!(screen.contains("\"text\":\"hi there\""), "{screen}");
    assert!(screen.contains("edited · original 8 B"), "{screen}");
    insta::assert_snapshot!("websockets_120x40", screen);

    app.resize(80, 24).settle();
    insta::assert_snapshot!("websockets_80x24", app.screen());

    // B5 UX (`websockets.md` §7 #4): the smallest and a large terminal,
    // and the flag colours at 16 colours.
    app.resize(60, 16).settle();
    insta::assert_snapshot!("websockets_60x16", app.screen());
    app.resize(200, 60).settle();
    insta::assert_snapshot!("websockets_200x60", app.screen());
    app.resize(80, 24).settle();
    insta::assert_snapshot!(
        "websockets_80x24_c16",
        app.styled_at(crate::theme::Depth::C16)
    );
}

/// B5 UX (`websockets.md` §7 #3): `alt+t` switches text / hex from both
/// panes (the viewer is a read-only editor, so bare `b` stays a typing key
/// there); the viewer's hint names it. Lens (QA-2753): Enter opens the
/// message, Esc goes back to the list with the message kept open.
#[test]
fn alt_t_toggles_hex_from_table_and_viewer() {
    let mut app = App::with_state(state_with(shown()), 120, 40);
    app.settle();
    let hex_on = |app: &App| app.screen().contains("00000000");
    app.keys("enter").settle();
    assert!(app.screen().contains("hi there"), "{}", app.screen());
    assert!(!hex_on(&app), "{}", app.screen());
    app.keys("esc").settle();
    assert_eq!(app.chain()[0], Context::List, "Esc: back to the list");
    assert!(
        app.screen().contains("hi there"),
        "still open: {}",
        app.screen()
    );
    app.keys("alt+t").settle();
    assert!(hex_on(&app), "table alt+t: {}", app.screen());
    app.keys("tab").settle();
    assert_eq!(
        app.chain(),
        vec![Context::Editor, Context::WsMessage, Context::Proxy]
    );
    assert!(app.screen().contains("M-T hex"), "{}", app.screen());
    app.keys("alt+t").settle();
    assert!(!hex_on(&app), "viewer alt+t: {}", app.screen());
    // Bare `b` in the viewer does not toggle.
    app.keys("b").settle();
    assert!(!hex_on(&app), "viewer b: {}", app.screen());
}

#[test]
fn websockets_empty_state_snapshot() {
    let fake = Fake::default();
    let mut p = Proxy {
        view: View::WebSockets,
        ..Proxy::default()
    };
    p.ws.sync(Some(&fake));
    answer(&mut p.ws, &fake, &[]);
    let mut app = App::with_state(state_with(p), 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("No WebSocket messages yet"), "{screen}");
    insta::assert_snapshot!("websockets_empty_80x24", screen);
}

#[test]
fn chips_and_sub_tab_are_buttons() {
    let mut app = App::with_state(state_with(shown()), 120, 40);
    app.settle();
    let hits = app.hits();
    let mut found = Vec::new();
    for y in 0..40 {
        for x in 0..120 {
            if let Some(HitTarget::Button(a)) = hits.hit(x, y) {
                if let Action::Intercept(c) = **a {
                    if !found.contains(&c) {
                        found.push(c);
                    }
                }
            }
        }
    }
    for want in [
        InterceptCmd::ShowWebSockets,
        InterceptCmd::WsDirection,
        InterceptCmd::WsKind,
        InterceptCmd::WsEditedOnly,
        InterceptCmd::WsHex,
    ] {
        assert!(found.contains(&want), "{want:?} not clickable: {found:?}");
    }
}

#[test]
fn ws_view_keys_reach_the_view() {
    // `t` (websockets.direction) in the table cycles the direction chip:
    // it turns on and `clear` joins it on the context line.
    let mut app = App::with_state(state_with(shown()), 120, 40);
    app.settle();
    assert!(!sockets_line(&app).contains("clear"), "{}", app.screen());
    app.keys("t").settle();
    let line = sockets_line(&app);
    assert!(
        line.contains("● ") && line.contains("clear"),
        "{}",
        app.screen()
    );
    assert!(line.contains("12 messages"), "{}", app.screen());
    app.keys("x").settle();
    let line = sockets_line(&app);
    assert!(
        !line.contains("clear") && !line.contains("● "),
        "{}",
        app.screen()
    );
}

/// QA-2753: a double-click opens a message the way Enter does, and the
/// open message stays the one shown while new traffic arrives.
#[test]
fn a_double_click_opens_a_message_that_new_traffic_leaves_alone() {
    let mut app = App::with_state(state_with(shown()), 120, 40);
    app.settle();
    assert!(!app.screen().contains("hi there"), "{}", app.screen());
    // Row 4 is the selected (loaded) message.
    let target = HitTarget::Row {
        tool: ToolId::Proxy.tab(),
        pane: TABLE,
        row: 4,
    };
    let (x, y) = app.find(|t| *t == target);
    app.act(Action::DoubleClick(crate::action::MouseAt {
        column: x,
        row: y,
        target: Some(target),
        mods: Mods::NONE,
    }));
    app.settle();
    assert!(app.screen().contains("hi there"), "{}", app.screen());
    assert_eq!(app.chain()[1], Context::WsMessage, "the message has focus");
    for i in 13..=20 {
        app.notice(EngineNotice::WsAdded(Box::new(msg(i))));
    }
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("hi there"), "{screen}");
    assert!(sockets_line(&app).contains("20 messages"), "{screen}");
    assert_eq!(app.chain()[1], Context::WsMessage, "focus stays");
    // Esc: back to the list.
    app.keys("esc").settle();
    assert_eq!(app.chain()[0], Context::List);
}

/// A Proxy like [`shown`] whose first message is loaded with `payload`.
fn shown_with(payload: &[u8]) -> Proxy {
    shown_frame(payload, None)
}

/// [`shown_with`], the loaded frame's opcode set to `opcode` when given.
fn shown_frame(payload: &[u8], opcode: Option<Opcode>) -> Proxy {
    let fake = Fake::default();
    let mut p = Proxy {
        view: View::WebSockets,
        ..Proxy::default()
    };
    let mut cx = ToolCx::default();
    p.ws.sync(Some(&fake));
    // The first row is the loaded frame (its length and opcode), so the
    // list and the viewer's title agree.
    let mut all = rows(12);
    if let Some(first) = all.first_mut() {
        first.length = payload.len() as u64;
        if let Some(op) = opcode {
            first.opcode = op;
        }
    }
    answer(&mut p.ws, &fake, &all);
    p.ws.handle(&Action::ScrollTop, Some(&fake), &mut cx);
    let (rid, ws) = *fake.loads.borrow().last().expect("load");
    let s = all
        .iter()
        .find(|r| r.id == ws)
        .cloned()
        .unwrap_or_else(|| msg(ws.0));
    p.ws.on_notice(
        &EngineNotice::WsRecord {
            request: rid,
            result: Ok(Some(record(&s, payload))),
        },
        Some(&fake),
    );
    p
}

/// ST0 review (QA-2753): the lens message viewer opens, switches to hex
/// and back, and returns to the list for an empty, a binary (every byte,
/// terminal escapes included) and a 2 MiB payload, at the smallest and a
/// common size, without a panic and without a raw control char on screen.
#[test]
fn the_lens_viewer_takes_empty_binary_and_huge_payloads() {
    let every: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
    let mut hostile = b"\x1b]52;c;cGF5bG9hZA==\x07\x1b[2J\x1b[31mred\x00".to_vec();
    hostile.extend_from_slice(&every);
    let huge = vec![b'A'; 2 * 1024 * 1024];
    for payload in [&b""[..], &hostile[..], &huge[..]] {
        for (w, h) in [(60, 16), (80, 24), (120, 40)] {
            let mut app = App::with_state(state_with(shown_with(payload)), w, h);
            app.settle();
            app.keys("enter").settle();
            assert_eq!(app.chain()[1], Context::WsMessage, "{w}x{h}: opened");
            for _ in 0..2 {
                let screen = app.screen();
                assert!(
                    !screen
                        .chars()
                        .any(|c| (c.is_control() && c != '\n') || c == '\u{9b}'),
                    "{w}x{h} len {}: a raw control char on screen:\n{screen:?}",
                    payload.len()
                );
                app.keys("alt+t").settle();
            }
            app.keys("pagedown end home").settle();
            app.keys("esc").settle();
            assert_eq!(app.chain()[0], Context::List, "{w}x{h}: Esc back");
        }
    }
}

/// ST0 (U9): the lens message viewer for a binary frame and an empty one
/// (opened with Enter, 120x40), and its focus state: peeked beside the
/// focused list (`v`) and focused itself (Enter), styled, at 120x40 and
/// 80x24.
#[test]
fn lens_viewer_snapshots() {
    let binary: Vec<u8> = (0u8..48).chain([0xff, 0xfe, 0x1b, 0x9b]).collect();
    for (name, proxy) in [
        (
            "websockets_viewer_binary_120x40",
            shown_frame(&binary, Some(Opcode::Binary)),
        ),
        ("websockets_viewer_empty_120x40", shown_with(b"")),
    ] {
        let mut app = App::with_state(state_with(proxy), 120, 40);
        app.settle();
        app.keys("enter").settle();
        assert_eq!(app.chain()[1], Context::WsMessage, "{name}: opened");
        insta::assert_snapshot!(name, app.screen());
    }

    for (w, h) in [(120, 40), (80, 24)] {
        let mut app = App::with_state(state_with(shown_with(br#"{"op":"hello"}"#)), w, h);
        app.settle();
        app.keys("v").settle();
        assert_eq!(
            app.chain()[0],
            Context::List,
            "{w}x{h}: the list keeps focus"
        );
        insta::assert_snapshot!(
            format!("websockets_viewer_peek_{w}x{h}_styled"),
            app.styled()
        );
        app.keys("enter").settle();
        assert_eq!(app.chain()[1], Context::WsMessage, "{w}x{h}: focused");
        insta::assert_snapshot!(format!("websockets_viewer_focused_{w}x{h}"), app.screen());
        insta::assert_snapshot!(
            format!("websockets_viewer_focused_{w}x{h}_styled"),
            app.styled()
        );
    }
}
