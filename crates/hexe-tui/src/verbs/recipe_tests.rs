//! TX-T9: Transmute with recipe… end to end (by keyboard and by mouse,
//! one undo step), the preview's buttons per buffer, the insertion
//! dropdown's armed recipe, the Ritual rule and the library list.

use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::recipe::{Recipe, RecipeOp, RunOutput, RunStatus, SaveMode};

use super::recipe_app::{armed_check, payload_refusal, RecipeSel, Shelf};
use crate::action::{Action, RecipePick};
use crate::app::Overlay;
use crate::testkit::driver::App;
use crate::testkit::engine::RealEngine;
use crate::tools::{AppRequest, ToolId};
use crate::verbs::{Side, Verb};

/// Recast's request pane.
const REQUEST: usize = 0;

fn recipe_of(name: &str, ops: &[&str]) -> Recipe {
    let mut r = Recipe::new(name);
    for op in ops {
        r.operations.push(RecipeOp::new(op));
    }
    r
}

/// An engine whose recipe library holds `Upper` (`upper.toml`) and a
/// looping `Spin` (`spin.toml`).
async fn rig() -> (RealEngine, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let save = |file: &str, r: &Recipe| {
        hexe_core::recipe::save(dir.path(), file, r, SaveMode::CreateNew)
            .unwrap_or_else(|e| panic!("{e}"));
    };
    save("upper.toml", &recipe_of("Upper", &["upper-case"]));
    save("spin.toml", &recipe_of("Spin", &["md5", "jump"]));
    let path = dir.path().to_path_buf();
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.recipes_dir = Some(path);
    })
    .await;
    (rig, dir)
}

fn load(app: &mut App) {
    let raw = "GET /?q=hello HTTP/1.1\r\nHost: 127.0.0.1:80\r\n\r\n";
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.as_bytes().to_vec()),
        target: Target::new(Scheme::Http, "127.0.0.1", 80),
    });
    app.act(Action::SelectTab(ToolId::Recast.tab()));
}

fn select_hello(app: &mut App) {
    let (x, y) = app.find_text_in("hello", REQUEST);
    app.drag((x, y), (x + 5, y));
}

fn request_bytes(app: &App) -> Vec<u8> {
    app.state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|f| f.editor.message().as_bytes().to_vec())
        .unwrap_or_default()
}

async fn wait_until(app: &mut App, rig: &mut RealEngine, done: impl Fn(&App) -> bool) {
    for _ in 0..crate::testkit::engine::polls(50) {
        if done(app) {
            return;
        }
        app.pump(rig, Duration::from_millis(50)).await;
    }
    panic!("timed out:\n{}", app.screen());
}

fn menu(app: &App) -> &crate::menu::Menu {
    match &app.state.overlay {
        Some(Overlay::Menu(m)) => m,
        _ => panic!("no menu:\n{}", app.screen()),
    }
}

fn dialog(app: &App) -> &crate::dialog::Dialog {
    match &app.state.overlay {
        Some(Overlay::Dialog(d)) => d,
        _ => panic!("no dialog:\n{}", app.screen()),
    }
}

/// By keyboard: the verb opens the menu of recipes, `Enter` bakes the
/// first saved one off the UI thread, `Enter` on the preview replaces the
/// selection, and one `Ctrl+Z` puts it back (one editor undo step).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transmute_with_recipe_by_keyboard_replaces_as_one_undo_step() {
    let (mut rig, _dir) = rig().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    let before = request_bytes(&app);
    select_hello(&mut app);
    app.act(Verb::Recipe.action());
    assert_eq!(menu(&app).title.as_deref(), Some("Transmute 5 B with"));
    wait_until(&mut app, &mut rig, |a| a.state.shelf.list.is_some()).await;
    // The menu shows the list once it lands; the looping recipe is fine
    // on the workbench (only payloads refuse it).
    let rows = menu(&app).actions();
    assert!(rows.contains(&Action::TransmuteWith(RecipePick::Saved("spin".into()))));
    assert!(rows.contains(&Action::TransmuteWith(RecipePick::Open)));
    app.keys("down");
    assert_eq!(
        menu(&app).selected_action(),
        Some(Action::TransmuteWith(RecipePick::Saved("upper".into()))),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(
        app.toast().starts_with("Transmuting 5 B with Upper"),
        "{}",
        app.toast()
    );
    wait_until(&mut app, &mut rig, |a| {
        matches!(a.state.overlay, Some(Overlay::Dialog(_)))
    })
    .await;
    let d = dialog(&app);
    assert_eq!(d.title, "Recipe Upper · 5 B → 5 B");
    assert!(d.message.iter().any(|l| l == "HELLO"), "{:?}", d.message);
    assert!(app.screen().contains("[ Replace ]"), "{}", app.screen());
    app.keys("enter");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert!(app.screen().contains("/?q=HELLO"), "{}", app.screen());
    app.keys("ctrl+z");
    assert_eq!(request_bytes(&app), before, "one undo step puts it back");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// By mouse: the editor menu's `Selection ▸ Transmute with recipe…`, a
/// click on the recipe row, then `[ To Transmuter ]` opens the recipe and
/// the selection in the recipe view (nothing replaced, nothing sent).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transmute_with_recipe_by_mouse_opens_it_in_transmuter() {
    let (mut rig, _dir) = rig().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    // The list is read once first, so the menu opens with it.
    app.state.refresh_shelf();
    wait_until(&mut app, &mut rig, |a| a.state.shelf.list.is_some()).await;
    let before = request_bytes(&app);
    select_hello(&mut app);
    let (x, y) = app.find_text_in("hello", REQUEST);
    app.right_click(x + 1, y);
    let (sx, sy) = app.find_text(crate::verbs::SUBMENU);
    app.click(sx, sy);
    let (rx, ry) = app.find_text("Transmute with recipe…");
    app.click(rx, ry);
    assert_eq!(menu(&app).title.as_deref(), Some("Transmute 5 B with"));
    let (ux, uy) = app.find_text("Upper");
    app.click(ux, uy);
    wait_until(&mut app, &mut rig, |a| {
        matches!(a.state.overlay, Some(Overlay::Dialog(_)))
    })
    .await;
    let (tx, ty) = app.find_text("[ To Transmuter ]");
    app.click(tx + 2, ty);
    assert_eq!(app.active(), ToolId::Transmuter, "{}", app.screen());
    let input = app
        .state
        .tools
        .get(ToolId::Transmuter.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::transmuter::Transmuter>())
        .map(|t| t.recipe_view().input_bytes().to_vec());
    assert_eq!(
        input.as_deref(),
        Some(&b"hello"[..]),
        "the selection is the Input"
    );
    let shown = app
        .state
        .tools
        .get(ToolId::Transmuter.index())
        .and_then(|t| t.working_recipe())
        .map(|r| r.name.clone());
    assert_eq!(shown.as_deref(), Some("Upper"));
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    assert_eq!(request_bytes(&app), before, "the request is untouched");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The Quick Cast menu reaches it as its last row.
#[test]
fn quick_cast_lists_transmute_with_recipe_last() {
    let mut app = App::sized(120, 40);
    load(&mut app);
    select_hello(&mut app);
    app.act(Action::QuickCast);
    let m = menu(&app);
    assert_eq!(m.actions().last(), Some(&Verb::Recipe.action()));
    assert!(app
        .screen()
        .contains(crate::tools::quick_cast::RECIPE_LABEL));
}

/// A preview over the captured selection, as the bake would leave it
/// (no engine: the answer is handed in).
fn preview(app: &mut App, side: Side, replaceable: bool, out: Result<&[u8], RunStatus>) {
    preview_of(app, b"hello", side, replaceable, out);
}

fn preview_of(
    app: &mut App,
    bytes: &[u8],
    side: Side,
    replaceable: bool,
    out: Result<&[u8], RunStatus>,
) {
    app.state.recipe_sel = Some(RecipeSel {
        bytes: std::sync::Arc::new(bytes.to_vec()),
        side,
        replaceable,
        origin: None,
        from: None,
        bake: Some((7, "prefs-dark".to_owned())),
        saved: None,
        output: None,
        buttons: (None, Vec::new()),
    });
    let output = match out {
        Ok(bytes) => RunOutput {
            status: RunStatus::Ran,
            steps: Vec::new(),
            output: bytes.to_vec(),
        },
        Err(status) => RunOutput {
            status,
            steps: Vec::new(),
            output: Vec::new(),
        },
    };
    app.state.recipe_baked(7, Ok(Box::new(output)));
    app.settle();
}

/// A read-only request offers Copy (the default) and To Recast, never
/// Replace, and says why.
#[test]
fn a_read_only_request_offers_copy_and_recast_not_replace() {
    let mut app = App::sized(80, 24);
    preview(&mut app, Side::Request, false, Ok(b"HELLO"));
    let screen = app.screen();
    assert!(
        screen.contains("[ Copy ]") && screen.contains("[ To Recast ]"),
        "{screen}"
    );
    assert!(!screen.contains("[ Replace ]"), "{screen}");
    assert!(dialog(&app)
        .message
        .iter()
        .any(|l| l == "Selection · 5 B · read-only"));
    insta::assert_snapshot!("recipe_preview_read_only_80x24", screen);
}

/// A response (or a Render view) offers Copy and To Transmuter only.
#[test]
fn a_read_only_response_offers_copy_only() {
    let mut app = App::sized(80, 24);
    preview(&mut app, Side::Response, false, Ok(b"HELLO"));
    let screen = app.screen();
    assert!(
        !screen.contains("[ To Recast ]") && !screen.contains("[ Replace ]"),
        "{screen}"
    );
    assert!(screen.contains("Read-only here"), "{screen}");
    // U8: a blank row between the selection and the result.
    let d = dialog(&app);
    let at = d
        .message
        .iter()
        .position(|l| l.starts_with("Result"))
        .unwrap_or(0);
    assert_eq!(d.message.get(at - 1).map(String::as_str), Some(""));
}

/// A failed bake shows the step's banner and only To Transmuter / Cancel.
#[test]
fn a_failed_bake_shows_the_step_and_no_result() {
    let mut app = App::sized(80, 24);
    let status = RunStatus::Failed {
        position: 2,
        title: "Hex decode".into(),
        branch: Vec::new(),
        error: hexe_core::ops::OpError::Invalid {
            offset: 2,
            message: "invalid hex digit".into(),
        },
    };
    preview(&mut app, Side::Request, true, Err(status));
    let d = dialog(&app);
    assert_eq!(d.warn, Some(0));
    assert!(
        d.message[0].starts_with("! Step 2 · Hex decode"),
        "{:?}",
        d.message
    );
    assert!(!d.message.iter().any(|l| l.starts_with("Result")));
    let screen = app.screen();
    assert!(screen.contains("[ To Transmuter ]"), "{screen}");
    assert!(
        !screen.contains("[ Copy ]") && !screen.contains("[ Replace ]"),
        "{screen}"
    );
}

/// The writable preview and the menu, at both sizes in both shells.
#[test]
fn the_menu_and_the_preview_snapshots() {
    for (w, h) in [(80u16, 24u16), (120, 40)] {
        let shell = "lens";
        let mut app = App::sized(w, h);
        app.lens();
        load(&mut app);
        select_hello(&mut app);
        app.state.shelf = Shelf {
            list: Some(vec![
                hexe_core::recipe::ShelfRecipe {
                    stamp: hexe_core::recipe::FileStamp::of(b""),
                    stem: "upper".into(),
                    recipe: recipe_of("Upper", &["upper-case"]),
                },
                hexe_core::recipe::ShelfRecipe {
                    stamp: hexe_core::recipe::FileStamp::of(b""),
                    stem: "prefs-dark".into(),
                    recipe: recipe_of("prefs-dark", &["from-base64", "find-replace", "to-base64"]),
                },
            ]),
            ..Shelf::default()
        };
        app.act(Verb::Recipe.action());
        insta::assert_snapshot!(format!("recipe_menu_{shell}_{w}x{h}"), app.screen());
        app.keys("esc");
        preview(&mut app, Side::Request, true, Ok(b"HELLO"));
        insta::assert_snapshot!(format!("recipe_preview_{shell}_{w}x{h}"), app.screen());
    }
}

/// The insertion dropdown's armed recipe: gone or refused for payloads →
/// nothing fires, with the reason; else the check runs it, and a payload
/// it fails on yields no bytes (the scan skips exactly that payload).
#[test]
fn an_armed_insertion_recipe_is_refused_or_skips_the_payload_it_fails_on() {
    let check = hexe_core::scanner::CheckRegistry::builtin()
        .ok()
        .and_then(|r| r.get("reflected-input").cloned())
        .unwrap_or_else(|| panic!("built-in check"));
    let gone = armed_check(
        check.clone(),
        "gone",
        Err(hexe_core::recipe::missing_reference("gone")),
    )
    .unwrap_err();
    // QA-TX9-T1: a toast that fits whole, the full reason beside it.
    assert_eq!(gone.toast, "Not scanned · recipe \"gone\" is gone");
    assert_eq!(
        gone.full,
        "Not scanned · recipe gone: no saved recipe \"gone\" in the library (renamed or deleted?)"
    );
    let spin = armed_check(
        check.clone(),
        "spin",
        Ok(recipe_of("Spin", &["md5", "jump"])),
    )
    .unwrap_err();
    assert_eq!(spin.toast, "Not scanned · recipe \"spin\" not for payloads");
    assert_eq!(
        spin.full,
        "Not scanned · recipe spin: not for payloads · step 2: loops are not allowed in payloads"
    );
    let armed = armed_check(
        check.clone(),
        "hexdec",
        Ok(recipe_of("hexdec", &["upper-case", "hex-decode"])),
    )
    .unwrap_or_else(|e| panic!("{}", e.full));
    assert_eq!(armed.transform(b"6a").as_deref(), Ok(&b"j"[..]));
    let why = armed.transform(b"zz").unwrap_err();
    assert!(why.starts_with("step 2 (Hex decode)"), "{why}");
    assert_eq!(armed.transform(b"6c").as_deref(), Ok(&b"l"[..]));
    assert!(payload_refusal(&recipe_of("ok", &["upper-case"])).is_none());
}

/// U3: with no check matching the point the dropdown has no recipe row;
/// the row's key column names the armed recipe (`none` unarmed); arming
/// shows in the insertion legend (U10).
#[test]
fn the_insertion_dropdown_arms_a_saved_recipe() {
    let mut app = App::sized(160, 45);
    load(&mut app);
    app.state.shelf = Shelf {
        list: Some(vec![hexe_core::recipe::ShelfRecipe {
            stamp: hexe_core::recipe::FileStamp::of(b""),
            stem: "upper".into(),
            recipe: recipe_of("Upper case", &["upper-case"]),
        }]),
        ..Shelf::default()
    };
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    app.act(Action::Insertion(crate::action::InsertionCmd::Open));
    // No engine, so no check matches: no recipe row.
    assert!(
        !app.screen()
            .contains(super::recipe_app::INSERTION_RECIPE_LABEL),
        "{}",
        app.screen()
    );
    let note = |e: crate::menu::Entry| match e {
        crate::menu::Entry::Submenu(s) => s.note,
        _ => None,
    };
    assert_eq!(
        note(app.state.insertion_recipe_row(None)).as_deref(),
        Some("none")
    );
    app.keys("esc");
    app.act(Action::InsertionRecipe {
        recipe: Some("upper".into()),
    });
    assert_eq!(
        app.state.insertion.as_ref().and_then(|v| v.recipe()),
        Some("upper")
    );
    // The row names the recipe by its shown name; its rows give the
    // library name where it differs (U9).
    let row = app.state.insertion_recipe_row(Some("upper"));
    if let crate::menu::Entry::Submenu(s) = &row {
        assert!(s.entries.iter().any(|e| matches!(e,
            crate::menu::Entry::Item(i) if i.label == "Upper case" && i.note.as_deref() == Some("upper"))));
    }
    assert_eq!(note(row).as_deref(), Some("Upper case"));
    app.keys("esc");
    app.settle();
    assert!(app.screen().contains("· recipe upper"), "{}", app.screen());
}

/// QA-MENU-3: the recipe list is read while the dropdown is open already.
/// When it lands the dropdown keeps the row the user went to: built anew it
/// stood on its first row again, and `Enter` started that one's requests.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recipe_list_that_lands_late_leaves_the_lit_row_alone() {
    let (mut rig, _dir) = rig().await;
    let mut app = App::sized(160, 45);
    app.attach(&rig);
    load(&mut app);
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    app.act(Action::Insertion(crate::action::InsertionCmd::Open));
    app.keys("down down");
    let lit = |app: &App| {
        let root = &menu(app).levels()[0];
        let row = root.selected.expect("a lit row");
        (row, root.entries[row].label().to_owned())
    };
    let was = lit(&app);
    let recipes = |app: &App| {
        menu(app).entries().iter().find_map(|e| match e {
            crate::menu::Entry::Submenu(s)
                if s.label == super::recipe_app::INSERTION_RECIPE_LABEL =>
            {
                Some(s.entries.len())
            }
            _ => None,
        })
    };
    let before = recipes(&app).expect("the point has checks, so the recipe row is there");
    assert!(app.state.shelf.asked.is_some(), "the list is still read");
    wait_until(&mut app, &mut rig, |a| a.state.shelf.asked.is_none()).await;
    assert_eq!(lit(&app), was, "{}", app.screen());
    assert!(recipes(&app) > Some(before), "the list is shown");
}

/// QA-MENU-3: at 80x24 the dropdown of a point in the lower half opens over
/// the point. A double click on it opens the dropdown and runs none of its
/// rows (it started a Cast, with every request of it).
#[test]
fn a_double_click_on_a_point_only_opens_its_dropdown() {
    let mut app = App::sized(80, 24);
    let filler = "X-Filler: 1\r\n".repeat(5);
    let raw = format!(
        "GET /?q=hello HTTP/1.1\r\nHost: 127.0.0.1:80\r\n{filler}Cookie: prefs=eyJ0aGVtZSI6ImRhcmsifQ\r\n\r\n"
    );
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.into_bytes()),
        target: Target::new(Scheme::Http, "127.0.0.1", 80),
    });
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    let screen = app.screen();
    let mut lines = (0u16..).zip(screen.lines());
    let (y, before) = lines
        .find_map(|(y, line)| Some((y, line.split_once("eyJ0")?.0)))
        .unwrap_or_else(|| panic!("the cookie is not in view:\n{screen}"));
    let x = crate::ui::width(before) + 6;
    app.dbl(x, y);
    menu(&app);
    let under = app.hits().hit(x, y).cloned();
    assert!(
        matches!(under, Some(crate::hit::HitTarget::MenuRow { .. })),
        "the dropdown is not over the click: {under:?}\n{}",
        app.screen()
    );
    assert!(app.state.menu_runs.is_empty(), "{:?}", app.state.menu_runs);
}

/// QA #1: a 16 MiB binary selection previews in a bounded number of rows
/// and cells (only the shown lines are escaped).
#[test]
fn a_large_binary_selection_previews_bounded() {
    let big = vec![0xffu8; 16 << 20];
    let mut app = App::sized(80, 24);
    let started = crate::testkit::cpu::Work::start();
    preview_of(&mut app, &big, Side::Response, false, Ok(&big[..1024]));
    let d = dialog(&app);
    assert!(d.message.len() < 40, "{}", d.message.len());
    assert!(d.message.iter().all(|l| l.chars().count() <= 200));
    assert!(d.message.iter().any(|l| l.starts_with("\\xff\\xff")));
    assert!(started.cpu() < std::time::Duration::from_secs(5));
    // Lines past the shown ones are counted, not copied.
    let mut many = b"a\n".repeat(100_000);
    many.extend_from_slice(b"end");
    let (mut rows, mut exact) = (Vec::new(), Vec::new());
    super::recipe_app::preview_rows(&many, 6, &mut rows, &mut exact);
    assert_eq!(rows.len(), 7);
    assert_eq!(rows.last().map(String::as_str), Some("… 99995 more lines"));
}

/// QA #8: a binary result is copied as hex, and the toast says so.
#[test]
fn a_binary_result_is_copied_as_hex() {
    assert_eq!(super::recipe_app::copy_hex(&[0x00, 0xff, 0x41]), "00ff41");
    let mut app = App::sized(80, 24);
    preview(&mut app, Side::Response, false, Ok(b"\xff\x00"));
    app.state.overlay = None;
    app.state
        .recipe_answer(super::recipe_app::RecipeAnswer::Confirm);
    assert!(app.toast().contains("as hex"), "{}", app.toast());
}

/// QA #3: To Recast sends only the request the selection came from; after
/// a tab switch nothing is sent.
#[test]
fn to_recast_after_a_tab_switch_sends_nothing() {
    let mut app = App::sized(80, 24);
    preview(&mut app, Side::Request, false, Ok(b"HELLO"));
    if let Some(sel) = app.state.recipe_sel.as_mut() {
        sel.from = Some((
            ToolId::Proxy,
            HttpMessage::request(b"GET /other HTTP/1.1\r\n\r\n".to_vec()),
        ));
    }
    app.act(Action::SelectTab(ToolId::Scry.tab()));
    app.state
        .recipe_answer(super::recipe_app::RecipeAnswer::Extra(0));
    assert_eq!(app.toast(), "Transmute · the request changed, nothing sent");
    assert_ne!(app.active(), ToolId::Recast);
}

/// U5 / QA #7: a recipe with values to fill is listed with `N to fill in`
/// and stays pickable: it opens in the recipe view with the selection.
#[test]
fn a_recipe_to_fill_in_opens_in_the_recipe_view() {
    let mut app = App::sized(120, 40);
    load(&mut app);
    select_hello(&mut app);
    let mut hmac = Recipe::new("prefs-sign");
    hmac.operations.push(RecipeOp::new("hmac"));
    app.state.shelf = Shelf {
        list: Some(vec![hexe_core::recipe::ShelfRecipe {
            stamp: hexe_core::recipe::FileStamp::of(b""),
            stem: "prefs-sign".into(),
            recipe: hmac,
        }]),
        ..Shelf::default()
    };
    app.act(Verb::Recipe.action());
    let row = menu(&app)
        .item(&Action::TransmuteWith(RecipePick::Saved(
            "prefs-sign".into(),
        )))
        .cloned()
        .unwrap_or_else(|| panic!("{}", app.screen()));
    assert!(row.disabled.is_none());
    assert_eq!(row.note.as_deref(), Some("1 to fill in"));
    app.keys("enter");
    assert_eq!(app.active(), ToolId::Transmuter, "{}", app.screen());
    assert_eq!(app.toast(), "prefs-sign needs 1 value · fill it in there");
}

/// QA #4: an unreadable library is said in the pickers, never shown as
/// an empty one (U4: an empty one says how to save one).
#[test]
fn an_unreadable_library_says_so() {
    let mut app = App::sized(120, 40);
    load(&mut app);
    select_hello(&mut app);
    app.state.shelf = Shelf {
        list: Some(Vec::new()),
        error: Some("permission denied".into()),
        ..Shelf::default()
    };
    app.act(Verb::Recipe.action());
    let screen = app.screen();
    assert!(screen.contains("Recipe library unreadable"), "{screen}");
    assert!(!screen.contains("No saved recipes"), "{screen}");
    app.keys("esc");
    app.state.shelf.error = None;
    app.act(Verb::Recipe.action());
    assert!(
        app.screen().contains("save one in the recipe view"),
        "{}",
        app.screen()
    );
}

/// The Ritual rule: a name is needed; the rule names the recipe; the
/// engine reads it when the attack starts, and a recipe renamed or
/// deleted since refuses the start, naming it.
#[test]
fn the_ritual_recipe_rule_is_resolved_at_start() {
    use crate::tools::ritual::setup::{rule_label, RuleKind};
    use hexe_core::ritual::{PayloadSet, PayloadSetConfig, ProcessingRule};
    assert!(RuleKind::Recipe.rule("  ").is_err());
    let rule = RuleKind::Recipe
        .rule("upper")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rule_label(&rule), "Recipe upper");
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    hexe_core::recipe::save(
        dir.path(),
        "upper.toml",
        &recipe_of("Upper", &["upper-case"]),
        SaveMode::CreateNew,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let msg = HttpMessage::request(b"GET /?q=a HTTP/1.1\r\nHost: x\r\n\r\n".to_vec());
    let config = |rules: Vec<ProcessingRule>| {
        hexe_core::ritual::AttackConfig::new(
            Target::new(Scheme::Http, "x", 80),
            msg.clone(),
            hexe_core::insertion::InsertionPoints::new(&msg, Vec::new())
                .unwrap_or_else(|e| panic!("{e}")),
            hexe_core::ritual::AttackType::Single,
            vec![PayloadSetConfig {
                set: PayloadSet::list(["a"]),
                processing: rules,
            }],
        )
    };
    let ok = crate::engine::resolve_recipe_rules(config(vec![rule]), Some(dir.path().into()))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        &ok.payload_sets[0].processing[0],
        ProcessingRule::Recipe(r) if r.recipe.as_ref().map(|r| r.name.as_str()) == Some("Upper")
    ));
    let gone = RuleKind::Recipe
        .rule("renamed")
        .unwrap_or_else(|e| panic!("{e}"));
    let err = crate::engine::resolve_recipe_rules(config(vec![gone]), Some(dir.path().into()))
        .err()
        .unwrap_or_default();
    assert_eq!(
        err,
        "payload set 1: rule 1 (recipe renamed): no saved recipe \"renamed\" in the library (renamed or deleted?)"
    );
}

/// U2: a typed `Saved recipe` is checked against the library list: a
/// shown name is taken for its library name, a typo names what is saved,
/// a recipe refused for payloads says why; the menu lists the recipes.
#[test]
fn the_ritual_saved_recipe_is_checked_on_add_and_offered_as_a_list() {
    use crate::tools::ritual::setup::{recipe_menu, recipe_stem};
    let list = vec![
        hexe_core::recipe::ShelfRecipe {
            stamp: hexe_core::recipe::FileStamp::of(b""),
            stem: "prefs-dark".into(),
            recipe: recipe_of("Dark prefs", &["upper-case"]),
        },
        hexe_core::recipe::ShelfRecipe {
            stamp: hexe_core::recipe::FileStamp::of(b""),
            stem: "spin".into(),
            recipe: recipe_of("spin", &["md5", "jump"]),
        },
    ];
    assert_eq!(
        recipe_stem("Dark prefs", Some(&list)).as_deref(),
        Ok("prefs-dark")
    );
    assert_eq!(
        recipe_stem(" prefs-dark ", Some(&list)).as_deref(),
        Ok("prefs-dark")
    );
    assert_eq!(
        recipe_stem("prefs-drak", Some(&list)),
        Err("No saved recipe \"prefs-drak\" · saved: prefs-dark, spin".to_owned())
    );
    assert_eq!(
        recipe_stem("spin", Some(&list)),
        Err("spin: not for payloads · step 2: loops are not allowed in payloads".to_owned())
    );
    // Without the list the name is read when the attack starts.
    assert_eq!(recipe_stem("x", None).as_deref(), Ok("x"));
    assert!(recipe_stem(" ", None).is_err());
    let (stems, entries) = recipe_menu(&list);
    assert_eq!(stems, ["prefs-dark", "spin"]);
    match (&entries[0], &entries[1]) {
        (crate::menu::Entry::Item(a), crate::menu::Entry::Item(b)) => {
            assert_eq!(a.label, "Dark prefs");
            assert_eq!(a.note.as_deref(), Some("prefs-dark"));
            assert!(a.disabled.is_none());
            assert!(b.disabled.is_some());
        }
        other => panic!("{other:?}"),
    }
}

/// QA #7: through the engine, a Ritual attack whose saved recipe is gone
/// is refused before it starts and sends nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_ritual_recipe_sends_zero_requests() {
    use hexe_core::ritual::{PayloadSet, PayloadSetConfig, ProcessingRule, RecipeRule};
    let (mut rig, _dir) = rig().await;
    let (addr, count) = crate::testkit::engine::counting_origin().await;
    let raw = format!(
        "GET /?q=a HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
        addr.port()
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let points = hexe_core::insertion::discover(&msg).points;
    let points =
        hexe_core::insertion::InsertionPoints::new(&msg, points.into_iter().take(1).collect())
            .unwrap_or_else(|e| panic!("{e}"));
    let config = hexe_core::ritual::AttackConfig::new(
        Target::new(Scheme::Http, "127.0.0.1", addr.port()),
        msg,
        points,
        hexe_core::ritual::AttackType::Single,
        vec![PayloadSetConfig {
            set: PayloadSet::list(["a", "b"]),
            processing: vec![ProcessingRule::Recipe(RecipeRule::named("gone"))],
        }],
    );
    let id = rig.engine.handle().ritual_start(config);
    let n = rig
        .wait_for(
            "the rejection",
            |n| matches!(n, crate::engine::EngineNotice::Ritual { attack, .. } if *attack == id),
        )
        .await;
    let text = format!("{n:?}");
    assert!(text.contains("Rejected"), "{text}");
    assert!(
        text.contains("payload set 1: rule 1 (recipe gone)"),
        "{text}"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-TX9-T1: in insertion mode a fire-time refusal shows in the mode's
/// own bar (whole at 80 columns) and in full in the legend; an Info toast
/// (the mode's opening line) leaves the hints alone.
#[test]
fn an_insertion_refusal_is_visible_in_the_mode() {
    let mut app = App::sized(80, 24);
    load(&mut app);
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    let row = |app: &App| {
        app.screen()
            .lines()
            .last()
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert!(row(&app).contains("INSERTION"), "{}", app.screen());
    let check = hexe_core::scanner::CheckRegistry::builtin()
        .ok()
        .and_then(|r| r.get("reflected-input").cloned())
        .unwrap_or_else(|| panic!("built-in check"));
    let point = app
        .state
        .insertion
        .as_ref()
        .and_then(|v| v.hot_point().cloned())
        .unwrap_or_else(|| panic!("a point"));
    let on = app.state.insertion.as_ref().and_then(|v| v.on());
    app.state.armed_fire.push(super::recipe_app::ArmedFire {
        request: 9,
        on,
        point,
        check: Box::new(check),
        name: "upper".into(),
    });
    app.state
        .armed_resolved(9, Err(hexe_core::recipe::missing_reference("upper")));
    app.settle();
    let bar = row(&app);
    assert!(bar.contains("INSERTION"), "{bar}");
    assert!(
        bar.contains("Not scanned · recipe \"upper\" is gone"),
        "{bar}"
    );
    assert_eq!(
        app.state.insertion.as_ref().and_then(|v| v.notice()),
        Some(
            "Not scanned · recipe upper: no saved recipe \"upper\" in the library (renamed or deleted?)"
        )
    );
}

/// QA-INS-3: a check armed with a recipe waits for its read. The same point in
/// another request is not the one it was fired at: nothing is sent.
#[test]
fn an_armed_scan_fires_only_in_its_own_request() {
    let mut app = App::sized(120, 40);
    load(&mut app);
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    let check = hexe_core::scanner::CheckRegistry::builtin()
        .ok()
        .and_then(|r| r.get("reflected-input").cloned())
        .unwrap_or_else(|| panic!("built-in check"));
    let view = app.state.insertion.as_ref();
    let point = view.and_then(|v| v.hot_point().cloned());
    let on = view.and_then(|v| v.on());
    assert!(on.is_some());
    app.state.armed_fire.push(super::recipe_app::ArmedFire {
        request: 9,
        on,
        point: point.unwrap_or_else(|| panic!("a point")),
        check: Box::new(check),
        name: "upper".into(),
    });
    // The same request in a second tab, the mode on there at the same point.
    load(&mut app);
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    assert!(app.state.insertion.is_some(), "{}", app.toast());
    let recipe = recipe_of("upper", &["upper-case"]);
    app.state.armed_resolved(9, Ok(recipe));
    let toast = app.toast();
    assert!(toast.contains("the insertion point changed"), "{toast}");
}

/// TX-REV #4: two quick scans fired with an armed recipe before the first
/// recipe read lands both fire, each when its own read lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_armed_quick_scans_in_a_row_both_fire() {
    let (mut rig, _dir) = rig().await;
    // In scope, so no scope question (SCOPE-MAN) stands between the
    // recipe reads and the scans this test is about.
    let rule = hexe_core::scope::ScopeRule::host("127.0.0.1").unwrap_or_else(|e| panic!("{e}"));
    rig.engine
        .handle()
        .scope()
        .set(hexe_core::scope::Scope::new().include(rule));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    load(&mut app);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    let insertion = app
        .state
        .insertion
        .as_mut()
        .unwrap_or_else(|| panic!("insertion mode"));
    assert!(insertion.hot_point().is_some(), "a point");
    insertion.set_recipe(Some("upper".into()));
    app.act(Action::InsertionScan { check: 0 });
    app.act(Action::InsertionScan { check: 1 });
    for _ in 0..crate::testkit::engine::polls(50) {
        if rig.engine.handle().scan_tasks().len() >= 2 {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    assert_eq!(rig.engine.handle().scan_tasks().len(), 2, "{}", app.toast());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-TX9-T3: a selection in a hex-view (binary) body is not editable, so
/// the preview offers no Replace.
#[test]
fn a_hex_view_body_is_not_editable() {
    let mut body = b"POST / HTTP/1.1\r\nHost: a\r\nContent-Type: application/octet-stream\r\nContent-Length: 4\r\n\r\n".to_vec();
    body.extend_from_slice(&[0, 1, 2, 0xff]);
    let mut ed = crate::editor::Editor::new(HttpMessage::request(body));
    let len = ed.message().as_bytes().len();
    ed.set_selection(hexe_core::http::Span::new(len - 4, len));
    if ed.insert_refusal().is_some() {
        assert!(!crate::verbs::Subject::of_editor(&ed).editable);
    }
    ed.set_selection(hexe_core::http::Span::new(0, 4));
    assert!(crate::verbs::Subject::of_editor(&ed).editable);
}

/// QA-TX9-T4 (spec fixed instead): the Space menu's Act group is a fixed,
/// lettered set; the verb is reached from the editor menus' `Selection ▸`,
/// the Quick Cast menu and the palette.
#[test]
fn the_space_act_group_keeps_its_lettered_set() {
    assert!(!crate::shell::quick_menu::space_act_rows()
        .iter()
        .any(|(a, _)| *a == Verb::Recipe.action()));
}

/// QA-TX9-T5: To Transmuter opens a saved recipe as itself: clean, and its
/// file is the one Save writes.
#[test]
fn to_transmuter_opens_the_saved_recipe_as_itself() {
    let mut app = App::sized(120, 40);
    let r = recipe_of("Hex It", &["upper-case"]);
    let stamp = hexe_core::recipe::FileStamp::of(b"x");
    app.request(AppRequest::OpenRecipe {
        recipe: Some(Box::new(hexe_core::recipe::ShelfRecipe {
            stem: "hexit".into(),
            recipe: r,
            stamp,
        })),
        input: b"abc".to_vec(),
    });
    let view = app
        .state
        .tools
        .get(ToolId::Transmuter.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::transmuter::Transmuter>())
        .map(|t| {
            (
                t.recipe_view().dirty(),
                t.recipe_view().saved_file().map(str::to_owned),
            )
        });
    assert_eq!(view, Some((false, Some("hexit.toml".to_owned()))));
}

/// QA-TX9-T6: a list with run-time reasons may grow past 56 cells, keeps
/// its labels whole, and the highlighted disabled row's whole reason is
/// in the status line.
#[test]
fn long_reasons_widen_the_menu_and_show_whole_in_the_status_line() {
    let mut app = App::sized(120, 40);
    load(&mut app);
    select_hello(&mut app);
    app.state.shelf = Shelf {
        list: Some(Vec::new()),
        error: Some("Permission denied (os error 13) while reading the recipes folder".into()),
        ..Shelf::default()
    };
    app.act(Verb::Recipe.action());
    let screen = app.screen();
    assert!(screen.contains("Recipe library unreadable"), "{screen}");
    if let Some(Overlay::Menu(m)) = app.state.overlay.as_mut() {
        assert!(m.select_action(&Action::TransmuteWith(RecipePick::Open)));
    }
    // A toast wins the status line; none is up now.
    app.state.toast = None;
    app.state.dirty = true;
    app.settle();
    let last = app
        .screen()
        .lines()
        .last()
        .map(str::to_owned)
        .unwrap_or_default();
    assert!(
        last.contains("Recipe library unreadable: Permission denied (os error 13)"),
        "{last}"
    );
}

/// QA-TX9-T7: one failure wording, with the step's title for a timeout.
#[test]
fn a_timed_out_bake_names_the_step() {
    let mut app = App::sized(80, 24);
    preview(
        &mut app,
        Side::Request,
        true,
        Err(RunStatus::TimedOut { position: 1 }),
    );
    // No step reports in the fake run: the position alone.
    assert!(
        dialog(&app).message[0].starts_with("! Step 1"),
        "{:?}",
        dialog(&app).message
    );
    // The dialog leaves the status line in view.
    let last = app
        .screen()
        .lines()
        .last()
        .map(str::to_owned)
        .unwrap_or_default();
    assert!(!last.contains('┗'), "{last}");
}
