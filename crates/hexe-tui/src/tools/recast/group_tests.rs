//! Q3 in Recast (lens shell): the group chip and `[ Cast group ]` in the
//! action bar, the `[ Group… ]` dialog in every state, the switcher with
//! groups, Mark rows grouping, the scope confirm, a real group cast, the
//! `not sent` line and the change marks — by key and by mouse.

use super::*;
use crate::action::GroupCmd;
use crate::testkit::RealEngine;
use hexe_core::recast::{CaptureDef, CaptureWhere, GroupMode};

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

fn recast(app: &App) -> &Recast {
    match app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn recast_mut(app: &mut App) -> &mut Recast {
    match app
        .state
        .tools
        .get_mut(ToolId::Recast.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

/// A request the user wrote.
fn get(path: &str, extra: &str) -> HttpMessage {
    HttpMessage::request(
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n{extra}\r\n").into_bytes(),
    )
    .typed()
}

fn open(r: &mut Recast, path: &str, extra: &str, t: Target) -> TabId {
    let mut c = cx();
    r.receive(
        &AppRequest::SendToRecast {
            request: get(path, extra),
            target: t,
        },
        &mut c,
    );
    match r.set.active_id() {
        Some(id) => id,
        None => panic!("no tab"),
    }
}

/// Mock 3: `login flow` = /login, /account, /search, plus `/api/v1/cart`;
/// `/search` shown.
fn mock3() -> Recast {
    let mut r = Recast::default();
    let t = Target::new(Scheme::Http, "127.0.0.1", 9000);
    let login = open(&mut r, "/login", "", t.clone());
    let account = open(&mut r, "/account", "X-Csrf: {{csrf}}\r\n", t.clone());
    let search = open(&mut r, "/search?q=%3Cscript%3E&sort=price", "", t.clone());
    let _cart = open(&mut r, "/api/v1/cart", "", t);
    let g = match r
        .set
        .new_group(Some("login flow"), GroupMode::SequenceOneConnection)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    for id in [login, account, search] {
        assert!(r.set.add_to_group(g, id).is_ok());
    }
    assert!(r
        .set
        .set_captures(
            login,
            vec![CaptureDef::new(
                "csrf",
                CaptureWhere::Regex,
                "csrf value=(\\w+)"
            )]
        )
        .is_ok());
    r.set.activate(search);
    r.restore(r.set.clone());
    r
}

fn bar_line(app: &App) -> String {
    app.screen()
        .lines()
        .nth(app.below_bar(2))
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn the_bar_shows_the_group_controls_in_mock_3_order() {
    let app = lens_at(mock3(), 160, 45);
    let bar = bar_line(&app);
    let order = [
        "▶ Cast",
        "[ Cast group ]",
        // Beside the tab list the chip is its name; mode and position
        // are the status line's (below) and the chip's menu.
        "group login flow ▾",
        "Group…",
        "Cast Settings",
        "+ New",
    ];
    let mut at = 0;
    for part in order {
        match bar[at..].find(part) {
            Some(i) => at += i + part.len(),
            None => panic!("{part} missing or out of order: {bar}"),
        }
    }
    // The status line names the group (mock 3).
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default();
    assert!(
        status.starts_with(" Recast › login flow · 3 of 3 "),
        "{status}"
    );
    insta::assert_snapshot!("recast_group_bar_160x45", screen);
}

#[tokio::test]
async fn group_snapshots_at_each_width() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let app = lens_at(mock3(), w, h);
        insta::assert_snapshot!(format!("recast_group_{w}x{h}"), app.screen());
    }
}

#[tokio::test]
async fn the_group_bar_low_colour() {
    let mut app = lens_at(mock3(), 120, 30);
    insta::assert_snapshot!(
        "recast_group_bar_c16",
        app.styled_at(crate::theme::Depth::C16)
    );
    insta::assert_snapshot!(
        "recast_group_bar_none",
        app.styled_at(crate::theme::Depth::None)
    );
}

#[tokio::test]
async fn the_bar_gives_way_without_half_buttons_from_60_to_200() {
    for w in 60..=200u16 {
        let app = lens_at(mock3(), w, 24);
        let bar = bar_line(&app);
        assert!(bar.contains("▶ Cast"), "Cast dropped at {w}: {bar}");
        assert_eq!(
            bar.matches('[').count(),
            bar.matches(']').count(),
            "{w}: {bar}"
        );
        assert!(
            bar.contains("[ Cast group ]"),
            "Cast group dropped at {w}: {bar}"
        );
    }
}

#[tokio::test]
async fn every_group_control_is_its_action_and_lights() {
    let app = lens_at(mock3(), 160, 45);
    for (label, target) in [
        (
            "[ Cast group ]",
            super::bar::spot_hit(&Action::RecastGroup(GroupCmd::Cast)),
        ),
        (
            "group login flow",
            HitTarget::Button(Box::new(Action::RecastGroup(GroupCmd::ModeMenu))),
        ),
        (
            "Group…",
            HitTarget::Button(Box::new(Action::RecastGroup(GroupCmd::Dialog))),
        ),
    ] {
        let (x, y) = app.find_text(label);
        assert_eq!(app.hits().hit(x + 1, y), Some(&target), "{label}");
        assert!(app.hits().hover_at(x + 1, y).is_some(), "{label} lights");
    }
}

#[tokio::test]
async fn an_item_in_no_group_has_no_chip_and_no_cast_group() {
    let mut r = mock3();
    let cart = r.set.tabs()[3].id();
    r.set.activate(cart);
    let app = lens_at(r, 160, 45);
    let bar = bar_line(&app);
    assert!(!bar.contains("Cast group"), "{bar}");
    assert!(!bar.contains("group "), "{bar}");
    assert!(bar.contains("Group…"), "{bar}");
}

#[tokio::test]
async fn the_chip_menu_changes_the_mode_and_never_overclaims() {
    let mut app = lens_at(mock3(), 160, 45);
    let (x, y) = app.find_text("group login flow");
    app.click(x + 2, y);
    let screen = app.screen();
    for m in GroupMode::ALL {
        assert!(
            screen.contains(m.label()),
            "{} in the menu: {screen}",
            m.label()
        );
    }
    assert!(
        screen.contains("last byte held, then sent together")
            && screen.contains("HTTP/1.1, one connection each"),
        "{screen}"
    );
    assert!(!screen.contains("HTTP/2"), "{screen}");
    assert!(!screen.to_lowercase().contains("tcp packet"), "{screen}");
    insta::assert_snapshot!("recast_group_mode_menu", screen);
    app.keys("esc");
    app.act(Action::RecastGroup(GroupCmd::Mode(GroupMode::AtOnce)));
    let r = recast(&app);
    let g = r.active_group().map(|g| g.mode());
    assert_eq!(g, Some(GroupMode::AtOnce));
    // `/account` reads `{{csrf}}`: the chip says why at once cannot run.
    let bar = bar_line(&app);
    assert!(bar.contains("Cast group · at once · 3"), "{bar}");
    let chip = super::group::chip(&r.set, active(r)).map(|c| c.state);
    assert_eq!(
        chip.as_deref(),
        Some("✗ GET /account uses {{csrf}}: not available at once")
    );
}

#[tokio::test]
async fn the_dialog_state_two_by_key_reorder_done_and_cancel() {
    let mut app = lens_at(mock3(), 120, 40);
    app.keys("ctrl+f5");
    assert!(matches!(
        recast(&app).group_dialog,
        Some(super::group::GroupDialog::Edit(_))
    ));
    insta::assert_snapshot!("recast_group_dialog_edit_120x40", app.screen());
    // QA-2777: the dialog is a tree `Dialog` of fields, lists and buttons.
    insta::assert_snapshot!(
        "tree__recast__group-dialog-edit",
        super::tree::dialog_snapshot(recast(&app))
    );
    // Shift+Up moves the shown /search above /account; Done applies.
    app.keys("shift+up");
    app.keys("enter");
    let r = recast(&app);
    let titles: Vec<String> = r
        .active_group()
        .map(|g| {
            g.members()
                .iter()
                .filter_map(|m| r.set.tab(m.tab).map(RecastTab::title))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        titles,
        vec!["GET /login", "GET /search", "GET /account"],
        "reordered"
    );
    assert!(recast(&app).group_dialog.is_none());
    // Cancel discards: Delete then Esc leaves the group whole.
    app.keys("ctrl+f5");
    app.keys("delete");
    app.keys("esc");
    assert_eq!(
        recast(&app).active_group().map(|g| g.members().len()),
        Some(3)
    );
}

#[tokio::test]
async fn the_capture_editor_validates_and_adds() {
    let mut app = lens_at(mock3(), 120, 40);
    // Select /login (row 1), then [ + Capture ].
    app.keys("ctrl+f5");
    app.keys("up up");
    let (x, y) = app.find_text("[ + Capture ]");
    app.click(x + 2, y);
    app.type_text("tok");
    // Where: `regex` (the default; space would cycle it).
    app.keys("tab");
    app.keys("tab");
    // `(` does not compile.
    app.type_text("ab(cd");
    app.keys("enter");
    let screen = app.screen();
    assert!(screen.contains("regex does not compile"), "{screen}");
    insta::assert_snapshot!("recast_group_dialog_capture_error", screen);
    insta::assert_snapshot!(
        "tree__recast__group-dialog-capture",
        super::tree::dialog_snapshot(recast(&app))
    );
    for _ in 0..5 {
        app.keys("backspace");
    }
    app.type_text("tok=(\\w+)");
    app.keys("enter");
    assert!(
        app.screen().contains("tok  regex tok=(\\w+)"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("[ Done ]");
    app.click(x + 2, y);
    let r = recast(&app);
    let login = r.set.tabs()[0].id();
    let caps: Vec<String> = r
        .set
        .group_of(login)
        .and_then(|g| g.member(login))
        .map(|m| m.captures.iter().map(|c| c.name.clone()).collect())
        .unwrap_or_default();
    assert_eq!(caps, vec!["csrf", "tok"]);
}

#[tokio::test]
async fn the_dialog_state_one_adds_and_says_nothing_is_sent() {
    let mut r = mock3();
    let cart = r.set.tabs()[3].id();
    r.set.activate(cart);
    let mut app = lens_at(r, 120, 40);
    let (x, y) = app.find_text("Group…");
    app.click(x + 2, y);
    let screen = app.screen();
    assert!(screen.contains("Add GET /api/v1/cart to"), "{screen}");
    assert!(screen.contains("Nothing is sent."), "{screen}");
    insta::assert_snapshot!("recast_group_dialog_add_120x40", screen);
    insta::assert_snapshot!(
        "tree__recast__group-dialog-add",
        super::tree::dialog_snapshot(recast(&app))
    );
    // `New group…` reveals Name and Mode.
    app.keys("down");
    let screen = app.screen();
    assert!(
        screen.contains("Name") && screen.contains("Mode"),
        "{screen}"
    );
    insta::assert_snapshot!("recast_group_dialog_add_new_120x40", screen);
    app.keys("up");
    let (x, y) = app.find_text("[ Add ]");
    app.click(x + 2, y);
    let r = recast(&app);
    assert_eq!(r.active_group().map(|g| g.members().len()), Some(4));
    assert!(
        r.set.tabs().iter().all(|t| t.history().is_empty()),
        "nothing sent"
    );
    assert!(app.toast().contains("nothing sent"), "{}", app.toast());
}

#[tokio::test]
async fn remove_this_item_and_delete_group() {
    let mut app = lens_at(mock3(), 120, 40);
    app.keys("ctrl+f5");
    let (x, y) = app.find_text("[ Remove this item ]");
    app.click(x + 2, y);
    let r = recast(&app);
    assert!(r.active_group().is_none(), "/search left the group");
    assert_eq!(r.set.groups()[0].members().len(), 2);
    // Delete group asks first (Cancel default), then deletes; tabs stay.
    let first = r.set.tabs()[0].id();
    recast_mut(&mut app).set.activate(first);
    app.keys("ctrl+f5");
    let (x, y) = app.find_text("[ Delete group ]");
    app.click(x + 2, y);
    let screen = app.screen();
    assert!(screen.contains("Delete group login flow?"), "{screen}");
    app.keys("y");
    let r = recast(&app);
    assert!(r.set.groups().is_empty());
    assert_eq!(r.set.len(), 4);
}

/// The rail's Bench is one Recast row with the item count; the group is
/// not drawn there (it is the bar's chip, the status line and the dialog).
#[tokio::test]
async fn the_rail_has_one_recast_row_and_no_group_tree() {
    let app = lens_at(mock3(), 160, 45);
    let screen = app.screen();
    // The tab list stands there until `← Places` puts the places back.
    assert!(screen.contains("4 tabs · "), "{screen}");
    let mut app = app;
    app.act(Action::RecastList(super::list_actions::ListCmd::Places))
        .settle();
    let rail = app.panel_rows();
    assert!(rail.iter().any(|l| l == "▸ Recast  4"), "{rail:#?}");
    assert!(
        !rail
            .iter()
            .any(|l| l.contains("login") || l.contains("GET")),
        "{rail:#?}"
    );
    // The navigation menu's Bench lists the tools, not the items.
    app.keys("ctrl+g");
    let menu = app.screen();
    assert!(!menu.contains("▼ login flow"), "{menu}");
    insta::assert_snapshot!("recast_group_go_menu_bench", menu);
}

#[tokio::test]
async fn mark_rows_in_the_bench_groups_marked_items() {
    let mut r = mock3();
    let g = r.set.groups()[0].id();
    let _ = r.set.delete_group(g);
    let first = r.set.tabs()[0].id();
    r.set.activate(first);
    let mut app = lens_at(r, 160, 45);
    app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::MarkRows));
    // space marks and moves on: /login, /account marked.
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::MarkToggle,
    ));
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::MarkToggle,
    ));
    assert_eq!(recast(&app).marks.len(), 2);
    // The tab list carries the `+` of each marked item.
    assert!(
        app.screen().contains("+ 1 GET    /login"),
        "{}",
        app.screen()
    );
    assert!(
        app.screen().contains("+ 2 GET    /account"),
        "{}",
        app.screen()
    );
    // By mouse: a click on an item in the switcher shows it, the mark key
    // marks it.
    let (x, y) = app.find_text("4 GET    /api");
    app.click(x + 2, y);
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::MarkToggle,
    ));
    assert_eq!(recast(&app).marks.len(), 3);
    app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::MarkAct));
    assert!(app.screen().contains("Group 3 items…"), "{}", app.screen());
    app.keys("enter");
    assert!(app.screen().contains("Add 3 items to"), "{}", app.screen());
    insta::assert_snapshot!("recast_group_dialog_marked", app.screen());
    app.keys("enter");
    let r = recast(&app);
    assert_eq!(r.set.groups().len(), 1);
    assert_eq!(r.set.groups()[0].members().len(), 3);
    assert_eq!(r.set.groups()[0].mode(), GroupMode::SequenceOneConnection);
}

#[tokio::test]
async fn an_out_of_scope_member_asks_first_and_sends_nothing() {
    let (addr, conns) = crate::testkit::counting_origin().await;
    let mut r = Recast::default();
    let t = target(addr.port());
    let a = open(&mut r, "/a", "", t.clone());
    let b = open(
        &mut r,
        "/b",
        "",
        Target::new(Scheme::Http, "127.0.0.2", addr.port()),
    );
    let g = match r
        .set
        .new_group(None, GroupMode::SequenceSeparateConnections)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    assert!(r.set.add_to_group(g, a).is_ok());
    assert!(r.set.add_to_group(g, b).is_ok());
    let rule = match hexe_core::scope::ScopeRule::host("127.0.0.1") {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    r.test_scope = Some(hexe_core::scope::Scope::new().include(rule));
    r.engine = Some(RecastEngine::new(client()));
    let mut c = cx();
    r.handle(&Action::RecastGroup(GroupCmd::Cast), &mut c);
    let asked = c.take_requests().into_iter().find_map(|q| match q {
        AppRequest::Confirm(d) => Some(d),
        _ => None,
    });
    let Some(d) = asked else {
        panic!("no confirm");
    };
    assert_eq!(d.title, "Cast group?");
    // QA-1846: the confirm names target and path, which the yes covers.
    assert_eq!(
        d.message[0], "1 of 2 items is out of scope:",
        "{:?}",
        d.message
    );
    assert!(
        d.message[1].starts_with("  http://127.0.0.2:") && d.message[1].ends_with("/b"),
        "{:?}",
        d.message
    );
    // Cancel: nothing sent to any member.
    r.on_dialog(d.id, false, &mut cx());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(conns.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(r.set.tabs().iter().all(|t| !t.is_sending()));
}

/// Acceptance 6 through the UI: three members, `sequence, one
/// connection`, cast by the key and by the button through the real engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_group_cast_records_an_attempt_per_member_in_order() {
    let mut rig = RealEngine::start().await;
    let (addr, conns) = crate::testkit::counting_origin().await;
    let mut r = Recast::default();
    let t = target(addr.port());
    let ids: Vec<TabId> = ["/login", "/account", "/search"]
        .iter()
        .map(|p| open(&mut r, p, "", t.clone()))
        .collect();
    let g = match r
        .set
        .new_group(Some("login flow"), GroupMode::SequenceOneConnection)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    for id in &ids {
        assert!(r.set.add_to_group(g, *id).is_ok());
    }
    let mut app = lens_at(r, 120, 40);
    app.attach(&rig);
    app.keys("shift+f5");
    app.wait_for_screen(&mut rig, " 1 200 ").await;
    for _ in 0..crate::testkit::engine::polls(50) {
        if recast(&app)
            .set
            .tabs()
            .iter()
            .all(|t| t.history().len() == 1)
        {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    let r = recast(&app);
    assert!(
        r.set.tabs().iter().all(|t| t.history().len() == 1),
        "an attempt per member"
    );
    // This origin closes after each answer, so each member reconnects; the
    // one-connection proof is `hexe-core/tests/recast_group.rs`.
    assert_eq!(
        conns.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "three requests"
    );
    // The click casts the same group again.
    let (x, y) = app.find_text("[ Cast group ]");
    app.click(x + 2, y);
    app.wait_for_screen(&mut rig, "2 200").await;
    rig.engine.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test]
async fn a_member_never_reached_says_why_in_its_response_pane() {
    let mut r = mock3();
    let search = r.set.active_id();
    let Some(search) = search else {
        panic!("no tab");
    };
    if let Some(ui) = r.tabs.get_mut(&search) {
        ui.not_sent = Some("{{csrf}} not found in GET /login's response".into());
    }
    // Wide enough for the reason on one line beside the tab list.
    let app = lens_at(r, 200, 60);
    let screen = app.screen();
    assert!(
        screen.contains("not sent · {{csrf}} not found in GET /login's response"),
        "{screen}"
    );
}

#[tokio::test]
async fn change_marks_follow_edits_under_the_lens_only() {
    let mut app = lens_at(one_tab(), 120, 40);
    let marks = |app: &App| {
        active_ui(recast(app))
            .request
            .line_marks()
            .map(<[usize]>::to_vec)
    };
    assert_eq!(marks(&app), None, "no edit, no marks");
    // Line 2 (`Host:`): type at its end.
    app.click(30, app.below_bar(5));
    app.keys("end");
    app.type_text("x");
    let m = marks(&app).unwrap_or_default();
    assert_eq!(m.len(), 1, "one line marked: {m:?}");
    let styled = app.styled_at(crate::theme::Depth::C16);
    assert!(styled.contains('▎'), "{styled}");
    insta::assert_snapshot!("recast_change_marks_120x40", app.screen());
    // With no colour the mark is still a glyph, not only a colour.
    let plain = app.styled_at(crate::theme::Depth::None);
    assert!(plain.contains('▎'), "{plain}");
    insta::assert_snapshot!("recast_change_marks_120x40_none", plain);
    // Undo: back to the original bytes, no marks.
    app.keys("ctrl+z");
    assert_eq!(marks(&app), None);
    // A blank tab keeps no original bytes: never marks.
    app.act(Action::RecastNewTab);
    app.type_text("GET / HTTP/1.1");
    assert_eq!(marks(&app), None);
}

/// QA-1847: change marks for a large request are computed off the UI
/// thread; the old marks stay until the new ones land.
#[test]
fn large_change_marks_are_diffed_off_the_ui_thread() {
    let mut body = String::new();
    for i in 0..6000 {
        body.push_str(&format!("line {i} of a long body\n"));
    }
    let raw = format!("POST /big HTTP/1.1\r\nHost: a\r\n\r\n{body}");
    assert!(raw.len() > super::group::INLINE_MARK_BYTES);
    let mut r = Recast::default();
    let mut c = cx();
    r.receive(
        &AppRequest::SendToRecast {
            request: HttpMessage::request(raw.into_bytes()),
            target: Target::new(Scheme::Http, "127.0.0.1", 9000),
        },
        &mut c,
    );
    let id = active(&r).id();
    // An edit on line 0 (the request line).
    let edited = {
        let msg = active_ui(&r).request.message().as_bytes().to_vec();
        let mut v = b"PUT".to_vec();
        v.extend_from_slice(msg.get(4..).unwrap_or_default());
        v
    };
    if let Some(ui) = r.tabs.get_mut(&id) {
        ui.request.set_message(HttpMessage::request(edited));
    }
    let started = crate::testkit::cpu::Work::start();
    r.sync_marks();
    // Structural: the diff did not run here; a job is pending and the old
    // (no) marks are still shown.
    assert!(r.group_ui.marks_pending(), "diffed on a worker");
    assert_eq!(active_ui(&r).request.line_marks(), None, "old marks kept");
    assert!(started.cpu() < Duration::from_millis(500));
    let limit = std::time::Instant::now() + Duration::from_secs(30);
    while r.group_ui.marks_pending() {
        assert!(std::time::Instant::now() < limit, "the job never landed");
        std::thread::sleep(Duration::from_millis(5));
        r.land_marks(std::time::Instant::now());
    }
    assert_eq!(
        active_ui(&r).request.line_marks().map(<[usize]>::to_vec),
        Some(vec![0])
    );
}

/// QA-1846: `Cast anyway` allows exactly the members (target and path) the
/// confirm showed; a member added since to the same out-of-scope target
/// asks again.
#[tokio::test]
async fn cast_anyway_covers_only_what_the_confirm_showed() {
    let (addr, conns) = crate::testkit::counting_origin().await;
    let mut r = Recast::default();
    let t = target(addr.port());
    let other = Target::new(Scheme::Http, "127.0.0.2", addr.port());
    let a = open(&mut r, "/a", "", t);
    let b = open(&mut r, "/b", "", other.clone());
    let g = match r
        .set
        .new_group(None, GroupMode::SequenceSeparateConnections)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    assert!(r.set.add_to_group(g, a).is_ok());
    assert!(r.set.add_to_group(g, b).is_ok());
    let rule = match hexe_core::scope::ScopeRule::host("127.0.0.1") {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    r.test_scope = Some(hexe_core::scope::Scope::new().include(rule));
    r.engine = Some(RecastEngine::new(client()));
    r.set.activate(a);
    let mut c = cx();
    r.handle(&Action::RecastGroup(GroupCmd::Cast), &mut c);
    let first = c.take_requests().into_iter().find_map(|q| match q {
        AppRequest::Confirm(d) => Some(d),
        _ => None,
    });
    let Some(first) = first else {
        panic!("no confirm");
    };
    // Before the answer, a member to the same target joins.
    let c3 = open(&mut r, "/c", "", other);
    assert!(r.set.add_to_group(g, c3).is_ok());
    r.set.activate(a);
    let mut c = cx();
    r.on_dialog(first.id, true, &mut c);
    let again = c.take_requests().into_iter().find_map(|q| match q {
        AppRequest::Confirm(d) => Some(d),
        _ => None,
    });
    let Some(again) = again else {
        panic!("/c was never shown: it must ask again");
    };
    assert_eq!(
        again.message[0], "1 of 3 items is out of scope:",
        "{:?}",
        again.message
    );
    assert!(again.message[1].ends_with("/c"), "{:?}", again.message);
    assert!(r.set.tabs().iter().all(|t| !t.is_sending()), "nothing cast");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(conns.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// Item 11: the `Cast group?` confirm, `[ Cancel ]` the default, in colour
/// and with no colour.
#[tokio::test]
async fn the_cast_group_confirm_snapshot() {
    let mut r = mock3();
    let rule = match hexe_core::scope::ScopeRule::host("10.9.9.9") {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    r.test_scope = Some(hexe_core::scope::Scope::new().include(rule));
    r.engine = Some(RecastEngine::new(client()));
    let mut app = lens_at(r, 120, 40);
    app.act(Action::RecastGroup(GroupCmd::Cast));
    let screen = app.screen();
    assert!(screen.contains("Cast group?"), "{screen}");
    assert!(
        screen.contains("3 of 3 items are out of scope:"),
        "{screen}"
    );
    insta::assert_snapshot!("recast_cast_group_confirm_120x40", screen);
    insta::assert_snapshot!(
        "recast_cast_group_confirm_120x40_none",
        app.styled_at(crate::theme::Depth::None)
    );
    app.keys("enter");
    assert!(
        recast(&app).set.tabs().iter().all(|t| !t.is_sending()),
        "Enter keeps (Cancel default)"
    );
}

/// Item 9: the collapse key folds the shown item's group to one item in
/// the switcher, with its count and the shown member, and expands it again.
#[tokio::test]
async fn the_collapse_key_folds_the_group_in_the_switcher() {
    let mut app = lens_at(mock3(), 160, 45);
    // The tab list's rows (the first 36 cells).
    let top = |app: &App| {
        app.screen()
            .lines()
            .map(|l| l.chars().take(36).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(top(&app).contains("1 GET    /login"), "{}", top(&app));
    assert!(top(&app).contains("2 GET    /account"), "{}", top(&app));
    app.keys("ctrl+shift+f5");
    let line = top(&app);
    // /search is shown and is a member: it stands for the group.
    assert!(line.contains("3 GET    ▶ (3) /search"), "{line}");
    assert!(!line.contains("/login"), "{line}");
    assert!(!line.contains("/account"), "{line}");
    assert!(line.contains("4 GET    /api/v1/cart"), "{line}");
    assert_eq!(recast(&app).set.len(), 4, "nothing closed");
    insta::assert_snapshot!("recast_group_bench_collapsed_160x45", app.screen());
    // The key expands it again.
    app.keys("ctrl+shift+f5");
    let line = top(&app);
    assert!(line.contains("1 GET    /login"), "{line}");
    assert!(line.contains("2 GET    /account"), "{line}");
    assert!(!line.contains('▶'), "{line}");
}

/// Item 10: a right click on an item in the switcher shows it and opens its
/// menu: the tab's rows, then the group's; they are the same actions as the
/// keys and the dialog.
#[tokio::test]
async fn an_item_has_the_group_rows_in_its_right_click_menu() {
    let mut app = lens_at(mock3(), 160, 45);
    let (x, y) = app.find_text("1 GET    /login");
    app.right_click(x + 3, y);
    let menu = app.screen();
    for row in [
        "Cast group",
        "Rename group…",
        "Change mode…",
        "Collapse",
        "Delete group…",
        "Remove from group",
    ] {
        assert!(menu.contains(row), "{row}: {menu}");
    }
    let shown = recast(&app).set.active().map(RecastTab::title);
    assert_eq!(shown.as_deref(), Some("GET /login"), "the item is shown");
    insta::assert_snapshot!("recast_group_bench_menu_160x45", menu);
    let (x, y) = app.find_text("Remove from group");
    app.click(x + 1, y);
    let r = recast(&app);
    assert_eq!(r.set.groups()[0].members().len(), 2, "/login left");
    assert!(r.active_group().is_none());
}

#[test]
fn every_group_command_is_in_the_palette_with_an_id() {
    for cmd in GroupCmd::all() {
        let a = Action::RecastGroup(cmd);
        assert!(Action::all().contains(&a), "{cmd:?}");
        assert!(a.id().starts_with("recast."), "{}", a.id());
    }
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let chain = [Context::Recast];
    for (cmd, chord) in [
        (GroupCmd::Cast, "shift+f5"),
        (GroupCmd::Dialog, "ctrl+f5"),
        (GroupCmd::Collapse, "ctrl+shift+f5"),
    ] {
        let c = match chord.parse::<KeyChord>() {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        assert_eq!(
            km.lookup(&chain, &c),
            Some(&Action::RecastGroup(cmd)),
            "{chord}"
        );
    }
}

/// QA-1920: under `at once` the dialog marks the member that reads another
/// member's capture `✗` and says why (`danger`), from the working copy —
/// as soon as the mode is cycled there, before Done — and says the jar is
/// not used. QA-1923: the mode's note gives way in whole parts (two rows
/// here), never cut at the frame.
#[tokio::test]
async fn the_dialog_marks_a_reader_at_once_and_keeps_the_note_whole() {
    let mut r = mock3();
    let account = r.set.tabs()[1].id();
    r.set.activate(account);
    r.restore(r.set.clone());
    let mut app = lens_at(r, 160, 45);
    app.keys("ctrl+f5");
    assert!(!app.screen().contains('✗'), "a sequence passes csrf on");
    // Cycle the working copy's mode to `at once` (by click on the field).
    for _ in 0..2 {
        let (x, y) = app.find_text("Mode   ");
        app.click(x + 14, y);
    }
    let screen = app.screen();
    assert!(screen.contains("at once, single packet ▾"), "{screen}");
    assert!(
        screen.contains("✗ GET /account uses {{csrf}}: not available at once"),
        "{screen}"
    );
    assert!(screen.contains("✗ in scope"), "the row is marked: {screen}");
    assert!(screen.contains("(no cookie jar at once)"), "{screen}");
    for part in [
        "last byte held, then sent together",
        "HTTP/1.1, one connection each",
    ] {
        assert!(screen.contains(part), "{part} whole: {screen}");
    }
    assert!(!screen.contains("together · HTTP/1.1, one┃"), "{screen}");
    insta::assert_snapshot!("recast_group_dialog_at_once_reader_160x45", screen);
    // The group itself is not changed until Done.
    assert_eq!(
        recast(&app).active_group().map(|g| g.mode()),
        Some(GroupMode::SequenceOneConnection)
    );
}

/// QA-1923: the note's parts never cut, at every dialog width.
#[test]
fn the_mode_note_gives_way_in_whole_parts() {
    let note = GroupMode::AtOnce.note().unwrap_or_default();
    for room in 0..80u16 {
        let rows = super::group::note_rows(note, room);
        assert!(rows.len() <= 2);
        for row in &rows {
            assert!(crate::ui::width(row) <= room, "{room}: {row}");
            assert!(
                row.split(" · ").all(|p| note.split(" · ").any(|q| q == p)),
                "{room}: {row}"
            );
        }
    }
    assert_eq!(super::group::note_rows(note, 200), vec![note.to_owned()]);
}

/// QA-1924: a member the last group cast never reached shows the `Not
/// sent` state alone — no older response under it, nor its status on the
/// rule; picking the older attempt shows it again.
#[tokio::test]
async fn not_sent_stands_alone_over_an_older_response() {
    let mut r = tab_with_response();
    if let Some(id) = r.set.active_id() {
        if let Some(ui) = r.tabs.get_mut(&id) {
            ui.not_sent = Some("{{tok}} not found in POST /xlogin's response".into());
        }
    }
    // Wide enough for the reason on one line beside the tab list.
    let mut app = App::with_state(app_with(r), 200, 60);
    app.lens();
    let screen = app.screen();
    assert!(
        screen.contains("not sent · {{tok}} not found in POST /xlogin's response"),
        "{screen}"
    );
    assert!(
        !screen.contains("HTTP/1.1 200 OK"),
        "stale response: {screen}"
    );
    assert!(!screen.contains("\"alice\"}"), "stale body: {screen}");
    assert!(!screen.contains("200 OK"), "stale status: {screen}");
    insta::assert_snapshot!("recast_group_not_sent_alone_lens_200x60", screen);
    app.act(Action::RecastHistorySelect(Some(0)));
    let screen = app.screen();
    assert!(!screen.contains("not sent ·"), "{screen}");
    assert!(screen.contains("\"alice\"}"), "the attempt again: {screen}");
}

/// A group of /login (captures `csrf`) and /account, whose request reads
/// `extra`; /account shown.
fn reader(extra: &str) -> (Recast, TabId) {
    let mut r = Recast::default();
    let t = Target::new(Scheme::Http, "127.0.0.1", 9000);
    let login = open(&mut r, "/login", "", t.clone());
    let account = open(&mut r, "/account", extra, t);
    let g = match r
        .set
        .new_group(Some("flow"), GroupMode::SequenceOneConnection)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    for id in [login, account] {
        assert!(r.set.add_to_group(g, id).is_ok());
    }
    let csrf = CaptureDef::new("csrf", CaptureWhere::Regex, "csrf=(\\w+)");
    assert!(r.set.set_captures(login, vec![csrf]).is_ok());
    r.set.activate(account);
    r.restore(r.set.clone());
    (r, account)
}

/// The placeholder marks of the shown request: (text, captured).
fn var_marks(app: &App) -> Vec<(String, bool)> {
    let ed = &active_ui(recast(app)).request;
    let bytes = ed.message().as_bytes();
    ed.marks()
        .iter()
        .filter_map(|o| match o.kind {
            crate::editor::OverlayKind::Placeholder { captured } => Some((
                String::from_utf8_lossy(bytes.get(o.span.start..o.span.end).unwrap_or_default())
                    .into_owned(),
                captured,
            )),
            _ => None,
        })
        .collect()
}

/// Puts the shown request's caret on the first `needle` and redraws.
fn caret_on(app: &mut App, account: TabId, needle: &[u8]) {
    let at = active_ui(recast(app))
        .request
        .message()
        .as_bytes()
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or_else(|| panic!("no {needle:?}"));
    if let Some(ui) = recast_mut(app).tabs.get_mut(&account) {
        ui.request.set_cursor(at);
    }
    app.state.dirty = true;
    app.settle();
}

/// Q3 (recast.md §B.4): `{{name}}` in a group member's request is drawn
/// as a mark that never changes bytes; a name no earlier member captures
/// is the `warn` form and the status line says why while the caret is on
/// it. Lens only.
#[test]
fn placeholders_are_highlighted_and_an_uncaptured_one_says_why() {
    let extra = "X-Csrf: {{csrf}}\r\nX-Other: {{ nope }}\r\nX-Open: {{csrf\r\n";
    let (r, account) = reader(extra);
    let mut app = lens_at(r, 120, 40);
    let before = active_ui(recast(&app))
        .request
        .message()
        .as_bytes()
        .to_vec();
    assert_eq!(
        var_marks(&app),
        vec![
            ("{{csrf}}".to_owned(), true),
            ("{{ nope }}".to_owned(), false)
        ],
        "the unterminated one is no placeholder"
    );
    // The non-colour cues: underline both, bold the problem.
    let none = app.styled_at(crate::theme::Depth::None);
    insta::assert_snapshot!("recast_placeholders_120x40_none", none);
    // The caret on `{{ nope }}`: the reason in the status line.
    caret_on(&mut app, account, b"nope");
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default();
    assert!(
        status.contains("no item captures nope") || status.contains("nope: no capture"),
        "{screen}"
    );
    insta::assert_snapshot!("recast_placeholders_120x40", screen);
    // On the captured one: no caveat.
    caret_on(&mut app, account, b"csrf");
    assert!(!app.screen().contains("captures"), "{}", app.screen());
    // Display only: the bytes are what was opened.
    assert_eq!(
        active_ui(recast(&app)).request.message().as_bytes(),
        before.as_slice()
    );
    // Typing a placeholder marks it at once (recomputed per edit).
    app.keys("ctrl+end");
    app.type_text("{{target.host}}");
    assert!(var_marks(&app).contains(&("{{target.host}}".to_owned(), true)));
}

#[test]
fn placeholders_follow_the_mode_and_the_shell() {
    let (mut r, account) = reader("X-Csrf: {{csrf}}\r\n");
    let g = r.set.group_of(account).map(|g| g.id());
    if let Some(g) = g {
        assert!(r.set.set_group_mode(g, GroupMode::AtOnce));
    }
    r.restore(r.set.clone());
    let mut app = lens_at(r, 120, 40);
    assert_eq!(var_marks(&app), vec![("{{csrf}}".to_owned(), false)]);
    caret_on(&mut app, account, b"csrf");
    assert!(
        app.screen().contains("not available at once") || app.screen().contains("csrf: at once"),
        "{}",
        app.screen()
    );
}

#[test]
fn hostile_placeholder_names_are_escaped_and_bounded() {
    let (r, account) = reader("");
    let Some(g) = r.set.group_of(account).cloned() else {
        panic!("no group")
    };
    let mark = |bytes: &[u8]| {
        let request = HttpMessage::request(bytes.to_vec()).typed();
        super::vars::marks_for(&request, g.mode(), g.members(), account)
    };
    // Bidi, controls, markup: escaped, never raw in the status text.
    let m = mark("{{\u{202e}evil}} {{<b>x</b>}} {{a\u{7}b}}".as_bytes());
    assert_eq!(m.len(), 3);
    for v in &m {
        assert!(!v.name.contains('\u{202e}'), "{:?}", v.name);
        for c in v.caveats() {
            assert!(!c.chars().any(char::is_control), "{c:?}");
            assert!(!c.contains('\u{202e}'), "{c:?}");
        }
    }
    // Unterminated braces, nested braces, invalid UTF-8, a brace flood.
    let flood = vec![b'{'; 4096];
    for bytes in [
        &b"{{csrf"[..],
        b"{{",
        b"}}",
        b"{{a{{",
        b"{{\xff}}",
        flood.as_slice(),
    ] {
        assert!(mark(bytes).is_empty(), "{bytes:?}");
    }
    // A name over the interpolation's limit is no placeholder.
    let long = format!("{{{{{}}}}}", "n".repeat(500));
    assert!(mark(long.as_bytes()).is_empty());
    // A long but valid name is cut for display.
    let name = "n".repeat(100);
    let m = mark(format!("{{{{{name}}}}}").as_bytes());
    assert_eq!(m.len(), 1);
    assert!(m[0].name.chars().count() <= 24, "{}", m[0].name);
    // Bounded scan: a request over the cap shows none.
    let big = "{{csrf}}".repeat(super::vars::MAX_SCAN / 8 + 1);
    assert!(mark(big.as_bytes()).is_empty());
}

/// QA-2777: the dialog's controls are tree nodes under the pointer (§9):
/// `[ Done ]` and the Mode field are `HitTarget::Node`s whose gestures are
/// what they did before, and a click on Mode steps the mode.
#[tokio::test]
async fn the_dialogs_controls_are_nodes_under_the_pointer() {
    use crate::action::{DialogButton, DialogPress};
    use crate::hit::HitTarget;
    use hexe_core::tree::{NodeId, NodeKey};
    let mut app = lens_at(mock3(), 120, 40);
    app.keys("ctrl+f5");
    let dialog = NodeId::root(&NodeKey::slot("root"))
        .child(&NodeKey::slot("recast"))
        .child(&NodeKey::slot("group-dialog"));
    let done = dialog
        .child(&NodeKey::slot("buttons"))
        .child(&NodeKey::slot("done"));
    let (x, y) = app.find_text("[ Done ]");
    assert_eq!(app.hits().node_at(x + 1, y), Some(done));
    assert_eq!(
        app.hits().hit(x + 1, y),
        Some(&HitTarget::ReleaseButton(Box::new(Action::RecastGroup(
            GroupCmd::Press(DialogPress::Button(DialogButton::Done))
        ))))
    );
    let mode = dialog.child(&NodeKey::slot("mode"));
    let (x, y) = app.find_text("Mode        ");
    assert_eq!(app.hits().node_at(x, y), Some(mode));
    let before = match &recast(&app).group_dialog {
        Some(super::group::GroupDialog::Edit(e)) => e.mode,
        other => panic!("{other:?}"),
    };
    app.click(x + 2, y);
    match &recast(&app).group_dialog {
        Some(super::group::GroupDialog::Edit(e)) => assert_ne!(e.mode, before),
        other => panic!("{other:?}"),
    }
}

/// CRASHSCREEN-1: `Cast group?` says what the yes covers, so a long host
/// keeps its owner (its last labels) in the list.
#[tokio::test]
async fn the_cast_group_confirm_keeps_the_owner_of_a_long_host() {
    let mut r = Recast::default();
    let far = Target::new(
        Scheme::Http,
        "accounts.trusted.example.session-7f3a9c2e41b8d605.login.evil.test",
        80,
    );
    let a = open(&mut r, "/a", "", target(9000));
    let b = open(&mut r, "/b", "", far);
    let g = match r
        .set
        .new_group(None, GroupMode::SequenceSeparateConnections)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    assert!(r.set.add_to_group(g, a).is_ok());
    assert!(r.set.add_to_group(g, b).is_ok());
    let rule = match hexe_core::scope::ScopeRule::host("127.0.0.1") {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    r.test_scope = Some(hexe_core::scope::Scope::new().include(rule));
    r.engine = Some(RecastEngine::new(client()));
    r.set.activate(a);
    let mut c = cx();
    r.handle(&Action::RecastGroup(GroupCmd::Cast), &mut c);
    let asked = c.take_requests().into_iter().find_map(|q| match q {
        AppRequest::Confirm(d) => Some(d),
        _ => None,
    });
    let Some(d) = asked else {
        panic!("no confirm");
    };
    assert_eq!(d.message[0], "1 of 2 items is out of scope:");
    let mut app = App::sized(120, 40);
    app.request(AppRequest::Confirm(d));
    let screen = app.screen();
    assert!(screen.contains("evil.test"), "{screen}");
}

/// CRASHSCREEN-1: the list says every member the yes covers: four are
/// named, the rest counted, and what a no does stays under them.
#[tokio::test]
async fn the_cast_group_confirm_accounts_for_every_member() {
    let mut r = Recast::default();
    let g = match r
        .set
        .new_group(None, GroupMode::SequenceSeparateConnections)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    for path in ["/a", "/b", "/c", "/d", "/e"] {
        let id = open(&mut r, path, "", target(9000));
        assert!(r.set.add_to_group(g, id).is_ok());
    }
    let rule = match hexe_core::scope::ScopeRule::host("10.9.9.9") {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    r.test_scope = Some(hexe_core::scope::Scope::new().include(rule));
    r.engine = Some(RecastEngine::new(client()));
    let mut c = cx();
    r.handle(&Action::RecastGroup(GroupCmd::Cast), &mut c);
    let asked = c.take_requests().into_iter().find_map(|q| match q {
        AppRequest::Confirm(d) => Some(d),
        _ => None,
    });
    let Some(d) = asked else {
        panic!("no confirm");
    };
    assert_eq!(
        d.message,
        [
            "5 of 5 items are out of scope:",
            "  http://127.0.0.1:9000/a",
            "  http://127.0.0.1:9000/b",
            "  http://127.0.0.1:9000/c",
            "  http://127.0.0.1:9000/d",
            "  and 1 more",
            "Nothing is sent unless you cast anyway; only these, as shown.",
        ]
    );
}

/// PLAYTESTFIX-2: a group cast sends the value still in its Cast Settings
/// field, as a single cast does.
#[tokio::test]
async fn a_group_cast_sends_the_value_still_in_its_field() {
    let mut rig = RealEngine::start().await;
    let (addr, _) = crate::testkit::counting_origin().await;
    let mut r = Recast::default();
    let t = target(addr.port());
    let first = open(&mut r, "/login", "", t.clone());
    let shown = open(&mut r, "/search?q=old", "", t);
    let g = r
        .set
        .new_group(Some("two"), GroupMode::SequenceOneConnection)
        .unwrap();
    for id in [first, shown] {
        assert!(r.set.add_to_group(g, id).is_ok());
    }
    let mut app = lens_at(r, 160, 45);
    app.attach(&rig);
    app.act(Action::CastSettings(crate::action::CastSettingsCmd::Toggle));
    app.act(Action::CastSettings(
        crate::action::CastSettingsCmd::ViewRequest,
    ));
    app.act(Action::CastSettings(
        crate::action::CastSettingsCmd::EditValue,
    ));
    assert!(
        recast(&app).settings.value_edit().is_some(),
        "{}",
        app.screen()
    );
    app.type_text("new");
    app.act(Action::RecastGroup(GroupCmd::Cast));
    let cast = |app: &App| {
        recast(app)
            .set
            .tabs()
            .iter()
            .all(|t| t.history().len() == 1)
    };
    for _ in 0..crate::testkit::engine::polls(50) {
        if cast(&app) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    assert!(cast(&app), "an attempt per member");
    let sent = &recast(&app).set.tab(shown).unwrap().history()[0].request;
    assert!(sent.as_bytes().starts_with(b"GET /search?q=new "));
    rig.engine.shutdown(Duration::from_secs(3)).await;
}
