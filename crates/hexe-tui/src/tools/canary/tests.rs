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

/// Roles-tables (docs/design/roles/tables.md §2.1): the hit table sorts by
/// the column a heading press runs — again on the same column reverses the
/// whole order — the default (Id, descending) is today's order exactly,
/// and the selection follows its hit (by identity) across the re-order.
#[test]
fn the_hit_table_sorts_by_column_and_keeps_the_selection() {
    let mut tool = populated();
    let rows = |t: &Canary| {
        t.filtered_hits()
            .iter()
            .map(|h| (h.txn.0, h.side))
            .collect::<Vec<_>>()
    };
    // Default: newest exchange first, its request before its response.
    assert_eq!(
        rows(&tool),
        [
            (231, Side::Response),
            (204, Side::Request),
            (204, Side::Response)
        ]
    );

    // Select the newest hit, then sort by source (a new column starts
    // ascending): Proxy before Recast, ties in today's order.
    tool.sel_hit = 0;
    let keep = tool.selected_hit().map(hit_identity);
    tool.hit_sort.sort_by(super::render::HitCol::Source);
    tool.reselect(keep);
    assert_eq!(
        rows(&tool),
        [
            (204, Side::Request),
            (204, Side::Response),
            (231, Side::Response)
        ]
    );
    assert_eq!(
        tool.selected_hit().map(|h| h.txn.0),
        Some(231),
        "the selection follows its hit"
    );

    // Again on the same column reverses the whole order.
    let keep = tool.selected_hit().map(hit_identity);
    tool.hit_sort.sort_by(super::render::HitCol::Source);
    tool.reselect(keep);
    assert_eq!(
        rows(&tool),
        [
            (231, Side::Response),
            (204, Side::Response),
            (204, Side::Request)
        ]
    );
    assert_eq!(tool.selected_hit().map(|h| h.txn.0), Some(231));

    // The id column: ascending is the exact reverse of today's order,
    // descending (the default) is today's order.
    tool.hit_sort.sort_by(super::render::HitCol::Id);
    assert_eq!(
        rows(&tool),
        [
            (204, Side::Response),
            (204, Side::Request),
            (231, Side::Response)
        ]
    );
    tool.hit_sort.sort_by(super::render::HitCol::Id);
    assert_eq!(
        rows(&tool),
        [
            (231, Side::Response),
            (204, Side::Request),
            (204, Side::Response)
        ]
    );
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
        side_page: false,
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

/// Roles-tables: a press on a sortable hit-table heading is a node whose
/// press sorts by that column (again: reverses) — driven through the
/// app's own mouse handling.
#[test]
fn a_heading_press_sorts_the_hit_table() {
    let mut app = crate::testkit::App::sized(120, 40);
    app.install(Box::new(populated()));
    app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
    app.settle();
    let sort = crate::action::Action::Canary(CanaryCmd::SortBy(super::render::HitCol::Source));
    let (x, y) = app.find(|t| matches!(t, crate::hit::HitTarget::Button(b) if **b == sort));
    assert!(
        app.hits().node_at(x, y).is_some(),
        "the Source heading is a node"
    );
    let line_of = |app: &crate::testkit::App, text: &str| {
        app.screen()
            .lines()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text} on screen:\n{}", app.screen()))
    };
    // Default order: the #231 (Recast) row above the #204 Proxy rows.
    let (recast, proxy) = (line_of(&app, "#231 "), line_of(&app, "#204 "));
    assert!(recast < proxy, "newest exchange first by default");
    // A press sorts ascending by source (Proxy before Recast); a second
    // press on the same heading reverses the whole order.
    app.click(x, y);
    let (recast, proxy) = (line_of(&app, "#231 "), line_of(&app, "#204 "));
    assert!(proxy < recast, "Proxy rows first after the press");
    app.click(x, y);
    let (recast, proxy) = (line_of(&app, "#231 "), line_of(&app, "#204 "));
    assert!(recast < proxy, "reversed after the second press");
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

/// QA-2463's fixture: 14 canaries, 50 hits on the first token.
fn crowded50() -> Canary {
    let canaries: Vec<Token> = (0..14)
        .map(|i| Token::new(token(&format!("cnry_AAAAbbbb{i:02}")), format!("c{i}")))
        .collect();
    let a = canaries[0].id.clone();
    let hits = (1..=50)
        .map(|n| hit(&a, n, ToolSource::Proxy, Side::Response, 0, "raw"))
        .collect();
    Canary {
        canaries,
        hits,
        ..Canary::default()
    }
}

/// QA-2463: at 80 columns the scroll cue was picked by a width guess that
/// ignored the title already drawn on the rule, and the rule then cut it
/// mid-word (`↑ 23 above · ↓ 18 mo…`); the cue now measures the rule's real
/// room and gives way to its short form whole.
#[test]
fn a_long_scroll_cue_gives_way_whole_at_80x24() {
    let mut app = crate::testkit::App::sized(80, 24);
    app.lens();
    app.install(Box::new(crowded50()));
    app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
    // Focus Hits, Down to the middle: both cues show on its rule.
    app.act(crate::action::Action::FocusNext);
    app.act(crate::action::Action::FocusNext);
    for _ in 0..25 {
        app.keys("down");
    }
    app.settle();
    let screen = app.screen();
    let hits_rule = screen
        .lines()
        .find(|l| l.contains("Hits (50)"))
        .unwrap_or_else(|| panic!("no Hits rule\n{screen}"));
    assert!(
        !hits_rule.contains('…'),
        "the Hits cue is cut mid-word: {hits_rule}"
    );
    assert!(hits_rule.contains('↑'), "no Hits cue: {hits_rule}");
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
        rewritten_by: None,
    };
    let req = format!("GET /search?q={TOKEN_A} HTTP/1.1\r\nHost: 127.0.0.1:23651\r\n\r\n");
    let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: 30\r\n\r\n<p>{TOKEN_A}</p>");
    HistoryRecord {
        summary,
        request: HttpMessage::request(req.into_bytes()),
        response: Some(HttpMessage::response(resp.into_bytes())),
        request_original: None,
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
        .editor()
        .overlays()
        .iter()
        .map(|o| {
            String::from_utf8_lossy(tool.detail.editor().message().span_bytes(o.span)).into_owned()
        })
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
    assert!(tool
        .detail
        .editor()
        .message()
        .as_bytes()
        .starts_with(b"GET /search"));
    assert_eq!(overlay_text(&tool), [TOKEN_A]);
    // Down to `#3 resp` (same exchange, no reload): the response.
    tool.handle(&Action::ScrollDown, &mut cx);
    assert_eq!(tool.view, Side::Response);
    assert!(tool
        .detail
        .editor()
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
    assert!(tool
        .detail
        .editor()
        .message()
        .as_bytes()
        .starts_with(b"GET /search"));
    assert!(overlay_text(&tool).is_empty());
    let screen = draw_tool(&tool, 120, 40);
    assert!(screen.contains("Hit detail · request"), "{screen}");
    assert!(!screen.contains("HTTP/1.1 200 OK"), "{screen}");
    // And back.
    tool.handle(&Action::Canary(CanaryCmd::ViewNext), &mut cx);
    assert!(tool
        .detail
        .editor()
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
        // Recast first, Scry after Ritual, as in Traffic (UA2 review).
        assert_eq!(
            actions.get(..4),
            Some(
                &[
                    Action::SendToRecast,
                    Action::SendToRitual,
                    Action::SendToScry,
                    Action::SendResponseToScry,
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
    assert!(tool.detail.editor().message().as_bytes().is_empty());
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
            side_page: false,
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

// ---- BX7: browser sightings and the Oracle pairing ---------------------------------

mod sightings {
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::{Duration, UNIX_EPOCH};

    use hexe_core::canary::pairing::{self, PairReport};
    use hexe_core::canary::sightings::{Sighting, Sink};
    use hexe_core::oast::{InteractionId, InteractionKind, InteractionSummary, OastSeq, PayloadId};

    use super::*;
    use crate::tools::findings::source::SourceExchange;

    const PID: &str = "c9tq0aaaaaaaaaaaaaaaaaaaaaaaaaxb4";

    fn pid() -> PayloadId {
        PayloadId::parse(PID).unwrap()
    }

    fn seen(
        n: u32,
        canary: &CanaryId,
        sink: Sink,
        url: &str,
        last_ms: i64,
        page: Option<i64>,
    ) -> Sighting {
        Sighting {
            n: u64::from(n),
            canary: canary.clone(),
            sink,
            url: url.to_owned(),
            frame_url: url.to_owned(),
            snippet: format!("<div class=\"bio\">{canary}</div>"),
            stack:
                "at render (https://shop.example/app.js:12:5)\nat https://shop.example/app.js:40:1"
                    .to_owned(),
            when_ms: last_ms,
            seen_ms: last_ms,
            last_ms,
            count: n,
            page,
        }
    }

    /// `populated()` with canary A's sightings, the DOM view on.
    fn dom_tool() -> Canary {
        let mut tool = populated();
        let a = tool.canaries[0].id.clone();
        let b = tool.canaries[1].id.clone();
        tool.sightings = vec![
            seen(
                1,
                &a,
                Sink::SetAttribute,
                "https://shop.example/search",
                1_766_138_560_000,
                None,
            ),
            seen(
                3,
                &a,
                Sink::InnerHtml,
                "https://shop.example/profile",
                1_766_138_592_000,
                Some(12),
            ),
            seen(
                1,
                &b,
                Sink::DocumentWrite,
                "https://shop.example/b",
                1_766_138_600_000,
                None,
            ),
        ];
        tool.source = SOURCES.len();
        tool.panes.set_focus(HITS);
        tool
    }

    fn callback(seq: i64) -> InteractionSummary {
        let at = UNIX_EPOCH + Duration::from_secs(1_766_142_000);
        InteractionSummary {
            seq: OastSeq(seq),
            id: InteractionId::new(format!("i{seq}")),
            kind: InteractionKind::Http,
            payload_id: pid(),
            custom_data: None,
            client_ip: IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)),
            client_port: 40_000,
            server_at: at,
            received_at: at,
            server: None,
            detail: "GET / HTTP/1.1".to_owned(),
        }
    }

    /// Pairs canary A and gives the tool its report (`own`: self-triggered).
    fn paired(tool: &mut Canary, callbacks: usize, own: bool) {
        tool.canaries[0].oast = Some(pid());
        let at = UNIX_EPOCH + Duration::from_secs(1_766_142_000);
        let loads = if own { vec![at] } else { Vec::new() };
        let cbs = (0..callbacks).map(|i| callback(i as i64)).collect();
        let report = pairing::report(pid(), cbs, callbacks, &loads);
        tool.pairing = Some((tool.canaries[0].id.clone(), Ok(report)));
    }

    #[test]
    fn the_source_cycle_ends_in_the_browser_dom_view() {
        let mut tool = populated();
        let mut cx = ToolCx::default();
        for _ in 0..SOURCES.len() {
            tool.command(CanaryCmd::HitsSource, &mut cx);
        }
        assert!(tool.dom());
        assert!(
            tool.filtered_hits().is_empty(),
            "hits are not listed in the DOM view"
        );
        tool.command(CanaryCmd::HitsSource, &mut cx);
        assert_eq!(tool.source, 0, "and wraps to all");
    }

    #[test]
    fn sightings_are_the_selected_canarys_newest_first_and_counted_unseen() {
        let mut tool = dom_tool();
        let shown: Vec<u64> = tool.shown_sightings().iter().map(|s| s.n).collect();
        assert_eq!(shown, [3, 1], "canary A's, newest first");
        assert_eq!(tool.hit_rows(), 2);
        tool.move_selection(5);
        assert_eq!(tool.sel_hit, 1, "clamped to the sightings");
        tool.seen_hits = tool.hits.len();
        assert_eq!(tool.unseen(), 3, "every sighting is unseen until shown");
        tool.seen_sightings = 3;
        assert_eq!(tool.unseen(), 0);
    }

    #[test]
    fn show_page_in_traffic_opens_the_page_row_or_says_why() {
        let mut tool = dom_tool();
        let mut cx = ToolCx::default();
        tool.command(CanaryCmd::HitShowInTraffic, &mut cx);
        let reqs = cx.take_requests();
        assert!(
            reqs.iter()
                .any(|r| matches!(r, AppRequest::ShowInTraffic { id, .. } if *id == HistoryId(12))),
            "{reqs:?}"
        );
        tool.sel_hit = 1;
        tool.command(CanaryCmd::HitShowInTraffic, &mut cx);
        let reqs = cx.take_requests();
        assert!(
            reqs.iter().any(
                |r| matches!(r, AppRequest::Toast(t, _) if t.starts_with("page not recorded"))
            ),
            "{reqs:?}"
        );
    }

    /// QA-3052: a sighting's row menu says `Show page in Traffic` and
    /// offers `Create finding from this`, refused with the pairing's reason
    /// until a callback comes from elsewhere, then enabled.
    #[test]
    fn a_sighting_row_menu_offers_the_page_and_a_finding() {
        let mut tool = dom_tool();
        tool.pairing = Some((tool.canaries[0].id.clone(), Ok(PairReport::not_paired())));
        let menu = tool.context_menu(&MenuTarget::Keyboard).expect("a menu");
        let labels: Vec<&str> = menu.entries().iter().map(Entry::label).collect();
        assert!(labels.contains(&"Show page in Traffic"), "{labels:?}");
        assert!(!labels.contains(&"Show in Traffic"), "{labels:?}");
        let create = Action::Findings(crate::action::FindingsCmd::CreateFrom);
        let row = menu
            .entries()
            .iter()
            .find(|e| matches!(e, Entry::Item(i) if i.action == create))
            .expect("Create finding from this");
        assert_eq!(row.label(), "Create finding from this");
        assert!(!row.enabled());
        assert_eq!(
            row.reason_text().as_deref(),
            Some("not paired · pair it with an Oracle payload")
        );
        paired(&mut tool, 1, false);
        let menu = tool.context_menu(&MenuTarget::Keyboard).expect("a menu");
        let row = menu
            .entries()
            .iter()
            .find(|e| matches!(e, Entry::Item(i) if i.action == create))
            .expect("Create finding from this");
        assert!(row.enabled(), "a callback from elsewhere: enabled");
    }

    #[test]
    fn a_finding_is_refused_until_a_callback_comes_from_elsewhere() {
        let mut tool = dom_tool();
        assert_eq!(tool.finding_source().unwrap_err(), "loading");
        tool.pairing = Some((tool.canaries[0].id.clone(), Ok(PairReport::not_paired())));
        assert_eq!(
            tool.finding_source().unwrap_err(),
            "not paired · pair it with an Oracle payload"
        );
        paired(&mut tool, 0, false);
        assert_eq!(tool.finding_source().unwrap_err(), "no Oracle callback yet");
        paired(&mut tool, 2, true);
        assert_eq!(
            tool.finding_source().unwrap_err(),
            "self-triggered · HEXE's own browser called it"
        );
        paired(&mut tool, 2, false);
        let src = tool.finding_source().unwrap();
        let SourceExchange::Paired { row, extra } = &src.exchange else {
            panic!("{:?}", src.exchange)
        };
        assert_eq!(*row, Some(HistoryId(12)), "the page's row first");
        assert_eq!(extra.len(), 2, "a note and the attachment");
        let draft = src.draft("me");
        assert_eq!(
            draft.title,
            "Canary admin-id reached innerHTML and called back"
        );
        assert_eq!(draft.status, hexe_core::findings::Status::Draft);
        assert_eq!(draft.author, "me");
        // Without its page row, the canary's first traffic hit.
        tool.sel_hit = 1;
        let src = tool.finding_source().unwrap();
        let SourceExchange::Paired { row, .. } = &src.exchange else {
            panic!()
        };
        assert_eq!(*row, Some(HistoryId(204)));
    }

    #[test]
    fn the_pair_field_pairs_unpairs_and_refuses_junk() {
        let mut app = crate::testkit::App::sized(120, 40);
        let mut tool = populated();
        tool.canaries[0].oast = Some(pid());
        app.install(Box::new(tool));
        app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
        app.act(crate::action::Action::Canary(CanaryCmd::Pair));
        let screen = app.screen();
        assert!(screen.contains("┏ Pair with Oracle"), "{screen}");
        assert!(
            screen.contains("Oracle payload (id or host · empty unpairs)"),
            "{screen}"
        );
        assert!(
            screen.contains(&PID[PID.len() - 20..]),
            "prefilled: {screen}"
        );
        assert!(screen.contains("[ Pair ]"), "{screen}");
        app.act(crate::action::Action::Cancel);
        assert!(!app.screen().contains("┏ Pair with Oracle"));
    }

    #[test]
    fn the_paired_marker_shows_in_the_list() {
        let mut tool = populated();
        tool.canaries[0].oast = Some(pid());
        let screen = draw_tool(&tool, 90, 24);
        assert!(screen.contains("●⇄cnry_AAAAbbbb11"), "{screen}");
        assert!(screen.contains("● cnry_CCCCdddd22"), "{screen}");
    }

    #[test]
    fn hostile_sighting_text_is_cleaned() {
        let mut tool = dom_tool();
        tool.sightings[1].snippet = "a\u{1b}[31mred\u{202e}cnry_AAAAbbbb11".to_owned();
        tool.sightings[1].url = "https://shop.example/\u{1b}]0;x\u{7}".to_owned();
        let screen = draw_tool(&tool, 200, 60);
        assert!(!screen.contains('\u{1b}'), "{screen}");
        assert!(!screen.contains('\u{202e}'), "{screen}");
    }

    #[test]
    fn snapshot_canary_sightings() {
        let mut tool = dom_tool();
        paired(&mut tool, 1, false);
        insta::assert_snapshot!("canary_sightings_80x24", draw_tool(&tool, 80, 24));
        insta::assert_snapshot!("canary_sightings_200x60", draw_tool(&tool, 200, 60));
        let mut empty = dom_tool();
        empty.sightings.clear();
        insta::assert_snapshot!("canary_sightings_empty_80x24", draw_tool(&empty, 80, 24));
    }

    /// BX7 on the tree (ST5): in the browser DOM view the hit table's rows
    /// are the sightings (`sighting-<n>`, page URL untrusted), every drawn
    /// row is a node, the viewer names the sighting, and a paired canary's
    /// row says so.
    #[test]
    fn the_dom_view_is_on_the_tree() {
        use crate::dispatch::View as TreeView;
        let mut tool = dom_tool();
        paired(&mut tool, 1, false);
        tool.list_rows = 5;
        tool.hits_rows = 5;
        let view = TreeView::ported(tool.tree());
        assert_eq!(view.tree().problems(), [], "build problems");
        assert_eq!(view.chain(), tool.focus_chain());
        let rows: Vec<_> = view
            .tree()
            .preorder()
            .filter(|n| {
                n.role == hexe_core::tree::Role::Row && n.label.text.starts_with("sighting ")
            })
            .collect();
        assert_eq!(rows.len(), 2, "canary A's two sightings");
        let page = view
            .tree()
            .preorder()
            .find(|n| {
                n.role == hexe_core::tree::Role::Cell
                    && n.value
                        .as_ref()
                        .is_some_and(|v| v.text.contains("shop.example/profile"))
            })
            .and_then(|n| n.value.clone());
        assert_eq!(
            page.map(|v| v.origin),
            Some(hexe_core::tree::Origin::Target),
            "the page URL is page-reported"
        );
        let a = view
            .tree()
            .preorder()
            .find(|n| n.label.text == "cnry_AAAAbbbb11")
            .and_then(|n| n.description.clone());
        assert_eq!(a.map(|d| d.text).as_deref(), Some("active · paired"));
        insta::assert_snapshot!(
            "tree__signals__canary_dom",
            crate::tree::snapshot(view.tree())
        );

        let mut app = crate::testkit::App::sized(120, 40);
        app.install(Box::new(dom_tool()));
        app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
        let (x, y) =
            app.find(|t| matches!(t, crate::hit::HitTarget::Row { pane, .. } if *pane == HITS));
        assert!(
            app.hits().node_at(x, y).is_some(),
            "the sighting row is a node"
        );
    }

    #[test]
    fn snapshot_canary_pair_field() {
        let mut tool = populated();
        tool.open_field(FieldKind::Pair(tool.canaries[0].id.clone()));
        insta::assert_snapshot!("canary_pair_field_80x24", draw_tool(&tool, 80, 24));
    }
}

/// ST5 lane C: Signals › canary on the semantic tree (`tree.rs`, schema
/// in `docs/ux/oracle.md` §20): the chain is the pane chain in
/// every state, the snapshot, and the drawn controls are nodes.
mod canary_tree {
    use super::*;
    use crate::dispatch::View as TreeView;

    fn view_of(c: &Canary) -> TreeView {
        TreeView::ported(c.tree())
    }

    /// Behaviour unchanged: the tree's focus path gives the pane chain.
    #[test]
    fn the_chain_is_the_pane_chain_in_every_state() {
        let mut c = populated();
        c.list_rows = 5;
        c.hits_rows = 5;
        for pane in [LIST, FORMS, HITS, DETAIL] {
            c.panes.set_focus(pane);
            assert_eq!(view_of(&c).chain(), c.focus_chain(), "pane {pane}");
        }
        c.open_field(FieldKind::New);
        assert_eq!(view_of(&c).chain(), c.focus_chain(), "field open");
        let empty = Canary::default();
        assert_eq!(view_of(&empty).chain(), empty.focus_chain(), "empty");
    }

    /// The tree builds cleanly; the selected token row has the focus;
    /// only the form chips, the dialog's buttons and the sort headings
    /// offer actions — none to agents but a sort (the lane B decision:
    /// a sort only reorders what the view shows).
    #[test]
    fn the_selected_token_has_the_focus() {
        let mut c = populated();
        c.list_rows = 5;
        let v = view_of(&c);
        assert_eq!(v.tree().problems(), [], "build problems");
        let last = v.focus().last().map(|n| n.label.text.clone());
        assert_eq!(last.as_deref(), Some("cnry_AAAAbbbb11"));
        for n in v.tree().preorder() {
            for a in &n.actions {
                if a.agent == hexe_core::tree::AgentExposure::Never {
                    continue;
                }
                assert!(
                    matches!(
                        v.resolve(n.id, a.name.as_str()),
                        Some(crate::action::Action::Canary(CanaryCmd::SortBy(_)))
                    ),
                    "{} is agent-exposed",
                    a.name
                );
            }
        }
    }

    /// The tree of two canaries, the first's three hits, a hit loaded.
    #[test]
    fn tree_snapshot() {
        let mut c = populated();
        c.list_rows = 5;
        c.hits_rows = 5;
        let v = view_of(&c);
        insta::assert_snapshot!("tree__signals__canary", crate::tree::snapshot(v.tree()));
    }

    /// Every verb the hit viewer's node offers is one Canary takes.
    #[test]
    fn the_hit_viewers_verbs_are_handled() {
        let mut c = one_exchange();
        let mut cx = ToolCx::new(None);
        c.panes.set_focus(HITS);
        c.load_detail(&mut cx);
        answer_load(&mut c, &mut cx);
        c.panes.set_focus(DETAIL);
        crate::ui::roles::message::tests::verbs_are_handled(&mut c);
    }

    /// A loaded hit's viewer is the message role's node: the view switch,
    /// the exchange verbs, and a caret that the keys and a drag move
    /// (before, the pane took no key at all).
    #[test]
    fn the_hit_viewer_is_the_message_role() {
        let mut c = one_exchange();
        let mut cx = ToolCx::new(None);
        c.panes.set_focus(HITS);
        c.load_detail(&mut cx);
        answer_load(&mut c, &mut cx);
        c.panes.set_focus(DETAIL);
        let v = view_of(&c);
        insta::assert_snapshot!("tree__signals__canary_hit", crate::tree::snapshot(v.tree()));
        // Every action the viewer lists resolves; none but the view
        // switch is an agent's.
        let viewer = v
            .tree()
            .get(crate::tools::canary::tree::Ids::viewer())
            .expect("the viewer");
        assert_eq!(
            viewer.role,
            hexe_core::tree::Role::RequestView { editable: false }
        );
        for a in &viewer.actions {
            assert!(v.resolve(viewer.id, a.name.as_str()).is_some(), "{a:?}");
            // The pivot on the exchange's entity is the dispatcher's, and
            // an agent may open it (navigation).
            let agent = if a.name.as_str() == "graph.pivot_open" {
                hexe_core::tree::AgentExposure::Read
            } else {
                hexe_core::tree::AgentExposure::Never
            };
            assert_eq!(a.agent, agent, "{a:?}");
        }
        // The keys reach the pane: hex and back, select all, a caret move.
        assert_eq!(
            c.handle(&Action::View(crate::action::ViewCmd::Hex), &mut cx),
            Handled::Yes
        );
        assert_eq!(c.detail.view(), crate::tools::peek::MsgView::Hex);
        assert_eq!(
            c.handle(&Action::View(crate::action::ViewCmd::Raw), &mut cx),
            Handled::Yes
        );
        assert_eq!(c.handle(&Action::SelectAll, &mut cx), Handled::Yes);
        assert!(c
            .focused_editor()
            .is_some_and(|f| f.editor.selected_bytes().starts_with(b"GET /search")));
        // The one id for "this exchange in Traffic" runs the hit's own.
        cx.take_requests();
        assert_eq!(c.handle(&Action::ShowInTraffic, &mut cx), Handled::Yes);
        assert!(cx.take_requests().iter().any(|r| matches!(
            r,
            AppRequest::ShowInTraffic { id, .. } if *id == HistoryId(3)
        )));
        // Its menu is the shared one after the side switch.
        let menu = c.context_menu(&MenuTarget::Keyboard).expect("a menu");
        let labels: Vec<&str> = menu.entries().iter().map(|e| e.label()).collect();
        for want in [
            "Send to Recast",
            "Send to Ritual",
            "Copy",
            "Show in Traffic",
            "View: hex",
        ] {
            assert!(labels.contains(&want), "{want} in {labels:?}");
        }
    }

    /// Every form chip and row drawn is a node; a chip's press is its
    /// toggle.
    #[test]
    fn the_drawn_controls_are_nodes() {
        let mut app = crate::testkit::App::sized(120, 40);
        app.install(Box::new(populated()));
        app.act(crate::action::Action::SelectTab(ToolId::Canary.tab()));
        let (x, y) = app.find(|t| {
            matches!(t, crate::hit::HitTarget::Button(a)
                if **a == crate::action::Action::Canary(CanaryCmd::FormToggle(2)))
        });
        assert!(app.hits().node_at(x, y).is_some(), "the chip is a node");
        app.click(x, y);
        assert!(canary_of(&app).forms_hidden.contains(&1));
        let (x, y) =
            app.find(|t| matches!(t, crate::hit::HitTarget::Row { pane, .. } if *pane == HITS));
        assert!(app.hits().node_at(x, y).is_some(), "the hit row is a node");
    }
}
