//! The recipe view with Operations on the left bar (TX-SHELF,
//! `docs/ux/transmuter-recipe.md` §1–§3, §7): dragging operations in and
//! steps up, down and out, the drop row, favourites, the value under each
//! step, and the way to all of it without the pointer.

use std::time::Duration;

use super::cmd::{Click, RecipeCmd, StepPart};
use super::*;
use crate::action::Action;
use crate::testkit::{assert_screen, App, RealEngine};
use crate::tools::transmuter::Transmuter;
use crate::tools::{AppRequest, ToolId};

/// The cookie of the pictures: still URL-encoded Base64 of a JSON object.
const TOKEN: &str = "eyJ1c2VyIjoiZGVtbyIsInJvbGUiOiJhZG1pbiJ9Cg%3D%3D";

fn rc(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

fn shelf(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    app.settle();
    app
}

fn view(app: &App) -> &RecipeView {
    app.state
        .tools
        .get(ToolId::Transmuter.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Transmuter>())
        .map(Transmuter::recipe_view)
        .expect("the transmuter")
}

fn send(app: &mut App, bytes: &[u8]) {
    app.request(AppRequest::SendToTransmuter {
        bytes: bytes.to_vec(),
        from_transmuter: false,
    });
}

fn ids(app: &App) -> Vec<&str> {
    view(app)
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.as_str())
        .collect()
}

fn output(app: &App) -> String {
    String::from_utf8_lossy(view(app).output_bytes()).into_owned()
}

/// The cell of step `i`'s row, on its grip (0) or `dx` cells right of it.
fn step(app: &App, i: usize, dx: u16) -> (u16, u16) {
    let row = view(app)
        .step_rows()
        .iter()
        .find(|(_, s)| *s == i)
        .map(|(r, _)| *r)
        .unwrap_or_else(|| panic!("step {i} is not on screen:\n{}", app.screen()));
    let (x, _) = app.find(|t| {
        matches!(t, HitTarget::Button(a) | HitTarget::ReleaseButton(a)
            if **a == rc(RecipeCmd::Click(Click::Step { step: i as u16, part: StepPart::Grip })))
    });
    (x + dx, row)
}

/// A cell under the last step, still inside the recipe.
fn under(app: &App) -> (u16, u16) {
    let last = view(app).recipe().operations.len() - 1;
    let (x, _) = step(app, last, 4);
    let y = view(app)
        .step_rows()
        .iter()
        .map(|(r, _)| *r)
        .max()
        .expect("rows");
    (x, y + 2)
}

/// Moves with the button down, without letting go.
fn carry(app: &mut App, from: (u16, u16), to: (u16, u16)) {
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    app.press(from.0, from.1);
    app.event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: to.0,
        row: to.1,
        modifiers: KeyModifiers::NONE,
    }));
}

/// The broken recipe the pictures start from.
fn broken(app: &mut App) {
    send(app, TOKEN.as_bytes());
    app.act(rc(RecipeCmd::Add("base64-decode")));
    app.act(rc(RecipeCmd::Add("hex-decode")));
    app.tick(10_000);
}

// ---- the task of the pictures ----------------------------------------------

/// The whole task by mouse: an operation in from the favourites, up to
/// step 1, the wrong step out, another in.
#[test]
fn a_broken_recipe_is_mended_by_dragging() {
    for (w, h) in [(100, 30), (120, 40), (173, 53), (200, 60)] {
        let mut app = shelf(w, h);
        broken(&mut app);
        assert!(view(&app).page_on(), "{w}x{h}: the page is on the bar");
        let from = app.find_text("URL decode");
        let to = under(&app);
        app.drag(from, to);
        assert_eq!(ids(&app), ["base64-decode", "hex-decode", "url-decode"]);
        let (from, to) = (step(&app, 2, 9), step(&app, 0, 9));
        app.drag(from, to);
        assert_eq!(ids(&app), ["url-decode", "base64-decode", "hex-decode"]);
        // Out: let go over the Operations page.
        let from = step(&app, 2, 9);
        app.drag(from, (4, 12));
        assert_eq!(ids(&app), ["url-decode", "base64-decode"]);
        assert!(
            app.toast().starts_with("Deleted Hex decode"),
            "{}",
            app.toast()
        );
        let from = app.find_text("JSON beautify");
        let to = under(&app);
        app.drag(from, to);
        assert_eq!(ids(&app), ["url-decode", "base64-decode", "json-beautify"]);
        assert!(output(&app).contains("\"role\": \"admin\""), "{w}x{h}");
        // Every drag was one change: four undos lead back to the start.
        for _ in 0..4 {
            app.act(rc(RecipeCmd::Undo));
        }
        assert_eq!(ids(&app), ["base64-decode", "hex-decode"]);
    }
}

#[test]
fn every_size_draws_the_shelf() {
    for (w, h) in [(80, 24), (100, 30), (120, 40), (200, 60)] {
        let mut app = shelf(w, h);
        broken(&mut app);
        assert_screen!(app, "shelf");
    }
}

/// A narrow Output rule gives up whole parts, never half a number.
#[test]
fn a_narrow_output_rule_names_the_step_in_full() {
    let mut app = shelf(80, 24);
    broken(&mut app);
    let screen = app.screen();
    let rule = screen
        .lines()
        .find(|l| l.contains("─ Output"))
        .expect("the Output rule");
    assert!(rule.contains("Output · stopped at step 1 ─"), "{screen}");
}

// ---- drags -------------------------------------------------------------------

#[test]
fn the_drop_row_says_what_letting_go_does() {
    let mut app = shelf(120, 40);
    broken(&mut app);
    let from = app.find_text("URL decode");
    let to = step(&app, 0, 9);
    carry(&mut app, from, to);
    let screen = app.screen();
    assert!(screen.contains("URL decode lands as step 1"), "{screen}");
    assert_screen!(app, "shelf_drag_in");
    app.keys("esc");
    let screen = app.screen();
    assert!(!screen.contains("lands as step"), "{screen}");
    app.release(to.0, to.1);
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"], "Esc cancelled");

    let (from, to) = (step(&app, 1, 9), step(&app, 0, 9));
    carry(&mut app, from, to);
    let screen = app.screen();
    assert!(screen.contains("Hex decode becomes step 1"), "{screen}");
    app.keys("esc");
    app.release(to.0, to.1);

    let from = step(&app, 1, 9);
    carry(&mut app, from, (4, 12));
    let screen = app.screen();
    assert!(screen.contains("Drop the step here"), "{screen}");
    assert!(screen.contains("let go to take it out"), "{screen}");
    assert_screen!(app, "shelf_drag_out");
    // Read without colour too.
    let text = app.styled_at(crate::theme::Depth::None);
    insta::assert_snapshot!("shelf_drag_out_no_color_120x40", text);
    app.keys("esc");
    app.release(4, 12);
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"], "Esc cancelled");
}

/// Every cell of a step's rows is its grip: the switch, the title, the
/// size and the value line; a click on them does what it always did.
#[test]
fn the_whole_row_is_the_grip_and_clicks_still_work() {
    let mut app = shelf(120, 40);
    send(&mut app, b"ab");
    app.act(rc(RecipeCmd::Add("hex-encode")));
    app.act(rc(RecipeCmd::Add("upper-case")));
    for dx in [0, 2, 5, 9, 25] {
        let (from, to) = (step(&app, 1, dx), step(&app, 0, dx));
        app.drag(from, to);
        assert_eq!(ids(&app), ["upper-case", "hex-encode"], "from cell {dx}");
        app.act(rc(RecipeCmd::Undo));
        assert_eq!(ids(&app), ["hex-encode", "upper-case"]);
    }
    let (x, y) = app.find_text("→ 6162");
    let to = under(&app);
    app.drag((x, y), to);
    assert_eq!(ids(&app), ["upper-case", "hex-encode"], "by the value line");
    app.act(rc(RecipeCmd::Undo));
    // A wobble that ends on the switch it began on is no click on it.
    let on = |app: &App| view(app).recipe().operations[1].enabled;
    let switch = |app: &App| {
        app.find(|t| {
            *t == HitTarget::ReleaseButton(Box::new(rc(RecipeCmd::Click(Click::Step {
                step: 1,
                part: StepPart::Switch,
            }))))
        })
    };
    let at = switch(&app);
    app.click(at.0, at.1);
    assert!(!on(&app), "a click there turns the step off");
    app.tick(2_000);
    let at = switch(&app);
    app.click(at.0, at.1);
    assert!(on(&app));
    app.tick(2_000);
    // The drop line takes the row and pushes the switch down one: letting
    // go there is on the control the press began on.
    let at = switch(&app);
    carry(&mut app, at, (at.0 + 4, at.1));
    assert!(view(&app).in_hand().is_some(), "the drag is under way");
    let moved = switch(&app);
    assert_ne!(moved, at, "the line stands in the pressed row");
    app.release(moved.0, moved.1);
    assert!(view(&app).in_hand().is_none());
    assert!(on(&app), "still on");
    assert_eq!(ids(&app), ["hex-encode", "upper-case"]);
}

/// Sliding off a `✕` cancels it, as it does on every such button.
#[test]
fn a_drag_from_the_delete_cross_is_no_drag() {
    let mut app = shelf(120, 40);
    broken(&mut app);
    let (x, y) = app.find(|t| {
        *t == HitTarget::ReleaseButton(Box::new(rc(RecipeCmd::Click(Click::Step {
            step: 1,
            part: StepPart::Delete,
        }))))
    });
    app.drag((x, y), (4, 12));
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"]);
}

/// Let go outside the recipe, an operation is not added.
#[test]
fn an_operation_let_go_elsewhere_is_not_added() {
    let mut app = shelf(120, 40);
    broken(&mut app);
    let from = app.find_text("URL decode");
    let to = app.find_text("Output");
    app.drag(from, to);
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"]);
    // On the empty recipe too, it lands anywhere in the pane.
    let mut app = shelf(120, 40);
    let from = app.find_text("URL decode");
    let to = app.find_text("No steps yet");
    app.drag(from, to);
    assert_eq!(ids(&app), ["url-decode"]);
}

// ---- without the pointer ------------------------------------------------------

/// The page by keyboard: search, add, clear; steps move and leave by
/// action.
#[test]
fn the_keyboard_does_all_the_mouse_does() {
    let mut app = shelf(120, 40);
    broken(&mut app);
    app.act(rc(RecipeCmd::AddOp));
    assert_eq!(view(&app).focus(), CATALOG);
    assert!(!view(&app).picker_open(), "the page, not the overlay");
    app.type_text("url dec");
    app.keys("enter");
    assert_eq!(ids(&app).len(), 3);
    app.act(Action::FocusNext);
    assert_eq!(view(&app).focus(), RECIPE);
    while view(&app).selected() != Some(0) {
        app.act(rc(RecipeCmd::MoveUp));
    }
    assert_eq!(ids(&app)[0], "url-decode");
    app.act(rc(RecipeCmd::MoveDown));
    assert_eq!(ids(&app)[1], "url-decode");
    app.act(rc(RecipeCmd::DeleteStep));
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"]);
}

/// Every drag is a node action on the thing dragged.
#[test]
fn every_drag_is_a_node_action() {
    let mut app = shelf(120, 40);
    broken(&mut app);
    // What the step's node runs, found the way an agent finds it.
    let run = |app: &mut App, step: usize, key: &'static str| {
        let id = super::tree::Ids::step(step).child(&hexe_core::tree::NodeKey::slot(key));
        let tool = app.state.tools.get(ToolId::Transmuter.index());
        let tree = tool.expect("the transmuter").tree();
        let found = tree.resolve.into_iter().find(|(n, _, _)| *n == id);
        let (_, _, action) = found.unwrap_or_else(|| panic!("no node #{key}"));
        app.act(action);
    };
    run(&mut app, 1, "up");
    assert_eq!(ids(&app), ["hex-decode", "base64-decode"]);
    run(&mut app, 0, "down");
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"]);
    run(&mut app, 1, "delete");
    assert_eq!(ids(&app), ["base64-decode"]);
    app.act(rc(RecipeCmd::Undo));
    // Past the ends: nothing moves.
    app.act(rc(RecipeCmd::Click(Click::Move { step: 0, up: true })));
    app.act(rc(RecipeCmd::Click(Click::Move { step: 9, up: false })));
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"]);
}

// ---- the page and the picker ---------------------------------------------------

#[test]
fn places_come_back_and_add_step_brings_operations_again() {
    let mut app = shelf(120, 40);
    let (x, y) = app.find_text("← Places");
    app.click(x, y);
    app.settle();
    assert!(!view(&app).page_on(), "{}", app.screen());
    assert!(!app.screen().contains("← Places"), "{}", app.screen());
    app.act(rc(RecipeCmd::AddOp));
    app.settle();
    assert!(view(&app).page_on(), "{}", app.screen());
    assert!(
        !view(&app).picker_open(),
        "one list of operations at a time"
    );
    assert_eq!(view(&app).focus(), CATALOG);
    // The panels view keeps the places.
    app.act(Action::Transmuter(TransmuterCmd::ShowPanels));
    app.settle();
    assert!(!app.screen().contains("← Places"), "{}", app.screen());
}

/// A terminal made narrower and wider hands the keys over between the page
/// and the recipe; the list is never on screen twice.
#[test]
fn a_resize_hands_over_between_page_and_picker() {
    let mut app = shelf(120, 40);
    app.act(rc(RecipeCmd::AddOp));
    app.resize(80, 24);
    app.settle();
    assert!(!view(&app).page_on());
    assert_eq!(view(&app).focus(), RECIPE);
    app.act(rc(RecipeCmd::AddOp));
    assert!(view(&app).picker_open());
    app.resize(120, 40);
    app.settle();
    assert!(view(&app).page_on() && !view(&app).picker_open());
    assert_eq!(view(&app).focus(), CATALOG);
}

/// 80 columns have no page: a row under the last step opens the picker.
#[test]
fn a_narrow_recipe_has_a_row_to_add_steps() {
    let mut app = shelf(80, 24);
    broken(&mut app);
    let (x, y) = app.find_text("add step…");
    app.click(x, y);
    assert!(view(&app).picker_open(), "{}", app.screen());
}

#[test]
fn the_wheel_over_the_page_scrolls_the_operations() {
    let mut app = shelf(120, 40);
    let (x, y) = app.find_text("Favourites");
    app.wheel(x, y + 2, 12);
    assert!(!app.screen().contains("Favourites"), "{}", app.screen());
    app.wheel(x, y + 2, -12);
    assert!(app.screen().contains("Favourites"), "{}", app.screen());
}

/// A double click adds one step, not two, also on a row already
/// highlighted.
#[test]
fn a_double_click_on_the_page_adds_once() {
    let mut app = shelf(120, 40);
    let (x, y) = app.find_text("Base64 decode");
    app.dbl(x, y);
    assert_eq!(ids(&app), ["base64-decode"]);
    app.tick(2_000);
    let (x, y) = app.find_text("Hex decode");
    app.click(x, y);
    app.tick(2_000);
    assert_eq!(ids(&app).len(), 1, "one click highlights");
    app.dbl(x, y);
    assert_eq!(ids(&app), ["base64-decode", "hex-decode"]);
}

/// A double click on the page's search opens it larger, as on every text
/// field; the text put back filters the list from its first row.
#[test]
fn a_double_click_on_the_search_opens_it_larger() {
    let mut app = shelf(120, 40);
    app.act(rc(RecipeCmd::AddOp)).keys("down down down");
    app.type_text("hex");
    app.keys("down");
    let (x, y) = app.find_text("› hex");
    app.tick(2_000).dbl(x + 2, y);
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Field(_))),
        "{}",
        app.screen()
    );
    app.keys("ctrl+a").type_text("base64 decode");
    app.keys("enter");
    assert_eq!(view(&app).catalog_query().text(), "base64 decode");
    assert_eq!(view(&app).catalog_sel(), 0);
    assert!(ids(&app).is_empty(), "nothing is added");
}

/// The arrows move the focused list and the letters go to the search beside
/// it, so the action opens the search larger, named as such: from the page
/// and from the picker. On the steps there is no such field.
#[test]
fn the_search_beside_the_focused_list_opens_larger_by_action() {
    for (w, page) in [(120, true), (80, false)] {
        let mut app = shelf(w, 40);
        app.act(rc(RecipeCmd::AddOp));
        assert_eq!(view(&app).page_on(), page, "{w}");
        app.type_text("hex").act(Action::FieldExpand);
        match &app.state.overlay {
            Some(crate::app::Overlay::Field(ed)) => {
                assert_eq!((ed.label.as_str(), ed.input.text()), ("Search", "hex"));
            }
            other => panic!("{w}: {other:?}\n{}", app.screen()),
        }
        app.keys("esc");
        assert_eq!(view(&app).catalog_query().text(), "hex", "{w}");
    }
    let mut app = shelf(120, 40);
    app.act(rc(RecipeCmd::Add("md5"))).act(Action::FieldExpand);
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(app.toast(), "Works in a text field");
}

// ---- favourites ------------------------------------------------------------------

#[test]
fn the_star_and_the_action_change_the_favourites() {
    let mut app = shelf(120, 40);
    assert_eq!(view(&app).favourite_rows(), 12);
    let star = |op: &'static str| move |t: &HitTarget| matches!(t, HitTarget::Button(a) if **a == rc(RecipeCmd::Click(Click::Fav(op))));
    let (x, y) = app.find(star("url-decode"));
    app.click(x, y);
    assert_eq!(view(&app).favourite_rows(), 11);
    assert!(!view(&app).is_favourite("url-decode"));
    assert_eq!(app.toast(), "URL decode is no favourite now · this session");
    // A double click is one change: the row that moved up keeps its star.
    app.tick(2_000);
    let (x, y) = app.find(star("base64-decode"));
    app.dbl(x, y);
    assert_eq!(view(&app).favourite_rows(), 10);
    app.tick(2_000);
    // By action, on the highlighted operation of a search.
    app.act(rc(RecipeCmd::AddOp));
    app.type_text("url dec");
    app.act(rc(RecipeCmd::Favourite));
    assert!(view(&app).is_favourite("url-decode"));
    // And on the selected step.
    app.keys("esc");
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(Action::FocusNext);
    app.act(rc(RecipeCmd::Favourite));
    assert!(view(&app).is_favourite("md5"));
}

/// The list as the config has it: unknown ids are skipped, one named twice
/// is listed once, `[]` lists none.
#[test]
fn favourites_come_from_the_config() {
    let app = |list: &str| {
        let toml = format!("[transmutations]\nfavourites = {list}\n");
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join(crate::config::CONFIG_FILE), toml).expect("writes");
        let config = crate::config::load(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        let state = crate::app::AppState::from_config(&config);
        let mut app = App::with_state(state, 120, 40);
        app.lens();
        app.act(Action::SelectTab(ToolId::Transmuter.tab()));
        app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
        app.settle();
        app
    };
    assert_eq!(
        view(&app("[\"md5\", \"no-such\", \"md5\", \"sha256\"]")).favourite_rows(),
        2
    );
    let none = app("[]");
    assert_eq!(view(&none).favourite_rows(), 0);
    assert!(!none.screen().contains("Favourites"), "{}", none.screen());
}

/// The star writes `[transmutations] favourites`, comments kept, and the
/// reload that follows keeps the list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_favourite_is_saved_to_the_config() {
    let mut rig = RealEngine::start().await;
    let dir = rig.dir.path().to_path_buf();
    let file = dir.join(crate::config::CONFIG_FILE);
    std::fs::write(&file, "# mine\n[transmutations]\nfavourites = [\"md5\"]\n").expect("writes");
    let config = crate::config::load(&dir).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.state.config_file = Some(file.clone());
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.lens();
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    app.settle();
    assert_eq!(view(&app).favourite_rows(), 1);
    app.act(rc(RecipeCmd::Click(Click::Fav("hex-decode"))));
    assert_eq!(app.toast(), "Hex decode is a favourite");
    let mut text = String::new();
    for _ in 0..40 {
        app.pump(&mut rig, Duration::from_millis(100)).await;
        text = std::fs::read_to_string(&file).unwrap_or_default();
        if text.contains("hex-decode") && app.state.favourites_write.is_none() {
            break;
        }
    }
    assert!(text.starts_with("# mine\n"), "{text}");
    assert!(
        text.contains("favourites = [\"md5\", \"hex-decode\"]"),
        "{text}"
    );
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(view(&app).favourite_rows(), 2);
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- the value under each step ------------------------------------------------------

#[test]
fn every_step_shows_what_it_made_and_a_click_shows_all_of_it() {
    let mut app = shelf(100, 30);
    let long = "x".repeat(3_000);
    send(&mut app, long.as_bytes());
    app.act(rc(RecipeCmd::Add("hex-encode")));
    app.act(rc(RecipeCmd::Add("upper-case")));
    app.act(rc(RecipeCmd::Add("md5")));
    let (x, y) = app.find_text("→ 7878");
    app.click(x, y);
    // The whole value, in Output.
    assert_eq!(output(&app), "78".repeat(3_000));
    let screen = app.screen();
    assert!(screen.contains("after step 1 of 3"), "{screen}");
    // The same click again goes back to the final output.
    let (x, y) = app.find_text("→ 7878");
    app.click(x, y);
    assert_eq!(output(&app).len(), 32);
}

/// Auto-bake off: after a move, a removal or an addition no line shows what
/// another step made; back at the baked recipe the values are right again.
#[test]
fn an_edit_without_a_bake_shows_no_other_steps_value() {
    let mut app = shelf(120, 40);
    send(&mut app, b"ab");
    app.act(rc(RecipeCmd::Add("hex-encode")));
    app.act(rc(RecipeCmd::Add("base64-encode")));
    app.act(rc(RecipeCmd::AutoBake));
    let shown = |app: &App| {
        let screen = app.screen();
        assert!(!screen.contains("→ 6162"), "{screen}");
        assert!(!screen.contains("→ NjE2"), "{screen}");
        screen.matches("→ not baked yet").count()
    };
    assert!(app.screen().contains("→ 6162"), "{}", app.screen());
    app.act(rc(RecipeCmd::Click(Click::Move { step: 1, up: true })));
    assert_eq!(shown(&app), 2, "moved");
    app.act(rc(RecipeCmd::Undo));
    assert!(app.screen().contains("→ 6162"), "{}", app.screen());
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 0,
        part: StepPart::Delete,
    })));
    assert_eq!(shown(&app), 1, "removed");
    app.act(rc(RecipeCmd::Undo));
    app.act(rc(RecipeCmd::Add("upper-case")));
    assert_eq!(shown(&app), 3, "added");
    app.act(rc(RecipeCmd::Bake));
    let screen = app.screen();
    assert!(!screen.contains("not baked yet"), "{screen}");
    assert!(screen.contains("→ 6162"), "{screen}");
}

/// Inside a block the line names the branch it is of, also when an earlier
/// one failed, and a click opens that branch.
#[test]
fn a_value_in_a_block_names_and_opens_its_branch() {
    let mut app = shelf(120, 40);
    let steps = "[[steps]]\nop = \"fork\"\nsplit = ','\njoin = ','\n\
        on_error = 'drop'\n[[steps]]\nop = \"hex-decode\"\n";
    super::tests::open_toml(&mut app, steps, b"zz,41,42");
    let (x, y) = app.find_text("→ 2 of 3 · A");
    app.click(x, y);
    assert_eq!(output(&app), "A");
    assert!(app.screen().contains("branch 2 of 3"), "{}", app.screen());
}

/// While one branch is previewed no bake counts the others: after another
/// input the old count is not told, until all of them ran.
#[test]
fn a_new_input_drops_the_old_count_of_branches() {
    let mut app = shelf(120, 40);
    let steps = "[[steps]]\nop = \"fork\"\nsplit = ','\njoin = ','\n\
        [[steps]]\nop = \"hex-decode\"\n";
    super::tests::open_toml(&mut app, steps, b"41,42,43");
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 1,
        part: StepPart::Grip,
    })));
    app.act(rc(RecipeCmd::PreviewStep));
    app.act(rc(RecipeCmd::BranchNext));
    app.act(rc(RecipeCmd::BranchNext));
    assert!(app.screen().contains("branch 2 of 3"), "{}", app.screen());
    send(&mut app, b"44,45,46,47,48");
    let screen = app.screen();
    assert_eq!(output(&app), "E");
    assert!(screen.contains("branch 2"), "{screen}");
    assert!(!screen.contains("of 3"), "{screen}");
    app.act(rc(RecipeCmd::BranchPrev));
    app.act(rc(RecipeCmd::BranchPrev));
    assert!(app.screen().contains("all 5"), "{}", app.screen());
}

/// Auto-bake off and another input: each step's last value is marked as
/// old in words, on the screen and on its node.
#[test]
fn a_value_of_the_input_before_says_old() {
    let mut app = shelf(120, 40);
    send(&mut app, b"ab");
    app.act(rc(RecipeCmd::Add("hex-encode")));
    app.act(rc(RecipeCmd::AutoBake));
    let marked = |app: &App| {
        let tool = app.state.tools.get(ToolId::Transmuter.index());
        let view = crate::dispatch::View::ported(tool.expect("the transmuter").tree());
        let n = view
            .tree()
            .preorder()
            .filter(|n| n.label.text == "Show the whole value")
            .filter(|n| n.value.as_ref().is_some_and(|v| v.text == "old"))
            .count();
        n
    };
    assert!(app.screen().contains("→ 6162"), "{}", app.screen());
    assert_eq!(marked(&app), 0);
    // A step added and undone again: the value still holds.
    app.act(rc(RecipeCmd::Add("upper-case")));
    app.act(rc(RecipeCmd::Undo));
    assert!(app.screen().contains("→ 6162"), "{}", app.screen());
    send(&mut app, b"cd");
    assert!(app.screen().contains("→ old · 6162"), "{}", app.screen());
    assert_eq!(marked(&app), 1);
    app.act(rc(RecipeCmd::Bake));
    assert!(app.screen().contains("→ 6364"), "{}", app.screen());
    assert_eq!(marked(&app), 0);
}

/// The first operation dragged into an empty recipe says where it lands.
#[test]
fn a_drag_over_the_empty_recipe_says_where_it_lands() {
    let mut app = shelf(120, 40);
    let from = app.find_text("URL decode");
    let to = app.find_text("Drag or double-click");
    carry(&mut app, from, to);
    let screen = app.screen();
    assert!(screen.contains("URL decode lands as step 1"), "{screen}");
    app.release(to.0, to.1);
    assert_eq!(ids(&app), ["url-decode"]);
}

/// What a target wrote is drawn as text: no control byte, no line break
/// and no bidi mark reaches the terminal.
#[test]
fn a_hostile_value_stays_on_its_line() {
    let mut app = shelf(120, 40);
    send(
        &mut app,
        b"\x1b[31mred\r\nSet: 1\t\x00\xff\xe2\x80\xaeevil\x07",
    );
    app.act(rc(RecipeCmd::Add("reverse")));
    app.act(rc(RecipeCmd::Add("reverse")));
    let screen = app.screen();
    let line = screen
        .lines()
        .find(|l| l.contains("→ \\x1b[31mred"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(line.contains("\\r\\n"), "{line}");
    assert!(
        !screen
            .chars()
            .any(|c| (c.is_control() && c != '\n') || c == '\u{202e}'),
        "{screen}"
    );
}

/// The name of a recipe stays where the command chips do not fit; the
/// view chips of a failed Output stay before `copy`.
#[test]
fn a_narrow_body_keeps_the_name_and_the_output_views() {
    let mut app = shelf(100, 30);
    broken(&mut app);
    // Without a name the commands stay instead.
    let screen = app.screen();
    assert!(!screen.contains("Untitled"), "{screen}");
    assert!(screen.contains("open save share"), "{screen}");
    app.act(rc(RecipeCmd::Details));
    app.keys("ctrl+u");
    app.type_text("prefs-dark");
    app.keys("enter");
    app.tick(10_000);
    assert!(app.screen().contains("prefs-dark"), "{}", app.screen());
    let mut app = shelf(120, 40);
    broken(&mut app);
    let screen = app.screen();
    assert!(screen.contains(" text  hex "), "{screen}");
}

/// Steps that made nothing have no line, nor has any without input; an
/// empty result says so.
#[test]
fn an_empty_value_and_a_step_that_did_not_run() {
    let mut app = shelf(120, 40);
    broken(&mut app);
    let screen = app.screen();
    assert!(!screen.contains("→ "), "nothing ran through: {screen}");
    let mut app = shelf(120, 40);
    app.act(rc(RecipeCmd::Add("upper-case")));
    assert!(!app.screen().contains("→ "), "{}", app.screen());
    let mut app = shelf(120, 40);
    send(&mut app, b"   ");
    app.act(rc(RecipeCmd::Add("remove-whitespace")));
    assert!(app.screen().contains("→ (empty)"), "{}", app.screen());
}

// ---- Output -----------------------------------------------------------------------

#[test]
fn the_output_rule_copies() {
    let mut app = shelf(120, 40);
    assert!(!app.screen().contains(" copy "), "nothing to copy yet");
    send(&mut app, b"hi");
    app.act(rc(RecipeCmd::Add("hex-encode")));
    let (x, y) =
        app.find(|t| matches!(t, HitTarget::Button(a) if **a == rc(RecipeCmd::CopyOutput)));
    app.click(x, y);
    assert_eq!(app.state.clipboard.internal(), Some("6869"));
}
