//! SC7 layered points in Ritual (`docs/ux/insertion-layered.md` §5): Auto
//! skips them (toast with the count), the reveal's *Add point to Ritual*
//! replaces the overlapping carrier in one undo step, a second layered
//! point of one carrier is refused, the Positions row names the chain, and
//! an edit that breaks the carrier leaves a stale point the attack refuses.
//!
//! Written before the UI (SC7 phase 2): these fail until the reveal
//! offers the Ritual rows for a layered point and Ritual takes one.

use base64::Engine as _;
use hexe_core::insertion::{Context as InsertionContext, Encoding};
use hexe_core::net::Scheme;

use super::*;
use crate::action::InsertionCmd;
use crate::app::Overlay;
use crate::testkit::App;
use crate::tools::{AppRequest, ToolId, ToolView as _};

fn cookie() -> String {
    base64::engine::general_purpose::STANDARD.encode(r#"{"lang":"en","theme":"dark"}"#)
}

fn raw() -> Vec<u8> {
    format!(
        "GET /account?q=1 HTTP/1.1\r\nHost: shop.test\r\nCookie: prefs={}\r\n\r\n",
        cookie()
    )
    .into_bytes()
}

fn carrier() -> std::ops::Range<usize> {
    let raw = raw();
    let c = cookie();
    let at = raw
        .windows(c.len())
        .position(|w| w == c.as_bytes())
        .unwrap_or_else(|| panic!("cookie not in raw"));
    at..at + c.len()
}

fn target() -> Target {
    Target::new(Scheme::Https, "shop.test", 443)
}

fn ritual(app: &mut App) -> &mut Ritual {
    match app
        .state
        .tools
        .get_mut(ToolId::Ritual.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Ritual>())
    {
        Some(r) => r,
        None => panic!("no Ritual"),
    }
}

fn names(app: &mut App) -> Vec<(String, InsertionContext, bool)> {
    ritual(app)
        .tab()
        .map(|t| {
            t.points
                .iter()
                .map(|p| {
                    (
                        p.name.clone(),
                        p.context.clone(),
                        matches!(p.encoding, Encoding::Chain(_)),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Ritual #1 holds the request with the carrier cookie as its one point
/// (as Auto or a selection leaves it), then Recast reveals the same request.
fn carrier_in_ritual_and_revealed(app: &mut App) {
    app.request(AppRequest::SendToRitual {
        request: HttpMessage::request(raw()),
        target: target(),
        positions: vec![carrier()],
    });
    assert_eq!(
        names(app),
        [("prefs".to_owned(), InsertionContext::CookieValue, false)]
    );
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw()),
        target: target(),
    });
    app.act(Action::SelectTab(TabId(2)));
    app.tick(10_000);
    app.act(Action::Insertion(InsertionCmd::Toggle));
    app.tick(10_000);
}

/// Tab to the layered point `name`, open its dropdown and run its
/// *Add point to Ritual* row.
fn add_from_reveal(app: &mut App, name: &str) {
    let total = app.state.insertion.as_ref().map_or(0, |v| v.total());
    for _ in 0..total + 8 {
        if app
            .state
            .insertion
            .as_ref()
            .and_then(|v| v.hot_point())
            .is_some_and(|p| p.name == name)
        {
            break;
        }
        app.act(Action::Insertion(InsertionCmd::Next));
    }
    assert!(
        app.state
            .insertion
            .as_ref()
            .and_then(|v| v.hot_point())
            .is_some_and(|p| p.name == name),
        "the reveal has no layered point `{name}`:\n{}",
        app.screen()
    );
    app.act(Action::Insertion(InsertionCmd::Open));
    let action = match &app.state.overlay {
        Some(Overlay::Menu(m)) => m.entries().iter().find_map(|e| match e {
            menu::Entry::Item(i) if i.label.contains("Add point to Ritual") => {
                Some(i.action.clone())
            }
            _ => None,
        }),
        _ => None,
    }
    .unwrap_or_else(|| panic!("no `Add point to Ritual` row:\n{}", app.screen()));
    app.act(action);
}

/// §5: the add replaces the overlapping carrier, says so, and one undo
/// brings the carrier back.
#[test]
fn adding_a_layered_point_replaces_the_carrier_in_one_undo_step() {
    let mut app = App::sized(120, 40);
    carrier_in_ritual_and_revealed(&mut app);
    add_from_reveal(&mut app, "prefs>lang");
    assert!(
        app.toast()
            .contains("Ritual #1 · replaced cookie prefs with prefs>lang"),
        "{}",
        app.toast()
    );
    assert_eq!(
        names(&mut app),
        [("prefs>lang".to_owned(), InsertionContext::CookieValue, true)]
    );
    // The point's form names the chain as the encoding.
    app.act(Action::SelectTab(TabId(3)));
    let screen = app.screen();
    assert!(screen.contains("prefs>lang"), "{screen}");
    assert!(screen.contains("base64›json"), "{screen}");
    // One undo step: the carrier is back, the layered point gone.
    app.act(Action::Undo);
    assert_eq!(
        names(&mut app),
        [("prefs".to_owned(), InsertionContext::CookieValue, false)]
    );
}

/// §5: a second layered point of the same carrier is refused.
#[test]
fn a_second_layered_point_of_one_carrier_is_refused() {
    let mut app = App::sized(120, 40);
    carrier_in_ritual_and_revealed(&mut app);
    add_from_reveal(&mut app, "prefs>lang");
    app.act(Action::SelectTab(TabId(2)));
    if app.state.insertion.is_none() {
        app.act(Action::Insertion(InsertionCmd::Toggle));
    }
    add_from_reveal(&mut app, "prefs>theme");
    assert!(
        app.toast().contains("Not added · overlaps another point"),
        "{}",
        app.toast()
    );
    assert_eq!(names(&mut app).len(), 1);
}

/// §5: Auto points never places a layered point and counts them.
#[test]
fn auto_points_skips_layered_points_and_counts_them() {
    let mut app = App::sized(120, 40);
    app.request(AppRequest::SendToRitual {
        request: HttpMessage::request(raw()),
        target: target(),
        positions: vec![],
    });
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::AutoPoints));
    assert!(
        app.toast()
            .ends_with(" · 2 inside encoded values (send from the reveal)"),
        "{}",
        app.toast()
    );
    assert!(names(&mut app).iter().all(|(_, _, chain)| !chain));
    assert!(names(&mut app).iter().any(|(n, _, _)| n == "prefs"));
}

/// §5: an edit that makes the carrier undecodable keeps the point but marks
/// it stale; the attack refuses to start and never sends.
#[test]
fn an_edit_that_breaks_the_carrier_leaves_a_stale_point_the_attack_refuses() {
    let mut app = App::sized(120, 40);
    carrier_in_ritual_and_revealed(&mut app);
    add_from_reveal(&mut app, "prefs>lang");
    assert_eq!(names(&mut app).len(), 1, "the layered point is in Ritual");
    app.act(Action::SelectTab(TabId(3)));
    // `!` inside the base64: no longer decodes.
    let at = carrier().start + 4;
    let mut cx = ToolCx::new(None);
    {
        let r = ritual(&mut app);
        if let Some(t) = r.tab_mut() {
            t.template.set_cursor(at);
        }
        r.handle(
            &Action::Key(crate::keymap::KeyChord::new(Mods::NONE, Key::Char('!'))),
            &mut cx,
        );
    }
    assert_eq!(names(&mut app).len(), 1, "the point follows the edit");
    app.state.dirty = true;
    app.tick(10);
    let screen = app.screen();
    assert!(screen.contains("stale · re-add"), "{screen}");
    let mut cx = ToolCx::new(None);
    ritual(&mut app).handle(&Action::Ritual(RitualCmd::Start), &mut cx);
    let said: Vec<String> = cx
        .take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t),
            _ => None,
        })
        .collect();
    assert!(
        said.iter().any(|t| t.contains("1 position is stale")),
        "{said:?}"
    );
    assert!(
        ritual(&mut app)
            .tab()
            .is_some_and(|t| t.attack == AttackState::Idle),
        "never sends a half-built carrier"
    );
}

// ---- SC7 review regressions ----------------------------------------------------

struct Fixed {
    meta: hexe_core::plugin::InsertionDetectorMeta,
    points: Vec<hexe_core::plugin::DetectedPoint>,
}

impl hexe_core::plugin::InsertionDetector for Fixed {
    fn meta(&self) -> &hexe_core::plugin::InsertionDetectorMeta {
        &self.meta
    }
    fn detect(
        &self,
        _r: &HttpMessage,
        _o: hexe_core::insertion::DiscoverOptions,
    ) -> Vec<hexe_core::plugin::DetectedPoint> {
        self.points.clone()
    }
}

fn span_in(raw: &[u8], needle: &[u8]) -> Span {
    let at = raw
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or_else(|| panic!("needle not in raw"));
    Span::new(at, at + needle.len())
}

/// hexe's detectors plus a vendor detector with a plain point on the
/// version's `1.1` (no built-in covers it) and a layered point inside the
/// `q` value (its chain rebuilds the carrier byte for byte).
fn vendor_registry() -> (
    hexe_core::plugin::PluginRegistry,
    Vec<hexe_core::plugin::Registration>,
) {
    use hexe_core::plugin::{DetectedPoint, InsertionDetectorMeta, PluginRegistry, API_VERSION};
    let raw = raw();
    let reg = PluginRegistry::new();
    let mut handles =
        hexe_core::plugin::register_builtin_detectors(&reg).unwrap_or_else(|e| panic!("{e}"));
    let plain = DetectedPoint::new(
        span_in(&raw, b"1.1"),
        InsertionContext::Plugin("vendor.ver".into()),
        "ver",
    );
    let q = span_in(&raw, b"q=1");
    let value = Span::new(q.start + 2, q.end);
    let chain = Encoding::Chain(Box::new(hexe_core::insertion::ChainEncoding {
        inner: b"1".to_vec(),
        start: 0,
        end: 1,
        inner_encoding: Encoding::None,
        layers: hexe_core::transmuter::Chain::new(Vec::new()),
    }));
    let layered = DetectedPoint::new(
        value,
        InsertionContext::Plugin("vendor.inner".into()),
        "q>inner",
    )
    .with_encoding(chain);
    let d = std::sync::Arc::new(Fixed {
        meta: InsertionDetectorMeta {
            id: "vendor.fixed".to_owned(),
            name: "vendor.fixed".to_owned(),
            api_version: API_VERSION,
        },
        points: vec![plain, layered],
    });
    handles.push(
        reg.register_insertion_detector("vendor.fixed", d)
            .unwrap_or_else(|e| panic!("{e}")),
    );
    (reg, handles)
}

/// SC7 review M1: Auto points runs the plugin detectors too: it places a
/// plain plugin point and counts a plugin's layered point with hexe's own
/// (`ritual/mod.rs` `auto_points` used `discover_with` and no registry).
#[test]
fn auto_points_places_plain_plugin_points_and_counts_plugin_layered_ones() {
    let (reg, _handles) = vendor_registry();
    let mut app = App::sized(120, 40);
    app.state.plugin_registry = Some(reg);
    app.request(AppRequest::SendToRitual {
        request: HttpMessage::request(raw()),
        target: target(),
        positions: vec![],
    });
    app.act(Action::SelectTab(TabId(3)));
    app.act(Action::Ritual(RitualCmd::AutoPoints));
    let names = names(&mut app);
    assert!(
        names.iter().any(|(n, _, chain)| n == "ver" && !chain),
        "the plain plugin point is not placed: {names:?}"
    );
    assert!(names.iter().all(|(_, _, chain)| !chain), "{names:?}");
    // prefs>lang, prefs>theme (hexe's) and q>inner (the plugin's).
    assert!(
        app.toast()
            .ends_with(" · 3 inside encoded values (send from the reveal)"),
        "{}",
        app.toast()
    );
}

/// QA-INS-3: the reveal is on in one Recast tab, then another one is shown.
/// It stayed on, and Send to Ritual took the first tab's request, cookies
/// included, to the second one's host.
#[test]
fn no_request_reaches_ritual_with_another_tabs_target() {
    let mut app = App::sized(120, 40);
    for host in ["one.test", "two.test"] {
        app.request(AppRequest::SendToRecast {
            request: HttpMessage::request(raw()),
            target: Target::new(Scheme::Https, host, 443),
        });
    }
    app.act(Action::SelectTab(TabId(2)));
    let send = Action::Insertion(InsertionCmd::SendToRitual);
    app.act(Action::Insertion(InsertionCmd::Toggle));
    assert!(app.state.insertion.is_some(), "{}", app.toast());
    app.act(Action::RecastTabPrev).act(send.clone());
    assert!(ritual(&mut app).tab().is_none(), "{}", app.screen());

    app.act(Action::Insertion(InsertionCmd::Toggle)).act(send);
    let target = ritual(&mut app).tab().and_then(|t| t.target.clone());
    assert_eq!(target.map(|t| t.host), Some("one.test".to_owned()));
}

/// SC7 review S6: Send to Ritual with this point takes the request of the
/// pane the reveal is on, not of whichever pane has focus.
#[test]
fn send_to_ritual_uses_the_revealed_request_whatever_the_focus() {
    let mut app = App::sized(120, 40);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw()),
        target: target(),
    });
    app.act(Action::SelectTab(TabId(2)));
    app.tick(10_000);
    app.act(Action::Insertion(InsertionCmd::Toggle));
    app.tick(10_000);
    let total = app.state.insertion.as_ref().map_or(0, |v| v.total());
    for _ in 0..total + 8 {
        if app
            .state
            .insertion
            .as_ref()
            .and_then(|v| v.hot_point())
            .is_some_and(|p| p.name == "prefs>lang")
        {
            break;
        }
        app.act(Action::Insertion(InsertionCmd::Next));
    }
    // Focus moves to Recast's response pane; the reveal stays on the request.
    if let Some(recast) = app.state.tools.get_mut(ToolId::Recast.index()) {
        assert!(recast.panes_mut().set_focus(1), "no response pane");
    }
    assert!(app.state.insertion.is_some(), "the reveal is still on");
    app.act(Action::Insertion(InsertionCmd::SendToRitual));
    let template = ritual(&mut app)
        .tab()
        .map(|t| t.template.message().as_bytes().to_vec())
        .unwrap_or_default();
    assert_eq!(
        String::from_utf8_lossy(&template),
        String::from_utf8_lossy(&raw()),
        "Ritual got another pane's request (toast: {})",
        app.toast()
    );
    assert_eq!(
        names(&mut app),
        [("prefs>lang".to_owned(), InsertionContext::CookieValue, true)]
    );
}
