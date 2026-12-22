//! EG5 (`entity-graph.md` P1–P6): the Map card reads the world. A merged
//! host with its `Joined`, `Sources`, `Seen`, `Scope` rows, tags and a
//! note; a path with `Methods`; a method row's own endpoint card; params
//! with `+N elsewhere` and a param's card; Tech (hostile header), Canary
//! and Scope rows; live refresh (selection kept, `+` marks, the `N new`
//! badge, holds, the rate limit, a click on the row seen, the reading-
//! history hint); the `card facts` region the tutorial lights.

use std::time::{Duration, Instant};

use hexe_core::graph::view::{
    CanaryFact, ElsewhereRow, EntityCard, EntityFact, EntityRef, EntityRow, EntitySection,
    EntitySectionKind, MethodRow, NameFact, ParamRow, ScopeState, TechFact, ViewKind,
};
use hexe_core::graph::{
    CardRow, CardValue, ComponentMask, Count, FactKind, FactValue, NodeId, Pivot, PivotAction,
    PivotGroup, SectionKind,
};
use hexe_core::history::HistoryId;

use super::super::super::card::{Act, Line};
use super::super::super::tests::{Call, Fake};
use super::super::super::SURF_CARD;
use super::*;
use crate::engine::EngineNotice;
use crate::tools::live::Gesture;
use crate::tools::Sources as _;
use crate::tools::{ToolCx, ToolView};

// ---- fixtures ---------------------------------------------------------------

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

fn host_ref() -> EntityRef {
    EntityRef::from_node(NodeId::Host("shop.acme.test".into()))
}

fn endpoint_ref(method: &str, path: &str) -> EntityRef {
    EntityRef::parse(&format!("endpoint:{method} https://shop.acme.test{path}"))
        .expect("an endpoint ref")
}

fn section(kind: EntitySectionKind, rows: Vec<EntityRow>, total: Option<Count>) -> EntitySection {
    EntitySection::new(kind, rows, total)
}

fn base(kind: SectionKind, rows: Vec<CardRow>, total: Option<Count>) -> EntitySection {
    section(
        EntitySectionKind::Base(kind),
        rows.into_iter().map(EntityRow::Base).collect(),
        total,
    )
}

fn facts(rows: Vec<EntityRow>) -> EntitySection {
    section(EntitySectionKind::Base(SectionKind::Facts), rows, None)
}

fn fact(f: EntityFact) -> EntityRow {
    EntityRow::Fact(f)
}

fn old_fact(kind: FactKind, v: &str) -> EntityRow {
    EntityRow::Base(CardRow::Fact {
        kind,
        value: FactValue::Text(v.into()),
        warn: false,
    })
}

fn seen() -> EntityFact {
    EntityFact::Seen {
        first: at(0),
        last: at(190_000),
        count: 23,
    }
}

fn scope_in() -> EntityFact {
    EntityFact::Scope {
        state: ScopeState::In,
        rule: Some("*.acme.test".into()),
        rules_enabled: true,
    }
}

fn service_row(port: u16, label: &str, detail: &str) -> CardRow {
    CardRow::Node {
        node: NodeId::Service {
            host: "shop.acme.test".into(),
            port,
        },
        label: label.into(),
        detail: detail.into(),
        note: None,
    }
}

fn req(id: i64, method: &str, status: u16, size: u64) -> CardRow {
    CardRow::Request {
        id: HistoryId(id),
        method: method.into(),
        url: "/x".into(),
        status: Some(status),
        size: Some(size),
        source: "proxy".into(),
        note: Vec::new(),
    }
}

/// P1: a scanned host joined to its traffic name by a certificate name.
fn merged_host(services: &[(u16, &str, &str)]) -> EntityCard {
    let rows: Vec<CardRow> = services
        .iter()
        .map(|(p, l, d)| service_row(*p, l, d))
        .collect();
    let n = rows.len();
    EntityCard {
        entity: host_ref(),
        title: "shop.acme.test".into(),
        kind: ViewKind::Host,
        place: None,
        sections: vec![
            facts(vec![
                fact(EntityFact::Address(vec!["192.0.2.10".into()])),
                fact(EntityFact::Names(vec![NameFact {
                    name: "shop.acme.test".into(),
                    source: "certificate".into(),
                    claimed: true,
                    validated: true,
                    seen_in_traffic: true,
                }])),
                fact(EntityFact::Joined {
                    name: "shop.acme.test".into(),
                    source: "certificate".into(),
                    claimed: true,
                    kinds: vec!["scan".into(), "traffic".into()],
                }),
                fact(EntityFact::Sources(vec![
                    "nmap import scan1.xml".into(),
                    "proxy".into(),
                    "ffuf".into(),
                ])),
                fact(seen()),
                fact(scope_in()),
                fact(EntityFact::Tags(vec![
                    ("prod".into(), true),
                    ("login-flow".into(), true),
                ])),
                fact(EntityFact::Note {
                    text: "Staging copy of prod.\nAsk before running ffuf.".into(),
                    bytes: 46,
                }),
            ]),
            base(SectionKind::Services, rows, Some(Count::Exact(n))),
        ],
        building: false,
        edit_block: None,
    }
}

/// P2: `/api/v1/users/42`, three methods.
fn path_42() -> EntityCard {
    let method = |m: &str, n: Option<u64>, unseen: Option<(&str, u16)>, worst| MethodRow {
        entity: endpoint_ref(m, "/api/v1/users/42"),
        method: m.into(),
        requests: n,
        status: None,
        unseen: unseen.map(|(t, s)| (t.to_owned(), Some(s))),
        worst,
    };
    EntityCard {
        entity: EntityRef::from_node(NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/api/v1/users/42".into(),
        }),
        title: "/api/v1/users/42".into(),
        kind: ViewKind::Path,
        place: None,
        sections: vec![
            section(
                EntitySectionKind::Methods,
                vec![
                    EntityRow::Method(method("GET", Some(1), None, None)),
                    EntityRow::Method(method(
                        "PUT",
                        Some(1),
                        None,
                        Some(hexe_core::findings::Severity::Medium),
                    )),
                    EntityRow::Method(method("DELETE", None, Some(("ffuf", 403)), None)),
                ],
                Some(Count::Exact(3)),
            ),
            base(
                SectionKind::Requests,
                vec![req(14, "GET", 200, 412), req(15, "PUT", 200, 388)],
                Some(Count::Exact(2)),
            ),
        ],
        building: false,
        edit_block: None,
    }
}

/// P3/P4: an endpoint with Seen/Sources/Scope, a Canary row, params.
fn search_endpoint(building: bool) -> EntityCard {
    let param = |loc: &str, name: &str, vals: &[&str], elsewhere: usize| ParamRow {
        entity: Some(EntityRef::from_node(NodeId::ParamName(name.into()))),
        location: loc.into(),
        name: name.into(),
        values: vals.iter().map(|v| CardValue::plain(v)).collect(),
        distinct: Count::Exact(vals.len()),
        elsewhere: Count::Exact(elsewhere),
    };
    EntityCard {
        entity: endpoint_ref("GET", "/search"),
        title: "GET /search".into(),
        kind: ViewKind::Endpoint,
        place: Some("shop.acme.test:443".into()),
        sections: vec![
            facts(vec![
                fact(EntityFact::Sources(vec!["proxy".into(), "recast".into()])),
                fact(EntityFact::Seen {
                    first: at(0),
                    last: at(190_000),
                    count: 3,
                }),
                fact(scope_in()),
            ]),
            section(
                EntitySectionKind::Canary,
                vec![EntityRow::Canary(CanaryFact {
                    canary: "cnry_7f3a".into(),
                    hits: 3,
                    last: HistoryId(21),
                    request: false,
                    response: true,
                })],
                Some(Count::Exact(1)),
            ),
            // §10 should-fix 17: the fixture tree's own `/search` rows
            // (#19–#21, 3 requests), so the card shows its own data.
            base(
                SectionKind::Requests,
                vec![
                    req(19, "GET", 200, 1_200),
                    req(20, "GET", 200, 1_210),
                    req(21, "GET", 200, 1_190),
                ],
                Some(Count::Exact(3)),
            ),
            section(
                EntitySectionKind::Base(SectionKind::Params),
                vec![
                    EntityRow::Param(param("query", "q", &["a"], 2)),
                    EntityRow::Param(param("query", "page", &["1"], 0)),
                    EntityRow::Param(param("query", "sort", &["x"], 1)),
                ],
                Some(Count::Exact(3)),
            ),
            base(
                SectionKind::Next,
                vec![CardRow::Next(Pivot::new(
                    PivotGroup::Send,
                    "recast #21",
                    PivotAction::SendToRecast(HistoryId(21)),
                ))],
                None,
            ),
        ],
        building,
        edit_block: None,
    }
}

/// P4: the 443 service with a hostile `Server` header.
fn service_443() -> EntityCard {
    let tech = |name: &str, v: Option<&str>, from: &'static str| TechFact {
        name: name.into(),
        version: v.map(str::to_owned),
        read_from: from,
        claimed: from != "scan",
    };
    EntityCard {
        entity: EntityRef::from_node(NodeId::Service {
            host: "shop.acme.test".into(),
            port: 443,
        }),
        title: "shop.acme.test:443".into(),
        kind: ViewKind::Port,
        place: None,
        sections: vec![facts(vec![
            fact(EntityFact::Sources(vec![
                "nmap import scan1.xml".into(),
                "proxy".into(),
            ])),
            fact(seen()),
            fact(scope_in()),
            fact(EntityFact::Tech(vec![
                tech("PHP", Some("8.2.3"), "X-Powered-By header"),
                tech("nginx/1.24.0\u{1b}[2J", None, "Server header"),
                tech("OpenSSL", Some("3.0"), "scan"),
                tech("Jetty", None, "Server header"),
            ])),
            fact(EntityFact::CanaryEndpoints(2)),
            old_fact(FactKind::Product, "nginx 1.24.0"),
        ])],
        building: false,
        edit_block: None,
    }
}

fn app_on(label: &str, w: u16, h: u16, card: EntityCard) -> App {
    let mut t = mock_target();
    select(&mut t, label);
    let mut a = lens_app(t, w, h);
    land(&mut a, card);
    a
}

fn land(a: &mut App, card: EntityCard) {
    target_mut(a).card_land_entity_for_test(card);
    a.state.dirty = true;
    a.settle();
}

fn open_card(a: &mut App) {
    if a.size().0 < 100 {
        a.keys("enter");
    } else {
        target_mut(a).surface_panes.set_focus(SURF_CARD);
    }
    a.state.dirty = true;
    a.settle();
}

fn lines(t: &Target) -> Vec<Line> {
    t.card
        .shown
        .as_ref()
        .map(|s| s.lines.clone())
        .unwrap_or_default()
}

fn text_of(l: &Line) -> String {
    match l {
        Line::Row { segs, .. } => segs.iter().map(|s| s.text.as_str()).collect(),
        Line::Fact { label, value, .. } => format!("{label}: {value}"),
        Line::Issue { text, .. } => text.clone(),
        Line::Rule { title, .. } => (*title).to_owned(),
    }
}

fn graph_changed(version: u64, building: bool) -> EngineNotice {
    EngineNotice::GraphChanged {
        version,
        touched: ComponentMask::everything(),
        building,
    }
}

fn answer(request: crate::engine::RequestId, card: EntityCard) -> EngineNotice {
    EngineNotice::Entity {
        request,
        result: Ok(crate::engine::graph::EntityReply::Card {
            entity: card.entity.clone(),
            card: Box::new(card),
        }),
    }
}

/// The last entity card the fake engine was asked for.
fn last_ask(api: &Fake) -> Option<EntityRef> {
    api.calls().into_iter().rev().find_map(|c| match c {
        Call::EntityCard(r) => Some(r),
        _ => None,
    })
}

// ---- P1–P5: the card's shapes ---------------------------------------------------

#[test]
fn a_merged_host_names_the_join_its_sources_tags_and_note() {
    let card = || {
        merged_host(&[
            (22, "22  ssh", "OpenSSH 9.7p1"),
            (443, "443  https", "nginx"),
        ])
    };
    let mut a = app_on("shop.acme.test", 80, 24, card());
    open_card(&mut a);
    let s = a.screen();
    for want in [
        "Joined      by name shop.acme.test (certificate · claimed): scan + traffic",
        "shop.acme.test  certificate · claimed · seen in traffic",
        "Sources     nmap import scan1.xml · proxy · ffuf",
        "Scope       rule *.acme.test",
        "Tags       #prod #login-flow",
        "Note       Staging copy of prod.",
        "Ask before running ffuf.",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
    // P4's order: who it is, the user's tags and note, then where from.
    let order: Vec<String> = lines(target(&a))
        .iter()
        .filter_map(|l| match l {
            Line::Fact { label, .. } if !label.is_empty() => Some((*label).to_owned()),
            // EG5b: the Tags and Note rows are buttons now.
            Line::Row {
                segs,
                act: Act::Edit(_),
                ..
            } => segs.first().map(|s| s.text.trim().to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(
        order,
        ["Address", "Names", "Joined", "Tags", "Note", "Seen", "Sources", "Scope"]
    );
    assert_screen!(a, "map_card_world_host");
    let a = app_on("shop.acme.test", 160, 45, card());
    assert_screen!(a, "map_card_world_host");
    // Facts are not selectable (mouse parity: no hit row on them).
    assert!(lines(target(&a))
        .iter()
        .filter(|l| matches!(l, Line::Fact { .. }))
        .all(|l| !l.selectable()));
}

#[test]
fn a_path_with_several_methods_lists_them_and_drills_into_one() {
    let mut a = app_on("42", 80, 24, path_42());
    open_card(&mut a);
    let s = a.screen();
    assert!(s.contains("path · shop.acme.test:443"), "{s}");
    assert!(s.contains("Methods 3"), "{s}");
    assert!(s.contains("DELETE  found by ffuf 403"), "{s}");
    assert_screen!(a, "map_card_world_path");
    let mut a = app_on("42", 160, 45, path_42());
    assert_screen!(a, "map_card_world_path");
    // Enter on a method row drills into that method's endpoint.
    {
        let t = target_mut(&mut a);
        t.surface_panes.set_focus(SURF_CARD);
        let i = lines(t)
            .iter()
            .position(|l| text_of(l).starts_with("PUT"))
            .expect("the PUT row");
        assert!(t.card.select(i));
    }
    a.keys("enter");
    a.settle();
    let t = target(&a);
    assert_eq!(t.card.trail.len(), 1);
    assert_eq!(
        t.card.standing().map(ToString::to_string).as_deref(),
        Some("endpoint:PUT https://shop.acme.test/api/v1/users/42")
    );
    assert_eq!(t.card.trail[0].title, "PUT /api/v1/users/42");
}

/// EG5b review item 2: on a path with several methods the context menu's
/// `Edit` rows are drawn disabled with the reason, like the menu's other
/// disabled rows (the card click and the palette keep the toast).
#[test]
fn the_edit_rows_of_a_path_with_several_methods_are_disabled_with_the_reason() {
    use crate::entity_edit::GraphEditCmd;
    let mut card = path_42();
    card.edit_block = Some(hexe_core::graph::view::EditBlock::SeveralMethods(3));
    let mut a = app_on("42", 80, 24, card);
    open_card(&mut a);
    assert_eq!(
        target(&a).menu_edit().and_then(|e| e.tags),
        Some("pick one method")
    );
    a.act(crate::action::Action::ContextMenu);
    let s = a.screen();
    let Some(crate::app::Overlay::Menu(m)) = &a.state.overlay else {
        panic!("no menu:\n{s}");
    };
    for cmd in [GraphEditCmd::TagAdd, GraphEditCmd::NoteEdit] {
        let item = m
            .item(&crate::action::Action::GraphEdit(cmd))
            .unwrap_or_else(|| panic!("no {cmd:?} row:\n{s}"));
        assert_eq!(item.disabled, Some("pick one method"), "{s}");
    }
    assert!(s.contains("pick one method"), "{s}");
}

/// QA-EG5b-3: with the overlay unavailable the card's `Tags` and `Note`
/// rows say so (not `click to edit`), selected or not.
#[test]
fn an_unavailable_overlay_shows_on_the_tags_and_note_rows() {
    let mut card = merged_host(&[(443, "443  https", "nginx")]);
    for s in &mut card.sections {
        s.rows.retain(|r| {
            !matches!(
                r,
                EntityRow::Fact(EntityFact::Tags(_) | EntityFact::Note { .. })
            )
        });
    }
    card.edit_block = Some(hexe_core::graph::view::EditBlock::Unavailable);
    let mut a = app_on("shop.acme.test", 160, 45, card);
    open_card(&mut a);
    let s = a.screen();
    // MAP-E2: an empty `Tags` or `Note` row takes no line (their menu
    // rows say why an edit is refused).
    assert!(!s.contains("tags unavailable"), "{s}");
    assert!(!s.contains("note unavailable"), "{s}");
    assert!(!s.contains(crate::tools::target::card::EDIT_HINT), "{s}");
}

/// QA-EG5b-1: a part whose saved row is kept untouched (a newer HEXE wrote
/// it) says why on its row and its menu row is disabled with it; the other
/// part stays editable.
#[test]
fn a_kept_row_shows_why_and_disables_only_its_menu_row() {
    use crate::entity_edit::GraphEditCmd;
    use hexe_core::graph::KeptWhy;
    let mut card = merged_host(&[(443, "443  https", "nginx")]);
    card.edit_block = Some(hexe_core::graph::view::EditBlock::Kept {
        tags: Some(KeptWhy::Newer),
        note: None,
    });
    let mut a = app_on("shop.acme.test", 160, 45, card);
    open_card(&mut a);
    let s = a.screen();
    assert!(s.contains("saved by a newer HEXE"), "{s}");
    let edit = target(&a).menu_edit();
    assert_eq!(edit.and_then(|e| e.tags), Some("saved by a newer HEXE"));
    assert_eq!(edit.and_then(|e| e.note), None);
    a.act(crate::action::Action::ContextMenu);
    let s = a.screen();
    let Some(crate::app::Overlay::Menu(m)) = &a.state.overlay else {
        panic!("no menu:\n{s}");
    };
    let row = |cmd| {
        m.item(&crate::action::Action::GraphEdit(cmd))
            .unwrap_or_else(|| panic!("no {cmd:?} row:\n{s}"))
            .disabled
    };
    assert_eq!(row(GraphEditCmd::TagAdd), Some("saved by a newer HEXE"));
    // (This app has no engine: the note row only says `needs a project`.)
    assert_ne!(row(GraphEditCmd::NoteEdit), Some("saved by a newer HEXE"));
}

/// EG5b review item 6: saving a note does not `+`-mark its own lines: a
/// continuation row belongs to the row it continues, which was there.
#[test]
fn a_saved_note_does_not_mark_its_own_lines_new() {
    let (mut a, api) = live_host(160, 45);
    let keys = target(&a)
        .card
        .shown
        .as_ref()
        .map(|s| s.keys.clone())
        .unwrap_or_default();
    // The refresh after a save: the note grew two more lines.
    let mut card = merged_host(&[
        (22, "22  ssh", "OpenSSH 9.7p1"),
        (443, "443  https", "nginx 1.24.0"),
        (8080, "8080  http", "Jetty 11"),
    ]);
    let grown = "Staging copy of prod.\nAsk before running ffuf.\nand a third\nand a fourth";
    for s in &mut card.sections {
        for r in &mut s.rows {
            if let EntityRow::Fact(EntityFact::Note { text, bytes }) = r {
                grown.clone_into(text);
                *bytes = grown.len();
            }
        }
    }
    let now = Instant::now();
    let id = change(&mut a, &api, 1, now);
    reply(&mut a, &api, id, card, now);
    let t = target(&a);
    let shown = t.card.shown.as_ref().expect("the card");
    let marked: Vec<String> = (0..shown.lines.len())
        .filter(|i| t.card.is_new(*i))
        .filter_map(|i| shown.lines.get(i).map(text_of))
        .collect();
    assert!(
        marked.is_empty(),
        "marked {marked:?} (keys before: {keys:?})"
    );
    assert!(a.screen().contains("and a third"), "{}", a.screen());
}

#[test]
fn a_method_row_asks_for_its_own_endpoint_card() {
    let api = Fake::default();
    let mut t = mock_target();
    t.level = crate::shell::levels::Level::Two;
    select(&mut t, "42");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    select(&mut t, "PUT");
    t.card_sync(Some(&api));
    let asked = last_ask(&api).expect("a card asked of the world");
    assert_eq!(
        asked.to_string(),
        "endpoint:PUT https://shop.acme.test/api/v1/users/42"
    );
    assert!(
        asked.durable().is_some(),
        "the method endpoint's own entity"
    );
    // The path row asks for the path.
    select(&mut t, "42");
    t.card_sync(Some(&api));
    let asked = last_ask(&api).expect("asked again");
    assert_eq!(
        asked.to_node(),
        Some(NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/api/v1/users/42".into(),
        })
    );
    // The method endpoint's card (wide column).
    let mut t = mock_target();
    select(&mut t, "42");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    select(&mut t, "PUT");
    let mut a = lens_app(t, 160, 45);
    let card = EntityCard {
        entity: endpoint_ref("PUT", "/api/v1/users/42"),
        title: "PUT /api/v1/users/42".into(),
        kind: ViewKind::Endpoint,
        place: Some("shop.acme.test:443".into()),
        sections: vec![base(
            SectionKind::Requests,
            vec![req(15, "PUT", 200, 388)],
            Some(Count::Exact(1)),
        )],
        building: false,
        edit_block: None,
    };
    land(&mut a, card);
    let s = a.screen();
    assert!(s.contains("PUT /api/v1/users/42"), "{s}");
    assert_screen!(a, "map_card_world_method");
}

#[test]
fn params_say_where_else_their_name_is_and_drill_in() {
    let mut a = app_on("/search", 80, 24, search_endpoint(false));
    open_card(&mut a);
    let s = a.screen();
    assert!(s.contains("+2 elsewhere"), "{s}");
    assert!(s.contains("+1 elsewhere"), "{s}");
    assert_screen!(a, "map_card_world_params");
    let mut a = app_on("/search", 160, 45, search_endpoint(false));
    assert_screen!(a, "map_card_world_params");
    // `+N elsewhere` is part of the row: Enter (or a click) drills in.
    {
        let t = target_mut(&mut a);
        t.surface_panes.set_focus(SURF_CARD);
        let i = lines(t)
            .iter()
            .position(|l| text_of(l).contains("  q "))
            .expect("the q row");
        assert!(t.card.select(i));
    }
    a.keys("enter");
    a.settle();
    assert_eq!(target(&a).card.trail.len(), 1);
    // The param's card: Values, Same name elsewhere, Requests.
    land(
        &mut a,
        EntityCard {
            entity: EntityRef::from_node(NodeId::ParamName("q".into())),
            title: "q".into(),
            kind: ViewKind::Param,
            place: Some("shop.acme.test:443".into()),
            sections: vec![
                section(
                    EntitySectionKind::Values,
                    ["a", "b", "c"]
                        .iter()
                        .map(|v| {
                            EntityRow::Base(CardRow::Value {
                                node: NodeId::ParamValue {
                                    name: "q".into(),
                                    value: (*v).into(),
                                },
                                name: "q".into(),
                                value: CardValue::plain(v),
                                detail: String::new(),
                            })
                        })
                        .collect(),
                    Some(Count::Exact(3)),
                ),
                section(
                    EntitySectionKind::SameNameElsewhere,
                    vec![
                        EntityRow::Elsewhere(ElsewhereRow {
                            entity: endpoint_ref("GET", "/api/v1/export"),
                            endpoint: "GET /api/v1/export".into(),
                            location: "query".into(),
                            requests: 12,
                        }),
                        EntityRow::Elsewhere(ElsewhereRow {
                            entity: endpoint_ref("POST", "/login"),
                            endpoint: "POST /login".into(),
                            location: "form".into(),
                            requests: 1,
                        }),
                    ],
                    Some(Count::Exact(2)),
                ),
            ],
            building: false,
            edit_block: None,
        },
    );
    let s = a.screen();
    assert!(s.contains("Same name elsewhere 2"), "{s}");
    assert!(s.contains("POST /login  form  1 request"), "{s}");
    assert_screen!(a, "map_card_world_param");
}

#[test]
fn tech_canary_and_scope_rows_are_escaped_capped_and_quiet() {
    let mut a = app_on("443 https", 80, 24, service_443());
    open_card(&mut a);
    let s = a.screen();
    // Product (the old fact) first, then Tech, then where it came from.
    let at = |w: &str| s.find(w).unwrap_or_else(|| panic!("{w}:\n{s}"));
    assert!(at("Product") < at("Tech") && at("Tech") < at("Seen"), "{s}");
    assert!(
        s.contains("PHP 8.2.3 · X-Powered-By header · claimed"),
        "{s}"
    );
    // The hostile header goes through the project escape model (EG5 §10
    // must-fix 4: `\x1b`, never a raw ESC nor a `·` that reads like the
    // card's own separator).
    assert!(!s.contains('\u{1b}'), "{s}");
    assert!(
        s.contains("nginx/1.24.0\\x1b[2J · Server header · claimed"),
        "{s}"
    );
    assert!(s.contains("OpenSSL 3.0 · scan"), "{s}");
    assert!(s.contains("+1 more"), "{s}");
    assert!(s.contains("2 endpoints reflect a canary"), "{s}");
    assert!(s.contains("23 requests"), "{s}");
    assert_screen!(a, "map_card_world_service");
    let a = app_on("443 https", 160, 45, service_443());
    assert_screen!(a, "map_card_world_service");
    // A Canary row opens the Canary tab (it is a row; facts are not).
    let mut a = app_on("/search", 160, 45, search_endpoint(false));
    let t = target_mut(&mut a);
    t.surface_panes.set_focus(SURF_CARD);
    let i = lines(t)
        .iter()
        .position(|l| matches!(l.act(), Some(Act::Canary(id)) if id == "cnry_7f3a"))
        .expect("the canary row");
    // P4: Canary after Params, before Findings / Next.
    let params = lines(t)
        .iter()
        .position(|l| {
            matches!(
                l,
                Line::Rule {
                    title: "Params",
                    ..
                }
            )
        })
        .expect("params");
    assert!(i > params, "Canary sits after Params");
    assert!(t.card.select(i));
    let mut cx = ToolCx::default();
    t.handle(&Action::Confirm, &mut cx);
    let runs: Vec<_> = cx.take_requests();
    assert!(
        runs.iter().any(|r| matches!(r,
            crate::tools::AppRequest::Run(a) if a.id() == "canary.show")),
        "{runs:?}"
    );
    // No Scope row without an enabled include rule.
    let none = super::super::super::card::build(
        &EntityCard {
            sections: vec![facts(vec![fact(EntityFact::Scope {
                state: ScopeState::Neither,
                rule: None,
                rules_enabled: false,
            })])],
            ..search_endpoint(false)
        },
        &Default::default(),
    );
    assert!(!none
        .lines
        .iter()
        .any(|l| matches!(l, Line::Fact { label: "Scope", .. })));
    // A canary's label from the Canary tab, when known.
    let mut cx = super::super::super::card::LandCx::default();
    cx.canary_labels
        .insert("cnry_7f3a".into(), "search probe".into());
    let shown = super::super::super::card::build(&search_endpoint(false), &cx);
    assert!(shown
        .lines
        .iter()
        .any(|l| text_of(l).starts_with("search probe  cnry_7f3a  3 hits  response  last #21")));
}

/// §10 should-fix 13: the landing reads a canary's label from the Canary
/// tab's snapshot (synchronous, as the tab does) and the row shows the
/// label and the id.
#[test]
fn a_canary_row_reads_its_label_from_the_canary_tab() {
    let api = Fake::default();
    api.canary_labels
        .borrow_mut()
        .push(("cnry_7f3a".into(), "search probe".into()));
    let mut t = mock_target();
    select(&mut t, "/search");
    let mut a = lens_app(t, 160, 47);
    let t = target_mut(&mut a);
    t.card_sync(Some(&api));
    let (id, _) = t.card.pending.clone().expect("the card asked");
    let mut cx = ToolCx::at(None, Instant::now());
    t.on_notice(&answer(id, search_endpoint(false)), Some(&api), &mut cx);
    a.state.dirty = true;
    a.settle();
    let s = a.screen();
    assert!(
        s.contains("search probe  cnry_7f3a  3 hits  response  last #21"),
        "{s}"
    );
    assert_screen!(a, "map_card_world_canary");
}

#[test]
fn hostile_world_text_is_escaped_and_cut() {
    let evil = "a\u{202e}b\u{200b}\u{7}".repeat(40);
    let card = EntityCard {
        sections: vec![facts(vec![
            fact(EntityFact::Sources(vec!["x\u{202e}y".into(); 6])),
            fact(EntityFact::Tags(vec![(evil.clone(), false)])),
            fact(EntityFact::Note {
                text: format!("{evil}\n{evil}\n{evil}\n{evil}"),
                bytes: 9_000,
            }),
        ])],
        ..merged_host(&[])
    };
    let a = app_on("shop.acme.test", 160, 45, card);
    let s = a.screen();
    for bad in ['\u{202e}', '\u{200b}', '\u{7}'] {
        assert!(!s.contains(bad), "{s}");
    }
    // Sources: three items, then `+N`.
    assert!(s.contains("· +3"), "{s}");
    // A note keeps at most three lines, the last ending in `…`.
    let note = lines(target(&a))
        .iter()
        .filter(|l| {
            matches!(
                l,
                Line::Fact {
                    label: "Note" | "",
                    ..
                }
            )
        })
        .count();
    assert!(note <= 3, "{note}");
}

// ---- P6: live refresh -------------------------------------------------------------

/// The app on the host, its card focused, the fake engine attached.
fn live_host(w: u16, h: u16) -> (App, Fake) {
    let api = Fake::default();
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    let mut a = lens_app(t, w, h);
    land(
        &mut a,
        merged_host(&[
            (22, "22  ssh", "OpenSSH 9.7p1"),
            (443, "443  https", "nginx 1.24.0"),
            (8080, "8080  http", "Jetty 11"),
        ]),
    );
    open_card(&mut a);
    let t = target_mut(&mut a);
    t.surface_panes.set_focus(SURF_CARD);
    let i = lines(t)
        .iter()
        .position(|l| text_of(l).starts_with("443"))
        .expect("443");
    assert!(t.card.select(i));
    (a, api)
}

/// A world change: the card re-asks live; returns the request id.
fn change(a: &mut App, api: &Fake, version: u64, now: Instant) -> crate::engine::RequestId {
    let t = target_mut(a);
    let mut cx = ToolCx::at(None, now);
    t.on_notice(&graph_changed(version, false), Some(api), &mut cx);
    let (id, k) = t.card.pending.clone().expect("a live re-ask");
    assert_eq!(k, host_ref());
    assert!(t.card.pending_live, "the re-ask is live");
    assert!(!t.card.loading(), "a live re-ask never dims the card");
    id
}

fn reply(a: &mut App, api: &Fake, id: crate::engine::RequestId, card: EntityCard, now: Instant) {
    let t = target_mut(a);
    let mut cx = ToolCx::at(None, now);
    t.on_notice(&answer(id, card), Some(api), &mut cx);
    a.state.dirty = true;
    a.settle();
}

fn selected_text(a: &App) -> String {
    target(a)
        .card
        .selected_line()
        .map(text_of)
        .unwrap_or_default()
}

fn screen_row_of(a: &App, want: &str) -> Option<usize> {
    a.screen().lines().position(|l| l.contains(want))
}

#[test]
fn a_scan_result_adds_its_row_without_moving_the_selection() {
    let (mut a, api) = live_host(80, 24);
    let before = screen_row_of(&a, "443  https").expect("443 on screen");
    let now = Instant::now();
    let id = change(&mut a, &api, 1, now);
    reply(
        &mut a,
        &api,
        id,
        merged_host(&[
            (22, "22  ssh", "OpenSSH 9.7p1"),
            (80, "80  http", "nginx"),
            (443, "443  https", "nginx 1.24.0"),
            (8080, "8080  http", "Jetty 11"),
        ]),
        now,
    );
    // Applied at once (nothing held it), the selection on the same row.
    assert!(selected_text(&a).starts_with("443"), "{}", a.screen());
    let s = a.screen();
    assert!(s.contains("Services 4"), "{s}");
    // The new row carries `+`; the section count changed in place.
    let new = s
        .lines()
        .find(|l| l.contains(" 80  http"))
        .expect("the new row");
    assert!(new.starts_with("+ "), "{new}");
    // The whole card fits: nothing had to scroll, 443 moved one down at
    // most (rule 1 keeps its row when the card scrolls).
    let after = screen_row_of(&a, "443  https").expect("443 on screen");
    assert!(after <= before + 1, "{before} → {after}");
    assert_screen!(a, "map_card_world_live_new");
    // The next key clears the marks.
    a.keys("down");
    a.settle();
    assert!(
        !a.screen().lines().any(|l| l.starts_with("+ ")),
        "{}",
        a.screen()
    );
}

#[test]
fn an_off_screen_new_row_shows_the_badge_which_scrolls_to_it() {
    let (mut a, api) = live_host(80, 16);
    let now = Instant::now();
    let id = change(&mut a, &api, 1, now);
    let mut services: Vec<(u16, String, String)> = [(22u16, "ssh"), (443, "https"), (8080, "http")]
        .iter()
        .map(|(p, n)| (*p, format!("{p}  {n}"), "x".to_owned()))
        .collect();
    services.push((9443, "9443  https".into(), "new".into()));
    let rows: Vec<(u16, &str, &str)> = services
        .iter()
        .map(|(p, l, d)| (*p, l.as_str(), d.as_str()))
        .collect();
    reply(&mut a, &api, id, merged_host(&rows), now);
    let s = a.screen();
    assert!(s.contains("1 new ↓"), "{s}");
    assert_screen!(a, "map_card_world_badge");
    let sel = selected_text(&a);
    // The badge is a button: it scrolls to the new row, selection kept.
    let (x, y) = a.find_text("1 new ↓");
    a.click(x, y);
    a.settle();
    let s = a.screen();
    assert!(s.contains("9443"), "{s}");
    assert!(!s.contains("new ↓"), "{s}");
    assert_eq!(selected_text(&a), sel);
}

#[test]
fn updates_wait_for_a_gesture_and_come_at_most_twice_a_second() {
    let (mut a, api) = live_host(160, 45);
    let t0 = Instant::now();
    // A wheel burst over the card holds the update.
    target_mut(&mut a).card.live.wheel.note(t0);
    let id = change(&mut a, &api, 1, t0);
    reply(
        &mut a,
        &api,
        id,
        merged_host(&[
            (22, "22  ssh", "a"),
            (7000, "7000  new", "b"),
            (443, "443  https", "c"),
        ]),
        t0,
    );
    assert!(!a.screen().contains("7000  new"), "applied mid-gesture");
    assert!(target(&a).card.live.parked.is_some());
    // After the burst the tick applies it.
    let t1 = t0 + crate::tools::live::WHEEL_HOLD + Duration::from_millis(1);
    assert!(target_mut(&mut a).card_live_tick(t1, Gesture::IDLE));
    a.state.dirty = true;
    a.settle();
    assert!(a.screen().contains("7000  new"), "{}", a.screen());
    // A second answer within half a second waits for the gap.
    let id = change(&mut a, &api, 2, t1);
    reply(
        &mut a,
        &api,
        id,
        merged_host(&[
            (22, "22  ssh", "a"),
            (7000, "7000  new", "b"),
            (7001, "7001  new", "d"),
            (443, "443  https", "c"),
        ]),
        t1 + Duration::from_millis(100),
    );
    assert!(
        !a.screen().contains("7001  new"),
        "two refreshes within 500 ms"
    );
    let due = target(&a).card.live_deadline().expect("a tick is due");
    assert!(due >= t1 + crate::tools::live::APPLY_GAP);
    assert!(target_mut(&mut a).card_live_tick(due, Gesture::IDLE));
    a.state.dirty = true;
    a.settle();
    assert!(a.screen().contains("7001  new"), "{}", a.screen());
    // A notice that touched nothing the card shows asks nothing.
    let t = target_mut(&mut a);
    let mut cx = ToolCx::at(None, due);
    t.on_notice(
        &EngineNotice::GraphChanged {
            version: 3,
            touched: ComponentMask::new(),
            building: false,
        },
        Some(&api),
        &mut cx,
    );
    assert!(t.card.pending.is_none());
}

#[test]
fn a_click_after_an_update_acts_on_the_row_seen() {
    let (mut a, api) = live_host(160, 45);
    // The frame the user saw: the 8080 row's hit.
    let (gen, line) = {
        let t = target(&a);
        let i = lines(t)
            .iter()
            .position(|l| text_of(l).starts_with("8080"))
            .expect("8080");
        (t.card.gen, i)
    };
    let now = Instant::now();
    let id = change(&mut a, &api, 1, now);
    reply(
        &mut a,
        &api,
        id,
        merged_host(&[
            (22, "22  ssh", "a"),
            (80, "80  http", "b"),
            (443, "443  https", "c"),
            (8080, "8080  http", "d"),
        ]),
        now,
    );
    // The update moved 8080 down a line; the click on the old frame's
    // line still lands on 8080.
    let t = target(&a);
    assert_ne!(t.card.gen, gen);
    let now_at = t.card.remap(gen, line).expect("remapped");
    assert!(text_of(&lines(t)[now_at]).starts_with("8080"));
    assert_ne!(now_at, line, "the row moved");
}

/// EG5 (P6 rule 4): what only the app sees holds the card too. A live
/// answer that lands while the left button is held, or a menu is open,
/// waits; the card looks again 100 ms later (a deadline ahead, never a
/// past one to spin on) and applies it once nothing holds it.
#[test]
fn a_held_button_or_an_open_menu_holds_the_card() {
    let holds = [
        Gesture {
            button_down: true,
            ..Gesture::IDLE
        },
        Gesture {
            menu: true,
            ..Gesture::IDLE
        },
    ];
    for held in holds {
        let (mut a, api) = live_host(160, 45);
        let t0 = Instant::now();
        let id = change(&mut a, &api, 1, t0);
        {
            let t = target_mut(&mut a);
            let mut cx = ToolCx::at(None, t0).holding(held);
            let card = merged_host(&[
                (22, "22  ssh", "a"),
                (7000, "7000  new", "b"),
                (443, "443  https", "c"),
            ]);
            t.on_notice(&answer(id, card), Some(&api), &mut cx);
        }
        assert!(target(&a).card.live.parked.is_some(), "{held:?}: applied");
        let t1 = t0 + Duration::from_millis(700);
        assert!(!target_mut(&mut a).card_live_tick(t1, held), "{held:?}");
        let due = target(&a).card.live_deadline().expect("a look again");
        assert_eq!(due, t1 + Duration::from_millis(100), "{held:?}");
        assert!(target_mut(&mut a).card_live_tick(due, Gesture::IDLE));
        a.state.dirty = true;
        a.settle();
        assert!(a.screen().contains("7000  new"), "{}", a.screen());
    }
}

#[test]
fn reading_history_shows_its_hint_and_open_counts() {
    let (mut a, api) = live_host(80, 24);
    let t0 = Instant::now();
    {
        let t = target_mut(&mut a);
        let mut cx = ToolCx::at(None, t0);
        t.on_notice(&graph_changed(1, true), Some(&api), &mut cx);
    }
    // Not before 400 ms (no flicker for a small project).
    assert!(!target_mut(&mut a).card_live_tick(t0 + Duration::from_millis(100), Gesture::IDLE));
    assert!(!target(&a).card.live.reading);
    assert!(target_mut(&mut a).card_live_tick(t0 + Duration::from_millis(500), Gesture::IDLE));
    // The endpoint card while history is read: `+` counts.
    let mut t = mock_target();
    select(&mut t, "/search");
    t.card.live.reading = true;
    let mut a = lens_app(t, 80, 24);
    land(&mut a, search_endpoint(true));
    open_card(&mut a);
    let s = a.screen();
    assert!(s.contains("↻ reading history"), "{s}");
    // The answer's exact count (3) is a lower bound too.
    assert!(s.contains("Requests 3+"), "{s}");
    // §10 must-fix 3: `where` gives way before the method (P6 mock keeps
    // `GET /search`).
    assert!(s.contains("─ GET /search "), "{s}");
    assert_screen!(a, "map_card_world_reading");
    // The read ends: one quiet refresh, the hint goes.
    let t = target_mut(&mut a);
    let mut cx = ToolCx::at(None, t0 + Duration::from_secs(2));
    t.card.live.gate = crate::tools::live::RefreshGate::new(ComponentMask::everything());
    t.on_notice(&graph_changed(5, true), None, &mut cx);
    t.on_notice(&graph_changed(6, false), None, &mut cx);
    assert!(!t.card.live.reading);
}

#[test]
fn a_failed_live_refresh_keeps_the_card() {
    let (mut a, api) = live_host(160, 45);
    let now = Instant::now();
    let id = change(&mut a, &api, 1, now);
    let t = target_mut(&mut a);
    let mut cx = ToolCx::at(None, now);
    t.on_notice(
        &EngineNotice::Entity {
            request: id,
            result: Err("the world is busy".into()),
        },
        Some(&api),
        &mut cx,
    );
    assert!(t.card.error_here().is_none());
    assert!(t.card.current());
}

// ---- tutorial: `region:card facts` ---------------------------------------------------

#[test]
fn the_card_records_its_facts_region() {
    let a = app_on("/search", 160, 45, search_endpoint(false));
    let facts = a
        .hits()
        .named()
        .iter()
        .find(|(_, r)| *r == crate::tutorial::anchor::Region::CardFacts)
        .map(|(r, _)| *r)
        .expect("region card facts");
    // The rule and its three rows (MAP-E2: the empty `Tags` / `Note`
    // rows take no line).
    assert_eq!(facts.height, 4, "{facts:?}");
    // At 80×24 as the tutorial does it: the card opens (`nav.confirm`),
    // then its answer lands into the drawn card.
    let mut t = mock_target();
    select(&mut t, "/search");
    let mut a = lens_app(t, 80, 24);
    open_card(&mut a);
    land(&mut a, search_endpoint(false));
    assert!(
        a.hits()
            .named()
            .iter()
            .any(|(_, r)| *r == crate::tutorial::anchor::Region::CardFacts),
        "{}",
        a.screen()
    );
    assert_screen!(a, "map_card_world_facts");
}

// ---- EG5 fix round (§10 1, 2, 6, 7, 11; QA-EG5-5, -6, -10) --------------------

/// `/api/v1/users/42` as the world answers it live: its methods, the
/// listed requests (`(id, method)`, oldest first) under a total of
/// `total`, and Next naming the newest request.
fn path_42_with(rows: &[(i64, &str)], total: usize) -> EntityCard {
    let newest = rows.last().map_or(0, |r| r.0);
    let mut methods: Vec<&str> = Vec::new();
    for (_, m) in rows {
        if !methods.contains(m) {
            methods.push(m);
        }
    }
    let method_rows: Vec<EntityRow> = methods
        .iter()
        .map(|m| {
            EntityRow::Method(MethodRow {
                entity: endpoint_ref(m, "/api/v1/users/42"),
                method: (*m).into(),
                requests: Some(rows.iter().filter(|r| r.1 == *m).count() as u64),
                status: None,
                unseen: None,
                worst: None,
            })
        })
        .collect();
    let n = method_rows.len();
    let filter = hexe_core::graph::HistoryFilter {
        host: Some("shop.acme.test".into()),
        port: Some(443),
        path_prefix: Some("/api/v1/users/42".into()),
        ..Default::default()
    };
    EntityCard {
        entity: EntityRef::from_node(NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/api/v1/users/42".into(),
        }),
        title: "/api/v1/users/42".into(),
        kind: ViewKind::Path,
        place: None,
        sections: vec![
            section(
                EntitySectionKind::Methods,
                method_rows,
                Some(Count::Exact(n)),
            ),
            base(
                SectionKind::Requests,
                rows.iter()
                    .map(|(id, m)| req(*id, m, if *m == "DELETE" { 403 } else { 200 }, 300))
                    .collect(),
                Some(Count::Exact(total)),
            ),
            base(
                SectionKind::Next,
                vec![
                    CardRow::Next(Pivot::new(
                        PivotGroup::Scan,
                        format!("insertion points on #{newest} · in Recast"),
                        PivotAction::RevealInsertion(HistoryId(newest)),
                    )),
                    CardRow::Next(Pivot::new(
                        PivotGroup::Send,
                        format!("recast #{newest}"),
                        PivotAction::SendToRecast(HistoryId(newest)),
                    )),
                    CardRow::Next(Pivot::counted(
                        PivotGroup::Related,
                        format!("these {total} requests in Traffic"),
                        PivotAction::FilterHistory(filter),
                        Count::Exact(total),
                    )),
                ],
                None,
            ),
        ],
        building: false,
        edit_block: None,
    }
}

/// The app on `label` with `card` landed and focused, the fake engine.
fn live_on(label: &str, w: u16, h: u16, card: EntityCard) -> (App, Fake) {
    let api = Fake::default();
    let mut t = mock_target();
    select(&mut t, label);
    let mut a = lens_app(t, w, h);
    land(&mut a, card);
    open_card(&mut a);
    target_mut(&mut a).surface_panes.set_focus(SURF_CARD);
    (a, api)
}

/// A world change re-asks the standing node live; its answer is `card`.
fn live_answer(a: &mut App, api: &Fake, version: u64, card: EntityCard, now: Instant) {
    let t = target_mut(a);
    let mut cx = ToolCx::at(None, now);
    t.on_notice(&graph_changed(version, false), Some(api), &mut cx);
    let (id, _) = t.card.pending.clone().expect("a live re-ask");
    t.on_notice(&answer(id, card), Some(api), &mut cx);
    a.state.dirty = true;
    a.settle();
}

#[test]
fn live_path_counts_come_from_the_answer_that_lists_the_rows() {
    // The tree says 3 (GET, PUT, DELETE); a PATCH and an OPTIONS arrive.
    let (mut a, api) = live_on(
        "42",
        160,
        45,
        path_42_with(&[(13, "GET"), (14, "PUT"), (15, "DELETE")], 3),
    );
    let s = a.screen();
    assert!(s.contains("Requests 3 "), "{s}");
    let rows = [
        (13, "GET"),
        (14, "PUT"),
        (15, "DELETE"),
        (16, "PATCH"),
        (17, "OPTIONS"),
    ];
    live_answer(&mut a, &api, 1, path_42_with(&rows, 5), Instant::now());
    let s = a.screen();
    assert!(s.contains("Requests 5 "), "{s}");
    assert!(!s.contains("Requests 3"), "{s}");
    // Nothing hidden: no `+N more` from an older tree count.
    assert!(
        !lines(target(&a))
            .iter()
            .any(|l| matches!(l.act(), Some(Act::MoreRequests))),
        "{s}"
    );
}

#[test]
fn the_tree_count_only_replaces_a_bound_it_reaches() {
    let card = |total| EntityCard {
        sections: vec![base(
            SectionKind::Requests,
            (0..25).map(|i| req(100 + i, "GET", 200, 1)).collect(),
            Some(total),
        )],
        ..search_endpoint(false)
    };
    let cx = |n| super::super::super::card::LandCx {
        tree_node: true,
        requests: Some(n),
        ..Default::default()
    };
    let rule = |shown: &super::super::super::card::Shown| {
        shown.lines.iter().find_map(|l| match l {
            Line::Rule {
                title: "Requests",
                count,
                ..
            } => count.clone(),
            _ => None,
        })
    };
    // QA-2265: past the bound the tree's exact count shows.
    let shown = super::super::super::card::build(&card(Count::AtLeast(500)), &cx(612));
    assert_eq!(rule(&shown).as_deref(), Some("612"));
    assert!(shown.lines.iter().any(|l| text_of(l) == "+587 more"));
    // An exact answer is never overruled by an older (smaller) tree count.
    let shown = super::super::super::card::build(&card(Count::Exact(40)), &cx(30));
    assert_eq!(rule(&shown).as_deref(), Some("40"));
    assert!(shown.lines.iter().any(|l| text_of(l) == "+15 more"));
}

#[test]
fn a_live_refresh_marks_only_rows_that_are_new() {
    let (mut a, api) = live_on("42", 160, 45, path_42_with(&[(13, "GET"), (14, "PUT")], 2));
    live_answer(
        &mut a,
        &api,
        1,
        path_42_with(&[(13, "GET"), (14, "PUT"), (16, "PUT")], 3),
        Instant::now(),
    );
    let t = target(&a);
    let shown = t.card.shown.clone().expect("a card");
    let marked: Vec<String> = (0..shown.lines.len())
        .filter(|i| t.card.is_new(*i))
        .map(|i| text_of(&shown.lines[i]))
        .collect();
    // Only the new request row; Next (insertion, recast, Traffic) and the
    // PUT method row (its count changed in place) are the same rows.
    assert_eq!(marked.len(), 1, "{marked:?}\n{}", a.screen());
    assert!(marked[0].starts_with("#16"), "{marked:?}");
}

#[test]
fn request_and_method_rows_align_and_show_their_status() {
    let a = app_on(
        "42",
        160,
        45,
        path_42_with(&[(7, "GET"), (16, "DELETE"), (114, "PUT")], 3),
    );
    let s = a.screen();
    for want in [
        "#7    GET     200",
        "#16   DELETE  403",
        "#114  PUT     200",
        "GET     1 request  200",
        "DELETE  1 request  403",
    ] {
        assert!(s.contains(want), "{want}:\n{s}");
    }
}

#[test]
fn the_requests_rule_folds_the_method_only_for_the_whole_set() {
    // `GET` and `get` are two methods (QA-EG5-6): a path whose shown rows
    // are all `GET` while a `get` is hidden keeps the method column.
    let mut card = path_42_with(&[(1, "GET"), (2, "get"), (3, "GET"), (4, "GET")], 4);
    if let Some(s) = card
        .sections
        .iter_mut()
        .find(|s| s.kind == EntitySectionKind::Base(SectionKind::Requests))
    {
        s.rows.remove(1);
        s.total = Some(Count::Exact(40));
    }
    let shown = super::super::super::card::build(&card, &Default::default());
    let rule = shown
        .lines
        .iter()
        .find_map(|l| match l {
            Line::Rule {
                title: "Requests",
                crumb,
                ..
            } => Some(crumb.clone()),
            _ => None,
        })
        .expect("the Requests rule");
    assert_eq!(rule, None, "two methods: no fold");
    // An endpoint's own requests fold.
    let shown = super::super::super::card::build(
        &EntityCard {
            kind: ViewKind::Endpoint,
            sections: vec![base(
                SectionKind::Requests,
                vec![req(1, "get", 200, 1), req(2, "get", 200, 1)],
                Some(Count::Exact(30)),
            )],
            ..search_endpoint(false)
        },
        &Default::default(),
    );
    assert!(shown.lines.iter().any(|l| matches!(l,
        Line::Rule { title: "Requests", crumb: Some(c), .. } if c == "get")));
}

#[test]
fn a_selected_request_stays_selected_when_newer_ones_push_it_out() {
    let sample =
        |from: i64| -> Vec<(i64, &'static str)> { (from..from + 5).map(|i| (i, "GET")).collect() };
    let (mut a, api) = live_on("42", 160, 45, path_42_with(&sample(30), 5));
    {
        let t = target_mut(&mut a);
        let i = lines(t)
            .iter()
            .position(|l| l.act() == Some(&Act::Request(HistoryId(31))))
            .expect("#31");
        assert!(t.card.select(i));
    }
    // Five newer requests: the newest sample is #35…#39.
    live_answer(
        &mut a,
        &api,
        1,
        path_42_with(&sample(35), 10),
        Instant::now(),
    );
    let t = target(&a);
    assert_eq!(
        t.card.selected_line().and_then(Line::act),
        Some(&Act::Request(HistoryId(31))),
        "{}",
        a.screen()
    );
    assert_eq!(t.card.subject(), Some(HistoryId(31)));
    let s = a.screen();
    assert!(s.contains(super::super::super::card::PINNED_NOTE), "{s}");
    // Rows that fell out without the selection go.
    assert!(!lines(t)
        .iter()
        .any(|l| l.act() == Some(&Act::Request(HistoryId(30)))));
    // Once the selection leaves it, the next update drops it.
    a.keys("down");
    a.settle();
    live_answer(
        &mut a,
        &api,
        2,
        path_42_with(&sample(36), 11),
        Instant::now() + Duration::from_secs(1),
    );
    assert!(!lines(target(&a))
        .iter()
        .any(|l| l.act() == Some(&Act::Request(HistoryId(31)))));
}

/// QA-EG5-12: a `path_42_with` card whose Methods section also has a `get`
/// row of `n` requests, its status `status` from the answer.
fn with_get_row(mut card: EntityCard, n: u64, status: Option<u16>) -> EntityCard {
    if let Some(s) = card
        .sections
        .iter_mut()
        .find(|s| s.kind == EntitySectionKind::Methods)
    {
        s.rows
            .retain(|r| !matches!(r, EntityRow::Method(m) if m.method == "get"));
        s.rows.push(EntityRow::Method(MethodRow {
            entity: endpoint_ref("get", "/api/v1/users/42"),
            method: "get".into(),
            requests: Some(n),
            status,
            unseen: None,
            worst: None,
        }));
        s.total = Some(Count::Exact(s.rows.len()));
    }
    card
}

/// The status segment of the Methods row of `method`.
fn method_status_of(t: &Target, method: &str) -> Option<u16> {
    lines(t).iter().find_map(|l| match l {
        Line::Row {
            segs,
            act: Act::Drill { .. },
            ..
        } if segs.first().is_some_and(|s| s.text.trim_end() == method) => {
            segs.iter().find_map(|s| match s.role {
                super::super::super::card::Role::Status(st) => Some(st),
                _ => None,
            })
        }
        _ => None,
    })
}

/// The `+N more` text of the card, if any.
fn more_text(t: &Target) -> Option<String> {
    lines(t).iter().find_map(|l| match l {
        Line::Row { segs, .. } => segs
            .first()
            .map(|s| s.text.clone())
            .filter(|s| s.starts_with('+') && s.ends_with(" more")),
        _ => None,
    })
}

#[test]
fn a_methods_row_keeps_its_status_and_more_skips_the_pinned_row() {
    let gets =
        |from: i64| -> Vec<(i64, &'static str)> { (from..from + 5).map(|i| (i, "GET")).collect() };
    let mut first = vec![(10, "get")];
    first.extend(gets(11));
    let (mut a, api) = live_on(
        "42",
        160,
        45,
        with_get_row(path_42_with(&first, 6), 1, Some(200)),
    );
    assert_eq!(method_status_of(target(&a), "get"), Some(200));
    {
        let t = target_mut(&mut a);
        let i = lines(t)
            .iter()
            .position(|l| l.act() == Some(&Act::Request(HistoryId(10))))
            .expect("#10");
        assert!(t.card.select(i));
    }
    // 30 more `GET`: the newest sample lists no `get`; the answer still
    // carries the method's own status.
    live_answer(
        &mut a,
        &api,
        1,
        with_get_row(path_42_with(&gets(36), 36), 1, Some(200)),
        Instant::now(),
    );
    let t = target(&a);
    assert_eq!(t.card.subject(), Some(HistoryId(10)), "{}", a.screen());
    assert_eq!(method_status_of(t, "get"), Some(200), "{}", a.screen());
    // 36 requests, 5 listed and #10 pinned: 30 hidden, not 31.
    assert_eq!(more_text(t).as_deref(), Some("+30 more"), "{}", a.screen());
    // With only the pinned row hidden, no `+1 more` row is left.
    live_answer(
        &mut a,
        &api,
        2,
        with_get_row(path_42_with(&gets(36), 6), 1, Some(200)),
        Instant::now() + Duration::from_secs(1),
    );
    let t = target(&a);
    assert_eq!(t.card.subject(), Some(HistoryId(10)), "{}", a.screen());
    assert_eq!(more_text(t), None, "{}", a.screen());
    // Without a status in the answer the newest listed request's is used.
    let shown = super::super::super::card::build(
        &with_get_row(path_42_with(&[(3, "get")], 1), 1, None),
        &Default::default(),
    );
    assert!(shown.lines.iter().any(|l| matches!(
        l,
        Line::Row { segs, act: Act::Drill { .. }, .. }
            if segs.iter().any(|s| s.role == super::super::super::card::Role::Status(200))
    )));
}

#[test]
fn a_folder_row_shows_a_folder_card() {
    // `/api/v1` was never requested itself; the world has no endpoint for
    // it, so the path card comes from the database with the cap's note.
    let card = EntityCard {
        entity: EntityRef::from_node(NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/api/v1".into(),
        }),
        title: "/api/v1".into(),
        kind: ViewKind::Path,
        place: None,
        sections: vec![
            facts(vec![fact(EntityFact::NotTracked(
                "not tracked per method · 9 requests".into(),
            ))]),
            base(
                SectionKind::Requests,
                vec![req(5, "POST", 201, 193), req(9, "GET", 500, 80)],
                Some(Count::Exact(13)),
            ),
        ],
        building: false,
        edit_block: None,
    };
    let a = app_on("/api/v1", 160, 45, card);
    let s = a.screen();
    assert!(!s.contains("Not tracked"), "{s}");
    assert!(!s.contains("per method"), "{s}");
    assert!(
        s.contains("Folder      not requested itself · 13 requests below"),
        "{s}"
    );
    assert!(s.contains("folder · "), "{s}");
}

#[test]
fn one_time_and_singular_words() {
    let shown = super::super::super::card::build(
        &EntityCard {
            sections: vec![
                facts(vec![fact(EntityFact::Seen {
                    first: at(60),
                    last: at(75),
                    count: 1,
                })]),
                base(
                    SectionKind::Cookies,
                    vec![CardRow::Cookie {
                        name: "sid".into(),
                        value: CardValue::plain("x"),
                        requests: Count::Exact(1),
                    }],
                    Some(Count::Exact(1)),
                ),
            ],
            ..search_endpoint(false)
        },
        &Default::default(),
    );
    let texts: Vec<String> = shown.lines.iter().map(text_of).collect();
    let seen = texts
        .iter()
        .find(|t| t.starts_with("Seen: "))
        .expect("Seen");
    assert!(!seen.contains(" to "), "{seen}");
    assert!(seen.ends_with("UTC · 1 request"), "{seen}");
    assert!(
        texts
            .iter()
            .any(|t| t.ends_with("in 1 request on this host")),
        "{texts:?}"
    );
}

#[test]
fn world_text_uses_visible_escapes_cut_on_a_glyph() {
    let card = EntityCard {
        sections: vec![facts(vec![
            fact(EntityFact::Tags(vec![("x\u{1b}bad".into(), false)])),
            fact(EntityFact::Note {
                text: "second \u{1b}[2J line\u{202e}evil".into(),
                bytes: 24,
            }),
        ])],
        ..merged_host(&[])
    };
    let a = app_on("shop.acme.test", 160, 45, card);
    let s = a.screen();
    assert!(s.contains("#x\\x1bbad"), "{s}");
    assert!(s.contains("second \\x1b[2J line\\u{202e}evil"), "{s}");
    // A cut never splits an escape: `\u{202e}` glyphs then `…`, ≤ 48 cells.
    let cut = super::super::super::card::escaped_cut(&"\u{202e}".repeat(20), 48);
    assert!(cut.ends_with('…'), "{cut}");
    assert!(cut.trim_end_matches('…').ends_with("\\u{202e}"), "{cut}");
    assert!(crate::tools::proxy::columns::cells(&cut) <= 48, "{cut}");
}
