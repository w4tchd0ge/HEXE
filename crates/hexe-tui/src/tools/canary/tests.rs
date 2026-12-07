//! Canary tool tests: the live filter behaviour and a rendered snapshot.

use crate::tools::Sources as _;
use hexe_core::canary::{Canary as Token, CanaryHit, CanaryId};
use hexe_core::findings::Side;
use hexe_core::history::ToolSource;
use hexe_core::matcher::hit::TransactionId;

use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::*;
use crate::hit::HitMap;
use crate::keymap::Keymap;
use crate::theme::Theme;
use crate::tools::{RenderCx, ToolId, ToolView, Values};

fn token(s: &str) -> CanaryId {
    CanaryId::parse(s).expect("token")
}

fn hit(
    canary: &CanaryId,
    txn: i64,
    source: ToolSource,
    side: Side,
    form: usize,
    label: &str,
) -> CanaryHit {
    CanaryHit {
        canary: canary.clone(),
        txn: TransactionId(txn),
        source,
        side,
        form_index: form,
        form_label: label.to_owned(),
        byte_range: 10..20,
        exchange: hexe_core::canary::HitExchange {
            method: "GET".into(),
            host: "shop.test".into(),
            path: format!("/t/{txn}"),
            seen: None,
        },
    }
}

/// A tool pre-loaded with two canaries and a handful of cross-surface hits.
fn populated() -> Canary {
    let mut tool = Canary::default();
    let a = token("cnry_AAAAbbbb11");
    let b = token("cnry_CCCCdddd22");
    tool.canaries = vec![
        Token::new(a.clone(), "admin-id"),
        Token::new(b.clone(), "csrf-x"),
    ];
    tool.hits = vec![
        hit(&a, 204, ToolSource::Proxy, Side::Request, 0, "raw"),
        hit(&a, 204, ToolSource::Proxy, Side::Response, 4, "base64"),
        hit(&a, 231, ToolSource::Recast, Side::Response, 5, "hex"),
        hit(&b, 77, ToolSource::Scanner, Side::Request, 0, "raw"),
    ];
    tool
}

#[test]
fn filtered_hits_follow_the_selected_canary() {
    let tool = populated();
    // Canary A selected: three of its hits, newest (231) first.
    let shown = tool.filtered_hits();
    assert_eq!(shown.len(), 3);
    assert_eq!(shown[0].txn.0, 231);
    assert!(shown.iter().all(|h| h.canary.as_str() == "cnry_AAAAbbbb11"));
}

#[test]
fn form_toggle_hides_matching_hits() {
    let mut tool = populated();
    // Hide the base64 form (index 4): its response hit drops out.
    tool.toggle_form(4);
    let shown = tool.filtered_hits();
    assert!(shown.iter().all(|h| h.form_index != 4));
    assert_eq!(shown.len(), 2);
    // Toggling it back restores it.
    tool.toggle_form(4);
    assert_eq!(tool.filtered_hits().len(), 3);
}

#[test]
fn source_filter_cycles_and_narrows() {
    let mut tool = populated();
    // Select canary B (Scanner-only hit).
    tool.sel_canary = 1;
    assert_eq!(tool.filtered_hits().len(), 1);
    // Cycle the source filter to Proxy: canary B has no proxy hit.
    tool.source = SOURCES
        .iter()
        .position(|s| *s == Some(ToolSource::Proxy))
        .unwrap();
    assert_eq!(tool.filtered_hits().len(), 0);
}

#[test]
fn form_chips_reflect_the_selected_canary() {
    let tool = populated();
    let chips = tool.form_chips();
    // The default preset has eight forms.
    assert_eq!(chips.len(), hexe_core::canary::preset_forms().len());
    assert_eq!(chips[0].0, "raw");
    assert!(chips.iter().all(|(_, _, on)| *on), "all on by default");
}

#[test]
fn every_tool_list_includes_canary() {
    assert!(ToolId::ALL.contains(&ToolId::Canary));
    let tools = crate::tools::all_tools();
    assert!(tools.iter().any(|t| t.id() == ToolId::Canary));
}

fn draw_tool(tool: &Canary, w: u16, h: u16) -> String {
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let theme = Theme::dark();
    let cx = RenderCx {
        theme: &theme,
        labels: crate::keymap::label::Labeler::new(&km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: Values {
            listener: "",
            config_dir: "",
            proxy_status: "",
            cert_url: "",
            ca_path: "",
            proxy_down: None,
        },
        images: Default::default(),
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
    };
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = term.draw(|f| {
        let mut hits = HitMap::new();
        tool.render(ToolId::Canary.tab(), f.area(), f, &mut hits, &cx);
    }) {
        panic!("{e}");
    }
    screen_text(term.backend().buffer())
}

fn screen_text(buf: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut skip = 0;
        for x in 0..buf.area.width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let sym = buf[(x, y)].symbol();
            skip = unicode_width::UnicodeWidthStr::width(sym).saturating_sub(1);
            out.push_str(sym);
        }
        out.push('\n');
    }
    out
}

#[test]
fn snapshot_workbench() {
    let tool = populated();
    insta::assert_snapshot!("canary_workbench_90x24", draw_tool(&tool, 90, 24));
}

#[test]
fn snapshot_empty_states() {
    let tool = Canary::default();
    insta::assert_snapshot!("canary_empty_90x24", draw_tool(&tool, 90, 24));
}

/// QA-2407 (third playtest): typing `mymark` as a new canary's label left
/// `mmar` — `y` (copy) and `k` (up) ran as list commands. With the field
/// open the chain is a text field: every letter is text.
#[test]
fn every_letter_typed_into_the_label_field_is_text() {
    let mut app = crate::testkit::App::sized(120, 40);
    app.install(Box::new(populated()));
    app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
    assert_eq!(app.active(), ToolId::Canary);
    app.act(crate::action::Action::Canary(CanaryCmd::New));
    assert!(app.screen().contains("┏ New canary"), "{}", app.screen());
    app.type_text("mymark jkly?");
    let screen = app.screen();
    assert!(screen.contains("mymark jkly?"), "{screen}");
}

/// UX-03-08 #3: the new-canary dialog is framed, shows its keys, and a
/// click outside it cancels visibly; `[ Cancel ]` closes it by mouse.
#[test]
fn the_new_canary_dialog_is_framed_and_mouse_driven() {
    use crate::hit::HitTarget;
    let mut app = crate::testkit::App::sized(120, 40);
    app.install(Box::new(populated()));
    app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
    app.act(crate::action::Action::Canary(CanaryCmd::New));
    let screen = app.screen();
    assert!(screen.contains("[ Create ]"), "{screen}");
    assert!(screen.contains("[ Cancel ]"), "{screen}");
    assert!(screen.contains("Enter create · Esc cancel"), "{screen}");
    // A click inside the frame keeps it.
    let (x, y) = app.find(|t| matches!(t, HitTarget::Overlay));
    app.click(x, y);
    assert!(app.screen().contains("┏ New canary"), "{}", app.screen());
    // `[ Cancel ]` closes it.
    let (x, y) =
        app.find(|t| matches!(t, HitTarget::Button(a) if **a == crate::action::Action::Cancel));
    app.tick(1000);
    app.click(x, y);
    assert!(!app.screen().contains("┏ New canary"), "{}", app.screen());
    // A click outside cancels and says so.
    app.act(crate::action::Action::Canary(CanaryCmd::New));
    app.tick(1000);
    let (x, y) = app.find(|t| matches!(t, HitTarget::Pane { .. } | HitTarget::Row { .. }));
    app.click(x, y);
    assert!(!app.screen().contains("┏ New canary"), "{}", app.screen());
    assert!(app.toast().contains("Not created"), "{}", app.toast());
}

/// Twenty hits on canary A (`#20` newest … `#1` oldest, a request hit)
/// and thirty canaries.
fn crowded() -> Canary {
    let canaries: Vec<Token> = (0..30)
        .map(|i| Token::new(token(&format!("cnry_AAAAbbbb{i:02}")), format!("c{i}")))
        .collect();
    let a = canaries[0].id.clone();
    let hits = (1..=20)
        .map(|n| {
            let side = if n == 1 {
                Side::Request
            } else {
                Side::Response
            };
            hit(&a, n, ToolSource::Proxy, side, 0, "raw")
        })
        .collect();
    Canary {
        canaries,
        hits,
        ..Canary::default()
    }
}

/// The shown hit row of transaction `txn` (`#1   Proxy`), if on screen.
fn hit_row(screen: &str, txn: i64) -> Option<String> {
    let key = format!("#{txn} ");
    screen
        .lines()
        .find(|l| {
            l.find(&key)
                .is_some_and(|at| l[at + key.len()..].trim_start().starts_with("Proxy"))
        })
        .map(str::to_owned)
}

fn canary_of(app: &crate::testkit::App) -> &Canary {
    app.state.tools[ToolId::Canary.index()]
        .as_any()
        .and_then(|t| t.downcast_ref::<Canary>())
        .expect("the Canary tool")
}

/// UA1 (CANARY-01): at 80×24 the hit list scrolls with the selection and
/// says what is above, the wheel scrolls it without moving the selection,
/// and the token list scrolls the same way.
#[test]
fn the_lists_scroll_with_their_selection_at_80x24() {
    let mut app = crate::testkit::App::sized(80, 24);
    app.install(Box::new(crowded()));
    app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
    app.settle();
    let screen = app.screen();
    assert!(hit_row(&screen, 20).is_some(), "{screen}");
    assert!(hit_row(&screen, 1).is_none(), "{screen}");
    assert!(
        screen.contains("more"),
        "a cue for the rows below\n{screen}"
    );
    // Focus Hits, Down ×19: `#1 … req` drawn selected, a `↑ N above` cue.
    app.act(crate::action::Action::FocusNext);
    app.act(crate::action::Action::FocusNext);
    for _ in 0..19 {
        app.keys("down");
    }
    app.settle();
    let screen = app.screen();
    let row = hit_row(&screen, 1).unwrap_or_else(|| panic!("#1 not drawn\n{screen}"));
    assert!(row.contains("req"), "{row}");
    assert!(screen.contains("above"), "{screen}");
    insta::assert_snapshot!("canary_hits_scrolled_80x24", screen);
    assert_eq!(canary_of(&app).sel_hit, 19);
    // The wheel scrolls up without moving the selection.
    let (x, y) = app.find_text(" #1 ");
    app.wheel(x, y, -3);
    app.settle();
    assert_eq!(
        canary_of(&app).sel_hit,
        19,
        "the wheel never moves the selection"
    );
    assert!(hit_row(&app.screen(), 1).is_none(), "{}", app.screen());
    // The token list: Down ×29 keeps the last canary on screen.
    app.act(crate::action::Action::FocusNext);
    app.act(crate::action::Action::FocusNext);
    for _ in 0..29 {
        app.keys("down");
    }
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("cnry_AAAAbbbb29"), "{screen}");
    assert!(!screen.contains("cnry_AAAAbbbb00"), "{screen}");
}

/// UA1 (CANARY-01) under the lens shell (the default): the cue sits in
/// the header rule, the selected row stays in the pane.
#[test]
fn the_hit_list_scrolls_under_the_lens_shell() {
    let mut app = crate::testkit::App::sized(80, 24);
    app.lens();
    app.install(Box::new(crowded()));
    app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
    app.act(crate::action::Action::FocusNext);
    app.act(crate::action::Action::FocusNext);
    for _ in 0..19 {
        app.keys("down");
    }
    app.settle();
    let screen = app.screen();
    assert!(
        hit_row(&screen, 1).is_some_and(|r| r.contains("req")),
        "{screen}"
    );
    assert!(screen.contains("above"), "{screen}");
    // The cue sits in the Hits header rule, right of the title, and the
    // list's `↓ N more` in its own rule (UA1 fix round).
    let rule = screen
        .lines()
        .find(|l| l.contains("Hits (20)"))
        .unwrap_or_else(|| panic!("no Hits rule\n{screen}"));
    let title = rule.find("Hits (20)").unwrap_or(0);
    let cue = rule
        .find(" above ")
        .unwrap_or_else(|| panic!("no cue on the rule: {rule}"));
    assert!(cue > title, "{rule}");
    insta::assert_snapshot!("canary_hits_scrolled_lens_80x24", screen);
}

/// UA1 review: the 500 ms refresh re-reads unchanged snapshots; it must
/// not snap a wheel-scrolled list back to its selection. A refresh that
/// did change something (a new hit) still follows the selection.
#[test]
fn an_unchanged_refresh_keeps_a_wheel_scroll() {
    let mut c = crowded();
    c.hits_rows = 9;
    c.panes.set_focus(HITS);
    for _ in 0..19 {
        c.move_selection(1);
    }
    assert_eq!((c.sel_hit, c.hits_top), (19, 11));
    c.scroll_list(HITS, -3);
    assert_eq!(c.hits_top, 8);
    // Same snapshots again: the scroll stays.
    let before = c.refresh_key();
    c.after_refresh(before);
    assert_eq!(c.hits_top, 8, "an unchanged refresh keeps the wheel scroll");
    // A new hit arrives: the selection is followed again.
    let a = c.canaries[0].id.clone();
    let before = c.refresh_key();
    c.hits
        .push(hit(&a, 21, ToolSource::Proxy, Side::Response, 0, "raw"));
    c.after_refresh(before);
    assert!(
        c.sel_hit >= c.hits_top && c.sel_hit < c.hits_top + 9,
        "{} in {}..",
        c.sel_hit,
        c.hits_top
    );
}

// ---- UA2 (CANARY-02..04) ---------------------------------------------------

const TOKEN_A: &str = "cnry_AAAAbbbb11";

/// Transaction `txn`'s record: a request carrying the token at 18..33 and a
/// response reflecting it at 42..57.
fn exchange_record(txn: i64) -> HistoryRecord {
    use hexe_core::history::{EntryTimings, HistoryOutcome, HistorySummary};
    use std::time::{Duration, UNIX_EPOCH};
    let started = UNIX_EPOCH + Duration::from_secs(19_675 * 86_400 + 3600 * 5 + 61);
    let summary = HistorySummary {
        id: HistoryId(txn),
        source: ToolSource::Proxy,
        exchange_id: None,
        started,
        completed: None,
        timings: EntryTimings::default(),
        client_addr: None,
        scheme: hexe_core::net::Scheme::Http,
        host: "127.0.0.1".into(),
        port: 23651,
        method: "GET".into(),
        url: format!("/search?q={TOKEN_A}"),
        http_version: None,
        status: Some(200),
        request_len: 0,
        response_len: None,
        mime: None,
        media_type: None,
        title: None,
        has_params: true,
        tls: false,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
    };
    let req = format!("GET /search?q={TOKEN_A} HTTP/1.1\r\nHost: 127.0.0.1:23651\r\n\r\n");
    let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: 30\r\n\r\n<p>{TOKEN_A}</p>");
    HistoryRecord {
        summary,
        request: HttpMessage::request(req.into_bytes()),
        response: Some(HttpMessage::response(resp.into_bytes())),
    }
}

/// One canary with a request and a response hit in transaction 3.
fn one_exchange() -> Canary {
    let a = token(TOKEN_A);
    let rec = exchange_record(3);
    let at = |bytes: &[u8]| {
        let start = bytes
            .windows(TOKEN_A.len())
            .position(|w| w == TOKEN_A.as_bytes())
            .unwrap_or(0) as u32;
        start..start + TOKEN_A.len() as u32
    };
    let mut req = hit(&a, 3, ToolSource::Proxy, Side::Request, 0, "raw");
    req.byte_range = at(rec.request.as_bytes());
    let mut resp = hit(&a, 3, ToolSource::Proxy, Side::Response, 0, "raw");
    resp.byte_range = at(rec.response.as_ref().map_or(&[][..], |m| m.as_bytes()));
    for h in [&mut req, &mut resp] {
        h.exchange = hexe_core::canary::HitExchange::from_request(
            rec.request.as_bytes(),
            Some(&hexe_core::net::Target::new(
                hexe_core::net::Scheme::Http,
                "127.0.0.1",
                23651,
            )),
            None,
        );
    }
    Canary {
        canaries: vec![Token::new(a, "probe")],
        // Insertion order: the response hit last (as a live scan records).
        hits: vec![req, resp],
        ..Canary::default()
    }
}

/// Answers the tool's pending record load with transaction 3.
fn answer_load(tool: &mut Canary, cx: &mut ToolCx) {
    let request = 7;
    tool.detail_req = Some(request);
    tool.on_engine(
        &EngineNotice::HistoryRecord {
            request,
            result: Ok(Some(Box::new(exchange_record(3)))),
        },
        cx,
    );
}

fn overlay_text(tool: &Canary) -> Vec<String> {
    tool.detail
        .overlays()
        .iter()
        .map(|o| String::from_utf8_lossy(tool.detail.message().span_bytes(o.span)).into_owned())
        .collect()
}

/// CANARY-04: the request of an exchange is listed above its response.
#[test]
fn a_request_hit_is_listed_above_its_response() {
    let tool = one_exchange();
    let sides: Vec<Side> = tool.filtered_hits().iter().map(|h| h.side).collect();
    assert_eq!(sides, [Side::Request, Side::Response]);
    // Newest exchange still first (populated(): 231 above 204).
    let tool = populated();
    let txns: Vec<i64> = tool.filtered_hits().iter().map(|h| h.txn.0).collect();
    assert_eq!(txns, [231, 204, 204]);
    assert_eq!(tool.filtered_hits()[1].side, Side::Request);
}

/// CANARY-02: selecting a hit shows the side it is in, under a title naming
/// that side, the token highlighted; the view keys really switch sides.
#[test]
fn the_detail_shows_the_side_the_hit_is_in() {
    let mut tool = one_exchange();
    let mut cx = ToolCx::new(None);
    tool.panes.set_focus(HITS);
    tool.load_detail(&mut cx);
    answer_load(&mut tool, &mut cx);
    // `#3 req` selected: the request, title `request`, token highlighted.
    assert_eq!(tool.view, Side::Request);
    assert!(tool.detail.message().as_bytes().starts_with(b"GET /search"));
    assert_eq!(overlay_text(&tool), [TOKEN_A]);
    // Down to `#3 resp` (same exchange, no reload): the response.
    tool.handle(&Action::ScrollDown, &mut cx);
    assert_eq!(tool.view, Side::Response);
    assert!(tool
        .detail
        .message()
        .as_bytes()
        .starts_with(b"HTTP/1.1 200 OK"));
    assert_eq!(overlay_text(&tool), [TOKEN_A]);
    let screen = draw_tool(&tool, 120, 40);
    assert!(screen.contains("Hit detail · response"), "{screen}");
    assert!(screen.contains("HTTP/1.1 200 OK"), "{screen}");
    // Show hit request: the request of that exchange, no highlight there
    // (the selected hit is in the response).
    tool.handle(&Action::Canary(CanaryCmd::ViewPrev), &mut cx);
    assert_eq!(tool.view, Side::Request);
    assert!(tool.detail.message().as_bytes().starts_with(b"GET /search"));
    assert!(overlay_text(&tool).is_empty());
    let screen = draw_tool(&tool, 120, 40);
    assert!(screen.contains("Hit detail · request"), "{screen}");
    assert!(!screen.contains("HTTP/1.1 200 OK"), "{screen}");
    // And back.
    tool.handle(&Action::Canary(CanaryCmd::ViewNext), &mut cx);
    assert!(tool
        .detail
        .message()
        .as_bytes()
        .starts_with(b"HTTP/1.1 200 OK"));
    assert_eq!(overlay_text(&tool), [TOKEN_A]);
}

/// CANARY-03: `Enter` on a hit shows it in the detail pane (focused) on its
/// side; Ctrl+R / Ctrl+I from the hit row and the detail pane preload the
/// hit's request (never sent), Ritual with the token as its position.
#[test]
fn a_hit_shows_and_sends_its_request() {
    let mut tool = one_exchange();
    let mut cx = ToolCx::new(None);
    tool.panes.set_focus(HITS);
    // Nothing loaded yet: says so instead of sending nothing.
    tool.handle(&Action::SendToRecast, &mut cx);
    assert!(
        matches!(cx.take_requests().as_slice(), [AppRequest::Toast(t, _)] if t.contains("loading")),
    );
    answer_load(&mut tool, &mut cx);
    tool.handle(&Action::Confirm, &mut cx);
    assert_eq!(tool.panes.focus(), DETAIL, "Enter shows the hit");
    assert_eq!(overlay_text(&tool), [TOKEN_A]);
    for focus in [HITS, DETAIL] {
        tool.panes.set_focus(focus);
        assert_eq!(
            tool.handle(&Action::SendToRecast, &mut cx),
            Handled::Yes,
            "pane {focus}"
        );
        match cx.take_requests().as_slice() {
            [AppRequest::SendToRecast { request, target }] => {
                assert!(request.as_bytes().starts_with(b"GET /search"));
                assert_eq!((target.host.as_str(), target.port), ("127.0.0.1", 23651));
            }
            other => panic!("{other:?}"),
        }
        tool.handle(&Action::SendToRitual, &mut cx);
        match cx.take_requests().as_slice() {
            [AppRequest::SendToRitual {
                request, positions, ..
            }] => {
                let p = positions.first().cloned().unwrap_or(0..0);
                assert_eq!(&request.as_bytes()[p], TOKEN_A.as_bytes());
            }
            other => panic!("{other:?}"),
        }
    }
    // A response hit: Ritual gets the request with no position.
    tool.panes.set_focus(HITS);
    tool.handle(&Action::ScrollDown, &mut cx);
    tool.handle(&Action::SendToRitual, &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::SendToRitual { positions, .. }] if positions.is_empty()
    ));
    // A loaded hit can be recorded as a finding.
    assert!(tool.finding_source().is_ok());
    // The hit is a request node for the pivot menu; the token list is not.
    assert_eq!(
        tool.graph_node().and_then(|e| e.to_node()),
        Some(hexe_core::graph::NodeId::Request(HistoryId(3)))
    );
    tool.panes.set_focus(LIST);
    assert_eq!(tool.graph_node(), None);
}

/// CANARY-03: the hit row's and the detail pane's menus lead with Send to
/// Recast / Ritual (the app puts the pivots above them).
#[test]
fn hit_menus_offer_send_to_recast_and_ritual() {
    let mut tool = one_exchange();
    for focus in [HITS, DETAIL] {
        tool.panes.set_focus(focus);
        let menu = tool
            .context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("a menu on pane {focus}"));
        let actions = menu.actions();
        // Recast first, Comparer after Ritual, as in Traffic (UA2 review).
        assert_eq!(
            actions.get(..4),
            Some(
                &[
                    Action::SendToRecast,
                    Action::SendToRitual,
                    Action::SendToComparer,
                    Action::SendResponseToComparer,
                ][..]
            ),
            "{actions:?}"
        );
    }
}

/// CANARY-04: a hit row names the exchange (method, host, path) and, on a
/// wide pane, the time; a muted header names the columns.
#[test]
fn hit_rows_name_their_exchange() {
    let mut tool = one_exchange();
    let mut cx = ToolCx::new(None);
    tool.panes.set_focus(HITS);
    tool.load_detail(&mut cx);
    answer_load(&mut tool, &mut cx);
    let screen = draw_tool(&tool, 120, 40);
    let rows: Vec<&str> = screen.lines().filter(|l| l.contains("#3 ")).collect();
    assert_eq!(rows.len(), 2, "{screen}");
    assert!(
        rows[0].contains("req ") && rows[1].contains("resp"),
        "{screen}"
    );
    assert!(
        rows[0].contains("GET 127.0.0.1:23651/search?q=cnry_"),
        "{screen}"
    );
    // The swept hit's time comes from its loaded record (05:01:01 UTC).
    assert!(rows[0].contains(":01:01"), "{screen}");
    assert!(
        screen.contains("Source") && screen.contains("Request"),
        "{screen}"
    );
    insta::assert_snapshot!("canary_hits_exchange_120x40", screen);
    // At 80 columns the time gives way; the exchange stays.
    let narrow = draw_tool(&tool, 80, 24);
    assert!(narrow.contains("GET 127.0.0.1"), "{narrow}");
    assert!(!narrow.contains(":01:01"), "{narrow}");
}

/// CANARY-04: a hostile path cannot reach the terminal raw.
#[test]
fn a_hostile_exchange_is_cleaned() {
    let mut tool = one_exchange();
    for h in &mut tool.hits {
        h.exchange.path = "/\u{1b}[31mx\u{202e}y\u{7}".into();
    }
    let screen = draw_tool(&tool, 120, 40);
    assert!(
        !screen.contains('\u{1b}') && !screen.contains('\u{202e}'),
        "{screen}"
    );
}

/// CANARY-03 by mouse: right-click a hit row, click Send to Recast and
/// Send to Ritual in its menu: each opens a preloaded tab (never sent).
#[test]
fn a_hit_row_menu_sends_by_mouse() {
    for (row, want) in [
        ("Send to Recast", "Recast #"),
        ("Send to Ritual", "Ritual #"),
    ] {
        let mut tool = one_exchange();
        tool.detail_txn = Some(HistoryId(3));
        tool.detail_record = Some(Box::new(exchange_record(3)));
        let mut app = crate::testkit::App::sized(120, 40);
        app.lens();
        app.install(Box::new(tool));
        app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
        app.settle();
        let (x, y) = app.find_text(" #3 ");
        app.right_click(x + 4, y);
        app.settle();
        let (mx, my) = app.find_text(row);
        app.hover(mx + 1, my);
        app.click(mx + 1, my);
        app.settle();
        let toast = app.toast();
        assert!(toast.contains(want), "{row}: {toast:?}\n{}", app.screen());
    }
}

/// UA2 review: a refresh that brings hits sorting in above the selection
/// (a newer exchange; a retroactive sweep's older one) keeps the selected
/// hit, so the row, the detail and the next Send to Recast stay on the
/// same exchange; a filter change keeps it too while it is still shown.
#[test]
fn a_refresh_with_new_hits_keeps_the_selected_hit() {
    let mut tool = one_exchange();
    let mut cx = ToolCx::new(None);
    tool.panes.set_focus(HITS);
    tool.handle(&Action::ScrollDown, &mut cx);
    answer_load(&mut tool, &mut cx);
    let picked = |t: &Canary| t.selected_hit().map(|h| (h.txn.0, h.side));
    assert_eq!(picked(&tool), Some((3, Side::Response)));
    let a = tool.canaries[0].id.clone();
    let mut hits = tool.hits.clone();
    hits.push(hit(&a, 9, ToolSource::Proxy, Side::Request, 0, "raw"));
    hits.push(hit(&a, 9, ToolSource::Proxy, Side::Response, 0, "raw"));
    let canaries = tool.canaries.clone();
    tool.apply_snapshots(canaries, hits);
    assert_eq!(picked(&tool), Some((3, Side::Response)));
    assert_eq!(tool.sel_hit, 3);
    // The detail still matches, so a send takes that exchange at once.
    tool.handle(&Action::SendToRecast, &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::SendToRecast { .. }]
    ));
    // A filter cycle that still shows the hit keeps it selected.
    tool.handle(&Action::Canary(CanaryCmd::HitsSource), &mut cx);
    assert_eq!(picked(&tool), Some((3, Side::Response)));
}

/// UA2 review: a hit whose span is past the viewer's cap or past the end
/// of the stored side (or in a missing response) clamps, never panics.
#[test]
fn an_out_of_range_hit_span_clamps() {
    let mut tool = one_exchange();
    let mut cx = ToolCx::new(None);
    tool.panes.set_focus(HITS);
    tool.hits[1].byte_range = (VIEW_CAP as u32 + 10)..u32::MAX;
    tool.hits[0].byte_range = u32::MAX - 1..u32::MAX;
    tool.load_detail(&mut cx);
    let request = 7;
    tool.detail_req = Some(request);
    let mut rec = exchange_record(3);
    rec.response = None;
    tool.on_engine(
        &EngineNotice::HistoryRecord {
            request,
            result: Ok(Some(Box::new(rec))),
        },
        &mut cx,
    );
    let _ = draw_tool(&tool, 80, 24);
    tool.handle(&Action::ScrollDown, &mut cx);
    assert_eq!(tool.shown_side, Side::Response);
    assert!(tool.detail.message().as_bytes().is_empty());
    let _ = draw_tool(&tool, 80, 24);
    tool.handle(&Action::SendToRitual, &mut cx);
    tool.handle(&Action::ScrollUp, &mut cx);
    tool.handle(&Action::SendToRitual, &mut cx);
    let reqs = cx.take_requests();
    assert!(
        reqs.iter().all(|r| !matches!(
            r,
            AppRequest::SendToRitual { positions, .. } if !positions.is_empty()
        )),
        "an out-of-range span is never a Ritual position"
    );
}

/// Draws `tool`, hands it the frame's layout notes, and draws again (what
/// the app does when `on_layout` asks for a redraw).
fn draw_laid_out(tool: &mut Canary, w: u16, h: u16) -> String {
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let theme = Theme::dark();
    let mut screen = String::new();
    for _ in 0..2 {
        let cx = RenderCx {
            theme: &theme,
            labels: crate::keymap::label::Labeler::new(
                &km,
                false,
                crate::config::KeyLabels::Physical,
            ),
            show_focus: true,
            values: Values {
                listener: "",
                config_dir: "",
                proxy_status: "",
                cert_url: "",
                ca_path: "",
                proxy_down: None,
            },
            images: Default::default(),
            level: Default::default(),
            now: crate::tools::wall_now(),
            scope_enforced: true,
        };
        let mut term = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        let mut hits = HitMap::new();
        if let Err(e) = term.draw(|f| {
            tool.render(ToolId::Canary.tab(), f.area(), f, &mut hits, &cx);
        }) {
            panic!("{e}");
        }
        screen = screen_text(term.backend().buffer());
        tool.on_layout(&hits, ToolId::Canary.tab());
    }
    screen
}

/// One exchange whose response has `headers` header lines before a body
/// of `pad` bytes then the token; the response hit selected and loaded.
fn deep_response(headers: usize, pad: usize) -> Canary {
    let mut tool = one_exchange();
    let mut cx = ToolCx::new(None);
    let mut rec = exchange_record(3);
    let mut resp = String::from("HTTP/1.1 200 OK\r\n");
    for i in 0..headers {
        resp.push_str(&format!("X-Pad-{i}: v\r\n"));
    }
    resp.push_str("\r\n");
    resp.push_str(&"a".repeat(pad));
    resp.push_str(&format!("<p>{TOKEN_A}</p>"));
    let start = resp.find(TOKEN_A).unwrap_or(0) as u32;
    tool.hits[1].byte_range = start..start + TOKEN_A.len() as u32;
    rec.response = Some(HttpMessage::response(resp.into_bytes()));
    tool.panes.set_focus(HITS);
    tool.handle(&Action::ScrollDown, &mut cx);
    let request = 7;
    tool.detail_req = Some(request);
    tool.on_engine(
        &EngineNotice::HistoryRecord {
            request,
            result: Ok(Some(Box::new(rec))),
        },
        &mut cx,
    );
    tool
}

/// UA2 review (UX must-fix): a response-side hit below the first lines is
/// scrolled into view, its highlighted line on screen, at 80x24 and 120x40.
#[test]
fn a_response_hit_is_scrolled_into_view() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut tool = deep_response(30, 0);
        assert_eq!(tool.shown_side, Side::Response);
        let screen = draw_laid_out(&mut tool, w, h);
        let want = format!("<p>{TOKEN_A}");
        assert!(screen.contains(&want), "{w}x{h}:\n{screen}");
    }
}

/// UA2 review (QA should-fix): a hit past the viewer's cap says so in the
/// detail title instead of leaving the caret at the end unexplained.
#[test]
fn a_hit_past_the_view_cap_says_so() {
    let mut tool = deep_response(0, VIEW_CAP + 10);
    let screen = draw_laid_out(&mut tool, 120, 40);
    assert!(screen.contains("match past the first 256 KiB"), "{screen}");
    // A hit inside the cap does not.
    let mut tool = deep_response(30, 0);
    let screen = draw_laid_out(&mut tool, 120, 40);
    assert!(!screen.contains("match past"), "{screen}");
}

/// UA2 review (UX should-fix): with the label field open the empty state
/// still names the live key, not `(unbound)`.
#[test]
fn the_empty_state_names_the_new_key_while_the_field_is_open() {
    let mut tool = Canary::default();
    let mut cx = ToolCx::new(None);
    tool.handle(&Action::Canary(CanaryCmd::New), &mut cx);
    assert!(tool.field.is_some());
    let screen = draw_tool(&tool, 90, 24);
    assert!(screen.contains("n makes one"), "{screen}");
    assert!(!screen.contains("unbound"), "{screen}");
}

/// UA2 (CANARY-03): a hit's row and detail menus offer Show in Traffic,
/// which asks for that exchange in Traffic on the hit's side with the
/// token marked; a hit past the view cap is shown unmarked.
#[test]
fn show_in_traffic_opens_the_hits_exchange_marked() {
    let mut tool = one_exchange();
    let mut cx = ToolCx::new(None);
    for focus in [HITS, DETAIL] {
        tool.panes.set_focus(focus);
        let menu = tool
            .context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("a menu on pane {focus}"));
        assert!(
            menu.actions()
                .contains(&Action::Canary(CanaryCmd::HitShowInTraffic)),
            "pane {focus}: {:?}",
            menu.actions()
        );
    }
    tool.panes.set_focus(HITS);
    let want = tool.selected_hit().map(|h| (h.side, h.byte_range.clone()));
    tool.handle(&Action::Canary(CanaryCmd::HitShowInTraffic), &mut cx);
    match cx.take_requests().as_slice() {
        [AppRequest::ShowInTraffic { id, filter, mark }] => {
            assert_eq!(*id, HistoryId(3));
            assert_eq!(filter, &None);
            let (side, range) = want.unwrap_or((Side::Response, 0..0));
            assert_eq!(
                mark,
                &Some((side, range.start as usize..range.end as usize))
            );
        }
        other => panic!("{other:?}"),
    }
    // Past the viewer's cap: the row still opens, nothing is marked.
    for h in &mut tool.hits {
        h.byte_range = VIEW_CAP as u32 + 10..VIEW_CAP as u32 + 20;
    }
    tool.handle(&Action::Canary(CanaryCmd::HitShowInTraffic), &mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::ShowInTraffic {
            id: HistoryId(3),
            mark: None,
            ..
        }]
    ));
    // With no hit selected the row is not offered.
    tool.hits.clear();
    let menu = tool.context_menu(&MenuTarget::Keyboard);
    assert!(!menu.is_some_and(|m| m
        .actions()
        .contains(&Action::Canary(CanaryCmd::HitShowInTraffic))));
}

/// UA2 (CANARY-03) by mouse: right-click a hit row, click Show in Traffic:
/// the app goes to Traffic.
#[test]
fn a_hit_row_menu_shows_in_traffic_by_mouse() {
    let mut tool = one_exchange();
    tool.detail_txn = Some(HistoryId(3));
    tool.detail_record = Some(Box::new(exchange_record(3)));
    let mut app = crate::testkit::App::sized(120, 40);
    app.lens();
    app.install(Box::new(tool));
    app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
    app.settle();
    let (x, y) = app.find_text(" #3 ");
    app.right_click(x + 4, y);
    app.settle();
    let (mx, my) = app.find_text("Show in Traffic");
    app.hover(mx + 1, my);
    app.click(mx + 1, my);
    app.settle();
    assert_eq!(app.active(), ToolId::Logger, "{}", app.screen());
}
