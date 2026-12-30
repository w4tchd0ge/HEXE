//! BX6 (`docs/ux/hexglass.md` §9.4): what HEXE's browser captured, on the
//! Map. The port card's Cookies rows say what the browser saw (HttpOnly,
//! Secure, the digest when only the browser saw it); its Client storage
//! section lists each key (size, JWT, digest), the values masked until
//! revealed; a storage row runs nothing and says why; a path the page named
//! that no request reached is a never-requested row found by `browser`.

use hexe_core::graph::view::{
    BrowserCookieFact, CookieRow, EntityCard, EntityRef, EntityRow, EntitySection,
    EntitySectionKind, StorageRow, ViewKind,
};
use hexe_core::graph::{CardValue, NodeId};

use super::super::super::card::{Act, Line, STORAGE_NOTE};
use super::super::super::SURF_CARD;
use super::*;
use crate::tools::{ToolCx, ToolView};

fn target_mut(a: &mut App) -> &mut Target {
    a.state.tools[ToolId::Target.index()]
        .as_any_mut()
        .and_then(|t| t.downcast_mut::<Target>())
        .expect("the Target tool")
}

fn cookie(name: &str, requests: u64, browser: Option<BrowserCookieFact>) -> EntityRow {
    EntityRow::Cookie(CookieRow {
        entity: EntityRef::from_node(NodeId::Cookie(name.to_owned())),
        name: name.to_owned(),
        requests,
        browser,
    })
}

fn seen_by_browser(http_only: bool, value: Option<&str>) -> BrowserCookieFact {
    BrowserCookieFact {
        http_only,
        secure: true,
        size: 32,
        digest: "ab12cd34".into(),
        value: value.map(|v| CardValue::of("sid", v, true)),
    }
}

fn key(area: &'static str, key: &str, size: u64, jwt: bool, value: Option<&str>) -> EntityRow {
    EntityRow::Storage(StorageRow {
        area,
        key: key.to_owned(),
        size,
        jwt,
        digest: "9f2c11aa".into(),
        value: value.map(|v| CardValue::of(key, v, true)),
    })
}

/// The 443 port after a capture: a cookie traffic and the browser both
/// saw, one only the browser saw (with its value), one only traffic saw,
/// and three storage keys (one with a hostile key name).
fn captured_443() -> EntityCard {
    EntityCard {
        entity: EntityRef::from_node(NodeId::Service {
            host: "shop.acme.test".into(),
            port: 443,
        }),
        title: "shop.acme.test:443".into(),
        kind: ViewKind::Port,
        place: None,
        sections: vec![
            EntitySection::new(
                EntitySectionKind::PortCookies,
                vec![
                    cookie("sid", 4, Some(seen_by_browser(true, None))),
                    cookie(
                        "csrf",
                        0,
                        Some(seen_by_browser(
                            false,
                            Some("q7XbT2mPz9LkV3wRf8YcN1sHd4GjA6eU"),
                        )),
                    ),
                    cookie("theme", 2, None),
                ],
                None,
            ),
            EntitySection::new(
                EntitySectionKind::ClientStorage,
                vec![
                    key("local", "token", 812, true, None),
                    key("local", "cart\u{1b}[2J", 64, false, None),
                    key("session", "step", 1, false, Some("2")),
                ],
                None,
            ),
        ],
        building: false,
        edit_block: None,
    }
}

fn app_on_card(w: u16, h: u16) -> App {
    let mut t = mock_target();
    select(&mut t, "443 https");
    let mut a = lens_app(t, w, h);
    target_mut(&mut a).card_land_entity_for_test(captured_443());
    a.state.dirty = true;
    a.settle();
    if a.size().0 < 100 {
        a.keys("enter");
    } else {
        target_mut(&mut a).surface_panes.set_focus(SURF_CARD);
    }
    a.state.dirty = true;
    a.settle();
    a
}

#[test]
fn the_port_card_shows_the_capture_masked_and_escaped() {
    let a = app_on_card(80, 24);
    let s = a.screen();
    assert!(s.contains("Client storage"), "{s}");
    assert!(
        s.contains("in 4 requests · browser · HttpOnly · Secure"),
        "{s}"
    );
    assert!(s.contains("from the browser · Secure · ab12cd34"), "{s}");
    assert!(!s.contains("q7XbT2mPz9"), "a captured value is masked: {s}");
    assert!(!s.contains('\u{1b}'), "a hostile key is escaped: {s}");
    assert_screen!(a, "glass_capture_card");
    let a = app_on_card(200, 60);
    let s = a.screen();
    assert!(
        s.contains("local") && s.contains("token") && s.contains("JWT"),
        "{s}"
    );
    assert!(s.contains("9f2c11aa"), "{s}");
    assert!(s.contains("cart\\x1b[2J"), "{s}");
    assert_screen!(a, "glass_capture_card");
}

/// A storage row is selectable (for the reveal) and runs nothing: its
/// `Enter` says where it came from.
#[test]
fn a_storage_row_runs_nothing_and_says_why() {
    let mut a = app_on_card(200, 60);
    let t = target_mut(&mut a);
    let lines = t.card.shown.as_ref().map(|s| s.lines.clone()).unwrap();
    let i = lines
        .iter()
        .position(
            |l| matches!(l, Line::Row { segs, .. } if segs.iter().any(|s| s.text.contains("step"))),
        )
        .expect("the session row");
    assert!(
        matches!(lines[i].act(), Some(Act::Disabled(why)) if why == STORAGE_NOTE),
        "{:?}",
        lines[i]
    );
    assert!(t.card.select(i));
    let mut cx = ToolCx::default();
    t.handle(&crate::action::Action::Confirm, &mut cx);
    let reqs = cx.take_requests();
    assert!(
        !reqs
            .iter()
            .any(|r| matches!(r, crate::tools::AppRequest::Run(_))),
        "{reqs:?}"
    );
}

/// A path HEXE's browser named that no request reached is a
/// never-requested row; its card says `Found by  browser`.
#[test]
fn an_endpoint_the_page_named_is_a_never_requested_row() {
    let mut t = mock_target();
    let mut x = extras();
    let shop = Origin::new(Scheme::Https, "shop.acme.test", 443);
    x.discovered.push(DiscoveredNode {
        described: Vec::new(),
        origin: shop.clone(),
        path: "/api/v1/refunds".to_owned(),
        status: None,
        source: "browser".to_owned(),
    });
    let x = Arc::new(x);
    t.surface.set_extras(x.clone());
    t.tree.discover(
        x.discovered
            .iter()
            .map(|d| (d.origin.clone(), d.path.clone())),
    );
    t.surface_refresh();
    select(&mut t, "refunds");
    let mut a = lens_app(t, 120, 30);
    a.state.dirty = true;
    a.settle();
    let s = a.screen();
    assert!(s.contains("refunds  found by browser"), "{s}");
    assert!(s.contains("browser"), "{s}");
    assert_screen!(a, "glass_capture_unseen");
}
