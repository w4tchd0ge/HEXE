//! SC7 layered insertion points in the reveal (`docs/ux/insertion-layered.md`):
//! the Inside strip (same component as SC4's Structural strip) with its
//! give-way, `+N more` and `capped 256` forms at 80×24, 16 colours and
//! `none`; the legend path (`cookie.value prefs › base64 › json › lang`);
//! the dropdown's muted layers line; a Bearer JWT; plugin points (`ᵖ`,
//! `plugin <id>`) and a plugin point overlapping a built-in one dropped;
//! the tutorial items the checklist asks for (tour, tip, last-card row,
//! the `inside strip` anchor) and the new `insertion.inside` action.
//!
//! Written before the UI (SC7 phase 2): every test here fails until the
//! Inside strip exists. Each asserts the feature's text or state *before*
//! any snapshot, so no snapshot of today's (strip-less) frame can be
//! accepted by mistake; the snapshots are pending (`.snap.new`) until the
//! implementer reviews them.
//!
//! Names proposed for the implementer (asserted only through `Debug` or
//! ids so this file compiles today): `InsertionCmd::Inside`
//! (`insertion.inside`), `tutorial::anchor::Region::InsideStrip`
//! (`region:inside strip`), tour id `insertion-inside`
//! (`TourWhen::InsertionInside`, `when = "insertion-inside"`), tip id
//! `inside-strip` (`Moment::LayeredReveal`, `moment = "layered-reveal"`).

use std::sync::Arc;

use base64::Engine as _;
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::{Context, DiscoverOptions};
use hexe_core::net::{Scheme, Target};
use hexe_core::plugin::{
    register_builtin_detectors, DetectedPoint, InsertionDetector, InsertionDetectorMeta,
    PluginRegistry, Registration, API_VERSION,
};

use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::menu::Entry;
use crate::testkit::{assert_screen, App};
use crate::theme::Depth;
use crate::tools::AppRequest;

// ---- fixtures ---------------------------------------------------------------

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s)
}

fn b64url(s: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
}

/// `prefs` = base64 of a two-member JSON object: two layered points,
/// `prefs>lang` and `prefs>theme`, both at `cookie.value`.
fn prefs_cookie() -> String {
    b64(r#"{"lang":"en","theme":"dark"}"#)
}

fn raw_with_cookie(cookie: &str) -> Vec<u8> {
    format!("GET /account?q=1 HTTP/1.1\r\nHost: shop.test\r\nCookie: prefs={cookie}\r\n\r\n")
        .into_bytes()
}

/// The JSON object `{"k0":"v","k1":"v",…}` with `n` members, base64.
fn many_members(n: usize) -> String {
    let body = (0..n)
        .map(|i| format!("\"k{i}\":\"v\""))
        .collect::<Vec<_>>()
        .join(",");
    b64(&format!("{{{body}}}"))
}

/// A JWT whose claims are `sub` and `role`.
fn jwt() -> String {
    format!(
        "{}.{}.c2lnbmF0dXJl",
        b64url(r#"{"alg":"HS256","typ":"JWT"}"#),
        b64url(r#"{"sub":"alice","role":"user"}"#)
    )
}

fn target() -> Target {
    Target::new(Scheme::Https, "shop.test", 443)
}

/// A Recast tab holding `raw` with its request pane focused, in insertion
/// mode (the SC4 pattern).
fn revealed_with(app: &mut App, raw: Vec<u8>) {
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw),
        target: target(),
    });
    app.act(Action::SelectTab(crate::tools::tab::TabId(2)));
    app.tick(10_000);
    app.act(Action::Insertion(InsertionCmd::Toggle));
    app.tick(10_000);
}

fn revealed(app: &mut App) {
    revealed_with(app, raw_with_cookie(&prefs_cookie()));
}

fn view(app: &App) -> &InsertionView {
    app.state.insertion.as_ref().expect("insertion mode on")
}

/// The `insertion.inside` action, once it exists.
fn inside_action() -> Action {
    Action::from_id("insertion.inside")
        .unwrap_or_else(|| panic!("no `insertion.inside` action (SC7 §2: new, no chord)"))
}

/// Walks with Tab until the hot point is named `name` (the Inside strip is
/// on the walk: value → Structural → Inside, §2).
fn hot_to(app: &mut App, name: &str) {
    let bound = view(app).total() + 300;
    for _ in 0..bound {
        if view(app).hot_point().is_some_and(|p| p.name == name) {
            return;
        }
        app.act(Action::Insertion(InsertionCmd::Next));
    }
    panic!(
        "Tab never reaches a point named `{name}`; points: {:?}\n{}",
        (0..view(app).total())
            .filter_map(|i| view(app).point_at(i).map(|p| p.name.clone()))
            .collect::<Vec<_>>(),
        app.screen()
    );
}

fn menu_labels(app: &App) -> Vec<String> {
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu open:\n{}", app.screen());
    };
    m.entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some(i.label.clone()),
            Entry::Header(h) => Some(h.clone()),
            _ => None,
        })
        .collect()
}

// ---- the strip --------------------------------------------------------------

#[test]
fn the_inside_strip_lists_the_layered_points_under_the_structural_strip() {
    // ST0.b: classic-only, delete with the classic shell
    for (w, h) in [(120, 40), (80, 24)] {
        let mut app = App::sized(w, h);
        app.classic();
        revealed(&mut app);
        let screen = app.screen();
        let (_, inside_y) = {
            assert!(
                screen.contains("Inside"),
                "no Inside strip at {w}x{h}:\n{screen}"
            );
            app.find_text("Inside")
        };
        assert!(screen.contains("prefs>lang"), "{screen}");
        // §2: placed under the Structural strip.
        let (_, structural_y) = app.find_text("Structural");
        assert!(
            inside_y > structural_y,
            "Inside ({inside_y}) is not under Structural ({structural_y})"
        );
        assert_screen!(app, "insertion_inside_strip_classic");
    }
}

/// §2 give-way: chips drop whole from the right, then a `+N more` chip
/// whose click opens a menu of every layered point. At 120×40, the
/// two-column lens (below 100 cells it draws the compact `Inside ▸ N`).
#[test]
fn give_way_ends_in_a_more_chip_that_lists_every_point() {
    let mut app = App::sized(120, 40);
    revealed_with(&mut app, raw_with_cookie(&many_members(20)));
    let screen = app.screen();
    assert!(screen.contains("Inside"), "no Inside strip:\n{screen}");
    let more = screen
        .lines()
        .find_map(|l| {
            let at = l.find("+")?;
            let rest = &l[at + 1..];
            let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            rest[n.len()..].starts_with(" more").then_some(n)
        })
        .unwrap_or_else(|| panic!("no `+N more` chip:\n{screen}"));
    let dropped: usize = more.parse().unwrap_or(0);
    assert!(dropped > 0, "{screen}");
    // Chips drop whole: no cut chip name (`k1…`) on the strip.
    assert!(!screen.contains("prefs>k1…"), "{screen}");
    assert_screen!(app, "insertion_inside_strip_give_way");
    let (x, y) = app.find_text(&format!("+{more} more"));
    app.click(x + 1, y);
    let labels = menu_labels(&app);
    for i in 0..20 {
        let name = format!("prefs>k{i}");
        assert!(
            labels.iter().any(|l| l.contains(&name)),
            "the more menu lacks {name}: {labels:?}"
        );
    }
}

/// §2: the lens shell's one-column form is `Inside ▸ N`, its click the menu.
#[test]
fn the_compact_form_in_the_one_column_lens() {
    let mut app = App::sized(80, 24);
    app.lens();
    revealed(&mut app);
    let screen = app.screen();
    assert!(screen.contains("Inside ▸ 2"), "{screen}");
    assert_screen!(app, "insertion_inside_strip_lens");
    let (x, y) = app.find_text("Inside ▸");
    app.click(x + 1, y);
    let labels = menu_labels(&app);
    assert!(
        labels.iter().any(|l| l.contains("prefs>lang")),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|l| l.contains("prefs>theme")),
        "{labels:?}"
    );
}

/// §2: more layered points than `MAX_DETECTED_POINTS` end in a muted
/// `capped 256` chip; the view never holds more than the cap.
#[test]
fn over_the_cap_the_strip_says_capped_256() {
    let mut app = App::sized(120, 40);
    revealed_with(&mut app, raw_with_cookie(&many_members(300)));
    let screen = app.screen();
    assert!(screen.contains("capped 256"), "{screen}");
    let layered = (0..view(&app).total())
        .filter_map(|i| view(&app).point_at(i))
        .filter(|p| p.name.starts_with("prefs>"))
        .count();
    assert!(
        (1..=hexe_core::plugin::MAX_DETECTED_POINTS).contains(&layered),
        "{layered} layered points in the view"
    );
}

/// §6: 16 colours put the hot chip in reverse video; `none` brackets it
/// `[>prefs>lang<]`, others `[ prefs>theme ]`, a marked one `[+]`, and the
/// path's `›` falls back to `>`.
#[test]
fn sixteen_colours_and_no_colour_keep_one_cue() {
    // The two-column lens draws the chips (below 100 cells: `Inside ▸ N`).
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    hot_to(&mut app, "prefs>lang");
    let none = app.styled_at(Depth::None);
    assert!(none.contains("[>prefs>lang<]"), "{none}");
    assert!(none.contains("[ prefs>theme ]"), "{none}");
    // `none` is a colour depth, not the ASCII glyph set (§6: `>` only
    // when the glyph set is ASCII; the tab bar's `›` stays): the legend
    // still carries label and path, so nothing depends on colour.
    assert!(none.contains("cookie.value prefs"), "{none}");
    let c16 = app.styled_at(Depth::C16);
    assert!(c16.contains("prefs>lang"), "{c16}");
    insta::assert_snapshot!("insertion_inside_strip_120x40_c16", c16);
    app.act(Action::Insertion(InsertionCmd::Mark));
    let none = app.styled_at(Depth::None);
    assert!(none.contains("[+]"), "a marked chip in `none`: {none}");
    insta::assert_snapshot!("insertion_inside_strip_120x40_none", none);
}

// ---- walking and the jump ---------------------------------------------------

/// §2: Tab walks value → Structural → Inside; `insertion.inside` jumps to
/// the strip and back to the last point.
#[test]
fn tab_reaches_the_strip_and_the_inside_jump_goes_there_and_back() {
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    hot_to(&mut app, "prefs>lang");
    // Back to the first value point, then the jump.
    while view(&app).hot() != 0 {
        app.act(Action::Insertion(InsertionCmd::Next));
    }
    let first = view(&app).hot_point().map(|p| p.name.clone());
    app.act(inside_action());
    assert!(
        view(&app)
            .hot_point()
            .is_some_and(|p| p.name.starts_with("prefs>")),
        "the jump lands on the Inside strip"
    );
    app.act(inside_action());
    assert_eq!(
        view(&app).hot_point().map(|p| p.name.clone()),
        first,
        "the jump returns to the last value point"
    );
}

/// §2: the carrier's outer span gets the hot Candidate overlay.
#[test]
fn the_hot_layered_point_lights_its_carrier_span() {
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    hot_to(&mut app, "prefs>lang");
    let raw = raw_with_cookie(&prefs_cookie());
    let cookie = prefs_cookie();
    let start = raw
        .windows(cookie.len())
        .position(|w| w == cookie.as_bytes())
        .unwrap_or(0);
    let hot = view(&app).hot_point().map(|p| p.span);
    assert_eq!(hot, Some(Span::new(start, start + cookie.len())));
}

// ---- legend and dropdown -----------------------------------------------------

/// §3: the legend names the path and what a send rebuilds.
#[test]
fn the_legend_names_the_decoded_path() {
    // "Narrow" is the request pane's width, not the terminal's (§3): at
    // 200x60 the pane (~98 cells) holds path and clause.
    let mut app = App::sized(200, 60);
    revealed(&mut app);
    hot_to(&mut app, "prefs>lang");
    let screen = app.screen();
    assert!(
        screen.contains("cookie.value prefs › base64 › json › lang · rebuilds prefs on send"),
        "{screen}"
    );
    // 120x40: the 58-cell pane cannot hold both, so the clause drops
    // first and the whole path stays.
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    hot_to(&mut app, "prefs>lang");
    let screen = app.screen();
    assert!(
        screen.contains("cookie.value prefs › base64 › json › lang"),
        "{screen}"
    );
    assert!(!screen.contains("rebuilds prefs on send"), "{screen}");
    // Narrower still: the middle layers collapse, the label stays.
    let mut app = App::sized(80, 24);
    revealed(&mut app);
    hot_to(&mut app, "prefs>lang");
    let screen = app.screen();
    assert!(screen.contains("cookie.value prefs"), "{screen}");
    assert!(!screen.contains("rebuilds prefs on send"), "{screen}");
}

/// §4: the dropdown offers the carrier's checks under a muted line naming
/// the layers, and the Ritual rows of §5.
#[test]
fn the_dropdown_names_the_layers_and_offers_ritual() {
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    hot_to(&mut app, "prefs>lang");
    app.act(Action::Insertion(InsertionCmd::Open));
    let labels = menu_labels(&app);
    assert!(
        labels
            .iter()
            .any(|l| l.contains("payload goes inside base64 › json")),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|l| l.contains("Add point to Ritual")),
        "{labels:?}"
    );
    // Never the empty list (§4.3).
    assert!(!labels.is_empty());
}

// ---- JWT in Authorization: Bearer ------------------------------------------

/// §2/§3: a JWT in `Authorization: Bearer` lists its claims; the hot claim
/// lights the token's claims segment (never `Bearer `), the legend keeps header and
/// signature.
#[test]
fn a_bearer_jwt_lists_its_claims_and_lights_the_token() {
    let token = jwt();
    let raw =
        format!("GET /me HTTP/1.1\r\nHost: shop.test\r\nAuthorization: Bearer {token}\r\n\r\n")
            .into_bytes();
    let start = raw
        .windows(token.len())
        .position(|w| w == token.as_bytes())
        .unwrap_or(0);
    let mut app = App::sized(120, 40);
    revealed_with(&mut app, raw);
    let screen = app.screen();
    assert!(screen.contains("Inside"), "no Inside strip:\n{screen}");
    hot_to(&mut app, "sub");
    let hot = view(&app)
        .hot_point()
        .cloned()
        .unwrap_or_else(|| panic!("no hot point"));
    assert_eq!(hot.context, Context::JwtClaim);
    // The claim's span is the token's claims segment (plan §28: a JWT
    // point spans the one segment it re-encodes); never `Bearer `.
    let claims = b64url(r#"{"sub":"alice","role":"user"}"#);
    let seg = start + token.find('.').map_or(0, |d| d + 1);
    assert_eq!(hot.span, Span::new(seg, seg + claims.len()));
    // At 120x40 the 58-cell pane holds the whole path; the clause drops
    // first (§3, QA-2805).
    let screen = app.screen();
    assert!(
        screen.contains("jwt.claim sub › base64url › json › sub"),
        "{screen}"
    );
    assert_screen!(app, "insertion_inside_strip_jwt");
    // A pane wide enough for both shows the clause.
    let raw =
        format!("GET /me HTTP/1.1\r\nHost: shop.test\r\nAuthorization: Bearer {token}\r\n\r\n")
            .into_bytes();
    let mut app = App::sized(200, 60);
    revealed_with(&mut app, raw);
    hot_to(&mut app, "sub");
    let screen = app.screen();
    assert!(
        screen.contains("jwt.claim sub › base64url › json › sub · keeps header and signature"),
        "{screen}"
    );
}

// ---- plugin points -------------------------------------------------------------

struct Fixed {
    meta: InsertionDetectorMeta,
    points: Vec<DetectedPoint>,
}

impl InsertionDetector for Fixed {
    fn meta(&self) -> &InsertionDetectorMeta {
        &self.meta
    }
    fn detect(&self, _r: &HttpMessage, _o: DiscoverOptions) -> Vec<DetectedPoint> {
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

/// A registry with hexe's detectors, a vendor point on bytes no built-in
/// covers (`1.1` of the version) and one overlapping the built-in `q`.
fn plugin_registry(raw: &[u8]) -> (PluginRegistry, Vec<Registration>) {
    let reg = PluginRegistry::new();
    let mut handles = register_builtin_detectors(&reg).unwrap_or_else(|e| panic!("{e}"));
    let detector = |id: &str, points: Vec<DetectedPoint>| {
        Arc::new(Fixed {
            meta: InsertionDetectorMeta {
                id: id.to_owned(),
                name: id.to_owned(),
                api_version: API_VERSION,
            },
            points,
        })
    };
    let fits = DetectedPoint::new(
        span_in(raw, b"1.1"),
        Context::Plugin("vendor.ver".into()),
        "ver",
    );
    let overlaps = DetectedPoint::new(
        span_in(raw, b"q=1"),
        Context::Plugin("vendor.pair".into()),
        "pair",
    );
    for (id, d) in [
        ("vendor.fits", detector("vendor.fits", vec![fits])),
        ("vendor.overlap", detector("vendor.overlap", vec![overlaps])),
    ] {
        handles.push(
            reg.register_insertion_detector(id, d)
                .unwrap_or_else(|e| panic!("{e}")),
        );
    }
    (reg, handles)
}

/// §3: a plugin point is marked `ᵖ` (`p` in `none`) and the legend and
/// dropdown name `plugin <id>`; one overlapping a built-in point is not
/// shown and the built-in stays (QA-2802).
#[test]
fn plugin_points_are_marked_and_an_overlapping_one_is_dropped() {
    let raw = raw_with_cookie(&prefs_cookie());
    let (reg, _handles) = plugin_registry(&raw);
    let mut app = App::sized(120, 40);
    app.state.plugin_registry = Some(reg);
    revealed_with(&mut app, raw);
    let names: Vec<String> = (0..view(&app).total())
        .filter_map(|i| view(&app).point_at(i).map(|p| p.name.clone()))
        .collect();
    assert!(
        names.iter().any(|n| n == "q"),
        "the built-in q stays: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n == "pair"),
        "an overlapping plugin point is dropped: {names:?}"
    );
    hot_to(&mut app, "ver");
    let screen = app.screen();
    assert!(screen.contains('ᵖ'), "{screen}");
    assert!(screen.contains("plugin vendor.fits"), "{screen}");
    assert!(!screen.contains("pair"), "{screen}");
    // A plain plugin value point has no chip (only strip points do): its
    // `none` cue is the `p` after its name in the legend (§3, §6).
    let none = app.styled_at(Depth::None);
    assert!(none.contains("ver p"), "{none}");
    app.act(Action::Insertion(InsertionCmd::Open));
    let labels = menu_labels(&app);
    assert!(
        labels
            .iter()
            .any(|l| l.contains("point from plugin vendor.fits")),
        "{labels:?}"
    );
}

// ---- the new action and the tutorial ------------------------------------------

/// §8: `insertion.inside` exists, is in the palette and has no default
/// chord (the user's keymap pass decides, `keybindings.md` §3.11).
#[test]
fn the_inside_action_exists_without_a_chord() {
    let action = inside_action();
    assert!(
        matches!(action, Action::Insertion(_)),
        "{action:?} is an insertion command"
    );
    let keymap = crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    let labels = crate::keymap::label::Labeler::new(
        &keymap,
        true,
        crate::keymap::label::KeyLabels::default(),
    );
    let chord = crate::keymap::Context::ALL
        .iter()
        .find_map(|c| labels.compact_preferring(&action, &[*c], None));
    assert_eq!(chord, None, "no default chord for insertion.inside");
}

/// Tutorial checklist: a first-visit tour card names the Inside row, the
/// decoded path and the carrier's checks at the `inside strip` anchor.
#[test]
fn a_first_visit_tour_covers_the_inside_strip() {
    use crate::tutorial::anchor::Anchor;
    let anchor = Anchor::parse("region:inside strip")
        .unwrap_or_else(|e| panic!("no `inside strip` region: {e}"));
    let tour = crate::tutorial::model::tours()
        .iter()
        .find(|t| t.id == "insertion-inside")
        .unwrap_or_else(|| panic!("no `insertion-inside` tour"));
    let step = tour.steps.first().unwrap_or_else(|| panic!("empty tour"));
    assert!(step.anchors.contains(&anchor), "{:?}", step.anchors);
    assert!(step.words.contains("Inside"), "{}", step.words);
}

/// Tutorial checklist: the live tip, its text with the `{insertion.inside}`
/// placeholder (never a hard-coded key).
#[test]
fn a_live_tip_teaches_the_inside_jump() {
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "inside-strip")
        .unwrap_or_else(|| panic!("no `inside-strip` tip"));
    assert!(tip.text.contains("{insertion.inside}"), "{}", tip.text);
    assert!(tip.text.contains("Inside row"), "{}", tip.text);
    assert!(
        tip.text.chars().count() <= 160 && tip.short.chars().count() <= 70,
        "{tip:?}"
    );
}

/// Tutorial checklist: the last card lists `insertion.inside`.
#[test]
fn the_last_card_lists_the_inside_jump() {
    let data = crate::tutorial::model::builtin().unwrap_or_else(|| panic!("tutorial data"));
    assert!(
        data.last_keys
            .iter()
            .any(|(id, _)| id == "insertion.inside"),
        "{:?}",
        data.last_keys
    );
}

/// The tutorial test must find the Inside label's hit target: the reveal
/// names its region (like SC4's `structural strip`).
#[test]
fn the_reveal_names_the_inside_strip_region() {
    let mut app = App::sized(120, 40);
    revealed(&mut app);
    let named: Vec<String> = app
        .hits()
        .named()
        .iter()
        .map(|(_, r)| format!("{r:?}"))
        .collect();
    assert!(
        named.iter().any(|r| r == "InsideStrip"),
        "no InsideStrip region: {named:?}"
    );
}

// ---- SC7 review regressions ----------------------------------------------------

/// SC7 review S3: the XML prolog point (`body.xml.prolog`, zero-width, the
/// external-resolution check's only point) is structural: it gets a chip on
/// the Structural strip with a mouse target, and its legend reads as a
/// structural point (never a value `prolog=`).
#[test]
fn the_xml_prolog_is_a_structural_chip_with_a_target_and_legend() {
    let body = r#"<?xml version="1.0" encoding="UTF-8"?><order id="7"><item>book</item></order>"#;
    let raw = format!(
        "POST /api/order HTTP/1.1\r\nHost: shop.test\r\nContent-Type: application/xml\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes();
    let mut app = App::sized(120, 40);
    revealed_with(&mut app, raw);
    assert!(
        view(&app)
            .structural()
            .iter()
            .any(|p| p.context == Context::BodyXmlProlog),
        "the prolog is not a structural point: {:?}",
        view(&app)
            .structural()
            .iter()
            .map(|p| p.context.taxonomy())
            .collect::<Vec<_>>()
    );
    assert!(
        !view(&app)
            .points()
            .iter()
            .any(|p| p.context == Context::BodyXmlProlog),
        "the prolog is listed as a value point"
    );
    // The strip row is found by its chips: SC4's give-way drops the
    // `Structural` label first when the chips need the room (58 cells).
    let screen = app.screen();
    let (strip_y, strip) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("method") && l.contains("prolog"))
        .unwrap_or_else(|| panic!("no prolog chip on the Structural strip:\n{screen}"));
    let strip_y = strip_y as u16;
    // The chip is a mouse target: its click opens the prolog's dropdown.
    let x = strip
        .find("prolog")
        .map_or(0, |b| strip[..b].chars().count()) as u16;
    app.click(x + 1, strip_y);
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("the prolog chip has no target:\n{}", app.screen());
    };
    assert!(
        m.title
            .as_deref()
            .is_some_and(|t| t.starts_with("body.xml.prolog")),
        "{:?}",
        m.title
    );
    app.act(Action::Cancel);
    hot_to(&mut app, "prolog");
    let screen = app.screen();
    assert!(screen.contains("body.xml.prolog"), "{screen}");
    assert!(!screen.contains("prolog="), "a value legend: {screen}");
}
