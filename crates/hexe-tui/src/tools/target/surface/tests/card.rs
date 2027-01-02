//! The Map lens's node card (U9, `map.md` §7–§11, G9–G13): mocks 9, 10
//! and 12 as snapshots at the check sizes and depths, drill-in with the
//! breadcrumb trail and back/forward, the tree-follows rule, Next rows run
//! only at the node the card shows (never retargeted), disabled rows with
//! their reason, `! intrusive`, the request preview (L18 header) and the
//! opened exchange inside the Map, the splitter by drag and by key with
//! its persistence, hostile text, and the frame budget.

use std::time::{Duration, Instant};

use hexe_core::actions::ActionClass;
use hexe_core::findings::FindingId;
use hexe_core::graph::view::{EntityCard, EntityRef};
use hexe_core::graph::{
    Card, CardRow, CardValue, Count, EdgeKind, FactKind, FactValue, HistoryFilter, NodeId,
    OrchestrateTarget, Pivot, PivotAction, PivotGroup, Section, SectionKind,
};
use hexe_core::history::{HistoryId, HistoryRecord};
use hexe_core::http::HttpMessage;

use super::super::super::card::{wrap_old, Act, Line};
use super::super::super::{SURF_CARD, SURF_TREE};
use crate::tools::LensData;
use crate::tools::ToolView;

fn fid(n: i64) -> FindingId {
    let mut b = [0u8; 16];
    b[0] = u8::try_from(n.rem_euclid(256)).unwrap_or(0);
    FindingId::from_bytes(b)
}
use super::super::super::tests::{Call, Fake};
use super::*;
use crate::tools::{AppRequest, ToolCx};

// ---- mock cards (mocks 9, 10, 12) -------------------------------------------

fn sec(kind: SectionKind, rows: Vec<CardRow>, total: Option<Count>) -> Section {
    Section {
        kind,
        total,
        rows,
        more: None,
    }
}

fn fact(kind: FactKind, v: &str) -> CardRow {
    CardRow::Fact {
        kind,
        value: FactValue::Text(v.to_owned()),
        warn: false,
    }
}

fn req(id: i64, status: u16, size: u64, source: &str, note: Option<&str>) -> CardRow {
    CardRow::Request {
        id: HistoryId(id),
        method: "POST".to_owned(),
        url: "/api/v1/cart".to_owned(),
        status: Some(status),
        size: Some(size),
        source: source.to_owned(),
        note: note
            .and_then(|n| n.split_once(' '))
            .map(|(name, v)| {
                vec![hexe_core::graph::Change {
                    name: name.to_owned(),
                    value: CardValue::plain(v),
                }]
            })
            .unwrap_or_default(),
    }
}

fn traffic(n: usize, path: Option<&str>) -> CardRow {
    CardRow::Next(Pivot::counted(
        PivotGroup::Related,
        format!("these {n} requests in Traffic"),
        PivotAction::FilterHistory(HistoryFilter {
            host: Some("shop.acme.test".into()),
            port: Some(443),
            path_prefix: path.map(str::to_owned),
            ..Default::default()
        }),
        Count::Exact(n),
    ))
}

/// Mock 9's endpoint card: `/api/v1/cart`.
pub(super) fn cart_card() -> Card {
    Card {
        node: NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/api/v1/cart".into(),
        },
        sections: vec![
            sec(
                SectionKind::Requests,
                vec![
                    req(11, 201, 193, "proxy", None),
                    req(21, 201, 193, "recast", None),
                    req(22, 400, 231, "recast", Some("qty 0")),
                    req(23, 201, 194, "recast", Some("qty -3")),
                ],
                Some(Count::Exact(4)),
            ),
            sec(
                SectionKind::Params,
                vec![
                    CardRow::Param {
                        taxonomy: "body.json.value".into(),
                        name: "sku".into(),
                        values: vec![CardValue::plain("A-1001")],
                        distinct: Count::Exact(1),
                    },
                    CardRow::Param {
                        taxonomy: "body.json.value".into(),
                        name: "qty".into(),
                        values: vec![
                            CardValue::plain("3"),
                            CardValue::plain("0"),
                            CardValue::plain("-3"),
                        ],
                        distinct: Count::Exact(3),
                    },
                    CardRow::Param {
                        taxonomy: "body.json.value".into(),
                        name: "coupon".into(),
                        values: vec![CardValue::plain("WELCOME10")],
                        distinct: Count::Exact(1),
                    },
                ],
                Some(Count::Exact(3)),
            ),
            sec(
                SectionKind::Cookies,
                vec![CardRow::Cookie {
                    name: "sid".into(),
                    value: CardValue::of("sid", "c0ffee1234", true),
                    requests: Count::Exact(17),
                }],
                Some(Count::Exact(1)),
            ),
            sec(
                SectionKind::Findings,
                vec![CardRow::Finding {
                    id: fid(1),
                    label: "F-1".into(),
                    severity: hexe_core::findings::Severity::High,
                    title: "Order quantity accepts negative values".into(),
                    evidence: Some(HistoryId(23)),
                }],
                Some(Count::Exact(1)),
            ),
            sec(
                SectionKind::Next,
                vec![
                    CardRow::Next(Pivot::new(
                        PivotGroup::Scan,
                        "insertion points on #23 · in Recast",
                        PivotAction::RevealInsertion(HistoryId(23)),
                    )),
                    CardRow::Next(Pivot::new(
                        PivotGroup::Send,
                        "recast #23",
                        PivotAction::SendToRecast(HistoryId(23)),
                    )),
                    CardRow::Next(Pivot::new(
                        PivotGroup::Send,
                        "ritual on #23",
                        PivotAction::SendToRitual(HistoryId(23)),
                    )),
                    traffic(4, Some("/api/v1/cart")),
                ],
                None,
            ),
        ],
    }
}

fn orch(t: &Target, id: &str, tool: &str, port: u16, class: ActionClass) -> PivotAction {
    let host = t
        .services
        .hosts()
        .iter()
        .find(|h| t.services.services_of(h.id).any(|s| s.port == port))
        .or_else(|| t.services.hosts().first())
        .cloned()
        .expect("a host");
    let service = t
        .services
        .services_of(host.id)
        .find(|s| s.port == port)
        .cloned()
        .unwrap_or_else(|| super::service(9, host.id.0, port, "x", None, None));
    PivotAction::Orchestrate(Box::new(OrchestrateTarget {
        action_id: id.into(),
        tool: tool.into(),
        label: id.into(),
        host,
        service,
        class,
    }))
}

/// Mock 10's host card: `shop.acme.test`.
fn host_card(t: &Target) -> Card {
    let node = |port: u16, label: &str, detail: &str| CardRow::Node {
        node: NodeId::Service {
            host: "shop.acme.test".into(),
            port,
        },
        label: label.into(),
        detail: detail.into(),
        note: None,
    };
    Card {
        node: NodeId::Host("shop.acme.test".into()),
        sections: vec![
            sec(
                SectionKind::Facts,
                vec![
                    fact(FactKind::Address, "192.0.2.10"),
                    fact(FactKind::Names, "shop.acme.test certificate"),
                    CardRow::Fact {
                        kind: FactKind::Unverified,
                        value: FactValue::Text("! www.acme.test ptr · unverified".into()),
                        warn: true,
                    },
                    fact(FactKind::Os, "Linux 5.0 - 6.2  nmap guess · 95%"),
                    CardRow::Fact {
                        kind: FactKind::Seen,
                        value: FactValue::Seen(super::at(0), super::at(100_000)),
                        warn: false,
                    },
                    fact(FactKind::Scope, "rule *.acme.test"),
                ],
                None,
            ),
            sec(
                SectionKind::Services,
                vec![
                    node(22, "22 ssh", "OpenSSH 9.7p1"),
                    node(80, "80 http", "nginx"),
                    node(443, "443 https", "nginx 1.24.0"),
                    node(8080, "8080 http", "Jetty 11"),
                ],
                Some(Count::Exact(4)),
            ),
            sec(
                SectionKind::Findings,
                vec![
                    CardRow::Finding {
                        id: fid(1),
                        label: "F-1".into(),
                        severity: hexe_core::findings::Severity::High,
                        title: "Order quantity accepts negative values".into(),
                        evidence: Some(HistoryId(23)),
                    },
                    CardRow::Finding {
                        id: fid(2),
                        label: "F-2".into(),
                        severity: hexe_core::findings::Severity::Medium,
                        title: "Stack trace in error response".into(),
                        evidence: Some(HistoryId(12)),
                    },
                ],
                Some(Count::Exact(2)),
            ),
            sec(
                SectionKind::Credentials,
                vec![CardRow::Node {
                    node: NodeId::Cred("c1".into()),
                    label: "shop admin".into(),
                    detail: "password · admin@acme.test".into(),
                    note: None,
                }],
                Some(Count::Exact(1)),
            ),
            sec(
                SectionKind::Next,
                vec![
                    CardRow::Next(Pivot::new(
                        PivotGroup::Orchestrate,
                        "ffuf: common paths · on 8080",
                        orch(t, "web.ffuf.common", "ffuf", 8080, ActionClass::Active),
                    )),
                    CardRow::Next(Pivot::new(
                        PivotGroup::Orchestrate,
                        "sslscan: protocols, ciphers, certificate · on 443",
                        orch(t, "tls.sslscan", "sslscan", 443, ActionClass::Passive),
                    )),
                    CardRow::Next(
                        Pivot::new(
                            PivotGroup::Orchestrate,
                            "nmap: service scan · on 22",
                            orch(t, "nmap.sv", "nmap", 22, ActionClass::Active),
                        )
                        .disabled("needs nmap · not installed"),
                    ),
                    traffic(23, None),
                ],
                None,
            ),
            sec(
                SectionKind::Imports,
                vec![CardRow::Import {
                    file: "scan1.xml".into(),
                    at: super::at(0),
                    what: "3 new services".into(),
                    command: Some("nmap -sV -oX scan1.xml 192.0.2.0/24".into()),
                }],
                Some(Count::Exact(1)),
            ),
        ],
    }
}

/// Mock 12's service card: `445 smb`.
fn smb_card(t: &Target) -> Card {
    Card {
        node: NodeId::Service {
            host: "fs01.corp.acme.test".into(),
            port: 445,
        },
        sections: vec![
            sec(
                SectionKind::Facts,
                vec![
                    fact(FactKind::Product, "Windows Server 2016"),
                    fact(FactKind::Smb, "signing not required · SMBv1 on"),
                    CardRow::Fact {
                        kind: FactKind::Seen,
                        value: FactValue::Seen(super::at(0), super::at(60)),
                        warn: false,
                    },
                ],
                None,
            ),
            sec(
                SectionKind::Findings,
                vec![CardRow::Finding {
                    id: fid(3),
                    label: "F-3".into(),
                    severity: hexe_core::findings::Severity::High,
                    title: "SMB signing not required".into(),
                    evidence: None,
                }],
                Some(Count::Exact(1)),
            ),
            sec(
                SectionKind::Credentials,
                vec![CardRow::Node {
                    node: NodeId::Cred("c2".into()),
                    label: "lab admin".into(),
                    detail: "password · CORP\\admin".into(),
                    note: Some("on host".into()),
                }],
                Some(Count::Exact(1)),
            ),
            sec(
                SectionKind::Jobs,
                vec![CardRow::Job {
                    id: 9,
                    label: "smb enumeration".into(),
                    tool: "nxc".into(),
                    at: super::at(1_800),
                    state: "done".into(),
                }],
                Some(Count::Exact(1)),
            ),
            sec(
                SectionKind::Next,
                vec![
                    CardRow::Next(Pivot::new(
                        PivotGroup::Orchestrate,
                        "nxc: list shares · on 445",
                        orch(t, "smb.nxc.shares", "nxc", 445, ActionClass::Active),
                    )),
                    CardRow::Next(Pivot::new(
                        PivotGroup::Orchestrate,
                        "nxc: spray · on 445",
                        orch(t, "smb.nxc.spray", "nxc", 445, ActionClass::Intrusive),
                    )),
                ],
                None,
            ),
        ],
    }
}

pub(super) fn record(id: i64) -> HistoryRecord {
    let body = r#"{"sku":"A-1001","qty":-3,"coupon":"WELCOME10"}"#;
    let request = format!(
        "POST /api/v1/cart HTTP/1.1\r\nHost: shop.acme.test\r\nCookie: sid=c0ffee1234\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let response = "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 25\r\n\r\n{\"ok\": true, \"items\": -3}";
    let mut summary = super::summary(
        id,
        "shop.acme.test",
        "POST",
        "/api/v1/cart",
        201,
        MimeKind::Json,
    );
    summary.source = ToolSource::Recast;
    summary.response_len = Some(194);
    summary.timings.total = Some(Duration::from_millis(4));
    HistoryRecord {
        summary,
        request: HttpMessage::request(request.into_bytes()),
        response: Some(HttpMessage::response(response.as_bytes().to_vec())),
        request_original: None,
    }
}

// ---- helpers --------------------------------------------------------------

fn target_mut(a: &mut App) -> &mut Target {
    a.state.tools[ToolId::Target.index()]
        .as_any_mut()
        .and_then(|t| t.downcast_mut::<Target>())
        .expect("the Target tool")
}

fn target(a: &App) -> &Target {
    a.state.tools[ToolId::Target.index()]
        .as_any()
        .and_then(|t| t.downcast_ref::<Target>())
        .expect("the Target tool")
}

/// The app at `w`×`h` on `label`, its card landed (`card`) and #23
/// previewed.
fn app_on(label: &str, w: u16, h: u16, card: impl Fn(&Target) -> Card) -> App {
    let mut t = mock_target();
    select(&mut t, label);
    let mut a = lens_app(t, w, h);
    land(&mut a, card);
    a
}

fn land(a: &mut App, card: impl Fn(&Target) -> Card) {
    let t = target_mut(a);
    t.card_sync(None);
    let c = card(t);
    t.card_land_for_test(c);
    t.card_record_for_test(record(23));
    a.state.dirty = true;
    a.settle();
}

/// Redraws after a test changed the tool behind the app's back.
fn redraw(a: &mut App) {
    a.state.dirty = true;
    a.settle();
}

fn lines(t: &Target) -> Vec<Line> {
    t.card_state()
        .shown
        .as_ref()
        .map(|s| s.lines.clone())
        .unwrap_or_default()
}

fn select_line(t: &mut Target, want: impl Fn(&Line) -> bool) {
    let i = lines(t).iter().position(want).expect("a line");
    assert!(t.card.select(i));
}

fn text_of(l: &Line) -> String {
    match l {
        Line::Row { segs, .. } => segs.iter().map(|s| s.text.as_str()).collect(),
        Line::Fact { value, .. } => value.clone(),
        Line::Issue { text, .. } => text.clone(),
        Line::Rule { title, .. } => (*title).to_owned(),
    }
}

// ---- snapshots against the mocks ------------------------------------------------

#[test]
fn mock_9_the_endpoint_card_at_160x45_and_200x60() {
    for (w, h) in [(160, 45), (200, 60)] {
        let a = app_on("cart", w, h, |_| cart_card());
        assert_screen!(a, "map_card_cart");
    }
}

#[test]
fn mock_10_the_host_card_at_120x40() {
    let a = app_on("shop.acme.test", 120, 40, host_card);
    assert_screen!(a, "map_card_host");
    let s = a.screen();
    // L18 and §16 #4: no `in scope` repeated in Facts › Scope.
    assert!(s.contains("rule *.acme.test"), "{s}");
    // MAP-E2: the rows of a tool that is not installed are one line.
    assert!(s.contains("install nmap for 1 more action here"), "{s}");
}

#[test]
fn the_cards_in_sixteen_colours_and_none() {
    for (w, h, label) in [(120, 40, "shop.acme.test"), (160, 45, "cart")] {
        let mut a = if label == "cart" {
            app_on(label, w, h, |_| cart_card())
        } else {
            app_on(label, w, h, host_card)
        };
        insta::assert_snapshot!(format!("map_card_{w}x{h}_c16"), a.styled_at(Depth::C16));
        insta::assert_snapshot!(format!("map_card_{w}x{h}_none"), a.styled_at(Depth::None));
    }
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    insta::assert_snapshot!("map_card_160x45_styled", a.styled());
}

#[test]
fn mock_12_the_compact_peek_and_the_whole_card_at_80x24() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    let mut a = lens_app(t, 80, 24);
    a.keys("v");
    a.settle();
    land(&mut a, smb_card);
    assert_screen!(a, "map_card_peek_smb");
    let s = a.screen();
    assert!(s.contains("! intrusive"), "{s}");
    assert!(s.contains("close peek"), "{s}");
    // `Enter` opens the whole card; `Esc` comes back to the tree.
    a.keys("v enter");
    a.settle();
    assert_screen!(a, "map_card_whole_smb");
    // `Card › 445 smb` goes bare (`Map`) at 80 columns so the kept hints
    // keep their room (L12 give-way); the card is open.
    assert!(target(&a).surface.card_open);
    a.keys("esc");
    a.settle();
    assert!(a.screen().contains("• visited"), "{}", a.screen());
}

/// QA-3007: shrinking the window with the card focused gives the tree the
/// keys back — the focus never stays on a pane the narrow layout does not
/// draw. The opened whole card, which is drawn at 80 cells too, keeps it.
#[test]
fn shrinking_moves_the_focus_off_the_hidden_card() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    // Wide: the card sits beside the tree and holds the focus.
    t.set_level(crate::shell::levels::Level::Two);
    t.surface_panes.set_focus(SURF_CARD);
    // Shrink under 100 cells: the card is no longer drawn beside the
    // tree, so the tree takes the focus back.
    t.set_level(crate::shell::levels::Level::One);
    assert_eq!(t.surface_panes.focus(), SURF_TREE);
    // The tree has the keys again: Enter opens the whole card.
    let mut cx = crate::tools::ToolCx::default();
    t.handle(&Action::Confirm, &mut cx);
    assert!(t.surface.card_open);
    assert_eq!(t.surface_panes.focus(), SURF_CARD);
    // The opened card is drawn at 80 cells: its focus survives a resize.
    t.set_level(crate::shell::levels::Level::One);
    assert_eq!(t.surface_panes.focus(), SURF_CARD);
    // Widening keeps the card's focus and closes the overlay.
    t.set_level(crate::shell::levels::Level::Two);
    assert_eq!(t.surface_panes.focus(), SURF_CARD);
    assert!(!t.surface.card_open);
}

/// QA-EG2-2, QA-EG2-3, QA-EG5-7: when rows land after a data change, the
/// card on screen is asked again against them. A re-ask made at the change
/// notice, before the build landed, baked the previous rows — the card
/// lagged one change behind (a stale request count, a deleted finding's
/// severity chip) until the next change. A rebuild with no data change (a
/// fold, a filter) asks nothing: the card and its cache stay.
#[test]
fn a_landed_rebuild_asks_the_card_again() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.level = crate::shell::levels::Level::Two;
    // The standing node follows the selection, then the first ask (whatever
    // state the card starts in) and its answer.
    t.card_sync(None);
    let _ = t.card_state_mut().want();
    let card = smb_card(&t);
    t.card_land_for_test(card);
    assert!(t.card_state().current());
    // Answered and current: served without a new ask...
    assert!(t.card_state_mut().want().is_none(), "current: no ask");
    // ...a rebuild of the same data (a fold) asks nothing...
    t.surface_refresh();
    assert!(
        t.card_state_mut().want().is_none(),
        "a rebuild with no data change asks nothing"
    );
    // ...but rows landing after a change ask it again.
    let mut cx = crate::tools::ToolCx::default();
    t.on_notice(&crate::engine::EngineNotice::FindingsResync, None, &mut cx);
    let _ = t.card_state_mut().want();
    let card = smb_card(&t);
    t.card_land_for_test(card);
    assert!(t.card_state_mut().want().is_none(), "answered: no ask");
    t.surface_refresh();
    assert!(
        t.card_state_mut().want().is_some(),
        "the landing asks the card again"
    );
    // And once that answer landed, nothing asks again until the next
    // landing.
    let card = smb_card(&t);
    t.card_land_for_test(card);
    assert!(t.card_state_mut().want().is_none(), "answered: no ask");
}

/// QA-EG2-3: a finding deleted while its severity chip is on the card.
/// The change notice re-asks the card at once — before the re-read rows
/// land, so that answer still bakes the chip. The rows that land after
/// the re-read must ask it again, or the chip stays until the next change.
#[test]
fn a_deleted_findings_chip_asks_the_card_again_after_the_rows_land() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let _ = t.card_state_mut().want();
    let card = smb_card(&t);
    t.card_land_for_test(card);
    assert!(t.card_state_mut().want().is_none(), "current: no ask");
    // The change notice re-asks the card at once...
    let mut cx = crate::tools::ToolCx::default();
    t.on_notice(&crate::engine::EngineNotice::FindingsResync, None, &mut cx);
    assert!(
        t.card_state_mut().want().is_some(),
        "the notice re-asks the card"
    );
    // ...and that answer lands still baking the previous rows.
    let card = smb_card(&t);
    t.card_land_for_test(card);
    assert!(t.card_state_mut().want().is_none(), "answered: no ask");
    // The re-read rows land: the card is asked again against them.
    t.surface_refresh();
    assert!(
        t.card_state_mut().want().is_some(),
        "the landed rows ask the card again"
    );
}

/// QA-EG5-7: a burst of traffic while the host card is on screen. A row
/// added arms only the debounced rebuild at the notice, so the card is
/// re-asked when the fresh rows land — without that it kept the previous
/// count until the next change.
#[test]
fn a_traffic_burst_asks_the_card_again_when_the_rows_land() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let _ = t.card_state_mut().want();
    let card = host_card(&t);
    t.card_land_for_test(card);
    assert!(t.card_state_mut().want().is_none(), "current: no ask");
    // Traffic arrives: the notice alone asks nothing...
    let mut cx = crate::tools::ToolCx::default();
    let s = summary(
        1000,
        "shop.acme.test",
        "GET",
        "/account",
        200,
        MimeKind::Html,
    );
    t.on_notice(
        &crate::engine::EngineNotice::HistoryAdded {
            summary: Box::new(s),
            total: 100,
        },
        None,
        &mut cx,
    );
    assert!(
        t.card_state_mut().want().is_none(),
        "the notice alone asks nothing"
    );
    // ...and the rows that land ask the card again.
    t.surface_refresh();
    assert!(
        t.card_state_mut().want().is_some(),
        "the landed rows ask the card again"
    );
}

#[test]
fn the_preview_rule_is_the_exchange_header_never_the_request_line() {
    let a = app_on("cart", 160, 45, |_| cart_card());
    let s = a.screen();
    let rule = s
        .lines()
        .find(|l| l.contains("#23 · recast"))
        .unwrap_or_else(|| panic!("no preview rule: {s}"));
    assert!(!rule.contains("POST /api"), "L18: {rule}");
    assert!(rule.contains("194 B"), "{rule}");
    assert!(rule.contains("brief") && rule.contains("raw"), "{rule}");
    // The body has the request line.
    assert!(s.contains("POST /api/v1/cart HTTP/1.1"), "{s}");
}

// ---- drill-in, back, forward, breadcrumb, tree follows -----------------------------

#[test]
fn a_param_drills_in_with_a_trail_and_esc_goes_back() {
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    a.keys("enter");
    a.settle();
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapCard));
    {
        let t = target_mut(&mut a);
        select_line(t, |l| {
            text_of(l).contains("qty")
                && matches!(
                    l,
                    Line::Row {
                        act: Act::Drill { .. },
                        ..
                    }
                )
        });
    }
    a.keys("enter");
    a.settle();
    let t = target(&a);
    assert_eq!(t.card.trail.len(), 1);
    assert_eq!(
        t.card.standing().and_then(|k| k.to_node()),
        Some(NodeId::ParamName("qty".into()))
    );
    // The generic card lands; the trail shows in the card's line.
    land(&mut a, |_| Card {
        node: NodeId::ParamName("qty".into()),
        sections: vec![sec(
            SectionKind::Related(EdgeKind::AppearedIn),
            vec![CardRow::Node {
                node: NodeId::Request(HistoryId(11)),
                label: "POST /api/v1/cart".into(),
                detail: "201 · shop.acme.test".into(),
                note: None,
            }],
            Some(Count::Exact(1)),
        )],
    });
    let s = a.screen();
    // EG5 (P2): the single-method path's title names its method.
    assert!(s.contains("‹ POST /api/v1/cart › qty"), "{s}");
    assert!(s.contains("appeared in 1"), "{s}");
    // Esc: back to the endpoint's card (cached: at once) with its row.
    a.keys("esc");
    a.settle();
    let t = target(&a);
    assert!(t.card.trail.is_empty());
    assert!(t.card.current(), "the cached card is back");
    assert!(text_of(t.card.selected_line().unwrap()).contains("qty"));
    // Forward again, then a crumb click goes back to depth 0.
    a.act(Action::Target(TargetCmd::MapForward));
    a.settle();
    assert_eq!(target(&a).card.trail.len(), 1);
    let (x, y) = a.find(|h| {
        matches!(h, crate::hit::HitTarget::Button(b)
            if matches!(**b, Action::Target(TargetCmd::MapCrumb(0))))
    });
    a.click(x, y);
    a.settle();
    assert!(target(&a).card.trail.is_empty());
    // Moving the tree resets the trail.
    a.act(Action::Target(TargetCmd::MapForward));
    a.settle();
    assert_eq!(target(&a).card.trail.len(), 1);
    target_mut(&mut a)
        .surface_panes
        .set_focus(super::super::super::SURF_TREE);
    a.keys("up");
    a.settle();
    assert!(target(&a).card.trail.is_empty());
}

#[test]
fn a_service_row_re_centres_the_tree() {
    let mut a = app_on("shop.acme.test", 120, 40, host_card);
    {
        let t = target_mut(&mut a);
        t.surface_panes.set_focus(SURF_CARD);
        select_line(t, |l| text_of(l).starts_with("443 https"));
    }
    a.keys("enter");
    a.settle();
    let t = target(&a);
    assert_eq!(
        t.surface.selected_row().map(|r| r.label.as_str()),
        Some("443 https"),
        "the tree selection follows"
    );
    assert!(t.card.trail.is_empty(), "a tree node grows no trail");
}

// ---- Next: keyed by node, ordinary path, never retargeted ------------------------------

fn requests(t: &mut Target, a: &Action) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    let _ = t.handle_with(a, None, &mut cx);
    cx.take_requests()
}

fn orchestrated(reqs: &[AppRequest]) -> Option<OrchestrateTarget> {
    reqs.iter().find_map(|r| match r {
        AppRequest::Run(a) => match &**a {
            Action::Pivot(p) => match &**p {
                PivotAction::Orchestrate(t) => Some((**t).clone()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    })
}

#[test]
fn a_next_row_runs_at_the_card_node_and_never_retargets() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let c = smb_card(&t);
    t.card_land_for_test(c);
    t.surface_panes.set_focus(SURF_CARD);
    select_line(&mut t, |l| text_of(l).contains("list shares"));
    let reqs = requests(&mut t, &Action::Confirm);
    let fired = orchestrated(&reqs).expect("the ordinary Run path");
    assert_eq!(fired.service.port, 445);
    assert!(fired
        .host
        .addresses
        .iter()
        .any(|a| a.to_string() == "192.0.2.20"));
    // The tree moves to another service: the card on screen is the old
    // node's until the new one lands, and its rows run nothing.
    select(&mut t, "3389 rdp");
    t.card_sync(None);
    assert!(!t.card.current());
    t.surface_panes.set_focus(SURF_CARD);
    let reqs = requests(&mut t, &Action::Confirm);
    assert!(
        orchestrated(&reqs).is_none(),
        "a stale row never fires: {reqs:?}"
    );
    assert!(
        reqs.iter()
            .any(|r| matches!(r, AppRequest::Toast(s, _) if s.starts_with("Loading the card"))),
        "{reqs:?}"
    );
}

#[test]
fn an_out_of_scope_target_reaches_the_ordinary_scope_confirm() {
    // The card's row hands its target to the ordinary Run ▸ runner
    // (`orchestrate_with`), whose prepare answers with the scope question
    // (m9c tests prove the override confirm comes before any job).
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let c = smb_card(&t);
    t.card_land_for_test(c);
    t.surface_panes.set_focus(SURF_CARD);
    select_line(&mut t, |l| text_of(l).contains("list shares"));
    let reqs = requests(&mut t, &Action::Confirm);
    let target = orchestrated(&reqs).expect("a run request");
    let api = Fake::default();
    let mut cx = ToolCx::default();
    t.orchestrate_with(target, Some(&api), &mut cx);
    assert!(
        api.calls().iter().any(|c| matches!(c, Call::ActionsFor(_))),
        "the ordinary path asks the service's rows first"
    );
    assert!(
        !api.calls()
            .iter()
            .any(|c| matches!(c, Call::JobsSubmit(..))),
        "nothing is queued before the confirm"
    );
}

#[test]
fn a_disabled_row_toasts_its_reason_and_runs_nothing() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    // A reason other than a missing tool keeps its row.
    let mut c = host_card(&t);
    for s in &mut c.sections {
        for r in &mut s.rows {
            if let CardRow::Next(p) = r {
                if p.disabled.is_some() {
                    *p = p.clone().disabled("excluded · tools never run");
                }
            }
        }
    }
    t.card_land_for_test(c);
    t.surface_panes.set_focus(SURF_CARD);
    select_line(&mut t, |l| text_of(l).contains("nmap: service scan"));
    let reqs = requests(&mut t, &Action::Confirm);
    assert!(orchestrated(&reqs).is_none());
    assert!(reqs
        .iter()
        .any(|r| matches!(r, AppRequest::Toast(s, _) if s == "Excluded · tools never run")));
}

/// MAP-E2: the rows of a tool that is not installed are one muted line,
/// not a row each.
#[test]
fn rows_of_a_tool_that_is_not_installed_become_one_line() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let c = host_card(&t);
    t.card_land_for_test(c);
    let ls = lines(&t);
    assert!(
        !ls.iter().any(|l| text_of(l).contains("nmap: service scan")),
        "{ls:?}"
    );
    let note: Vec<&Line> = ls
        .iter()
        .filter(|l| matches!(l, Line::Fact { value, .. } if value.starts_with("install nmap for ")))
        .collect();
    assert_eq!(note.len(), 1, "{ls:?}");
    assert!(
        matches!(note[0], Line::Fact { value, muted: true, .. } if value.ends_with("here")),
        "{note:?}"
    );
    assert!(!note[0].selectable());
}

/// QA-2979: a row whose tool is still being looked for says why it waits,
/// and the end of the check asks the card again (no service selection
/// needed), so the row becomes runnable without a restart or a detour.
#[test]
fn a_row_still_checking_says_why_and_the_check_asks_again_qa2979() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let mut c = host_card(&t);
    for s in &mut c.sections {
        for r in &mut s.rows {
            if let CardRow::Next(p) = r {
                if p.disabled.is_some() {
                    *p = p
                        .clone()
                        .disabled(format!("needs nmap · {}", hexe_core::graph::TOOL_CHECKING));
                }
            }
        }
    }
    t.card_land_for_test(c);
    t.surface_panes.set_focus(SURF_CARD);
    select_line(&mut t, |l| text_of(l).contains("nmap: service scan"));
    let reqs = requests(&mut t, &Action::Confirm);
    assert!(orchestrated(&reqs).is_none());
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::Toast(s, _)
            if s == "Needs nmap · checking… · the row updates when done")),
        "{reqs:?}"
    );
    let api = Fake::default();
    let mut cx = ToolCx::default();
    t.on_notice(
        &crate::engine::EngineNotice::ToolsChecked,
        Some(&api),
        &mut cx,
    );
    assert!(
        api.calls().iter().any(|c| matches!(c, Call::EntityCard(_))),
        "the card is asked again: {:?}",
        api.calls()
    );
}

/// QA-3001: the card answered while the tool check ran is shown with its
/// rows runnable once the check ends, with no input between: the
/// `ToolsChecked` notice asks again, the answer lands live, and the
/// card's own tick applies it if it was parked.
#[test]
fn the_tools_checked_answer_shows_without_input_qa3001() {
    use crate::tools::Lifecycle;
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let ready = host_card(&t);
    let mut checking = ready.clone();
    for s in &mut checking.sections {
        for r in &mut s.rows {
            if let CardRow::Next(p) = r {
                *p = p
                    .clone()
                    .disabled(format!("needs nmap · {}", hexe_core::graph::TOOL_CHECKING));
            }
        }
    }
    t.card_land_for_test(checking);
    let shows_checking = |t: &Target| {
        lines(t)
            .iter()
            .any(|l| text_of(l).contains(hexe_core::graph::TOOL_CHECKING))
    };
    assert!(shows_checking(&t));
    let api = Fake::default();
    let start = Instant::now();
    let mut cx = ToolCx::at(None, start);
    t.on_notice(
        &crate::engine::EngineNotice::ToolsChecked,
        Some(&api),
        &mut cx,
    );
    let (request, key) = t.card.pending.clone().expect("the card is asked again");
    let answer = crate::engine::EngineNotice::Entity {
        request,
        result: Ok(crate::engine::graph::EntityReply::Card {
            entity: key,
            card: Box::new(wrap_old(&ready)),
        }),
    };
    t.on_notice(&answer, Some(&api), &mut cx);
    // No key, no click: only the tool's own deadlines run.
    let mut now = start;
    for _ in 0..20 {
        if !shows_checking(&t) {
            break;
        }
        let Some(due) = t.deadline() else { break };
        now = due.max(now);
        let mut cx = ToolCx::at(None, now);
        t.on_tick(now, &mut cx);
    }
    assert!(
        !shows_checking(&t),
        "{:?}",
        lines(&t).iter().map(text_of).collect::<Vec<_>>()
    );
    assert!(now.duration_since(start) < Duration::from_secs(2));
}

#[test]
fn send_rows_open_a_tab_and_never_send() {
    let mut t = mock_target();
    select(&mut t, "cart");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    t.card_land_for_test(cart_card());
    t.surface_panes.set_focus(SURF_CARD);
    // MAP-E2: the action row has the send verbs; the card's Next rows
    // that said the same are gone.
    let texts: Vec<String> = lines(&t).iter().map(text_of).collect();
    assert!(
        !texts.iter().any(|l| l.starts_with("recast #")
            || l.starts_with("ritual on #")
            || l.starts_with("insertion points")
            || l.ends_with("in Traffic")),
        "{texts:?}"
    );
    // `recast.send_to` on the endpoint acts on the loaded preview: a
    // preloaded tab (rule 9), never a cast.
    t.card_record_for_test(record(23));
    let reqs = requests(&mut t, &Action::SendToRecast);
    assert!(reqs
        .iter()
        .any(|r| matches!(r, AppRequest::SendToRecast { .. })));
}

// ---- the opened exchange inside the Map --------------------------------------------

/// R7.1: the preview's `hex` and `decoded` switch the view (before: a
/// toast, "Enter for hex"), through the message role's panes: a caret, a
/// selection the clipboard verbs take, the role's nodes in the tree;
/// `brief` is the glance again, and Enter still opens the exchange.
#[test]
fn the_preview_shows_every_view_through_the_message_role() {
    use crate::action::ViewCmd;
    use crate::tools::peek::MsgView;
    use crate::tools::ToolView as _;
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    target_mut(&mut a)
        .surface_panes
        .set_focus(super::super::super::SURF_PREVIEW);
    redraw(&mut a);
    let glance = a.screen();
    assert!(
        target(&a).card.preview_panes().is_none(),
        "the glance first"
    );
    assert!(target(&a).focused_editor().is_none());
    let toasts = a.toasts_shown();
    a.act(Action::View(ViewCmd::Hex));
    a.settle();
    assert_eq!(a.toasts_shown(), toasts, "no dead end: {}", a.screen());
    let views = |a: &App| {
        let l = target(a).card.preview_panes().expect("the role's panes");
        (l.request.view(), l.response.as_ref().map(|p| p.view()))
    };
    assert_eq!(views(&a), (MsgView::Hex, Some(MsgView::Hex)));
    assert_eq!(
        a.chain().first(),
        Some(&crate::keymap::Context::Editor),
        "the panes take the editor's keys"
    );
    assert_screen!(a, "map_card_preview_hex");
    // `decoded` is the response's view; the request stays as it was.
    a.act(Action::View(ViewCmd::Decoded));
    a.settle();
    assert_eq!(views(&a).0, MsgView::Hex);
    assert!(target(&a)
        .card
        .preview_panes()
        .and_then(|l| l.response.as_ref())
        .is_some_and(|p| p.decoded()));
    // Raw: the bytes with a caret; a selection is the focused editor's.
    a.act(Action::View(ViewCmd::Raw));
    a.settle();
    assert_eq!(views(&a), (MsgView::Raw, Some(MsgView::Raw)));
    a.act(Action::SelectAll);
    a.settle();
    let ed = target(&a).focused_editor().expect("the preview's request");
    assert!(ed.editor.selection().is_some(), "{}", a.screen());
    {
        let lens = target(&a).tree();
        let root = hexe_core::tree::NodeSpec::new(
            crate::dispatch::root_key(),
            hexe_core::tree::Role::Window,
            hexe_core::tree::TreeText::hexe("HEXE"),
        )
        .child(lens.spec.clone());
        let tree = crate::tree::TreeBuilder::new().build(root);
        assert_eq!(tree.problems(), [], "build problems");
        insta::assert_snapshot!("tree__map__preview-panes", crate::tree::snapshot(&tree));
    }
    // A right click on a previewed message opens the role's menu (the
    // real-app run found the Map node's menu there), and so does the
    // menu key.
    {
        use crate::menu::MenuTarget;
        let (x, y) = a.find(|h| {
            matches!(h, crate::hit::HitTarget::Pane { pane, .. } if *pane == super::super::super::EX_RESPONSE)
        });
        let at = crate::action::MouseAt {
            column: x,
            row: y,
            target: Some(crate::hit::HitTarget::Pane {
                tool: ToolId::Target.tab(),
                pane: super::super::super::EX_RESPONSE,
            }),
            mods: crate::keymap::Mods::NONE,
        };
        for target_at in [MenuTarget::Pointer(at), MenuTarget::Keyboard] {
            let menu = target(&a).context_menu(&target_at).expect("a menu");
            let text = format!("{menu:?}");
            assert!(
                text.contains("ShowInTraffic") && text.contains("Save("),
                "{text}"
            );
            assert!(!text.contains("RemoveFromScope"), "{text}");
        }
    }
    // `brief` is the glance again.
    a.act(Action::View(ViewCmd::Brief));
    a.settle();
    assert!(target(&a).card.preview_panes().is_none());
    assert!(target(&a).focused_editor().is_none());
    assert_eq!(a.screen().lines().count(), glance.lines().count());
    // Enter opens the exchange from either form.
    a.act(Action::View(ViewCmd::Raw));
    a.keys("enter");
    a.settle();
    assert!(target(&a).card.exchange, "{}", a.screen());
}

/// Every verb the opened exchange's nodes offer is one the Map takes, and
/// so are the preview's out of its glance.
#[test]
fn the_exchange_and_preview_verbs_are_handled() {
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    a.keys("enter");
    a.settle();
    a.keys("enter");
    a.settle();
    assert!(target(&a).card.exchange);
    crate::ui::roles::message::tests::verbs_are_handled(target_mut(&mut a));
    // Back on the card: the preview, shown raw, is the role's two panes.
    a.keys("esc");
    a.settle();
    // MAP-E2: the preview stands over the sections, one stop back.
    a.keys("shift+tab");
    a.settle();
    a.act(Action::View(crate::action::ViewCmd::Raw));
    a.settle();
    assert!(target(&a).card.preview_panes().is_some(), "{}", a.screen());
    crate::ui::roles::message::tests::verbs_are_handled(target_mut(&mut a));
}

#[test]
fn enter_on_a_request_opens_the_exchange_in_the_map_and_esc_returns() {
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    a.keys("enter");
    a.settle();
    // #23 (the newest) is selected: Enter opens its exchange.
    a.keys("enter");
    a.settle();
    let s = a.screen();
    assert!(target(&a).card.exchange, "{s}");
    assert!(!s.contains("• visited"), "the tree gives way: {s}");
    assert!(s.contains("Request") && s.contains("Response"), "{s}");
    assert!(s.contains("#23 · recast"), "the exchange header: {s}");
    assert_eq!(a.active(), ToolId::Target, "it does not go to Traffic");
    assert_screen!(a, "map_card_exchange");
    // Its viewers are the message role's nodes: the view switch (the only
    // thing an agent may run there) and the exchange verbs, each resolving.
    {
        let lens = target(&a).tree();
        let root = hexe_core::tree::NodeSpec::new(
            crate::dispatch::root_key(),
            hexe_core::tree::Role::Window,
            hexe_core::tree::TreeText::hexe("HEXE"),
        )
        .child(lens.spec.clone());
        let tree = crate::tree::TreeBuilder::new().build(root);
        assert_eq!(tree.problems(), [], "build problems");
        insta::assert_snapshot!("tree__map__exchange", crate::tree::snapshot(&tree));
        let mut switches = 0;
        for n in tree.nodes() {
            for act in &n.actions {
                let found = lens
                    .resolve
                    .iter()
                    .find(|(id, name, _)| *id == n.id && name.as_str() == act.name.as_str());
                let Some((_, _, action)) = found else {
                    panic!("{} on {:?} does not resolve", act.name, n.key);
                };
                let view = matches!(action, Action::MessageView { .. });
                switches += usize::from(view);
                assert_eq!(
                    act.agent != hexe_core::tree::AgentExposure::Never,
                    view || crate::ui::roles::message::find::agent_readable(act.name.as_str()),
                    "{}",
                    act.name
                );
                // Rule 10: no verb that hands the request on is an agent's.
                let verb = matches!(
                    action,
                    Action::SendToRecast
                        | Action::SendToRitual
                        | Action::SendToTransmuter
                        | Action::SendToScry
                        | Action::ShowInTraffic
                );
                assert!(view || !verb || !crate::a11y::allow::agent_may_run(action));
                assert!(
                    !view || crate::a11y::allow::agent_may_run(action),
                    "{action:?}"
                );
            }
        }
        assert!(switches >= 4, "both viewers carry a view switch");
    }
    // A switch item shows that side in hex; the bytes are the record's.
    a.act(Action::MessageView {
        response: true,
        view: crate::action::ViewCmd::Hex,
    });
    let t = target(&a);
    let l = t.card.loaded.as_ref().expect("the loaded record");
    assert_eq!(
        l.response.as_ref().map(|p| p.view()),
        Some(crate::tools::peek::MsgView::Hex)
    );
    assert_eq!(l.request.view(), crate::tools::peek::MsgView::Raw);
    a.act(Action::MessageView {
        response: true,
        view: crate::action::ViewCmd::Raw,
    });
    a.keys("esc");
    a.settle();
    let t = target(&a);
    assert!(!t.card.exchange);
    assert_eq!(
        t.surface.selected_row().map(|r| r.label.as_str()),
        Some("cart")
    );
    assert!(matches!(
        t.card.selected_line(),
        Some(Line::Row {
            act: Act::Request(HistoryId(23)),
            ..
        })
    ));
}

#[test]
fn clicks_select_rows_run_actions_and_open_the_preview() {
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    // A click on `#21` selects it (the preview follows it).
    let (x, y) = a.find_text("#21");
    a.click(x, y);
    a.settle();
    assert_eq!(target(&a).card.subject(), Some(HistoryId(21)));
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapCard));
    // A double click on the preview opens the exchange.
    target_mut(&mut a).card_record_for_test(record(21));
    redraw(&mut a);
    let (px, py) = a.find(|h| {
        matches!(h, crate::hit::HitTarget::Pane { pane, .. } if *pane == crate::tools::peek::PANE_REQUEST)
    });
    a.dbl(px, py);
    a.settle();
    assert!(target(&a).card.exchange);
}

/// QA-2984: with the tree focused (the host row just selected), a left
/// click on the card's first column of a Services row selects that row
/// and moves the focus to the card, and a click on a Next row runs it (the
/// confirmation); the column left of the splitter is the tree's, so a
/// click there keeps the tree's focus and hints. Clicks go through the
/// app's event path (`process_event`, hit map of the drawn frame), as a
/// terminal's do.
#[test]
fn card_rows_take_left_clicks_from_their_first_column_qa2984() {
    use crate::hit::HitTarget;
    use crate::keymap::Context;
    let mut a = app_on("shop.acme.test", 160, 45, host_card);
    target_mut(&mut a)
        .surface_panes
        .set_focus(super::super::super::SURF_TREE);
    redraw(&mut a);
    assert_eq!(a.chain().first(), Some(&Context::MapTree));
    let card_row = |h: Option<&HitTarget>| {
        matches!(
            h,
            Some(HitTarget::Row {
                pane: SURF_CARD,
                ..
            })
        )
    };
    // The card's first column on the `80 http` row (the tree lists the
    // service too: the card's copy is the one on a card row).
    let screen = a.screen();
    let (x, y) = screen
        .lines()
        .enumerate()
        .find_map(|(y, l)| {
            let y = u16::try_from(y).ok()?;
            let x = (0..160).find(|x| card_row(a.hits().hit(*x, y)))?;
            let card: String = l.chars().skip(usize::from(x)).collect();
            card.trim_start_matches([' ', '▸'])
                .starts_with("80 http")
                .then_some((x, y))
        })
        .expect("a card row reads 80 http");
    assert!(
        matches!(a.hits().hit(x - 1, y), Some(HitTarget::PaneGutter { .. })),
        "the splitter is left of the card"
    );
    let tree = a.hits().hit(x - 2, y).cloned();
    assert!(
        matches!(
            tree,
            Some(
                HitTarget::Pane { pane: 0, .. }
                    | HitTarget::Row { pane: 0, .. }
                    | HitTarget::ScrollBar(_)
            )
        ),
        "the tree's column ends at the splitter: {tree:?}"
    );
    // A click on the tree's empty column keeps the tree's focus (what
    // the report saw); it selects no other node.
    let (ex, ey) = a.find(|h| matches!(h, HitTarget::Pane { pane: 0, .. }));
    let (ex, ey) = (ex + 2, ey + 30);
    assert!(matches!(
        a.hits().hit(ex, ey),
        Some(HitTarget::Pane { pane: 0, .. })
    ));
    a.click(ex, ey);
    a.settle();
    assert_eq!(a.chain().first(), Some(&Context::MapTree), "a tree click");
    a.click(x, y);
    a.settle();
    assert_eq!(a.chain().first(), Some(&Context::MapCard));
    let t = target(&a);
    assert!(
        t.card
            .selected_line()
            .is_some_and(|l| text_of(l).starts_with("80 http")),
        "{:?}",
        t.card.selected_line()
    );
    // A Next row runs on a click: the target the drawn frame put under its
    // text fires the ordinary Run path (whose scope confirm the engine
    // answers; `an_out_of_scope_target_reaches_the_ordinary_scope_confirm`).
    let (nx, ny) = a.find_text("sslscan: protocols");
    let hit = a.hits().hit(nx, ny).cloned();
    assert!(card_row(hit.as_ref()), "{hit:?}");
    let at = crate::action::MouseAt {
        column: nx,
        row: ny,
        target: hit,
        mods: Default::default(),
    };
    let reqs = requests(target_mut(&mut a), &Action::Click(at));
    let fired = orchestrated(&reqs).expect("the click runs the row");
    assert_eq!(fired.service.port, 443);
}

// ---- splitter -------------------------------------------------------------------

#[test]
fn the_splitter_drags_resizes_by_key_and_persists() {
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    let (gx, gy) = a.find(|h| matches!(h, crate::hit::HitTarget::PaneGutter { boundary: 0, .. }));
    a.drag((gx, gy + 3), (gx + 10, gy + 3));
    a.settle();
    let pct = target(&a).surface_pct.expect("a dragged split");
    let (_, ratio) = target(&a).resizable().split_persist();
    assert_eq!(ratio, Some(vec![pct, 100 - pct, 0]));
    // The `Shift+F11` family grows the focused pane.
    a.act(Action::PaneGrow);
    a.settle();
    assert_ne!(target(&a).surface_pct, Some(pct));
    // A saved Map split comes back; a classic four-pane ratio is not read
    // as one.
    let mut t = mock_target();
    t.resizable_mut().apply_split(None, Some(&[40, 60, 0]));
    assert_eq!(t.surface_pct, Some(40));
    let mut c = Target::default();
    c.resizable_mut().apply_split(None, Some(&[25, 25, 25, 25]));
    assert_eq!(c.surface_pct, None);
}

// ---- hostile text and the frame budget ----------------------------------------------

#[test]
fn hostile_card_text_is_escaped_and_bounded() {
    let evil = format!("\u{202e}\x1b[31mevil{}", "A".repeat(10_000));
    let card = Card {
        node: NodeId::Host("shop.acme.test".into()),
        sections: vec![
            sec(
                SectionKind::Facts,
                vec![fact(FactKind::Notes, &hexe_core::graph::card_cut(&evil))],
                None,
            ),
            sec(
                SectionKind::Cookies,
                vec![CardRow::Cookie {
                    name: evil.chars().take(64).collect(),
                    value: CardValue::of("x", &evil, true),
                    requests: Count::AtLeast(500),
                }],
                None,
            ),
        ],
    };
    let a = app_on("shop.acme.test", 120, 40, move |_| card.clone());
    let s = a.screen();
    assert!(
        !s.contains('\u{202e}') && !s.contains('\x1b'),
        "escaped: {s}"
    );
    assert!(
        lines(target(&a))
            .iter()
            .any(|l| text_of(l).contains("in 500+ requests")),
        "the capped count"
    );
    for l in lines(target(&a)) {
        assert!(text_of(&l).chars().count() <= hexe_core::graph::MAX_TEXT * 4);
    }
}

#[test]
fn a_capped_card_draws_within_the_frame_budget() {
    let budget = if cfg!(debug_assertions) {
        Duration::from_millis(120)
    } else {
        Duration::from_millis(16)
    };
    let rows: Vec<CardRow> = (0..25)
        .map(|i| req(1000 + i, 200, 10, "proxy", None))
        .collect();
    let card = Card {
        node: NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/api/v1/cart".into(),
        },
        sections: vec![
            sec(SectionKind::Requests, rows, Some(Count::AtLeast(500))),
            sec(
                SectionKind::Findings,
                (0..25)
                    .map(|i| CardRow::Finding {
                        id: fid(i),
                        label: format!("F-{i}"),
                        severity: hexe_core::findings::Severity::Low,
                        title: "x".into(),
                        evidence: None,
                    })
                    .collect(),
                Some(Count::AtLeast(500)),
            ),
        ],
    };
    let mut a = app_on("cart", 160, 45, move |_| card.clone());
    assert!(
        lines(target(&a)).iter().any(|l| matches!(
            l,
            Line::Row {
                act: Act::MoreFindings,
                ..
            }
        ) && text_of(l) == "more…"),
        "QA-2265: past a bound the row is `more…`, never `+475+ more`"
    );
    // QA-2265: no row mixes an exact remainder with a bound.
    assert!(
        !lines(target(&a))
            .iter()
            .any(|l| text_of(l).contains("+ more")),
        "a mixed `+N+ more`"
    );
    // EG5 §10 must-fix 1: the answer that lists the rows counts them; the
    // tree's exact `Req` (4 here) only replaces a bound it reaches.
    assert!(lines(target(&a))
        .iter()
        .any(|l| matches!(l, Line::Rule { title: "Requests", count: Some(c), .. } if c == "500+")));
    assert!(lines(target(&a)).iter().any(|l| matches!(
        l,
        Line::Row {
            act: Act::MoreRequests,
            ..
        }
    ) && text_of(l) == "more…"));
    let start = Instant::now();
    for _ in 0..10 {
        a.settle();
    }
    let per = start.elapsed() / 10;
    assert!(per < budget * 3, "a frame took {per:?}");
}

// ---- the engine is asked once, off the UI thread --------------------------------------

#[test]
fn the_card_is_asked_for_once_and_a_stale_answer_is_dropped() {
    let api = Fake::default();
    let mut t = mock_target();
    t.level = crate::shell::levels::Level::Two;
    select(&mut t, "cart");
    t.card_sync(Some(&api));
    t.card_sync(Some(&api));
    let asked: Vec<EntityRef> = api
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::EntityCard(k) => Some(k),
            _ => None,
        })
        .collect();
    assert_eq!(asked.len(), 1, "one request in flight");
    // A stale answer (another request id) is dropped.
    let mut cx = ToolCx::default();
    t.on_notice(
        &entity_answer(9_999, wrap_old(&cart_card())),
        Some(&api),
        &mut cx,
    );
    assert!(t.card.shown.is_none());
}

/// The world API's answer to a card request.
fn entity_answer(
    request: crate::engine::RequestId,
    card: EntityCard,
) -> crate::engine::EngineNotice {
    crate::engine::EngineNotice::Entity {
        request,
        result: Ok(crate::engine::graph::EntityReply::Card {
            entity: card.entity.clone(),
            card: Box::new(card),
        }),
    }
}

/// QA-2260: the answer for a node the selection has since left never
/// paints; the newer node's answer does, and its preview record is asked
/// for by the landing itself (no key needed).
#[test]
fn a_superseded_card_answer_never_paints_and_the_landing_asks_the_preview() {
    let api = Fake::default();
    let mut t = mock_target();
    t.level = crate::shell::levels::Level::Two;
    select(&mut t, "445 smb");
    t.card_sync(Some(&api));
    let old_id = t.card.pending.as_ref().map(|(id, _)| *id).expect("asked");
    select(&mut t, "cart");
    t.card_sync(Some(&api));
    let new_id = t.card.pending.as_ref().map(|(id, _)| *id).expect("asked");
    assert_ne!(old_id, new_id, "the move asked again");
    let mut cx = ToolCx::default();
    let answer =
        |request: crate::engine::RequestId, card: Card| entity_answer(request, wrap_old(&card));
    // The old node's answer arrives after the move: dropped.
    let smb = smb_card(&t);
    t.on_notice(&answer(old_id, smb), Some(&api), &mut cx);
    assert!(t.card.shown.is_none(), "a superseded answer painted");
    let before = api.calls().len();
    t.on_notice(&answer(new_id, cart_card()), Some(&api), &mut cx);
    assert!(t.card.current() && !t.card.loading());
    // The preview's record was asked for by the landing.
    let id = t.card.subject().expect("the cart card previews a request");
    {
        assert!(
            api.calls()[before..]
                .iter()
                .any(|c| matches!(c, Call::Load(h) if *h == id)),
            "the preview's record was not asked for: {:?}",
            &api.calls()[before..]
        );
    }
}

// ---- QA-2250..2252: a click or key acts on the row the user saw --------------

fn click_card_row(t: &mut Target, row: u64) -> Vec<AppRequest> {
    let at = crate::action::MouseAt {
        column: 0,
        row: 0,
        target: Some(crate::hit::HitTarget::Row {
            tool: ToolId::Target.tab(),
            pane: SURF_CARD,
            row,
        }),
        mods: Default::default(),
    };
    requests(t, &Action::Click(at))
}

fn line_of(t: &Target, want: &str) -> usize {
    lines(t)
        .iter()
        .position(|l| text_of(l).contains(want))
        .expect("a line")
}

/// QA-2250: a row's hit target names the card it was drawn for; after
/// another card (here a re-read of the same node) lands, a click recorded
/// against the old frame runs nothing.
#[test]
fn a_click_on_a_row_of_a_replaced_card_runs_nothing() {
    use super::super::super::card::row_hit;
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let c = smb_card(&t);
    t.card_land_for_test(c);
    let drawn = t.card.gen;
    let i = line_of(&t, "list shares");
    // The same node is read again (the data changed): a new card lands.
    let c = smb_card(&t);
    t.card_land_for_test(c);
    assert_ne!(t.card.gen, drawn);
    let reqs = click_card_row(&mut t, row_hit(drawn, i));
    assert!(
        orchestrated(&reqs).is_none(),
        "a stale click fired: {reqs:?}"
    );
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::Toast(s, _)
            if s == super::super::super::card_ops::CARD_CHANGED_TOAST)),
        "{reqs:?}"
    );
    // A click on the row as drawn now runs it through the ordinary path.
    let gen = t.card.gen;
    let reqs = click_card_row(&mut t, row_hit(gen, i));
    let fired = orchestrated(&reqs).expect("the ordinary Run path");
    assert_eq!(fired.action_id, "smb.nxc.shares");
}

/// QA-2251: a re-read of the standing node that adds a row above the
/// selection keeps the selection on the same row (by what it runs), so
/// `Enter` never runs its neighbour.
#[test]
fn a_refresh_keeps_the_selection_on_the_same_row_not_the_same_index() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let c = smb_card(&t);
    t.card_land_for_test(c);
    t.surface_panes.set_focus(SURF_CARD);
    select_line(&mut t, |l| text_of(l).contains("list shares"));
    // The refreshed card has one more fact above Next.
    let mut c = smb_card(&t);
    c.sections[0]
        .rows
        .push(fact(FactKind::Product, "an extra fact row"));
    t.card_land_for_test(c);
    assert!(text_of(t.card.selected_line().expect("a selection")).contains("list shares"));
    let reqs = requests(&mut t, &Action::Confirm);
    let fired = orchestrated(&reqs).expect("the ordinary Run path");
    assert_eq!(
        fired.action_id, "smb.nxc.shares",
        "never the intrusive spray"
    );
}

/// QA-2252: while the opened exchange waits for its request's record, the
/// previous record is not what keys, the wheel or clicks act on.
#[test]
fn the_exchange_acts_only_on_the_record_it_shows() {
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    let t = target_mut(&mut a);
    // #23 is loaded and previewed; select #21 (not loaded yet).
    select_line(t, |l| matches!(l.act(), Some(Act::Request(HistoryId(21)))));
    assert_eq!(t.card.subject(), Some(HistoryId(21)));
    assert!(t.card.subject_loaded_mut().is_none());
    t.card_record_for_test(record(21));
    assert!(t.card.subject_loaded_mut().is_some());
}

// ---- U9 fix round: hints, errors, scope notes, masked values, snapshots --------

fn focus_card(a: &mut App) {
    target_mut(a).surface_panes.set_focus(SURF_CARD);
    redraw(a);
}

fn status_line(a: &App) -> String {
    a.screen().lines().last().unwrap_or_default().to_owned()
}

fn verb_on(a: &mut App, want: &str) -> String {
    select_line(target_mut(a), |l| text_of(l).contains(want));
    redraw(a);
    status_line(a)
}

/// Must-fix 1: the card's `Enter` hint says what `Enter` does on the
/// selected row: `run` on a Next row, `why` on a disabled one, `open` on a
/// node or request row (from the live keymap).
#[test]
fn the_enter_hint_follows_the_selected_row() {
    let mut a = app_on("shop.acme.test", 160, 45, host_card);
    focus_card(&mut a);
    let s = verb_on(&mut a, "ffuf: common paths");
    assert!(s.contains("Enter run"), "{s}");
    // (A tool that is not installed has no row to ask `why` on, MAP-E2;
    // `a_row_still_checking_says_why…` covers a disabled row.)
    let s = verb_on(&mut a, "443 https");
    assert!(s.contains("Enter open"), "{s}");
    insta::assert_snapshot!("map_card_status_card_focused_160x45", status_line(&a));
    // The preview's own hints when it has focus.
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    target_mut(&mut a)
        .surface_panes
        .set_focus(super::super::super::SURF_PREVIEW);
    redraw(&mut a);
    let s = status_line(&a);
    assert!(s.contains("open exchange"), "{s}");
    insta::assert_snapshot!("map_card_status_preview_focused_160x45", s);
}

/// Must-fix 2: a card that cannot be read says so in plain words with the
/// next step; `Enter` and a click try again; the raw reason is escaped and
/// bounded on a line of its own.
#[test]
fn the_error_state_says_what_to_do_and_retries() {
    let api = Fake::default();
    let mut a = app_on("cart", 120, 40, |_| cart_card());
    let raw = format!("database is locked\x1b[31m{}", "x".repeat(5_000));
    {
        let t = target_mut(&mut a);
        let key = t.card.standing().cloned().expect("a standing node");
        t.card.failed(key, raw);
        t.surface_panes.set_focus(SURF_CARD);
    }
    redraw(&mut a);
    let s = a.screen();
    assert!(s.contains("This card could not be read"), "{s}");
    assert!(s.contains("Enter or click to try again"), "{s}");
    assert!(
        s.contains("database is locked") && !s.contains('\x1b'),
        "{s}"
    );
    assert!(!s.contains(&"x".repeat(200)), "bounded: {s}");
    assert!(
        status_line(&a).contains("Enter retry"),
        "{}",
        status_line(&a)
    );
    assert_screen!(a, "map_card_error");
    // A click on the error state asks again (it is a button).
    let (x, y) = a.find(|h| {
        matches!(h, crate::hit::HitTarget::Button(b)
            if **b == Action::Target(TargetCmd::MapCardRetry))
    });
    a.click(x, y);
    a.settle();
    assert!(target(&a).card.error_here().is_none());
    // `Enter` asks again too.
    let t = target_mut(&mut a);
    let key = t.card.standing().cloned().expect("a standing node");
    t.card.pending = None;
    t.card.failed(key, "gone".into());
    t.surface_panes.set_focus(SURF_CARD);
    let mut cx = ToolCx::default();
    let _ = t.handle_with(&Action::Confirm, Some(&api), &mut cx);
    assert!(t.card.error_here().is_none());
    assert!(api.calls().iter().any(|c| matches!(c, Call::EntityCard(_))));
}

/// Must-fix 3: an out-of-scope host's tool row stays runnable and says, in
/// words, that the run asks first (so it reads without colour).
#[test]
fn an_out_of_scope_row_says_it_asks_first_and_still_runs() {
    let card = |t: &Target| {
        let mut c = smb_card(t);
        if let Some(next) = c.sections.iter_mut().find(|s| s.kind == SectionKind::Next) {
            for r in &mut next.rows {
                if let CardRow::Next(p) = r {
                    *p = p.clone().noted(hexe_core::graph::OUT_OF_SCOPE_NOTE);
                }
            }
        }
        c
    };
    let mut a = app_on("445 smb", 160, 45, card);
    let s = a.styled_at(Depth::None);
    assert!(s.contains("asks first · not in scope"), "{s}");
    let t = target_mut(&mut a);
    t.surface_panes.set_focus(SURF_CARD);
    select_line(t, |l| text_of(l).contains("list shares"));
    let reqs = requests(t, &Action::Confirm);
    assert!(orchestrated(&reqs).is_some(), "runnable: {reqs:?}");
}

/// A card with secret values: a `token` param, a capped hostile-named
/// password param and a change note naming a password.
fn secret_card() -> Card {
    let mut c = cart_card();
    let evil = format!("\u{202e}pass\x1b[31mword{}", "A".repeat(500));
    for s in &mut c.sections {
        match s.kind {
            SectionKind::Params => {
                s.rows.push(CardRow::Param {
                    taxonomy: "param.value".into(),
                    name: "token".into(),
                    values: vec![CardValue::of("token", &"f".repeat(32), false)],
                    distinct: Count::Exact(1),
                });
                s.rows.push(CardRow::Param {
                    taxonomy: "body.form.value".into(),
                    name: evil.chars().take(14).collect(),
                    values: vec![CardValue::of(&evil, "hunter2", false)],
                    distinct: Count::AtLeast(64),
                });
            }
            SectionKind::Requests => {
                if let Some(CardRow::Request { note, .. }) = s.rows.last_mut() {
                    note.push(hexe_core::graph::Change {
                        name: "password".into(),
                        value: CardValue::of("password", "hunter2", false),
                    });
                }
            }
            _ => {}
        }
    }
    c
}

/// The cell of the reveal button on the screen row holding `text`.
fn reveal_button(a: &App, text: &str) -> (u16, u16) {
    let s = a.screen();
    let y = s
        .lines()
        .position(|l| l.contains(text))
        .and_then(|y| u16::try_from(y).ok())
        .unwrap_or_else(|| panic!("no {text}: {s}"));
    a.hits()
        .lowered()
        .find(|(r, h)| {
            r.y == y
                && matches!(h, crate::hit::HitTarget::Button(b)
                    if matches!(**b, Action::Target(TargetCmd::MapRevealAt(_))))
        })
        .map(|(r, _)| (r.x, r.y))
        .unwrap_or_else(|| panic!("no reveal button on {text}"))
}

/// Must-fix 4 (QA-2253): secret values are masked with their length; the
/// row's note says how to show it; `map.reveal_value` and a click on the
/// note reveal it for the session (and mask it again).
#[test]
fn secret_values_are_masked_until_revealed() {
    let mut a = app_on("cart", 200, 60, |_| secret_card());
    // The card's lines (the preview under them shows the raw request,
    // where the value always was).
    let card_text = |a: &App| -> String {
        lines(target(a))
            .iter()
            .map(|l| {
                let shown = match l {
                    Line::Row { mask: Some(m), .. } if target(a).card.is_revealed(m) => {
                        m.shown.iter().map(|s| s.text.as_str()).collect()
                    }
                    other => text_of(other),
                };
                shown + "\n"
            })
            .collect()
    };
    let s = card_text(&a) + a.screen().as_str();
    assert!(s.contains("token") && s.contains("••• (32)"), "{s}");
    assert!(!s.contains(&"f".repeat(32)), "masked: {s}");
    let c = card_text(&a);
    assert!(
        s.contains("sid  ••• (10)") && !c.contains("c0ffee1234"),
        "{c}"
    );
    assert!(
        s.contains("password ••• (7)") && !c.contains("hunter2"),
        "{c}"
    );
    assert!(s.contains("click reveals"), "{s}");
    assert!(!s.contains('\u{202e}') && !s.contains('\x1b'), "{s}");
    assert!(s.contains("64+ values"), "{s}");
    assert_screen!(a, "map_card_masked");
    // The key action reveals the selected row, then masks it again.
    focus_card(&mut a);
    select_line(target_mut(&mut a), |l| text_of(l).contains("token"));
    a.act(Action::Target(TargetCmd::MapRevealValue));
    a.settle();
    assert!(a.screen().contains(&"f".repeat(23)), "{}", a.screen());
    assert!(a.screen().contains("click hides"), "{}", a.screen());
    a.act(Action::Target(TargetCmd::MapRevealValue));
    a.settle();
    assert!(!a.screen().contains(&"f".repeat(23)));
    // A click on the cookie row's note reveals that row only.
    let (x, y) = reveal_button(&a, "sid  •••");
    a.click(x, y);
    a.settle();
    let c = card_text(&a);
    assert!(c.contains("sid  c0ffee1234"), "{c}");
    assert!(c.contains("••• (32)"), "the token stays masked: {c}");
    // Revealed for the session: the same card landing again keeps it.
    land(&mut a, |_| secret_card());
    assert!(card_text(&a).contains("sid  c0ffee1234"));
}

/// Should-fix 6: a finding row keeps its `F-n  evidence #id` label and its
/// title gives way first.
#[test]
fn a_findings_row_keeps_its_label_and_cuts_its_title() {
    let card = |_: &Target| {
        let mut c = cart_card();
        if let Some(f) = c
            .sections
            .iter_mut()
            .find(|s| s.kind == SectionKind::Findings)
        {
            if let Some(CardRow::Finding { title, .. }) = f.rows.first_mut() {
                *title = "A very long finding title ".repeat(10);
            }
        }
        c
    };
    // Tall enough for the sections under the preview to list Findings.
    let a = app_on("cart", 120, 80, card);
    let s = a.screen();
    let row = s
        .lines()
        .find(|l| l.contains("HIGH  A very"))
        .unwrap_or_else(|| panic!("{s}"));
    assert!(row.contains("F-1  evidence #23"), "{row}");
    assert!(row.contains('…'), "{row}");
}

/// QA-2259: `map.forward` with nothing ahead says so in its own words.
#[test]
fn forward_with_nothing_ahead_has_its_own_toast() {
    let mut t = mock_target();
    select(&mut t, "cart");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    t.card_land_for_test(cart_card());
    t.surface_panes.set_focus(SURF_CARD);
    let reqs = requests(&mut t, &Action::Target(TargetCmd::MapForward));
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::Toast(s, _)
            if s == super::super::super::card_ops::NOTHING_FORWARD_TOAST)),
        "{reqs:?}"
    );
}

/// Should-fix 9: the tree│card splitter lights under the pointer like
/// every gutter.
#[test]
fn the_splitter_has_a_hover_cue() {
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    let (gx, gy) = a.find(|h| matches!(h, crate::hit::HitTarget::PaneGutter { boundary: 0, .. }));
    let hovered = a.hits().hover_at(gx, gy + 3).map(|r| r.target);
    assert!(
        matches!(
            hovered,
            Some(crate::hit::HitTarget::PaneGutter { boundary: 0, .. })
        ),
        "{hovered:?}"
    );
    let before = a.styled();
    a.hover(gx, gy + 3);
    a.settle();
    assert_ne!(before, a.styled(), "the cell restyles under the pointer");
}

/// Should-fix 7: in the peek's flowed Next line the `!` follows the
/// intrusive action's own name, never its service.
#[test]
fn the_peek_puts_the_mark_after_the_intrusive_actions_name() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    let mut a = lens_app(t, 80, 24);
    a.keys("v");
    a.settle();
    land(&mut a, smb_card);
    let s = a.screen();
    assert!(s.contains("nxc: spray ! intrusive · on 445"), "{s}");
}

/// Should-fix 14: the check sizes with data, the old card while the next
/// loads, `N+` counts, `!` in colour and in 16 colours, a disabled row
/// under `none`.
#[test]
fn snapshots_of_the_card_at_the_check_sizes_and_states() {
    // 60×16 and 80×24 with data: the endpoint's compact peek.
    for (w, h) in [(60, 16), (80, 24)] {
        let mut t = mock_target();
        select(&mut t, "cart");
        let mut a = lens_app(t, w, h);
        a.keys("v");
        a.settle();
        land(&mut a, |_| cart_card());
        assert_screen!(a, "map_card_peek_cart");
        if w == 80 {
            // The whole card under 100 cells.
            a.keys("v enter");
            a.settle();
            assert_screen!(a, "map_card_whole_cart");
        }
    }
    // 200×60: the host and the service cards.
    let a = app_on("shop.acme.test", 200, 60, host_card);
    assert_screen!(a, "map_card_host");
    let mut a = app_on("445 smb", 200, 60, smb_card);
    assert_screen!(a, "map_card_smb");
    // `!` in colour and in 16 colours.
    insta::assert_snapshot!("map_card_smb_200x60_styled", a.styled());
    insta::assert_snapshot!("map_card_smb_200x60_c16", a.styled_at(Depth::C16));
    // A disabled row under `none`: its reason is the cue.
    let mut a = app_on("shop.acme.test", 120, 40, host_card);
    let none = a.styled_at(Depth::None);
    assert!(
        none.contains("install nmap for 1 more action here"),
        "{none}"
    );
    insta::assert_snapshot!("map_card_host_disabled_120x40_none", none);
    // `N+` counts.
    let capped = |_: &Target| {
        let mut c = cart_card();
        for s in &mut c.sections {
            if s.kind == SectionKind::Cookies {
                s.total = Some(Count::AtLeast(24));
                if let Some(CardRow::Cookie { requests, .. }) = s.rows.first_mut() {
                    *requests = Count::AtLeast(200);
                }
            }
        }
        c
    };
    let a = app_on("cart", 160, 45, capped);
    let s = a.screen();
    assert!(
        s.contains("Cookies 24+") && s.contains("in 200+ requests"),
        "{s}"
    );
    assert_screen!(a, "map_card_capped");
    // The old card stays, dimmed, while the next node's loads.
    let mut a = app_on("cart", 160, 45, |_| cart_card());
    {
        let t = target_mut(&mut a);
        let key = EntityRef::from_node(NodeId::Host("shop.acme.test".into()));
        t.card.sent(9_999, key);
    }
    redraw(&mut a);
    assert!(a.screen().contains("Loading…"), "{}", a.screen());
    assert_screen!(a, "map_card_loading");
}

// ---- QA-2261, QA-2263, QA-2265 -------------------------------------------------

/// QA-2263: a traffic-only host's card lists the services the tree
/// synthesised from its traffic, `not scanned`, each drilling in.
#[test]
fn a_traffic_only_host_lists_its_traffic_services() {
    let a = app_on("cdn.acme.test", 160, 45, |_| Card {
        node: NodeId::Host("cdn.acme.test".into()),
        sections: vec![sec(
            SectionKind::Facts,
            vec![fact(FactKind::Scope, "rule *.acme.test")],
            None,
        )],
    });
    let l = lines(target(&a));
    let rule = l
        .iter()
        .position(|l| matches!(l, Line::Rule { title: "Services", count: Some(c), .. } if c == "1"))
        .unwrap_or_else(|| {
            panic!(
                "no Services 1: {:?}",
                l.iter().map(text_of).collect::<Vec<_>>()
            )
        });
    let row = l.get(rule + 1).expect("a service row");
    assert!(text_of(row).contains("443  https"), "{}", text_of(row));
    assert!(text_of(row).contains("not scanned"), "{}", text_of(row));
    assert!(matches!(
        row.act().and_then(|a| match a {
            Act::Drill { node, .. } => node.to_node(),
            _ => None,
        }),
        Some(NodeId::Service { port: 443, .. })
    ));
    assert!(a.screen().contains("not scanned"), "{}", a.screen());
}

/// QA-2273: a host with an imported service kept only that service on its
/// card; the traffic-only siblings the tree lists stay listed next to the
/// scanned ones.
#[test]
fn a_scanned_host_keeps_its_traffic_only_services() {
    let mut t = mock_target();
    // Traffic to a port the scan did not list: the tree synthesises the
    // service from it next to the scanned ones.
    let mut s = summary(999, "shop.acme.test", "GET", "/extra", 200, MimeKind::Html);
    s.port = 8443;
    t.tree.on_added_with(&s, Instant::now(), None);
    t.surface_refresh();
    select(&mut t, "shop.acme.test");
    let mut a = lens_app(t, 160, 45);
    // The engine's answer lists the scanned services only (the asset
    // store), as the old card builds it.
    land(&mut a, |_| Card {
        node: NodeId::Host("shop.acme.test".into()),
        sections: vec![sec(
            SectionKind::Services,
            vec![
                CardRow::Node {
                    node: NodeId::Service {
                        host: "shop.acme.test".into(),
                        port: 443,
                    },
                    label: "443  https".into(),
                    detail: "nginx".into(),
                    note: None,
                },
                CardRow::Node {
                    node: NodeId::Service {
                        host: "shop.acme.test".into(),
                        port: 22,
                    },
                    label: "22  ssh".into(),
                    detail: "OpenSSH".into(),
                    note: None,
                },
            ],
            Some(Count::Exact(2)),
        )],
    });
    let l = lines(target(&a));
    let texts: Vec<String> = l.iter().map(text_of).collect();
    assert!(texts.iter().any(|t| t.contains("443  https")), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|t| t.contains("8443") && t.contains("not scanned")),
        "the traffic-only sibling stays listed: {texts:?}"
    );
    assert!(
        l.iter()
            .any(|l| matches!(l, Line::Rule { title: "Services", count: Some(c), .. } if c == "3")),
        "the count covers the merge: {texts:?}"
    );
}

/// QA-2263: whatever the engine answers, the card is never blank.
#[test]
fn an_empty_answer_still_says_something() {
    let a = app_on("/backup", 160, 45, |_| Card {
        node: NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/backup".into(),
        },
        sections: Vec::new(),
    });
    assert!(!lines(target(&a)).is_empty());
    assert!(
        a.screen().contains("nothing recorded here yet"),
        "{}",
        a.screen()
    );
}

/// QA-2261: the tool is named once in a job row.
#[test]
fn a_job_row_names_its_tool_once() {
    let job = |label: &str, tool: &str| CardRow::Job {
        id: 1,
        label: label.into(),
        tool: tool.into(),
        at: std::time::UNIX_EPOCH,
        state: "done".into(),
    };
    let a = app_on("445 smb", 160, 45, |_| Card {
        node: NodeId::Service {
            host: "192.0.2.20".into(),
            port: 445,
        },
        sections: vec![sec(
            SectionKind::Jobs,
            vec![job("ffuf: common paths", "ffuf"), job("u9 spray", "u9tool")],
            Some(Count::Exact(2)),
        )],
    });
    let texts: Vec<String> = lines(target(&a)).iter().map(text_of).collect();
    assert!(
        texts.iter().any(|t| t.contains("#1 ffuf: common paths")),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|t| t.contains("ffuf: ffuf")), "{texts:?}");
    assert!(
        texts.iter().any(|t| t.contains("#1 u9tool: u9 spray")),
        "{texts:?}"
    );
}

/// QA-2265: on a tree node the Next row's count is the tree's exact one,
/// as in the Requests rule (never `500+` beside `+4975 more`).
#[test]
fn the_traffic_row_counts_like_the_tree() {
    let a = app_on("cart", 160, 45, |_| Card {
        node: NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/api/v1/cart".into(),
        },
        sections: vec![sec(
            SectionKind::Next,
            vec![CardRow::Next(Pivot::counted(
                PivotGroup::Related,
                "these 500+ requests in Traffic",
                PivotAction::FilterHistory(HistoryFilter::default()),
                Count::AtLeast(500),
            ))],
            None,
        )],
    });
    // MAP-E2: the action row's `Traffic` is that row now; the card does
    // not repeat it, with any count.
    let texts: Vec<String> = lines(target(&a)).iter().map(text_of).collect();
    assert!(!texts.iter().any(|t| t.contains("in Traffic")), "{texts:?}");
    assert!(a.screen().contains("Traffic"), "{}", a.screen());
}

/// MAP-03 (CONV-05): `Enter` on an import row unfolds its whole command
/// under it (the footer says `more`, then `fold`), `Enter` again folds it;
/// the unfolded lines stay in view at 80×24, and a file without a command
/// says so instead of doing nothing.
#[test]
fn enter_on_an_import_unfolds_its_command_and_folds_it_again() {
    let long = |t: &Target| {
        let mut c = host_card(t);
        if let Some(CardRow::Import { command, .. }) = c
            .sections
            .iter_mut()
            .find(|s| s.kind == SectionKind::Imports)
            .and_then(|s| s.rows.first_mut())
        {
            *command = Some(format!(
                "nmap -sV -sC -p- --min-rate 500 -oX scan1.xml {} END",
                "192.0.2.0/24 ".repeat(6)
            ));
        }
        c
    };
    for (w, h) in [(120, 40), (80, 24)] {
        let mut a = app_on("shop.acme.test", w, h, long);
        if w < 100 {
            // One column: `Enter` on the tree row opens the whole card.
            a.keys("enter");
            a.settle();
            assert!(target(&a).surface.card_open);
        }
        focus_card(&mut a);
        let s = verb_on(&mut a, "scan1.xml");
        assert!(s.contains("Enter more"), "{w}x{h}\n{s}");
        assert!(
            !a.screen().contains("END"),
            "{w}x{h} folded\n{}",
            a.screen()
        );
        a.keys("enter");
        a.settle();
        let screen = a.screen();
        assert!(screen.contains("END"), "{w}x{h} unfolded\n{screen}");
        assert!(status_line(&a).contains("Enter fold"), "{w}x{h}");
        if w == 120 {
            assert_screen!(a, "map_card_import_unfolded");
        }
        a.keys("enter");
        a.settle();
        assert!(!a.screen().contains("END"), "{w}x{h} folded again");
        assert!(status_line(&a).contains("Enter more"), "{w}x{h}");
    }
    // No command recorded: the unfold says so.
    let bare = |t: &Target| {
        let mut c = host_card(t);
        for s in &mut c.sections {
            for r in &mut s.rows {
                if let CardRow::Import { command, .. } = r {
                    *command = None;
                }
            }
        }
        c
    };
    let mut a = app_on("shop.acme.test", 120, 40, bare);
    focus_card(&mut a);
    verb_on(&mut a, "scan1.xml");
    a.keys("enter");
    a.settle();
    assert!(
        a.screen().contains(super::super::super::card::NO_COMMAND),
        "{}",
        a.screen()
    );
}

#[test]
fn an_unfolded_command_wraps_and_is_capped() {
    use super::super::super::card::{unfold_lines, NO_COMMAND, UNFOLD_LINES};
    assert_eq!(unfold_lines(None, 40), vec![NO_COMMAND.to_owned()]);
    assert_eq!(unfold_lines(Some("abcdef"), 4), vec!["abcd", "ef"]);
    let many = unfold_lines(Some(&"x".repeat(100)), 10);
    assert_eq!(many.len(), UNFOLD_LINES);
    assert!(many.last().is_some_and(|l| l.ends_with('…')), "{many:?}");
    assert_eq!(
        unfold_lines(Some("ffuf -u http://a/FUZZ -w x"), 12),
        vec!["ffuf -u", "http://a/FUZ", "Z -w x"]
    );
    // Wide glyphs never split a cell.
    assert_eq!(unfold_lines(Some("日本語"), 3), vec!["日", "本", "語"]);
}

/// UA2 review (MAP-03): with two import rows, a re-read of the card keeps
/// the selection and the unfold on the second row (the identical line wins
/// over the first row with the same action), so the command shown is the
/// selected file's.
#[test]
fn a_refresh_keeps_the_second_import_selected_and_unfolded() {
    let two = |t: &Target| {
        let mut c = host_card(t);
        if let Some(s) = c
            .sections
            .iter_mut()
            .find(|s| s.kind == SectionKind::Imports)
        {
            s.rows.push(CardRow::Import {
                file: "scan2.xml".into(),
                at: super::at(0),
                what: "1 new service".into(),
                command: Some("nmap -p 443 -oX scan2.xml SECOND".into()),
            });
        }
        c
    };
    let mut a = app_on("shop.acme.test", 120, 40, two);
    focus_card(&mut a);
    verb_on(&mut a, "scan2.xml");
    a.keys("enter");
    a.settle();
    assert!(a.screen().contains("SECOND"), "{}", a.screen());
    // The same node re-read (a refresh).
    let t = target_mut(&mut a);
    let c = two(t);
    t.card_land_for_test(c);
    redraw(&mut a);
    let t = target(&a);
    assert!(text_of(t.card.selected_line().expect("a selection")).contains("scan2.xml"));
    assert!(a.screen().contains("SECOND"), "{}", a.screen());
}

/// UA2 review: a capped unfold ends its last line in `…` and never glues
/// the next line's text onto it.
#[test]
fn a_capped_unfold_never_glues_lines() {
    use super::super::super::card::{unfold_lines, UNFOLD_LINES};
    // Five lines at 6 cells: `aa bb`, `cc dd`, `ee ff`, `gg`, `hhhhhh`;
    // before the fix the fourth read `gghhh…`.
    let got = unfold_lines(Some("aa bb cc dd ee ff gg hhhhhh"), 6);
    assert_eq!(got.len(), UNFOLD_LINES, "{got:?}");
    assert_eq!(got[3], "gg…", "{got:?}");
}

/// UA2 fix round: the scroll keeps an unfolded command in view at the
/// card's real width, also when the card is narrower than the fallback
/// (a narrow lens exchange column).
#[test]
fn an_unfolded_import_stays_in_view_on_a_narrow_card() {
    use super::super::super::card::unfold_lines;
    let long = |t: &Target| {
        let mut c = host_card(t);
        if let Some(CardRow::Import { command, .. }) = c
            .sections
            .iter_mut()
            .find(|s| s.kind == SectionKind::Imports)
            .and_then(|s| s.rows.first_mut())
        {
            *command = Some("nmap -sV -sC -p- --min-rate 500 -oX scan1.xml 192.0.2.0/24".into());
        }
        c
    };
    let mut a = app_on("shop.acme.test", 120, 40, long);
    focus_card(&mut a);
    verb_on(&mut a, "scan1.xml");
    a.keys("enter");
    a.settle();
    let t = target_mut(&mut a);
    let (rows, cols) = (8u16, 24u16);
    t.card.set_view(rows, cols);
    let sel = t.card.sel.expect("the import row");
    let more = match t.card.selected_line() {
        Some(Line::Row { more, .. }) => more.clone(),
        _ => None,
    };
    let under = unfold_lines(more.as_deref(), cols - 3).len();
    // Wider than the 40-cell fallback would reserve.
    assert!(under > unfold_lines(more.as_deref(), 37).len(), "{under}");
    assert!(
        sel + under < t.card.offset + usize::from(rows),
        "sel {sel} + {under} under, offset {}",
        t.card.offset
    );
}

/// Playtest F4: a job row opens that job in Jobs, by `Enter` and by a
/// click; the row keys by the job, so two rows of one tool stay apart.
#[test]
fn f4_a_job_row_opens_that_job_in_jobs() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.level = crate::shell::levels::Level::Two;
    t.card_sync(None);
    let c = smb_card(&t);
    t.card_land_for_test(c);
    t.surface_panes.set_focus(SURF_CARD);
    select_line(&mut t, |l| text_of(l).contains("#9"));
    let reqs = requests(&mut t, &Action::Confirm);
    assert!(
        reqs.iter()
            .any(|r| matches!(r, AppRequest::ShowJob(hexe_core::jobs::JobId(9)))),
        "{reqs:?}"
    );
    // The mouse: one click on the row opens it (a button row).
    let mut a = app_on("445 smb", 160, 45, smb_card);
    let (x, y) = a.find_text("#9");
    a.click(x, y);
    a.settle();
    assert_eq!(a.active(), ToolId::Tools, "{}", a.screen());
}

/// Playtest F4: the service card with its Jobs row, 80×24 (the whole
/// card) and wide.
#[test]
fn f4_service_card_with_a_job_row_snapshots() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    let mut a = lens_app(t, 80, 24);
    a.keys("v");
    a.settle();
    land(&mut a, smb_card);
    a.keys("v enter");
    a.settle();
    assert!(a.screen().contains("#9"), "{}", a.screen());
    assert_screen!(a, "map_card_f4_job_row");
    let a = app_on("445 smb", 200, 60, smb_card);
    assert!(a.screen().contains("#9"), "{}", a.screen());
    assert_screen!(a, "map_card_f4_job_row");
}

/// BK 1.1: an endpoint replays its newest request; a path nobody asked
/// for has none. It opens the view and sends nothing.
#[test]
fn replay_as_takes_the_paths_newest_request() {
    use crate::action::ReplayCmd;
    let mut t = mock_target();
    select(&mut t, "cart");
    let row = t.surface.selected_row().cloned().unwrap();
    let newest = t.path_newest(&row).expect("seen");
    let reqs = requests(&mut t, &Action::Replay(ReplayCmd::As));
    assert!(
        reqs.iter().any(|r| matches!(
            r,
            AppRequest::ReplayAs { source, identity: false, .. }
                if matches!(**source, crate::engine::replay::ReplaySource::Row(id) if id == newest)
        )),
        "{reqs:?}"
    );
}

/// `alt+y` on a path of the Map is the same action (user, 2026-12-30).
#[test]
fn alt_y_on_a_path_is_replay_as() {
    let mut t = mock_target();
    select(&mut t, "cart");
    let mut a = lens_app(t, 160, 45);
    a.keys("alt+y").settle();
    let want = Action::Replay(crate::action::ReplayCmd::As);
    assert!(a.actions().contains(&want), "{:?}", a.actions());
    assert_eq!(a.active(), ToolId::Replay, "{}", a.toast());
}
