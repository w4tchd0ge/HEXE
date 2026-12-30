//! OPENAPI under the lens shell: the prompt, the form (addresses, the note
//! under the field, what was left out), the import, and what the Map says
//! of a path only a description names. By keyboard and mouse.

use std::time::Instant;

use hexe_core::assets::{ApiSource, API_SOURCE};
use hexe_core::graph::world::Method;
use hexe_core::history::HistoryId;

use super::super::super::api_form::TITLE;
use super::super::super::tests::{Call, Fake};
use super::super::super::{Modal, TargetApi};
use super::*;
use crate::engine::assets::AssetsReply;
use crate::engine::EngineNotice;
use crate::tools::{AppRequest, ToolCx};

const SPEC: &str = r##"{
  "openapi": "3.0.3",
  "info": {"title": "Shop API", "version": "2.1"},
  "servers": [{"url": "https://shop.acme.test/api"}, {"url": "https://out.example/v2"}, {"url": "/v3"}],
  "paths": {
    "/orders": {"get": {}, "post": {}},
    "/orders/{id}": {"get": {"responses": {"200": {"$ref": "other.yaml#/x"}}},
                     "delete": {"parameters": [{"$ref": "params.yaml#/p"}]}}
  }
}"##;

fn source(text: &str, served_from: Option<&str>) -> ApiSource {
    ApiSource::read(
        "openapi.json".into(),
        served_from.map(str::to_owned),
        text.as_bytes(),
    )
    .unwrap()
}

fn act(t: &mut Target, api: &Fake, action: Action) -> Vec<AppRequest> {
    let mut cx = ToolCx::at(None, Instant::now());
    let _ = t.handle_with(&action, Some(api as &dyn TargetApi), &mut cx);
    cx.take_requests()
}

fn key(t: &mut Target, api: &Fake, k: crate::keymap::chord::Key) {
    act(
        t,
        api,
        Action::Key(crate::keymap::KeyChord::new(crate::keymap::Mods::NONE, k)),
    );
}

fn reply(t: &mut Target, api: &Fake, r: Result<AssetsReply, String>) -> Vec<String> {
    let mut cx = ToolCx::at(None, Instant::now());
    let request = api.next.get();
    t.on_notice(
        &EngineNotice::Assets { request, result: r },
        Some(api),
        &mut cx,
    );
    cx.take_requests()
        .iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn form(t: &Target) -> &super::super::super::api_form::ApiForm {
    match &t.modal {
        Some(Modal::Api(f)) => f,
        m => panic!("the form is not open: {m:?}"),
    }
}

/// The form open over the mock, `text` read from a file.
fn with_form(text: &str) -> (Target, Fake) {
    let api = Fake::default();
    api.set_scope(scope());
    let mut t = mock_target();
    act(&mut t, &api, Action::Target(TargetCmd::ImportApi));
    act(&mut t, &api, Action::Paste("~/openapi.json".into()));
    key(&mut t, &api, crate::keymap::chord::Key::Enter);
    assert!(api
        .calls()
        .contains(&Call::ReadApi("~/openapi.json".into())));
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::ApiRead(Box::new(source(text, None)))),
    );
    (t, api)
}

#[test]
fn a_file_is_read_the_address_confirmed_and_the_import_asked() {
    use crate::keymap::chord::Key;
    let (mut t, api) = with_form(SPEC);
    assert_eq!(
        form(&t).headline(),
        "Shop API 2.1 · OpenAPI 3.0.3 · 4 operations"
    );
    assert_eq!(form(&t).address.text(), "https://shop.acme.test/api");
    // Down picks the next address; the last one lacks its host.
    key(&mut t, &api, Key::Down);
    assert_eq!(form(&t).address.text(), "https://out.example/v2");
    key(&mut t, &api, Key::Down);
    assert!(form(&t).problem().unwrap().contains("names no host"));
    key(&mut t, &api, Key::Enter);
    assert!(t.modal.is_some(), "no import without a host");
    key(&mut t, &api, Key::Up);
    key(&mut t, &api, Key::Up);
    key(&mut t, &api, Key::Enter);
    assert!(t.modal.is_none());
    assert!(api
        .calls()
        .contains(&Call::ImportApi("https://shop.acme.test/api".into(), 4)));
    // No scope rule was touched.
    let set = |c: &Call| matches!(c, Call::SetScope(_));
    let sets = api.calls().into_iter().filter(set).count();
    assert_eq!(sets, 1, "only the test's own");
    let said = reply(&mut t, &api, Err("disk full".into()));
    assert_eq!(said, ["Not imported · disk full"]);
}

#[test]
fn a_response_opens_the_form_on_the_address_that_served_it() {
    let api = Fake::default();
    let mut t = mock_target();
    t.read_api_response(
        HistoryId(9),
        Some(&api),
        &mut ToolCx::at(None, Instant::now()),
    );
    assert_eq!(
        api.calls().last(),
        Some(&Call::ReadApiResponse(HistoryId(9)))
    );
    let from = Some("https://api.acme.test:8443/docs/openapi.json");
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::ApiRead(Box::new(source(SPEC, from)))),
    );
    assert_eq!(
        form(&t).address.text(),
        "https://api.acme.test:8443/api",
        "the origin that answered, with the file's base path"
    );
    // A response that is none says so.
    t.modal = None;
    t.read_api_response(
        HistoryId(9),
        Some(&api),
        &mut ToolCx::at(None, Instant::now()),
    );
    let said = reply(
        &mut t,
        &api,
        Err("not an OpenAPI or Swagger description".into()),
    );
    assert!(said[0].starts_with("Not imported · "), "{said:?}");
}

#[test]
fn a_bad_file_keeps_the_prompt_with_its_reason() {
    let api = Fake::default();
    let mut t = mock_target();
    act(&mut t, &api, Action::Target(TargetCmd::ImportApi));
    act(&mut t, &api, Action::Paste("/x".into()));
    key(&mut t, &api, crate::keymap::chord::Key::Enter);
    reply(&mut t, &api, Err("no such file · /x".into()));
    match &t.modal {
        Some(Modal::Path(p)) => assert_eq!(p.error.as_deref(), Some("No such file · /x")),
        m => panic!("{m:?}"),
    }
    // Esc while it reads: the late answer opens nothing.
    key(&mut t, &api, crate::keymap::chord::Key::Enter);
    act(&mut t, &api, Action::Cancel);
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::ApiRead(Box::new(source(SPEC, None)))),
    );
    assert!(t.modal.is_none());
}

/// The form on screen, in colour and without; addresses by click; the
/// scope warning; the buttons.
#[test]
fn the_form_by_keys_and_mouse() {
    for (w, h) in [(80, 24), (200, 60)] {
        let (t, _) = with_form(SPEC);
        let mut a = lens_app(t, w, h);
        let screen = a.screen();
        assert!(screen.contains("2 references to other files"), "{screen}");
        assert!(screen.contains("[ Import 4 ]"), "{screen}");
        assert_screen!(a, "map_api_form");
        let (x, y) = a.find_text("  https://out.example/v2");
        a.click(x + 4, y);
        a.settle();
        let screen = a.screen();
        assert!(screen.contains("▸ https://out.example/v2"), "{screen}");
        assert!(screen.contains("out of scope"), "{screen}");
        // Typing changes the address; no row is marked then.
        a.type_text("/x");
        a.settle();
        let screen = a.screen();
        assert!(screen.contains("https://out.example/v2/x"), "{screen}");
        assert!(!screen.contains("▸ https://"), "{screen}");
        let (x, y) = a.find_text("[ Cancel ]");
        a.click(x, y);
        a.settle();
        assert!(!a.screen().contains(TITLE));
    }
    // Without colour the marks carry it; the tree marks the file's text.
    let (t, _) = with_form(SPEC);
    let mut a = lens_app(t, 120, 40);
    insta::assert_snapshot!(
        "map_api_form_120x40_none",
        a.styled_at(crate::theme::Depth::None)
    );
    let view = a.state.window_view().expect("a view");
    let tree = crate::tree::snapshot(view.tree());
    let at = tree.find("Dialog").expect("the dialog");
    let dialog = tree[at..].split("\n  Bar(").next().unwrap_or_default();
    insta::assert_snapshot!("tree__map_api_form", dialog);
    let keymap = crate::keymap::Keymap::defaults().unwrap();
    let a = lens_app(mock_target(), 120, 40);
    for cmd in [TargetCmd::ImportApi, TargetCmd::ImportApiResponse] {
        let action = Action::Target(cmd);
        assert!(Action::all().contains(&action));
        assert!(keymap.bindings_for(&action, &a.chain()).is_empty());
    }
}

/// What a limit cut is said in the form, before the milder notes.
#[test]
fn the_form_says_what_the_limits_left_out() {
    let params: Vec<String> = (0..130)
        .map(|i| format!(r#"{{"name":"q{i}","in":"query"}}"#))
        .collect();
    let text = format!(
        r#"{{"openapi":"3.0.0","servers":[{{"url":"https://shop.acme.test"}}],"paths":{{
        "/{}":{{"get":{{}},"put":{{}}}},"a":{{"get":{{}}}},
        "/a":{{"get":{{"parameters":[{}]}}}}}}}}"#,
        "x".repeat(3_000),
        params.join(",")
    );
    let (t, _) = with_form(&text);
    assert_eq!(
        super::super::super::api_form::left_out(&form(&t).source.description.notes),
        [
            "2 operations with too long a path",
            "30 parameters over the limit",
            "1 operation unusable or repeated",
        ]
    );
}

/// Everything the file says is escaped on screen and untrusted in the tree.
#[test]
fn hostile_text_stays_text() {
    let hostile = r#"{"openapi":"3.0.0",
      "info":{"title":"a\u001b[31m\u202eb\nc","version":"\u0007"},
      "servers":[{"url":"https://a.example/\u001b]0;x\u0007"}],
      "paths":{"/a":{"get":{}}}}"#;
    let (t, _) = with_form(hostile);
    let mut a = lens_app(t, 80, 24);
    a.settle();
    let screen = a.screen();
    assert!(screen.contains(TITLE), "{screen}");
    assert!(
        !screen.contains(['\u{1b}', '\u{202e}', '\u{7}']),
        "{screen:?}"
    );
}

/// The mock with `/orders/{id}` (GET DELETE) named by a description, and
/// `/login` (POST seen) with a PUT nobody used.
fn described() -> Target {
    described_at(&[
        ("/api/v1/users/{id}", &["DELETE", "GET"]),
        ("/refunds", &["POST"]),
        ("/login", &["POST", "PUT"]),
    ])
}

fn described_at(paths: &[(&str, &[&str])]) -> Target {
    let mut t = mock_target();
    let mut x = extras();
    let origin = Origin::new(Scheme::Https, "shop.acme.test", 443);
    for (path, methods) in paths {
        x.discovered.push(DiscoveredNode {
            described: methods.iter().map(|m| Method::new(m.as_bytes())).collect(),
            origin: origin.clone(),
            path: (*path).to_owned(),
            status: None,
            source: API_SOURCE.to_owned(),
        });
    }
    let x = Arc::new(x);
    t.surface.set_extras(x.clone());
    t.tree.discover(
        x.discovered
            .iter()
            .map(|d| (d.origin.clone(), d.path.clone())),
    );
    t.surface_refresh();
    t
}

fn sent(t: &mut Target, action: Action) -> Option<Action> {
    let api = Fake::default();
    act(t, &api, action).into_iter().find_map(|r| match r {
        AppRequest::Run(a) => Some(*a),
        _ => None,
    })
}

#[test]
fn a_described_path_is_unseen_with_its_methods_and_opens_as_one() {
    let mut t = described();
    let r = row(&t, "{id}").clone();
    assert!(r.unseen && r.has_children, "{r:?}");
    assert_eq!(
        r.detail,
        "GET DELETE · API description · seen as /api/v1/users/1"
    );
    let one = row(&t, "/refunds").clone();
    assert!(one.unseen && !one.has_children, "{one:?}");
    assert_eq!(one.detail, "POST · API description");
    // One described method opens as itself.
    select(&mut t, "/refunds");
    match sent(&mut t, Action::SendToRecast) {
        Some(Action::SendUrlToRecast { url, method, .. }) => {
            assert_eq!(url, "https://shop.acme.test/refunds");
            assert_eq!(method, Some(Method::new(b"POST")));
        }
        a => panic!("{a:?}"),
    }
    // A method row opens its own, in Ritual too.
    select(&mut t, "{id}");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    let i = t.surface.selected().unwrap();
    assert_eq!(t.surface.rows()[i + 2].label, "DELETE");
    t.surface.select(i + 2);
    match sent(&mut t, Action::SendToRitual) {
        Some(Action::SendUrlToRitual { url, method, .. }) => {
            assert_eq!(url, "https://shop.acme.test/api/v1/users/{id}");
            assert_eq!(method, Method::new(b"DELETE"));
        }
        a => panic!("{a:?}"),
    }
    // A visited path lists the method nobody used.
    select(&mut t, "/login");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    let i = t.surface.selected().unwrap();
    let kids: Vec<(&str, bool)> = t.surface.rows()[i + 1..i + 3]
        .iter()
        .map(|r| (r.label.as_str(), r.unseen))
        .collect();
    assert_eq!(kids, [("POST", false), ("PUT", true)]);
}

/// Every operation has a row: a described path is not folded into the one
/// below it, and one above visited paths lists its method.
#[test]
fn no_operation_is_hidden_by_a_folder() {
    let mut t = described_at(&[
        ("/orders/{id}", &["GET"]),
        ("/orders/{id}/refund", &["POST"]),
        ("/api/v1/users", &["POST"]),
    ]);
    select(&mut t, "shop.acme.test");
    t.command_for_test(TargetCmd::ExpandAll);
    t.surface_refresh();
    let row = |t: &Target, label: &str| {
        let r = t.surface.rows().iter().find(|r| r.label == label);
        r.unwrap_or_else(|| panic!("no {label}")).clone()
    };
    assert_eq!(row(&t, "/orders/{id}").detail, "GET · API description");
    assert_eq!(row(&t, "refund").detail, "POST · API description");
    let users = t.surface.rows().iter().position(|r| r.label == "users");
    let first = &t.surface.rows()[users.unwrap() + 1];
    assert_eq!((first.label.as_str(), first.unseen), ("POST", true));
    assert_eq!(first.detail, "API description");
    // Each is counted and kept by the `found` chip, the one above visited
    // paths too.
    let before = found_paths(&described_at(&[]));
    assert_eq!(found_paths(&t), before + 3);
    t.tree.filter.seen = Seen::Found;
    t.surface_refresh();
    for label in ["/orders/{id}", "refund", "POST"] {
        assert_eq!(row(&t, label).label, label);
    }
}

fn found_paths(t: &Target) -> u32 {
    let rows = t.surface.rows();
    let host = rows.iter().position(|r| r.label == "shop.acme.test");
    t.surface.seen_counts(host.unwrap()).unwrap().found
}

/// The field starts where the address is incomplete: typing gives the host
/// or replaces the variable.
#[test]
fn the_address_field_starts_at_what_is_missing() {
    for (server, typed) in [
        ("/v3", "https://X/v3"),
        ("https://{tenant}.example/v1", "https://X.example/v1"),
    ] {
        let text = format!(
            r#"{{"openapi":"3.0.3","info":{{}},"servers":[{{"url":"{server}"}}],"paths":{{"/a":{{"get":{{}}}}}}}}"#
        );
        let (mut t, api) = with_form(&text);
        key(&mut t, &api, crate::keymap::chord::Key::Char('X'));
        assert_eq!(form(&t).address.text(), typed);
    }
}

#[test]
fn described_paths_on_screen() {
    for (w, h) in [(80, 24), (200, 60)] {
        let mut t = described();
        select(&mut t, "/refunds");
        let mut a = lens_app(t, w, h);
        a.settle();
        assert_screen!(a, "map_described");
    }
}

/// Jump mode over the form: its addresses and buttons have labels and the
/// Map beneath has none (the shell's bars, which a view's dialog leaves
/// free for the mouse too, keep theirs); a label holds, `Enter` picks or imports.
#[test]
fn jump_mode_labels_the_form() {
    use crate::jump::{JumpCmd, Landing};
    for (w, h) in [(80, 24), (160, 45)] {
        let (t, _) = with_form(SPEC);
        let mut a = lens_app(t, w, h);
        let rect = |a: &App, text: &str| a.find_text(text).1;
        let rows = [
            "https://shop.acme.test/api",
            "https://out.example/v2",
            "https:///v3",
            "[ Import 4 ]",
        ]
        .map(|s| rect(&a, s));
        a.act(Action::Jump(JumpCmd::Start));
        let mut shown = a.state.jump.as_ref().unwrap().shown().to_vec();
        let mut under = a.hits().regions().iter();
        let under = under
            .find(|(_, t)| *t == crate::hit::HitTarget::Backdrop)
            .unwrap()
            .0;
        shown.retain(|l| under.contains(l.target.at));
        let at: Vec<u16> = shown.iter().map(|l| l.target.at.y).collect();
        assert_eq!(at, [rows[0], rows[1], rows[2], rows[3], rows[3]]);
        let holds = |l: &&crate::jump::Labelled| matches!(l.target.landing, Landing::Hold(_));
        assert_eq!(shown.iter().filter(holds).count(), 5);
        insta::assert_snapshot!(format!("map_api_form_jump_{w}x{h}"), a.screen());
        a.type_text(&shown[1].label);
        assert!(a.screen().contains("▸ https://shop.acme.test/api"));
        a.keys("enter");
        let screen = a.screen();
        assert!(screen.contains("▸ https://out.example/v2"), "{screen}");
        assert!(screen.contains(TITLE), "held Enter only picks");
    }
}

/// A described row and its method rows have labels; landing selects.
#[test]
fn jump_mode_goes_to_a_described_row() {
    use crate::jump::JumpCmd;
    let line = |a: &App, y: u16| {
        let screen = a.screen();
        let line = screen.lines().nth(usize::from(y));
        line.unwrap_or_default().to_owned()
    };
    for (w, h) in [(100, 60), (160, 60)] {
        let mut t = described();
        select(&mut t, "{id}");
        t.command_for_test(TargetCmd::Expand);
        t.surface_refresh();
        let mut a = lens_app(t, w, h);
        for text in ["/refunds", "DELETE"] {
            let y = (0..h)
                .find(|y| {
                    let row = line(&a, *y);
                    row.contains(text) && !row.contains("GET DELETE")
                })
                .unwrap_or_else(|| panic!("no row {text}\n{}", a.screen()));
            a.act(Action::Jump(JumpCmd::Start));
            let shown = a.state.jump.as_ref().unwrap().shown().to_vec();
            let l = shown.iter().find(|l| l.target.at.y == y && l.target.row);
            let l = l.unwrap_or_else(|| panic!("no label on {text}\n{}", a.screen()));
            a.type_text(&l.label);
            assert!(a.state.jump.is_none());
            let row = line(&a, y);
            assert!(row.contains('▸'), "{row}");
        }
    }
}

/// The form is a dialog: it stands from its first frame, whatever was
/// moving when it opened (the menu it was asked from, the panel).
#[test]
fn the_form_never_moves() {
    use crate::shell::quick_menu::ShellCmd;
    let open = |a: &mut App| {
        let (mut from, _) = with_form(SPEC);
        let t = a.state.tools[ToolId::Target.index()]
            .as_any_mut()
            .and_then(|t| t.downcast_mut::<Target>());
        t.expect("the Map").modal = from.modal.take();
        a.state.dirty = true;
        a.settle();
    };
    let app = |on: bool| {
        let mut a = lens_app(mock_target(), 150, 42);
        a.state.eyecandy.configure(on, false);
        a.state.dirty = true;
        a.settle();
        a.tick(2000);
        a
    };
    for cmd in [ShellCmd::RailToggle, ShellCmd::SpaceMenu] {
        let mut apps = [app(false), app(true)];
        for a in &mut apps {
            a.act(Action::Shell(cmd));
            a.state.toast = None;
            if cmd == ShellCmd::SpaceMenu {
                a.tick(2000);
                a.act(Action::Cancel);
            } else {
                a.tick(50);
            }
        }
        assert_eq!(apps[1].state.eyecandy.moving().len(), 1, "{cmd:?}");
        for a in &mut apps {
            open(a);
        }
        let [off, on] = &apps;
        assert!(on.state.eyecandy.moving().is_empty(), "{cmd:?}");
        assert_eq!(on.screen(), off.screen(), "{cmd:?}");
    }
}
