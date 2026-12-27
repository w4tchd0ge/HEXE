//! Recipe view tests (TX-T8): the whole view through the testkit (actions,
//! keys, mouse), the layouts of every form in both shells, the dialogs,
//! and bakes and the library on the real engine.

use std::sync::Arc;
use std::time::Duration;

use hexe_core::ops::{OpDef, OpRegistry};

use super::cmd::{Click, DialogPart, FieldPart, RecipeCmd, StepPart};
use super::*;
use crate::action::Action;
use crate::testkit::ops::{PathArgOp, PATH_ARG_OP_ID};
use crate::testkit::{assert_screen, App, RealEngine};
use crate::tools::tab::TabId;
use crate::tools::transmuter::{Transmuter, TxView};
use crate::tools::{AppRequest, ToolId};

const LIGHT: &str = "eyJ0aGVtZSI6ImxpZ2h0In0=";
const DARK: &str = "eyJ0aGVtZSI6ImRhcmsifQ==";

fn rc(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

fn clicked(c: Click) -> HitTarget {
    HitTarget::Button(Box::new(rc(RecipeCmd::Click(c))))
}

/// Transmuter's recipe view at `w`x`h`, classic shell.
fn recipe_app(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.act(Action::SelectTab(TabId(6)));
    assert_eq!(app.active(), ToolId::Transmuter);
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    app
}

fn tx(app: &App) -> &Transmuter {
    app.state
        .tools
        .get(ToolId::Transmuter.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Transmuter>())
        .expect("the transmuter")
}

fn view(app: &App) -> &RecipeView {
    tx(app).recipe_view()
}

fn send(app: &mut App, bytes: &[u8]) {
    app.request(AppRequest::SendToTransmuter {
        bytes: bytes.to_vec(),
        from_transmuter: false,
    });
}

/// The prefs-cookie recipe of the practice task, by keyboard and the
/// palette's `Add step:` actions: decode, light → dark, encode.
fn prefs(app: &mut App) {
    send(app, LIGHT.as_bytes());
    app.act(rc(RecipeCmd::Add("base64-decode")));
    app.act(rc(RecipeCmd::Add("find-replace")));
    // Expand the step: the form opens on Find; Tab to Replace; Enter.
    app.act(rc(RecipeCmd::EditArg));
    app.type_text("light");
    app.keys("tab");
    app.type_text("dark");
    app.keys("enter");
    app.act(rc(RecipeCmd::Add("base64-encode")));
}

fn output(app: &App) -> String {
    String::from_utf8_lossy(view(app).output_bytes()).into_owned()
}

// ---- the practice recipe, everywhere --------------------------------------

#[test]
fn the_prefs_cookie_turns_dark_and_the_practice_check_holds() {
    let mut app = recipe_app(100, 30);
    prefs(&mut app);
    assert_eq!(output(&app), DARK);
    assert_eq!(
        view(&app).final_digest(),
        Some(crate::tutorial::check::digest(DARK.as_bytes()))
    );
    let facts = crate::tools::tutorial_facts_of(
        app.state
            .tools
            .get(ToolId::Transmuter.index())
            .expect("tool")
            .as_ref(),
    );
    assert_eq!(facts.view, "recipe");
    let check = crate::tutorial::check::NamedCheck::parse(&format!("recipe output is {DARK}"))
        .expect("parses");
    let probe = crate::tutorial::check::Probe {
        tool: facts,
        ..Default::default()
    };
    assert!(check.holds(&probe, &crate::tutorial::check::Baseline::default()));
    // A step preview is not the final output.
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 0,
        part: StepPart::Grip,
    })));
    app.act(rc(RecipeCmd::PreviewStep));
    assert_eq!(output(&app), "{\"theme\":\"light\"}");
    assert_eq!(
        view(&app).final_digest(),
        Some(crate::tutorial::check::digest(DARK.as_bytes()))
    );
    assert!(
        app.screen().contains("Output · after step 1 of 3"),
        "{}",
        app.screen()
    );
    app.act(rc(RecipeCmd::PreviewStep));
    assert_eq!(output(&app), DARK);
}

#[test]
fn the_practice_recipe_at_every_form_in_both_shells() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let mut app = recipe_app(w, h);
        prefs(&mut app);
        // The middle step selected and expanded, as in the mocks.
        app.act(rc(RecipeCmd::Click(Click::Step {
            step: 1,
            part: StepPart::Grip,
        })));
        app.act(rc(RecipeCmd::EditArg));
        assert_screen!(app, "recipe_prefs");
        app.lens();
        assert_screen!(app, "recipe_prefs_lens");
    }
}

#[test]
fn decks_under_80_columns_carry_the_result_in_inputs_rule() {
    let mut app = recipe_app(70, 24);
    prefs(&mut app);
    assert_screen!(app, "recipe_decks");
    // Input in the rule shows Input in the slot, its rule the result. The
    // click target is the word as drawn.
    let (x, y) = app.find(|t| *t == clicked(Click::Show(INPUT as u8)));
    let (wx, wy) = app.find_text("│ Input");
    assert_eq!((x, y), (wx + 2, wy));
    app.click(x, y);
    let screen = app.screen();
    assert!(screen.contains("Input · 24 B → 24 B │ Recipe"), "{screen}");
    assert_screen!(app, "recipe_decks_input");
    app.lens();
    assert_screen!(app, "recipe_decks_input_lens");
    // Nothing breaks at the smallest size.
    app.resize(60, 16);
    assert!(app.screen().contains("Input"), "{}", app.screen());
}

#[test]
fn an_empty_recipe_teaches_the_next_step() {
    let mut app = recipe_app(80, 24);
    let screen = app.screen();
    assert!(screen.contains("No steps yet"), "{screen}");
    assert!(
        screen.contains("› Add step… picks an"),
        "the palette route when unbound: {screen}"
    );
    assert!(screen.contains("No input yet"), "{screen}");
    assert_screen!(app, "recipe_empty");
    app.lens();
    assert_screen!(app, "recipe_empty_lens");
}

#[test]
fn status_cues_read_without_colour() {
    let mut app = recipe_app(80, 24);
    send(&mut app, b"zz");
    app.act(rc(RecipeCmd::Add("hex-decode")));
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::ToggleStep));
    app.act(rc(RecipeCmd::Add("hmac")));
    app.keys("esc");
    let text = app.styled_at(crate::theme::Depth::None);
    insta::assert_snapshot!("recipe_status_no_color_80x24", text);
}

// ---- contexts and the palette --------------------------------------------

#[test]
fn each_pane_has_its_chain_and_the_actions_are_in_the_palette() {
    let mut app = recipe_app(120, 40);
    use crate::keymap::Context as C;
    assert_eq!(
        app.chain(),
        [C::List, C::TransmuterSteps, C::TransmuterRecipe]
    );
    app.act(rc(RecipeCmd::AddOp));
    assert_eq!(app.chain(), [C::TransmuterCatalog, C::TransmuterRecipe]);
    app.keys("tab tab");
    assert_eq!(app.chain(), [C::Editor, C::TransmuterRecipe]);
    app.act(rc(RecipeCmd::Add("hmac")));
    assert_eq!(app.chain(), [C::TransmuterArgs, C::TransmuterRecipe]);
    for id in [
        "transmuter.show_recipe",
        "transmuter.recipe.add_op",
        "transmuter.recipe.add.base64-decode",
        "transmuter.recipe.on_selection",
        "transmuter.recipe.from_panels",
    ] {
        assert!(Action::from_id(id).is_some(), "{id}");
    }
    // No default chord on any new action (keys rule).
    let km = crate::keymap::Keymap::defaults().expect("keymap");
    for a in Action::all() {
        if a.id().starts_with("transmuter.recipe.") || a.id().starts_with("transmuter.show_") {
            assert!(
                km.bindings_for(&a, &[C::List, C::TransmuterSteps, C::TransmuterRecipe])
                    .is_empty(),
                "{} has a default chord",
                a.id()
            );
        }
    }
}

#[test]
fn the_view_switch_works_from_anywhere_and_by_the_strip() {
    let mut app = App::sized(80, 24);
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    assert_eq!(app.active(), ToolId::Transmuter);
    assert_eq!(tx(&app).view(), TxView::Recipe);
    // The context line's views.
    let (x, y) = app.find_text("panels");
    app.click(x, y);
    assert_eq!(tx(&app).view(), TxView::Panels);
    let (x, y) = app.find_text("recipe");
    app.click(x, y);
    assert_eq!(tx(&app).view(), TxView::Recipe);
}

// ---- steps ------------------------------------------------------------------

#[test]
fn steps_move_toggle_duplicate_delete_and_undo() {
    let mut app = recipe_app(100, 30);
    send(&mut app, b"ab");
    app.act(rc(RecipeCmd::Add("hex-encode")));
    app.act(rc(RecipeCmd::Add("upper-case")));
    assert_eq!(output(&app), "6162");
    app.act(rc(RecipeCmd::MoveUp));
    assert_eq!(output(&app), "4142");
    app.act(rc(RecipeCmd::MoveUp));
    assert_eq!(app.toast(), "Already first");
    app.act(rc(RecipeCmd::ToggleStep));
    assert_eq!(output(&app), "6162");
    assert!(
        app.screen().contains("[ ] ○ Upper case"),
        "{}",
        app.screen()
    );
    app.act(rc(RecipeCmd::DuplicateStep));
    assert_eq!(view(&app).recipe().operations.len(), 3);
    app.act(rc(RecipeCmd::DeleteStep));
    assert!(
        app.toast().starts_with("Deleted Upper case"),
        "{}",
        app.toast()
    );
    assert_eq!(view(&app).recipe().operations.len(), 2);
    app.act(rc(RecipeCmd::Undo));
    assert_eq!(view(&app).recipe().operations.len(), 3);
    app.act(rc(RecipeCmd::Redo));
    assert_eq!(view(&app).recipe().operations.len(), 2);
    // Undo back to the empty recipe, one step per change.
    while view(&app).undo_len() > 0 {
        app.act(rc(RecipeCmd::Undo));
    }
    assert!(view(&app).recipe().operations.is_empty());
    assert_eq!(output(&app), "ab");
}

#[test]
fn the_mouse_adds_from_the_catalog_and_reorders_by_the_grip() {
    let mut app = recipe_app(120, 40);
    send(&mut app, b"hi");
    // Search, then a double click on the hit adds it.
    app.act(rc(RecipeCmd::AddOp));
    app.type_text("hex enc");
    let (x, y) = app.find_text("Hex encode");
    app.dbl(x, y);
    assert_eq!(output(&app), "6869");
    // The query stays selected: typing replaces it.
    app.type_text("upper");
    app.keys("enter");
    assert_eq!(output(&app), "6869", "upper of digits");
    assert_eq!(view(&app).recipe().operations.len(), 2);
    app.act(rc(RecipeCmd::Add("base64-encode")));
    // Drag step 3's grip above step 1.
    let grip = |app: &App, step: u16| {
        app.find(|t| {
            *t == clicked(Click::Step {
                step,
                part: StepPart::Grip,
            })
        })
    };
    let from = grip(&app, 2);
    let to = grip(&app, 0);
    app.drag(from, to);
    let ids: Vec<&str> = view(&app)
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.as_str())
        .collect();
    assert_eq!(ids, ["base64-encode", "hex-encode", "upper-case"]);
    // One undo step.
    app.act(rc(RecipeCmd::Undo));
    assert_eq!(view(&app).recipe().operations[2].op, "base64-encode");
    // The switch and the ✕ (release on it).
    let (x, y) = app.find(|t| {
        *t == HitTarget::ReleaseButton(Box::new(rc(RecipeCmd::Click(Click::Step {
            step: 0,
            part: StepPart::Switch,
        }))))
    });
    app.click(x, y);
    assert!(!view(&app).recipe().operations[0].enabled);
    let (x, y) = app.find(|t| {
        *t == HitTarget::ReleaseButton(Box::new(rc(RecipeCmd::Click(Click::Step {
            step: 0,
            part: StepPart::Delete,
        }))))
    });
    app.click(x, y);
    assert_eq!(view(&app).recipe().operations.len(), 2);
    // A catalog row dragged into Recipe lands at the drop line.
    app.act(rc(RecipeCmd::AddOp));
    app.keys("ctrl+u");
    app.type_text("md5");
    let (cx, cy) = app.find_text("MD5");
    let to = grip(&app, 0);
    app.drag((cx, cy), to);
    assert_eq!(view(&app).recipe().operations[0].op, "md5");
}

#[test]
fn right_click_opens_the_step_menu() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("md5")));
    let (x, y) = app.find_text("MD5");
    app.right_click(x, y);
    let screen = app.screen();
    assert!(screen.contains("Turn off"), "{screen}");
    assert!(screen.contains("already first"), "{screen}");
    assert_screen!(app, "recipe_step_menu");
    app.keys("esc");
}

// ---- results ----------------------------------------------------------------

#[test]
fn a_failing_step_shows_the_banner_the_detail_and_the_bytes_it_got() {
    let mut app = recipe_app(100, 30);
    send(&mut app, b"hi");
    app.act(rc(RecipeCmd::Add("base64-encode")));
    app.act(rc(RecipeCmd::Add("hex-decode")));
    app.act(rc(RecipeCmd::Add("md5")));
    let screen = app.screen();
    assert!(
        screen.contains("✗ Step 2 · Hex decode: invalid hex digit 0x47 at byte 1"),
        "{screen}"
    );
    assert!(
        screen.contains("Output · stopped at step 2 · 4 B in"),
        "{screen}"
    );
    assert!(
        screen.contains("✗ invalid hex digit"),
        "the row's detail: {screen}"
    );
    assert!(
        screen.contains("· MD5"),
        "the step after: not run: {screen}"
    );
    assert_eq!(output(&app), "aGk=");
    assert_screen!(app, "recipe_failed");
}

#[test]
fn a_required_argument_waits_for_fill_in_then_bakes() {
    let mut app = recipe_app(160, 45);
    send(&mut app, b"msg");
    app.act(rc(RecipeCmd::Add("hmac")));
    // Added expanded, the key focused; the Output says what to fill in.
    let screen = app.screen();
    assert!(screen.contains("Fill in 1 argument to bake"), "{screen}");
    assert!(screen.contains("1 to fill in"), "{screen}");
    // A secret: one • per typed character, never the text.
    app.type_text("6b6579");
    let screen = app.screen();
    assert!(screen.contains("••••••"), "{screen}");
    assert!(!screen.contains("6b6579"), "{screen}");
    app.keys("enter");
    assert_eq!(view(&app).problems().to_fill(), 0);
    assert!(!view(&app).output_bytes().is_empty());
    // Collapsed: masked.
    assert!(app.screen().contains("Key ••••"), "{}", app.screen());
    // Revealed while the form shows; masked again when the view changes.
    app.act(rc(RecipeCmd::EditArg));
    app.act(rc(RecipeCmd::ArgReveal));
    assert!(app.screen().contains("6b6579"), "{}", app.screen());
    assert!(app.screen().contains("hide"), "{}", app.screen());
    app.act(Action::Transmuter(TransmuterCmd::ShowPanels));
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    assert!(!app.screen().contains("6b6579"), "{}", app.screen());
}

#[test]
fn a_format_switch_keeps_the_bytes_and_refuses_what_it_cannot_write() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("xor")));
    assert_eq!(view(&app).expanded(), None, "no required argument");
    app.act(rc(RecipeCmd::EditArg));
    assert_eq!(view(&app).expanded(), Some(0));
    app.type_text("6c 69");
    let key = || "key";
    let value = |app: &App| view(app).recipe().operations[0].args.get(key()).cloned();
    assert_eq!(value(&app), Some(serde_json::json!("6c 69")));
    // Next format: the same bytes written another way.
    app.act(rc(RecipeCmd::ArgFormat));
    let v = value(&app).expect("value");
    let (fmt, text) = model::source_of(Some(&v)).expect("source");
    let fmt = hexe_core::ops::ByteFormat::from_name(fmt.unwrap_or("hex")).expect("format");
    assert_eq!(fmt.decode(text), Ok(b"li".to_vec()));
    // Revert puts the field back as it was when editing began (empty).
    app.keys("esc");
    assert!(view(&app).recipe().operations[0].args.get("key").is_none());
}

#[test]
fn a_random_fill_writes_salt_bytes_once() {
    let mut app = recipe_app(160, 45);
    app.act(rc(RecipeCmd::Add("pbkdf2")));
    // The form opens on the first required field; go to the salt.
    let salt = model::fields(view(&app).ops(), &view(&app).recipe().operations[0])
        .iter()
        .position(|(s, _)| s.key == "salt")
        .expect("salt");
    let s16 = 0u16;
    app.act(rc(RecipeCmd::Click(Click::Field {
        step: s16,
        field: u8::try_from(salt).expect("small"),
        part: FieldPart::Random,
    })));
    let v = view(&app).recipe().operations[0].args.get("salt").cloned();
    let (_, text) = model::source_of(v.as_ref()).expect("filled");
    assert_eq!(
        hexe_core::ops::ByteFormat::Hex
            .decode(text)
            .map(|b| b.len()),
        Ok(16)
    );
    assert!(app.screen().contains(" random"), "{}", app.screen());
}

#[test]
fn a_fork_nests_its_body_and_the_preview_steps_through_branches() {
    let mut app = recipe_app(120, 40);
    send(&mut app, b"a\nb");
    app.act(rc(RecipeCmd::Add("fork")));
    app.keys("esc");
    app.act(rc(RecipeCmd::Add("upper-case")));
    app.act(rc(RecipeCmd::Add("merge")));
    assert_eq!(output(&app), "A\nB");
    let screen = app.screen();
    assert!(screen.contains("✓ Fork \\n → \\n"), "{screen}");
    assert!(screen.contains("│ Upper case"), "{screen}");
    assert!(screen.contains("└ Merge"), "{screen}");
    // Preview the body step, then one branch.
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 1,
        part: StepPart::Grip,
    })));
    app.act(rc(RecipeCmd::PreviewStep));
    assert!(app.screen().contains("all 2"), "{}", app.screen());
    app.act(rc(RecipeCmd::BranchNext));
    assert_eq!(output(&app), "A");
    assert!(app.screen().contains("branch 1 of 2"), "{}", app.screen());
    let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(rc(RecipeCmd::BranchPrev))));
    app.click(x, y);
    assert_eq!(output(&app), "A\nB", "back to all");
    app.act(rc(RecipeCmd::BranchNext));
    app.act(rc(RecipeCmd::BranchNext));
    assert_eq!(output(&app), "B");
    app.act(rc(RecipeCmd::BranchNext));
    assert_eq!(output(&app), "A\nB");
    assert_screen!(app, "recipe_fork_preview");
}

#[test]
fn auto_bake_off_marks_the_output_stale_until_bake() {
    let mut app = recipe_app(100, 30);
    send(&mut app, b"x");
    app.act(rc(RecipeCmd::AutoBake));
    app.act(rc(RecipeCmd::Add("hex-encode")));
    // The last bake's bytes stay, marked stale.
    assert_eq!(output(&app), "x");
    let screen = app.screen();
    assert!(screen.contains("Output · stale"), "{screen}");
    assert!(screen.contains("auto-bake off"), "{screen}");
    let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(rc(RecipeCmd::Bake))));
    app.click(x, y);
    assert_eq!(output(&app), "78");
}

#[test]
fn payload_refusals_are_marked_on_the_rows_and_the_bar() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("label")));
    app.keys("esc");
    app.act(rc(RecipeCmd::Add("md5")));
    let screen = app.screen();
    assert!(screen.contains("not for payloads · 1"), "{screen}");
    assert!(screen.contains("⊘"), "{screen}");
    app.act(rc(RecipeCmd::NextRefused));
    assert_eq!(view(&app).selected(), Some(0));
    assert!(
        app.screen().contains("⊘ loops are not allowed"),
        "{}",
        app.screen()
    );
}

// ---- input, output, panels --------------------------------------------------

#[test]
fn send_to_goes_to_the_view_shown_last_and_use_output_feeds_back() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("hex-encode")));
    send(&mut app, b"A");
    assert_eq!(app.toast(), "Sent 1 B to Transmuter › recipe");
    assert_eq!(output(&app), "41");
    app.act(rc(RecipeCmd::UseOutput));
    assert_eq!(view(&app).input_bytes(), b"41");
    assert_eq!(output(&app), "3431");
    // The panels view keeps its own input.
    app.act(Action::Transmuter(TransmuterCmd::ShowPanels));
    send(&mut app, b"P");
    assert_eq!(view(&app).input_bytes(), b"41");
    app.act(rc(RecipeCmd::CopyOutput));
    assert_eq!(app.state.clipboard.internal(), Some("3431"));
}

#[test]
fn from_panels_turns_the_chain_into_a_recipe() {
    let mut app = App::sized(100, 30);
    app.act(Action::SelectTab(TabId(6)));
    app.type_text("aGk=");
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        hexe_core::transmuter::Transform::Base64Decode,
    )));
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        hexe_core::transmuter::Transform::HexEncode,
    )));
    app.act(rc(RecipeCmd::FromPanels));
    assert_eq!(tx(&app).view(), TxView::Recipe);
    assert!(
        app.toast().starts_with("Recipe from 2 panel steps"),
        "{}",
        app.toast()
    );
    let ids: Vec<&str> = view(&app)
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.as_str())
        .collect();
    assert_eq!(ids, ["base64-decode", "hex-encode"]);
    assert_eq!(output(&app), "6869");
}

// ---- share, import, dialogs ---------------------------------------------------

#[test]
fn share_withholds_secrets_unless_ticked_and_import_asks_for_them() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("hmac")));
    app.type_text("6b");
    app.keys("enter");
    app.act(rc(RecipeCmd::Share));
    let screen = app.screen();
    assert!(screen.contains("Share Untitled"), "{screen}");
    assert!(
        screen.contains("[ ] Include secrets (1: HMAC key)"),
        "{screen}"
    );
    assert_screen!(app, "recipe_share");
    app.keys("enter");
    assert_eq!(app.toast(), "Share string copied · 1 secret left out");
    let share = app.state.clipboard.internal().expect("copied").to_owned();
    assert!(share.starts_with("hexe:transmutation:v1:"));
    // Ticked: the help warns, the button says so, Cancel is the default.
    app.act(rc(RecipeCmd::Share));
    let (x, y) = app.find(|t| *t == clicked(Click::Dialog(DialogPart::Check)));
    app.click(x, y);
    let screen = app.screen();
    assert!(
        screen.contains("The string holds 1 secret in clear text"),
        "{screen}"
    );
    assert!(screen.contains("[ Copy with secrets ]"), "{screen}");
    app.keys("esc");
    // Import the withheld string: it loads, one to fill in.
    app.act(rc(RecipeCmd::Import));
    app.paste(&share);
    app.keys("enter");
    assert_eq!(app.toast(), "Imported Untitled · 1 to fill in");
    assert!(app.screen().contains("1 to fill in"), "{}", app.screen());
    app.act(rc(RecipeCmd::NextError));
    assert_eq!(view(&app).expanded(), Some(0));
    // A bad string is refused in the help line.
    app.act(rc(RecipeCmd::Import));
    app.paste("hexe:transmutation:v1:@@@");
    app.keys("enter");
    assert!(app.screen().contains("Not imported ·"), "{}", app.screen());
    app.keys("esc");
}

#[test]
fn details_rename_the_recipe_without_saving() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::Details));
    app.keys("ctrl+u");
    app.type_text("prefs-dark");
    app.keys("tab");
    app.type_text("Flip the theme");
    let (x, y) = app.find(|t| {
        *t == HitTarget::ReleaseButton(Box::new(rc(RecipeCmd::Click(Click::Dialog(
            DialogPart::Confirm,
        )))))
    });
    app.click(x, y);
    assert_eq!(view(&app).recipe().name, "prefs-dark");
    let screen = app.screen();
    assert!(screen.contains("prefs-dark •"), "{screen}");
    assert!(screen.contains("Flip the theme"), "{screen}");
}

// ---- the engine ---------------------------------------------------------------

/// A bake over the inline budget runs on the engine: the Output keeps its
/// bytes and says `baking`, the UI takes actions meanwhile, the result
/// lands through the notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_input_bakes_on_the_engine() {
    let mut rig = RealEngine::start().await;
    let mut app = recipe_app(100, 30);
    app.attach(&rig);
    app.act(rc(RecipeCmd::Add("hex-encode")));
    send(&mut app, &vec![b'a'; 64 * 1024]);
    assert!(view(&app).baking(), "nothing ran inline");
    app.tick(200);
    assert!(
        app.screen().contains("Output · ↻ baking"),
        "{}",
        app.screen()
    );
    app.act(Action::FocusNext);
    app.wait_for_screen(&mut rig, "Output · 128.0 KiB").await;
    rig.shutdown(Duration::from_secs(5)).await;
}

/// QA-3069: Tab on a recipe step's Path argument completes it like every
/// other `Field(Path)`: the ask goes to the engine off the UI thread, and
/// the answer rewrites the field's text and writes the value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tab_completes_a_recipe_path_argument() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("readme.txt"), b"hi").expect("the file");
    let mut rig = RealEngine::start().await;
    let mut app = recipe_app(120, 40);
    app.attach(&rig);
    // No built-in operation declares a Path argument (only plugin
    // operations can), so a test op's registry is injected (TX-T10's way).
    let op: Arc<dyn OpDef> = Arc::new(PathArgOp);
    let registry = OpRegistry::with(vec![op]).expect("the fixture registry");
    recipe_mut(&mut app).set_ops(registry);
    app.act(rc(RecipeCmd::Add(PATH_ARG_OP_ID)));
    app.act(rc(RecipeCmd::EditArg));
    assert_eq!(view(&app).expanded_field(), Some(0));
    // Type a partial path; Tab asks the engine to complete it.
    let typed = format!("{}/read", dir.path().display());
    app.type_text(&typed);
    app.keys("tab");
    let want = format!("{}/readme.txt", dir.path().display());
    for _ in 0..crate::testkit::engine::polls(25) {
        let input = view(&app).form_view().and_then(|f| f.input);
        if input.is_some_and(|i| i.text() == want) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    // The answer rewrote the field's text; the focus stayed (there was
    // something to complete).
    let f = view(&app).form_view().expect("the form is open");
    assert_eq!(f.input.map(|i| i.text()), Some(want.as_str()));
    assert_eq!(view(&app).expanded_field(), Some(0));
    // And the completed text is the argument's value now.
    let value = view(&app)
        .recipe()
        .operations
        .first()
        .and_then(|o| o.args.get("dir"))
        .and_then(serde_json::Value::as_str);
    assert_eq!(value, Some(want.as_str()));
    rig.shutdown(Duration::from_secs(5)).await;
}

/// Save, then Open from the library (the engine's blocking pool), through
/// the dialogs by keyboard and mouse.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn save_as_then_open_round_trips_through_the_library() {
    let lib = tempfile::tempdir().expect("dir");
    let dir = lib.path().join("recipes");
    let d2 = dir.clone();
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.recipes_dir = Some(d2);
    })
    .await;
    let mut app = recipe_app(100, 30);
    app.attach(&rig);
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::Save));
    assert!(app.screen().contains("Save recipe as"), "{}", app.screen());
    app.keys("ctrl+u");
    app.type_text("Prefs Dark");
    assert!(app.screen().contains("prefs-dark.toml"), "{}", app.screen());
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Saved Prefs Dark").await;
    assert_eq!(app.toast(), "Saved Prefs Dark");
    assert!(dir.join("prefs-dark.toml").exists());
    assert!(!view(&app).dirty());
    // A new recipe, then Open picks the saved one.
    app.act(rc(RecipeCmd::New));
    app.act(rc(RecipeCmd::Open));
    app.wait_for_screen(&mut rig, "Prefs Dark · 1 step").await;
    let (x, y) = app.find(|t| *t == clicked(Click::Dialog(DialogPart::Row(0))));
    app.click(x, y);
    app.click(x, y);
    app.wait_for_screen(&mut rig, "Opened Prefs Dark").await;
    assert!(
        app.toast().starts_with("Opened Prefs Dark"),
        "{}",
        app.toast()
    );
    assert_eq!(view(&app).recipe().operations.len(), 1);
    assert!(view(&app).library().is_some());
    rig.shutdown(Duration::from_secs(5)).await;
}
/// Decision 2 (session-only recipe): the quit dialog names an unsaved one.
#[test]
fn the_quit_dialog_names_an_unsaved_recipe() {
    let mut app = recipe_app(100, 30);
    app.keys("ctrl+q");
    assert!(!app.screen().contains("unsaved recipe"), "{}", app.screen());
    app.keys("esc");
    app.act(rc(RecipeCmd::Add("md5")));
    app.keys("ctrl+q");
    assert!(
        app.screen().contains("An unsaved recipe will be lost"),
        "{}",
        app.screen()
    );
    app.keys("esc");
}

/// The Output's text/hex chips and the non-UTF-8 `binary` mark (§4).
#[test]
fn binary_output_says_so_and_switches_to_hex() {
    let mut app = recipe_app(100, 30);
    send(&mut app, b"ff00");
    app.act(rc(RecipeCmd::Add("hex-decode")));
    let screen = app.screen();
    assert!(screen.contains("Output · 2 B · binary"), "{screen}");
    assert!(screen.contains("\\xff"), "escaped: {screen}");
    let (x, y) = app.find(|t| *t == clicked(Click::OutputHex(true)));
    app.click(x, y);
    assert_eq!(view(&app).out_view(), OutView::Hex);
    assert!(app.screen().contains("00000000  ff 00"), "{}", app.screen());
    app.act(rc(RecipeCmd::OutputView));
    assert_eq!(view(&app).out_view(), OutView::Text);
    // A copy of non-UTF-8 bytes says what became of them.
    app.act(rc(RecipeCmd::CopyOutput));
    assert_eq!(app.toast(), "non-UTF-8 bytes became U+FFFD");
}

/// The picker overlay under 100 columns (§2): it owns focus, `b64 ⏎ json ⏎`
/// chains, `Esc` clears the query, then closes.
#[test]
fn the_picker_overlay_chains_adds_and_closes() {
    let mut app = recipe_app(80, 24);
    send(&mut app, b"{\"a\":1}");
    app.act(rc(RecipeCmd::AddOp));
    assert!(view(&app).picker_open());
    assert_screen!(app, "recipe_picker");
    app.type_text("b64 enc");
    app.keys("enter");
    app.type_text("b64 dec");
    app.keys("enter");
    assert_eq!(view(&app).recipe().operations.len(), 2);
    assert_eq!(output(&app), "{\"a\":1}");
    app.keys("esc");
    assert!(view(&app).picker_open(), "the query goes first");
    assert!(view(&app).catalog_query().text().is_empty());
    app.keys("esc");
    assert!(!view(&app).picker_open());
}
/// The wheel scrolls the step list and the catalog, and a redraw keeps the
/// scroll (the selection is only brought back when it moves).
#[test]
fn the_wheel_scrolls_steps_and_operations() {
    let mut app = recipe_app(120, 40);
    for _ in 0..30 {
        app.act(rc(RecipeCmd::Add("upper-case")));
    }
    assert!(app.screen().contains("30 [x]"), "{}", app.screen());
    let (x, y) = app.find_text("Recipe · 30 steps");
    app.wheel(x, y + 3, -5);
    assert!(app.screen().contains(" 1 [x]"), "{}", app.screen());
    app.settle();
    assert!(app.screen().contains(" 1 [x]"), "kept: {}", app.screen());
    // The catalog scrolls under the wheel too.
    assert!(!app.screen().contains("Hex dump"), "{}", app.screen());
    let (x, y) = app.find_text("Favourites");
    app.wheel(x, y + 2, 12);
    assert!(app.screen().contains("Hex dump"), "{}", app.screen());
}
// ---- review fix round (QA / UX TX-T8) -------------------------------------

/// Records the bakes asked for; ids count up from 1.
#[derive(Default)]
struct FakeBakes {
    jobs: std::cell::RefCell<Vec<RecipeJob>>,
    /// Magic searches asked for (TX-T17); ids count up from 1001.
    magic: std::cell::RefCell<Vec<crate::engine::recipe_run::MagicJob>>,
}

impl RecipeApi for FakeBakes {
    fn recipe_run(&self, job: RecipeJob) -> RequestId {
        let mut jobs = self.jobs.borrow_mut();
        jobs.push(job);
        u64::try_from(jobs.len()).unwrap_or(u64::MAX)
    }

    fn recipe_cancel(&self, _id: RequestId) {}

    fn recipe_library(&self, _op: LibraryOp) -> RequestId {
        0
    }

    fn recipe_magic(&self, job: crate::engine::recipe_run::MagicJob) -> RequestId {
        let mut m = self.magic.borrow_mut();
        m.push(job);
        1000 + u64::try_from(m.len()).unwrap_or(u64::MAX)
    }
}

impl FakeBakes {
    /// Runs job `id` as the engine would.
    fn answer(&self, id: RequestId) -> Result<Box<RunOutput>, String> {
        let jobs = self.jobs.borrow();
        let i = usize::try_from(id).unwrap_or(usize::MAX) - 1;
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        Ok(Box::new(jobs[i].run(flag)))
    }
}

/// A view over a 64 KiB input (over the inline budget), auto-bake off,
/// one bake sent to `api`: its id.
fn view_with_a_bake_out(api: &FakeBakes, cx: &mut ToolCx) -> (RecipeView, RequestId) {
    let mut v = RecipeView::default();
    v.command(RecipeCmd::AutoBake, cx);
    v.command(RecipeCmd::Add("hex-encode"), cx);
    v.receive_input(&vec![b'a'; 64 * 1024], cx);
    v.command(RecipeCmd::Bake, cx);
    assert!(v.baking());
    v.tick(cx.now() + Duration::from_secs(1), Some(api));
    assert_eq!(api.jobs.borrow().len(), 1, "sent after the debounce");
    (v, 1)
}

/// QA #1: an edit with auto-bake off while a bake is out: the reply that
/// lands answers for the old recipe and never clears `stale`.
#[test]
fn a_bake_for_an_older_recipe_never_clears_stale() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let (mut v, id) = view_with_a_bake_out(&api, &mut cx);
    v.command(RecipeCmd::Add("upper-case"), &mut cx);
    assert!(v.stale());
    let reply = api.answer(id);
    let now = cx.now();
    v.on_baked(id, &reply, now, &mut cx);
    assert!(v.stale(), "the old bake must not look current");
    assert!(v.output_bytes().is_empty(), "nothing old was shown");
    // Bake now: the new recipe's bake applies.
    v.command(RecipeCmd::Bake, &mut cx);
    v.tick(cx.now() + Duration::from_secs(1), Some(&api));
    let reply = api.answer(2);
    v.on_baked(2, &reply, now, &mut cx);
    assert!(!v.stale());
    assert_eq!(v.output_bytes().len(), 128 * 1024);
    assert!(v.output_bytes().starts_with(b"6161"));
}

/// The value under each step (`None`: no value of its own to show) and what
/// stands in for it.
fn values(v: &RecipeView) -> Vec<(Option<String>, Option<&'static str>)> {
    let (run, states) = (v.own_run(), v.states());
    (0..v.recipe().operations.len())
        .map(|i| {
            let own = render::step_value(v, run, i, &states)
                .map(|s| String::from_utf8_lossy(s.head.get(..4).unwrap_or(&s.head)).into_owned());
            (own, render::step_waits(v, run, i, &states))
        })
        .collect()
}

/// A bake off the UI thread: from the move to the answer no step shows a
/// value, for it would be the one the step in its place made; the same
/// after a bake that fails. An input change keeps each step's own, as old.
#[test]
fn a_moved_step_shows_no_value_until_its_own_bake_lands() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let mut v = RecipeView::default();
    v.command(RecipeCmd::Add("hex-encode"), &mut cx);
    v.command(RecipeCmd::Add("upper-case"), &mut cx);
    v.receive_input(&vec![b'a'; 64 * 1024], &mut cx);
    let baking = (None, Some("↻ baking"));
    let own = |s: &str| (Some(s.to_owned()), None);
    let now = cx.now();
    let sent = |n: u64| now + Duration::from_secs(n);
    v.tick(sent(1), Some(&api));
    v.on_baked(1, &api.answer(1), now, &mut cx);
    assert_eq!(values(&v), [own("6161"), own("6161")]);
    assert!(v.states().iter().all(|s| !s.stale));
    // Moved: nothing is told as another step's, before and after it is sent.
    v.command(RecipeCmd::Click(Click::Move { step: 1, up: true }), &mut cx);
    assert_eq!(values(&v), [baking.clone(), baking.clone()]);
    v.tick(sent(2), Some(&api));
    assert_eq!(values(&v), [baking.clone(), baking]);
    // The bake fails: still nothing, and the old output is marked.
    v.on_baked(2, &Err("the engine stopped".to_owned()), now, &mut cx);
    let not = (None, Some("not baked yet"));
    assert_eq!(values(&v), [not.clone(), not]);
    assert!(v.stale());
    v.command(RecipeCmd::Bake, &mut cx);
    v.tick(sent(3), Some(&api));
    v.on_baked(3, &api.answer(3), now, &mut cx);
    assert_eq!(values(&v), [own("AAAA"), own("4141")]);
    assert!(!v.stale());
    // Another input, the same steps: their own values, drawn as old.
    v.receive_input(&vec![b'b'; 64 * 1024], &mut cx);
    assert_eq!(values(&v), [own("AAAA"), own("4141")]);
    assert!(v.states().iter().all(|s| s.stale));
    v.tick(sent(4), Some(&api));
    v.on_baked(4, &api.answer(4), now, &mut cx);
    assert_eq!(values(&v), [own("BBBB"), own("4242")]);
    assert!(v.states().iter().all(|s| !s.stale));
}

/// A plugin's operation as one version of its code has it: the version,
/// then the first byte of the input.
#[derive(Debug)]
struct Version(&'static str);

const VERSION_ID: &str = "version-fixture";

impl OpDef for Version {
    fn meta(&self) -> hexe_core::ops::OpMeta<'_> {
        hexe_core::ops::OpMeta {
            id: VERSION_ID,
            title: "Version fixture",
            group: hexe_core::ops::OpGroup::Text,
            help: "A test operation that is reloaded",
            description: "Test fixture: says which version of it ran.",
            names: &[],
            keywords: &[],
            args: &[],
            flow: false,
            plugin: false,
            checks: &[],
        }
    }

    fn static_args(&self) -> Option<&'static [hexe_core::ops::ArgSpec<'static>]> {
        Some(&[])
    }

    fn build(
        &self,
        _args: &hexe_core::ops::Args,
    ) -> Result<Box<dyn hexe_core::ops::Operation>, hexe_core::ops::ArgsError> {
        Ok(Box::new(VersionRun(self.0)))
    }
}

#[derive(Debug)]
struct VersionRun(&'static str);

impl hexe_core::ops::Operation for VersionRun {
    fn id(&self) -> &str {
        VERSION_ID
    }

    fn apply_within(
        &self,
        input: &[u8],
        _limit: usize,
    ) -> Result<Vec<u8>, hexe_core::ops::OpError> {
        let mut out = self.0.as_bytes().to_vec();
        out.extend(input.first());
        Ok(out)
    }
}

/// A view over version 1 of the operation, its registry and slot; `a` is
/// baked (job 1).
fn versioned(
    api: &FakeBakes,
    cx: &mut ToolCx,
) -> (RecipeView, OpRegistry, hexe_core::ops::LiveSlot) {
    let ops = OpRegistry::live();
    let alive = || Arc::new(std::sync::atomic::AtomicBool::new(true));
    let slot = ops.add(Arc::new(Version("v1")), alive()).expect("added");
    let mut v = RecipeView::default();
    v.set_ops(ops.clone());
    v.command(RecipeCmd::Add(VERSION_ID), cx);
    v.receive_input(&vec![b'a'; 64 * 1024], cx);
    let now = cx.now();
    v.tick(now + Duration::from_secs(1), Some(api));
    v.on_baked(1, &api.answer(1), now, cx);
    assert_eq!(v.output_bytes(), b"v1a");
    (v, ops, slot)
}

fn reload(ops: &OpRegistry, slot: hexe_core::ops::LiveSlot) {
    ops.remove(slot);
    let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    ops.add(Arc::new(Version("v2")), alive).expect("added");
}

fn landed(api: &FakeBakes, id: RequestId) -> EngineNotice {
    EngineNotice::RecipeBaked {
        request: id,
        result: api.answer(id),
    }
}

/// A plugin reloaded while a bake is out, noticed by a tick first: what the
/// old code made is never shown as current, and the new code is run.
#[test]
fn a_plugin_reload_during_a_bake_bakes_again() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let (mut v, ops, slot) = versioned(&api, &mut cx);
    let now = cx.now();
    let sent = |n: u64| now + Duration::from_secs(n);
    v.receive_input(&vec![b'b'; 64 * 1024], &mut cx);
    v.tick(sent(2), Some(&api));
    assert_eq!(api.jobs.borrow().len(), 2, "on the engine");
    reload(&ops, slot);
    v.tick(sent(3), Some(&api));
    assert_eq!(values(&v), [(None, Some("↻ baking"))]);
    assert!(v.stale());
    v.on_engine(&landed(&api, 2), &mut cx);
    assert_eq!(v.output_bytes(), b"v1a", "the old code's answer is dropped");
    assert_eq!(values(&v), [(None, Some("↻ baking"))]);
    assert!(v.stale());
    v.tick(sent(4), Some(&api));
    v.on_engine(&landed(&api, 3), &mut cx);
    assert_eq!(v.output_bytes(), b"v2b");
    assert_eq!(values(&v), [(Some("v2b".to_owned()), None)]);
    assert!(!v.stale());
}

/// Reloaded before a bake that is due was sent: the bake runs the new code,
/// and one is enough. With nothing under way, the shown result is marked.
#[test]
fn a_plugin_reload_before_a_bake_is_sent_needs_one_bake() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let (mut v, ops, slot) = versioned(&api, &mut cx);
    let now = cx.now();
    v.receive_input(&vec![b'b'; 64 * 1024], &mut cx);
    reload(&ops, slot);
    v.tick(now + Duration::from_secs(2), Some(&api));
    v.on_engine(&landed(&api, 2), &mut cx);
    assert_eq!(v.output_bytes(), b"v2b");
    assert_eq!(values(&v), [(Some("v2b".to_owned()), None)]);
    assert!(!v.stale() && !v.baking());
    ops.touch();
    v.tick(now + Duration::from_secs(3), Some(&api));
    assert!(v.stale(), "no bake asked for yet");
    assert_eq!(values(&v), [(None, Some("not baked yet"))]);
}

/// A bake the user cancelled is caught up on when auto-bake is turned on
/// again; one that is out already is not started a second time.
#[test]
fn auto_bake_turned_on_again_bakes_what_was_cancelled() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let mut v = RecipeView::default();
    v.command(RecipeCmd::Add("hex-encode"), &mut cx);
    v.receive_input(&vec![b'a'; 64 * 1024], &mut cx);
    v.command(RecipeCmd::Cancel, &mut cx);
    assert!(v.cancelled() && !v.baking());
    v.command(RecipeCmd::AutoBake, &mut cx);
    assert!(!v.baking(), "turned off");
    v.command(RecipeCmd::AutoBake, &mut cx);
    assert!(v.baking() && !v.cancelled());
    v.tick(cx.now() + Duration::from_secs(1), Some(&api));
    assert_eq!(api.jobs.borrow().len(), 1);
    v.command(RecipeCmd::AutoBake, &mut cx);
    v.command(RecipeCmd::AutoBake, &mut cx);
    v.tick(cx.now() + Duration::from_secs(2), Some(&api));
    assert_eq!(api.jobs.borrow().len(), 1, "still the same bake");
}

/// QA #12: a cancelled bake says so, and its late reply changes nothing.
#[test]
fn a_cancelled_bake_ignores_its_late_reply() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let (mut v, id) = view_with_a_bake_out(&api, &mut cx);
    v.command(RecipeCmd::Cancel, &mut cx);
    assert!(v.cancelled());
    assert!(!v.baking());
    let reply = api.answer(id);
    let now = cx.now();
    v.on_baked(id, &reply, now, &mut cx);
    assert!(
        v.output_bytes().is_empty(),
        "the cancelled bake shows nothing"
    );
    assert!(v.cancelled());
}

/// QA #5: deleting another step while a field is being typed in keeps
/// what was typed. UX U3: the form collapses with the selection.
#[test]
fn deleting_another_step_keeps_the_field_being_typed() {
    let mut app = recipe_app(120, 40);
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::Add("find-replace")));
    app.act(rc(RecipeCmd::EditArg));
    app.type_text("abc");
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 0,
        part: StepPart::Delete,
    })));
    let ops = &view(&app).recipe().operations;
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].op, "find-replace");
    assert_eq!(ops[0].args.get("find"), Some(&serde_json::json!("abc")));
}

/// QA #6: a mouse edit during a field session, then undo: each undo step
/// is its own (the field's session never pops another's entry).
#[test]
fn a_mouse_edit_during_a_field_session_keeps_undo_in_order() {
    let mut app = recipe_app(120, 40);
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::Add("find-replace")));
    app.act(rc(RecipeCmd::EditArg));
    app.type_text("x");
    // Switch step 0 off by its [x] while the field is open.
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 0,
        part: StepPart::Switch,
    })));
    assert!(!view(&app).recipe().operations[0].enabled);
    // The field kept its text; Esc now has no session to revert.
    app.keys("esc");
    let find = |app: &App| view(app).recipe().operations[1].args.get("find").cloned();
    assert_eq!(find(&app), Some(serde_json::json!("x")));
    assert!(!view(&app).recipe().operations[0].enabled);
    // Undo: the switch first, then the typing.
    app.act(rc(RecipeCmd::Undo));
    assert!(view(&app).recipe().operations[0].enabled);
    assert_eq!(find(&app), Some(serde_json::json!("x")));
    app.act(rc(RecipeCmd::Undo));
    assert_eq!(find(&app), None);
    // A field session reverted with Esc drops exactly its own entry.
    app.act(rc(RecipeCmd::Redo));
    let before = view(&app).undo_len();
    app.act(rc(RecipeCmd::EditArg));
    app.type_text("yy");
    app.keys("esc");
    assert_eq!(view(&app).undo_len(), before);
}

/// QA #7: a dialog whose request cannot be sent (no engine) says so; it
/// never stays `Working…`.
#[test]
fn a_dialog_without_an_engine_says_so_instead_of_working() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::Export));
    app.keys("enter");
    let screen = app.screen();
    assert!(
        screen.contains("Not exported · the engine is still starting"),
        "{screen}"
    );
    assert!(!screen.contains("Working…"), "{screen}");
    assert!(!view(&app).dialog().is_some_and(|d| d.busy));
}

/// QA #10: a share string cut by the field's cap is never decoded.
#[test]
fn a_paste_too_long_for_the_field_is_refused() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Import));
    let long = format!("hexe:transmutation:v1:{}", "A".repeat(4000));
    app.paste(&long);
    app.keys("enter");
    assert!(
        app.screen().contains("Not imported · too long to paste"),
        "{}",
        app.screen()
    );
}

/// UX U1: with the default keymap the step list's status line names keys
/// (Enter edits, the menu reaches the rest). U9: a choice says where it is.
#[test]
fn the_status_line_names_bound_keys_and_a_choice_its_place() {
    let mut app = recipe_app(160, 45);
    app.act(rc(RecipeCmd::Add("hmac")));
    app.keys("esc");
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("edit"), "{status}");
    assert!(status.contains("menu"), "{status}");
    app.act(rc(RecipeCmd::EditArg));
    assert!(app.screen().contains(" of "), "{}", app.screen());
    // Space on the choice lists every choice in a menu.
    app.keys("tab");
    app.keys("space");
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Menu(_))),
        "{}",
        app.screen()
    );
    app.keys("esc");
}

/// UX U11: `Add step: …` rows need a query and the recipe view.
#[test]
fn add_step_rows_show_only_for_a_query_in_the_recipe_view() {
    let has = |p: &crate::palette::Palette| {
        p.entries()
            .iter()
            .any(|e| e.action.id() == "transmuter.recipe.add.base64-decode")
    };
    let mut p = crate::palette::Palette::new().with_recipe_adds(true);
    assert!(!has(&p), "never with an empty query");
    p.query = "add step base64 dec".into();
    assert!(has(&p));
    let mut q = crate::palette::Palette::new();
    q.query = "add step base64 dec".into();
    assert!(!has(&q), "not outside the recipe view");
}

/// The library over the engine: QA #2 (`•` compares with what was
/// written), #3 (one request per dialog), #4 (a taken name is refused, not
/// renamed), #12 (a hostile folder lists without a panic).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn library_requests_are_one_at_a_time_and_never_rename() {
    let lib = tempfile::tempdir().expect("dir");
    let dir = lib.path().join("recipes");
    let d2 = dir.clone();
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.recipes_dir = Some(d2);
    })
    .await;
    let mut app = recipe_app(100, 30);
    app.attach(&rig);
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::Save));
    app.keys("ctrl+u");
    app.type_text("prefs-dark");
    // Enter twice before the answer: one file.
    app.keys("enter");
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Saved prefs-dark").await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    let files = || {
        let mut v: Vec<String> = std::fs::read_dir(&dir)
            .map(|r| {
                r.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    };
    assert_eq!(files(), ["prefs-dark.toml"]);
    assert!(!view(&app).dirty());
    // Save, then an edit before the answer lands: still unsaved.
    app.act(rc(RecipeCmd::Add("upper-case")));
    app.act(rc(RecipeCmd::Save));
    app.act(rc(RecipeCmd::Add("lower-case")));
    // The first save's toast may still be up: wait for this one's answer.
    for _ in 0..crate::testkit::engine::polls(25) {
        if view(&app).saving.is_none() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    assert_eq!(app.toast(), "Saved prefs-dark");
    assert!(view(&app).dirty(), "the edit after the save is not saved");
    app.keys("ctrl+q");
    assert!(app.screen().contains("An unsaved recipe will be lost"));
    app.keys("esc");
    // Save as onto the taken name: refused in place, nothing renamed.
    app.act(rc(RecipeCmd::New));
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::SaveAs));
    app.keys("ctrl+u");
    app.type_text("prefs-dark");
    app.keys("enter");
    // TX-T9: `Replace "prefs-dark"?` asks first (Cancel the default);
    // Esc keeps the file and the refusal stays in place.
    app.wait_for_screen(&mut rig, "Replace \"prefs-dark\"?")
        .await;
    assert_eq!(
        view(&app).dialog().and_then(|d| d.note.clone()).as_deref(),
        Some("Not saved · prefs-dark already exists · Save as… picks another name"),
        "{}",
        app.screen()
    );
    assert!(app
        .screen()
        .contains("prefs-dark.toml in the library will be overwritten"));
    app.keys("enter");
    assert!(app.screen().contains("already exists · Save as… picks"));
    assert_eq!(files(), ["prefs-dark.toml"]);
    app.keys("esc");
    // A hostile folder: garbage and an odd name are listed, disabled.
    std::fs::write(dir.join("garbage.toml"), b"\xff\xfe [[").expect("w");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let odd = std::ffi::OsStr::from_bytes(b"odd-\xff.toml");
        std::fs::write(dir.join(odd), b"id = 'x'\nsteps = []\n").expect("w");
    }
    app.act(rc(RecipeCmd::Open));
    app.wait_for_screen(&mut rig, "! garbage.toml").await;
    // Open twice before the answer: one replace, one undo step.
    let undo = view(&app).undo_len();
    let row = view(&app)
        .dialog()
        .map(|d| {
            d.open_rows()
                .iter()
                .position(|e| e.file_name == "prefs-dark.toml")
                .unwrap_or(0)
        })
        .unwrap_or(0);
    for _ in 0..row {
        app.keys("down");
    }
    app.keys("enter");
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Opened prefs-dark").await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert!(
        app.toast().starts_with("Opened prefs-dark"),
        "{}",
        app.toast()
    );
    assert_eq!(view(&app).undo_len(), undo + 1);
    rig.shutdown(Duration::from_secs(5)).await;
}
/// UX U10 + the sensitive default: once Include secrets is ticked Enter
/// cancels (Cancel is the default); Tab reaches Copy with secrets; the
/// status line names the dialog's keys.
#[test]
fn a_ticked_share_dialog_cancels_on_enter_and_copies_from_its_button() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("hmac")));
    app.type_text("6b");
    app.keys("enter");
    app.act(rc(RecipeCmd::Share));
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(
        status.contains("Space secrets · Enter copy · Esc cancel"),
        "{status}"
    );
    app.keys("space");
    app.keys("enter");
    assert!(view(&app).dialog().is_none(), "Enter cancelled");
    assert!(app.state.clipboard.internal().is_none(), "nothing copied");
    // Tab to [ Copy with secrets ], then Enter.
    app.act(rc(RecipeCmd::Share));
    app.keys("space");
    app.keys("tab");
    app.keys("enter");
    assert_eq!(app.toast(), "Share string copied · with 1 secret");
}
// ---- real-app test round (QA-TX8-T1…T13) ----------------------------------

/// The decode, find, encode recipe of the practice task with the preview
/// on step 3, at `w`x`h`.
fn previewing_step_3(w: u16, h: u16) -> App {
    let mut app = recipe_app(w, h);
    prefs(&mut app);
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 2,
        part: StepPart::Grip,
    })));
    app.act(rc(RecipeCmd::PreviewStep));
    assert_eq!(output(&app), DARK);
    app
}

/// QA-TX8-T4 (major): the preview follows the selection by keyboard and
/// the bytes are always the step's the rule names.
#[test]
fn the_preview_follows_the_selection_by_keyboard() {
    let mut app = previewing_step_3(120, 40);
    app.keys("up");
    assert_eq!(output(&app), "{\"theme\":\"dark\"}");
    assert!(
        app.screen().contains("after step 2 of 3"),
        "{}",
        app.screen()
    );
    app.keys("up");
    assert_eq!(output(&app), "{\"theme\":\"light\"}");
    assert!(
        app.screen().contains("after step 1 of 3"),
        "{}",
        app.screen()
    );
}

/// QA-TX8-T4 by mouse: a row click previews that row.
#[test]
fn the_preview_follows_the_selection_by_mouse() {
    let mut app = previewing_step_3(120, 40);
    let (x, y) = app.find_text("Base64 decode");
    app.click(x, y);
    assert_eq!(output(&app), "{\"theme\":\"light\"}");
    assert!(
        app.screen().contains("after step 1 of 3"),
        "{}",
        app.screen()
    );
}

/// QA-TX8-T4 off-thread: while a moved preview is baking, the old step's
/// bytes are not shown under the new step's label.
#[test]
fn a_moved_preview_shows_no_other_steps_bytes_while_it_bakes() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let mut v = RecipeView::default();
    v.command(RecipeCmd::Add("hex-encode"), &mut cx);
    v.command(RecipeCmd::Add("upper-case"), &mut cx);
    v.receive_input(&vec![b'a'; 64 * 1024], &mut cx);
    v.tick(cx.now() + Duration::from_secs(1), Some(&api));
    let reply = api.answer(1);
    let now = cx.now();
    v.on_baked(1, &reply, now, &mut cx);
    v.command(RecipeCmd::PreviewStep, &mut cx);
    v.tick(cx.now() + Duration::from_secs(2), Some(&api));
    v.on_baked(2, &api.answer(2), now, &mut cx);
    assert_eq!(v.shown_preview().map(|p| p.step), Some(1));
    // Up: step 1 is asked for; until it lands the shown bytes are step 2's
    // and say so.
    v.handle(&Action::ScrollUp, &mut cx);
    assert_eq!(v.preview().map(|p| p.step), Some(0));
    assert_eq!(v.shown_preview().map(|p| p.step), Some(1));
    assert!(v.baking());
    v.tick(cx.now() + Duration::from_secs(3), Some(&api));
    v.on_baked(3, &api.answer(3), now, &mut cx);
    assert_eq!(v.shown_preview().map(|p| p.step), Some(0));
    assert!(v.output_bytes().starts_with(b"6161"));
}

/// QA-TX8-T5: Esc cancels a step drag; the release then moves nothing.
#[test]
fn esc_cancels_a_step_drag() {
    let mut app = recipe_app(120, 40);
    for op in ["md5", "upper-case", "lower-case"] {
        app.act(rc(RecipeCmd::Add(op)));
    }
    let grip = |app: &App, step: u16| {
        app.find(|t| {
            *t == clicked(Click::Step {
                step,
                part: StepPart::Grip,
            })
        })
    };
    let from = grip(&app, 0);
    let to = grip(&app, 2);
    app.press(from.0, from.1);
    app.event(crossterm::event::Event::Mouse(
        crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
            column: to.0,
            row: to.1,
            modifiers: crossterm::event::KeyModifiers::NONE,
        },
    ));
    assert!(view(&app).drop_line().is_some());
    app.keys("esc");
    app.release(to.0, to.1);
    let ids: Vec<&str> = view(&app)
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.as_str())
        .collect();
    assert_eq!(ids, ["md5", "upper-case", "lower-case"]);
}

/// QA-TX8-T7: the bake timer comes due and advances; an empty Output
/// says it is baking.
#[test]
fn the_bake_timer_advances_and_an_empty_output_says_baking() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let mut v = RecipeView::default();
    v.command(RecipeCmd::Add("hex-encode"), &mut cx);
    v.receive_input(&vec![b'a'; 64 * 1024], &mut cx);
    let t0 = cx.now() + Duration::from_secs(1);
    v.tick(t0, Some(&api));
    let due = v.deadline().expect("a tick is wanted while baking");
    assert!(due <= t0 + Duration::from_millis(100));
    v.tick(due, Some(&api));
    assert_eq!(v.running_for(), Some(Duration::from_millis(100)));
    let next = v.deadline().expect("again");
    assert!(next > due);
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Add("hex-encode")));
    send(&mut app, &vec![b'a'; 64 * 1024]);
    assert!(
        app.screen().contains("Baking 64.0 KiB…"),
        "{}",
        app.screen()
    );
}

/// QA-TX8-T8: an empty recipe's Enter opens the picker; Esc cancels a bake.
#[test]
fn enter_on_an_empty_recipe_opens_the_picker() {
    let mut app = recipe_app(80, 24);
    app.keys("enter");
    assert!(view(&app).picker_open());
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("add"), "{status}");
    app.keys("esc");
    app.keys("esc");
    app.act(rc(RecipeCmd::Add("hex-encode")));
    send(&mut app, &vec![b'a'; 64 * 1024]);
    assert!(view(&app).baking());
    app.keys("esc");
    assert!(!view(&app).baking());
    assert!(view(&app).cancelled());
}

/// QA-TX8-T10 / T3: a withheld secret reads `withheld · fill in`; a secret
/// with a value keeps its format chip at 80 columns; a format that would
/// need control characters is passed over.
#[test]
fn secrets_show_withheld_and_their_format() {
    let mut app = recipe_app(80, 24);
    let mut r = hexe_core::recipe::Recipe::new("w");
    r.operations.push(
        hexe_core::recipe::RecipeOp::new("hmac")
            .with_args(serde_json::json!({"key": {"secret": "hmac key"}})),
    );
    let share = hexe_core::recipe::share::encode_recipe(&r);
    app.act(rc(RecipeCmd::Import));
    app.paste(&share);
    app.keys("enter");
    app.act(rc(RecipeCmd::NextError));
    let screen = app.screen();
    assert!(screen.contains("hex ▾ withheld"), "{screen}");
    assert!(!screen.contains("secret ▾"), "{screen}");
    app.type_text("0011223344");
    app.keys("enter");
    app.act(rc(RecipeCmd::EditArg));
    assert!(app.screen().contains("hex ▾"), "{}", app.screen());
    // hex → base64 → (utf8 has control bytes: passed over) → latin1? no:
    // never a format holding control characters.
    for _ in 0..6 {
        app.act(rc(RecipeCmd::ArgFormat));
        let v = view(&app).recipe().operations[0].args.get("key").cloned();
        let (_, text) = model::source_of(v.as_ref()).expect("value");
        assert!(!text.chars().any(char::is_control), "{text:?}");
    }
}

/// QA-TX8-T3: PBKDF2's salt and its random button fit at 80 columns.
#[test]
fn every_field_and_button_is_reachable_at_80_columns() {
    let mut app = recipe_app(80, 24);
    app.act(rc(RecipeCmd::Add("pbkdf2")));
    let salt = model::fields(view(&app).ops(), &view(&app).recipe().operations[0])
        .iter()
        .position(|(s, _)| s.key == "salt")
        .expect("salt");
    let target = clicked(Click::Field {
        step: 0,
        field: u8::try_from(salt).expect("small"),
        part: FieldPart::Random,
    });
    let (x, y) = app.find(|t| *t == target);
    app.click(x, y);
    let v = view(&app).recipe().operations[0].args.get("salt").cloned();
    assert!(v.is_some(), "{}", app.screen());
}

/// QA-TX8-T2: undo and Recipe from panels collapse the form.
#[test]
fn a_recipe_replacement_collapses_the_form() {
    let mut app = recipe_app(120, 40);
    app.act(rc(RecipeCmd::Add("md5")));
    app.act(rc(RecipeCmd::Add("find-replace")));
    app.act(rc(RecipeCmd::EditArg));
    assert_eq!(view(&app).expanded(), Some(1));
    app.keys("esc");
    app.act(rc(RecipeCmd::Undo));
    assert_eq!(view(&app).expanded(), None);
    app.act(rc(RecipeCmd::Redo));
    app.act(rc(RecipeCmd::EditArg));
    app.act(rc(RecipeCmd::New));
    assert_eq!(view(&app).expanded(), None);
}

/// QA-TX8-T12: right-click on empty Recipe space is the recipe's menu.
#[test]
fn right_click_below_the_steps_is_the_recipe_menu() {
    let mut app = recipe_app(120, 40);
    app.act(rc(RecipeCmd::Add("md5")));
    let (x, y) = app.find_text("MD5");
    app.right_click(x, y + 5);
    let screen = app.screen();
    assert!(screen.contains("Import…"), "{screen}");
    assert!(screen.contains("Export…"), "{screen}");
    app.keys("esc");
}

/// QA-TX8-T11: the picker opens with its highlight on screen.
#[test]
fn the_picker_opens_with_the_highlight_on_screen() {
    let mut app = recipe_app(160, 45);
    app.act(rc(RecipeCmd::AddOp));
    app.type_text("hmac");
    app.keys("ctrl+u");
    for _ in 0..60 {
        app.keys("down");
    }
    app.resize(70, 24);
    app.act(rc(RecipeCmd::AddOp));
    assert!(app.screen().contains("┃▸ "), "{}", app.screen());
}

/// QA-TX8-T6: a filter with no match says so, with no `(unbound)`.
#[test]
fn the_open_picker_says_when_a_filter_matches_nothing() {
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Open));
    if let Some(d) = app
        .state
        .tools
        .builtin_mut(ToolId::Transmuter)
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Transmuter>())
        .and_then(|t| t.recipe_view_mut().dialog_mut())
    {
        d.library(&hexe_core::recipe::LibraryScan::default());
    }
    app.type_text("zzz");
    let screen = app.screen();
    assert!(screen.contains("No recipe matches \"zzz\""), "{screen}");
    assert!(!screen.contains("(unbound)"), "{screen}");
}

/// QA-TX8-T13: in the recipe view `import recipe` ranks the Transmuter
/// row first; a Details name error names the field.
#[test]
fn the_recipe_view_ranks_its_own_rows_first() {
    let mut p = crate::palette::Palette::new().with_recipe_adds(true);
    p.query = "import recipe".into();
    let first = p.entries().first().map(|e| e.action.id());
    assert_eq!(first, Some("transmuter.recipe.import"));
    let mut app = recipe_app(100, 30);
    app.act(rc(RecipeCmd::Details));
    app.keys("ctrl+u");
    app.type_text(&"n".repeat(90));
    app.keys("enter");
    assert!(app.screen().contains("Name is over 80"), "{}", app.screen());
}

// ---- TX-T10: plugin operations ------------------------------------------------

fn recipe_mut(app: &mut App) -> &mut RecipeView {
    app.state
        .tools
        .builtin_mut(ToolId::Transmuter)
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Transmuter>())
        .map(Transmuter::recipe_view_mut)
        .expect("the transmuter")
}

/// TX-T10: a loaded plugin's operation is in the picker (marked `◇
/// <plugin>`, under Plugins) and has its `Add step:` palette row; it is
/// added by the palette's action and by double click; unloaded, it leaves
/// the picker and the palette, the steps it left read `plugin not loaded`
/// and are not run, and its add action says why.
#[test]
fn plugin_operations_come_and_go_with_their_plugin() {
    use hexe_core::plugin::demo::{demo_plugin, DEMO_ROT_N_ID};
    use hexe_core::plugin::{PluginHost, PluginRegistry};
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).expect("loads");
    let mut app = recipe_app(120, 40);
    recipe_mut(&mut app).set_ops(registry.operations());
    send(&mut app, b"Hello");

    // The picker lists it, marked.
    app.act(rc(RecipeCmd::AddOp));
    app.type_text("rot");
    let screen = app.screen();
    assert!(screen.contains("ROT-n (demo) ◇ hexe.demo"), "{screen}");
    assert_screen!(app, "recipe_plugin_op_in_picker");
    // Its palette row, for a query in the recipe view.
    let adds = cmd::plugin_adds(&registry.operations(), "◇");
    assert_eq!(adds.len(), 1);
    let (add, label) = adds[0].clone();
    assert_eq!(add.meta().0, "transmuter.recipe.add.plugin.hexe.demo.rot-n");
    let row = |p: &crate::palette::Palette| {
        p.entries()
            .iter()
            .any(|e| e.action == rc(add) && e.label == label)
    };
    let mut p = crate::palette::Palette::new()
        .with_recipe_adds(true)
        .with_runtime(vec![(rc(add), label.clone())]);
    p.query = "add step rot".into();
    assert!(row(&p), "the plugin's Add step row");

    // Added by the palette's action, then by double click on the row.
    app.act(rc(add));
    let (x, y) = app.find_text("ROT-n (demo) ◇");
    app.dbl(x, y);
    let ops: Vec<String> = view(&app)
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.clone())
        .collect();
    assert_eq!(
        ops,
        vec![DEMO_ROT_N_ID.to_owned(), DEMO_ROT_N_ID.to_owned()]
    );
    assert_eq!(view(&app).rows()[0].plugin.as_deref(), Some("hexe.demo"));

    // Unloaded: gone from the picker and the palette; the steps stay,
    // marked and refused.
    assert!(host.unload("hexe.demo"));
    app.act(rc(RecipeCmd::Bake));
    assert!(cmd::plugin_adds(&registry.operations(), "◇").is_empty());
    assert!(!view(&app)
        .catalog_lines()
        .iter()
        .any(|l| matches!(l, CatLine::Op { entry, .. } if entry.plugin)));
    assert_eq!(view(&app).recipe().operations.len(), 2, "never dropped");
    assert_eq!(view(&app).rows()[0].plugin.as_deref(), Some("hexe.demo"));
    let errors = &view(&app).problems().errors;
    assert!(
        errors
            .iter()
            .any(|(_, m)| m == "plugin hexe.demo not loaded or off · load it in Extensions"),
        "{errors:?}"
    );
    // The reason is cut in a narrow column; a wider one shows it.
    app.resize(160, 45);
    assert!(
        app.screen().contains("not loaded or off"),
        "{}",
        app.screen()
    );
    // Its add action now only says why.
    app.act(rc(add));
    assert_eq!(view(&app).recipe().operations.len(), 2);
    assert!(app.toast().contains("Plugin not loaded"), "{}", app.toast());

    // Loaded again: the same steps build.
    host.load(demo_plugin()).expect("loads again");
    app.act(rc(RecipeCmd::Bake));
    assert!(view(&app).problems().errors.is_empty());
}

// ---- TX-T17: Suggest recipe (Magic) --------------------------------------------

/// Base64 of hex of `hello world`.
const LAYERED: &str = "Njg2NTZjNmM2ZjIwNzc2ZjcyNmM2NA==";

fn magic_report(input: &[u8]) -> Box<hexe_core::ops::magic::MagicReport> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let cx = hexe_core::ops::OpCx {
        limit: 1 << 20,
        cancel: &cancel,
        deadline: None,
        memory: u64::MAX,
    };
    Box::new(
        hexe_core::ops::magic::search(input, &hexe_core::ops::magic::MagicOptions::default(), &cx)
            .expect("ran"),
    )
}

/// Lands `report` as the open overlay's answer (the testkit app has no
/// engine; the engine path is tested in `engine::recipe_run`).
fn land(app: &mut App, report: Box<hexe_core::ops::magic::MagicReport>) {
    let v = recipe_mut(app);
    if let Some(s) = v.suggest.as_mut() {
        s.request = Some(4242);
        s.due = None;
    }
    v.on_suggested(4242, &Ok(report));
    app.state.dirty = true;
    app.settle();
}

/// Suggest on an empty recipe: the overlay names the input, the candidates
/// rank Base64 then Hex first, Enter inserts both steps as one undo step,
/// and the output is the plain text.
#[test]
fn suggest_inserts_the_best_recipe_as_one_undo_step() {
    let mut app = recipe_app(100, 30);
    send(&mut app, LAYERED.as_bytes());
    app.act(rc(RecipeCmd::Suggest));
    assert!(view(&app).suggest().is_some());
    assert!(view(&app).modal_open());
    assert_eq!(
        view(&app).pane_chain(RECIPE),
        [Context::TextInput, Context::TransmuterRecipe]
    );
    land(&mut app, magic_report(LAYERED.as_bytes()));
    let screen = app.screen();
    assert!(
        screen.contains("Suggest recipe · for the input"),
        "{screen}"
    );
    assert!(screen.contains("▸ Base64 decode → Hex decode"), "{screen}");
    assert!(screen.contains("hello world"), "{screen}");
    let undo = view(&app).undo_len();
    app.keys("enter");
    assert!(view(&app).suggest().is_none());
    let ops: Vec<&str> = view(&app)
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.as_str())
        .collect();
    assert_eq!(ops, ["base64-decode", "hex-decode"]);
    assert_eq!(view(&app).undo_len(), undo + 1, "one undo step");
    assert_eq!(output(&app), "hello world");
    assert!(app.toast().contains("Inserted 2 steps"), "{}", app.toast());
    app.act(rc(RecipeCmd::Undo));
    assert!(view(&app).recipe().operations.is_empty());
}

/// The insertion point is after the selected step: the job runs the steps
/// above it, and the chosen steps go there.
#[test]
fn suggest_searches_and_inserts_after_the_selected_step() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let mut v = RecipeView::default();
    v.receive_input(b"68656c6c6f", &mut cx);
    v.command(RecipeCmd::Add("upper-case"), &mut cx);
    v.command(RecipeCmd::Add("lower-case"), &mut cx);
    v.select(0);
    v.command(RecipeCmd::Suggest, &mut cx);
    v.tick(cx.now(), Some(&api));
    let jobs = api.magic.borrow();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].stop_after, Some(1), "after step 1");
    assert!(jobs[0].recipe.is_some());
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let report = jobs[0].run(flag).expect("searched");
    drop(jobs);
    v.on_suggested(1001, &Ok(Box::new(report)));
    let top = v.suggest().and_then(|s| s.selected()).expect("a candidate");
    assert_eq!(top.steps[0].op, "hex-decode");
    v.handle(&Action::Confirm, &mut cx);
    let ops: Vec<&str> = v
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.as_str())
        .collect();
    assert_eq!(ops, ["upper-case", "hex-decode", "lower-case"]);
    assert_eq!(v.selected(), Some(1));
}

/// A crib edit waits for the debounce, then sends a new search with the
/// crib; a reply for the old one is ignored. Intensive re-sends at once.
#[test]
fn the_crib_and_intensive_send_a_new_search() {
    let api = FakeBakes::default();
    let mut cx = ToolCx::default();
    let mut v = RecipeView::default();
    v.receive_input(LAYERED.as_bytes(), &mut cx);
    // Without an engine it says so instead of searching for ever.
    v.command(RecipeCmd::Suggest, &mut cx);
    v.tick(cx.now(), None);
    assert!(matches!(
        v.suggest().map(|s| &s.state),
        Some(SuggestState::Failed(m)) if m.contains("engine is still starting")
    ));
    v.handle(&Action::Cancel, &mut cx);
    v.command(RecipeCmd::Suggest, &mut cx);
    v.tick(cx.now(), Some(&api));
    assert_eq!(api.magic.borrow().len(), 1);
    v.handle(&Action::Paste("WORLD".into()), &mut cx);
    v.tick(cx.now(), Some(&api));
    assert_eq!(api.magic.borrow().len(), 1, "debounced");
    // The first search's reply is for the old crib.
    v.on_suggested(1001, &Ok(magic_report(LAYERED.as_bytes())));
    assert!(matches!(
        v.suggest().map(|s| &s.state),
        Some(SuggestState::Searching)
    ));
    v.tick(cx.now() + Duration::from_secs(1), Some(&api));
    assert_eq!(api.magic.borrow().len(), 2);
    assert_eq!(api.magic.borrow()[1].options.crib, "WORLD");
    v.handle(
        &rc(RecipeCmd::Click(Click::Suggest(DialogPart::Check))),
        &mut cx,
    );
    v.tick(cx.now() + Duration::from_secs(1), Some(&api));
    assert_eq!(api.magic.borrow().len(), 3);
    assert!(api.magic.borrow()[2].options.intensive);
    // Esc closes and nothing changed.
    v.handle(&Action::Cancel, &mut cx);
    assert!(v.suggest().is_none());
    assert!(v.recipe().operations.is_empty());
}

/// By mouse: a click selects a row, a second click on it inserts; Close
/// closes; the menu of the recipe area offers it.
#[test]
fn suggest_by_mouse() {
    let mut app = recipe_app(120, 40);
    send(&mut app, LAYERED.as_bytes());
    // The recipe area's menu.
    let (x, y) = app.find_text("No steps yet");
    app.right_click(x, y);
    assert!(app.screen().contains("Suggest recipe…"), "{}", app.screen());
    let (x, y) = app.find_text("Suggest recipe…");
    app.click(x, y);
    assert!(view(&app).suggest().is_some());
    land(&mut app, magic_report(LAYERED.as_bytes()));
    // The second row, then the first again, then insert it.
    let rows = view(&app).suggest().map(|s| s.rows().len()).unwrap_or(0);
    assert!(rows >= 2, "{}", app.screen());
    let (x, y) = app.find_text("▸ Base64 decode → Hex decode");
    app.click(x + 4, y + 1);
    assert_eq!(view(&app).suggest().map(|s| s.sel), Some(1));
    app.click(x + 4, y);
    assert_eq!(view(&app).suggest().map(|s| s.sel), Some(0));
    let (bx, by) = app.find_text("[ Insert ]");
    app.click(bx + 2, by);
    assert_eq!(view(&app).recipe().operations.len(), 2);
    assert_eq!(output(&app), "hello world");
    // Again, and Close.
    app.act(rc(RecipeCmd::Suggest));
    land(&mut app, magic_report(b"hello world"));
    let (cx_, cy) = app.find_text("[ Close ]");
    app.click(cx_ + 2, cy);
    assert!(view(&app).suggest().is_none());
    assert_eq!(view(&app).recipe().operations.len(), 2);
}

#[test]
fn suggest_overlay_snapshots_in_both_shells() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = recipe_app(w, h);
        send(&mut app, LAYERED.as_bytes());
        app.act(rc(RecipeCmd::Suggest));
        land(&mut app, magic_report(LAYERED.as_bytes()));
        assert_screen!(app, "recipe_suggest");
        app.lens();
        app.settle();
        assert_screen!(app, "recipe_suggest_lens");
    }
}

/// Nothing found, and a recipe that does not build above the point.
#[test]
fn suggest_says_when_it_finds_nothing_or_cannot_run() {
    let mut app = recipe_app(100, 30);
    send(&mut app, b"\x00\x01\x02");
    app.act(rc(RecipeCmd::Suggest));
    land(&mut app, magic_report(b"\x00\x01\x02"));
    assert!(
        app.screen().contains("Nothing of interest found"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(app.toast().contains("Nothing to insert"), "{}", app.toast());
    app.keys("esc");
    assert!(view(&app).suggest().is_none());
    // A step that does not build (a required key not given) above the
    // insertion point.
    app.act(rc(RecipeCmd::Add("hmac")));
    app.keys("esc");
    app.act(rc(RecipeCmd::Suggest));
    assert!(view(&app).suggest().is_none());
    assert!(
        app.toast().contains("Fix the recipe first"),
        "{}",
        app.toast()
    );
}

/// UX TX-T17 U1, U4, U5, U8, U9: the place names its fork, rows carry their
/// tags and the score header, the empty crib explains itself when
/// unfocused, Intensive says what it does, and an insertion before later
/// steps says they now run on its result.
#[test]
fn suggest_names_its_place_and_explains_its_controls() {
    let mut app = recipe_app(120, 40);
    send(&mut app, LAYERED.as_bytes());
    // The empty recipe offers Suggest once there is input.
    assert!(
        app.screen().contains("Suggest recipe (Magic)…")
            && app.screen().contains("guesses the Input's layers"),
        "{}",
        app.screen()
    );
    app.act(rc(RecipeCmd::Add("fork")));
    app.keys("esc");
    app.act(rc(RecipeCmd::Add("upper-case")));
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 0,
        part: StepPart::Grip,
    })));
    app.act(rc(RecipeCmd::Suggest));
    assert!(
        app.screen()
            .contains("Suggest recipe · after step 1 in fork 1"),
        "{}",
        app.screen()
    );
    land(&mut app, magic_report(LAYERED.as_bytes()));
    let screen = app.screen();
    assert!(screen.contains("score"), "{screen}");
    assert!(screen.contains("English · UTF-8"), "{screen}");
    assert!(!screen.contains("not a regex"), "the crib has the keyboard");
    app.keys("tab");
    let screen = app.screen();
    assert!(screen.contains("not a regex"), "{screen}");
    assert!(
        screen.contains("Intensive also tries 1-byte XOR keys and bit rotations"),
        "{screen}"
    );
    app.keys("shift+tab");
    app.keys("enter");
    assert!(
        app.toast().contains("later steps now run on its result"),
        "{}",
        app.toast()
    );
    assert_eq!(view(&app).recipe().operations[1].op, "base64-decode");
}

/// UX TX-T17 U2: the overlay says why a search stopped and what it
/// skipped in the report's words.
#[test]
fn suggest_says_why_it_stopped_in_the_reports_words() {
    let mut app = recipe_app(120, 40);
    send(&mut app, LAYERED.as_bytes());
    app.act(rc(RecipeCmd::Suggest));
    let mut report = magic_report(LAYERED.as_bytes());
    report.stopped = Some(hexe_core::ops::magic::MagicStop::Deadline);
    report.skipped = 2;
    report.over_cap = 1;
    land(&mut app, report);
    let screen = app.screen();
    assert!(
        screen.contains("stopped early: the deadline passed · 1 result over 4 MiB not kept · 2 c"),
        "{screen}"
    );
}

/// QA-TX17-T1: a right-click on a step that is not selected selects it, so
/// the menu's items act on it.
#[test]
fn right_click_selects_the_step_its_menu_acts_on() {
    let mut app = recipe_app(120, 40);
    send(&mut app, b"6869");
    app.act(rc(RecipeCmd::Add("hex-decode")));
    app.act(rc(RecipeCmd::Add("upper-case")));
    assert_eq!(view(&app).selected(), Some(1));
    let (x, y) = app.find_text("Hex decode");
    app.right_click(x, y);
    assert_eq!(view(&app).selected(), Some(0), "the right-clicked step");
    app.keys("esc");
    app.act(rc(RecipeCmd::DeleteStep));
    let ops: Vec<&str> = view(&app)
        .recipe()
        .operations
        .iter()
        .map(|o| o.op.as_str())
        .collect();
    assert_eq!(ops, ["upper-case"]);
}

/// QA-TX17-T2, T4, T6: the wheel moves the overlay's highlight (not the
/// pane behind), the placeholder and the tags are set apart, and an empty
/// Input has nothing to examine.
#[test]
fn suggest_takes_the_wheel_and_sets_its_hints_apart() {
    let mut app = recipe_app(120, 40);
    app.act(rc(RecipeCmd::Suggest));
    assert!(view(&app).suggest().is_none());
    assert!(
        app.toast().contains("Nothing to examine"),
        "{}",
        app.toast()
    );
    send(&mut app, LAYERED.as_bytes());
    app.act(rc(RecipeCmd::Suggest));
    land(&mut app, magic_report(LAYERED.as_bytes()));
    let (x, y) = app.find_text("▸ Base64 decode → Hex decode");
    app.wheel(x + 4, y, 1);
    assert_eq!(view(&app).suggest().map(|s| s.sel), Some(1));
    app.wheel(x + 4, y, -1);
    assert_eq!(view(&app).suggest().map(|s| s.sel), Some(0));
    let screen = app.screen();
    assert!(
        screen.contains("Hex decode                     · English · UTF-8"),
        "{screen}"
    );
    app.keys("tab");
    assert!(
        app.screen().contains("‹text the result holds"),
        "{}",
        app.screen()
    );
}

// ---- TX-REV: review fixes ------------------------------------------------

/// Opens the recipe `steps` (`[[steps]]` TOML) over `input` in the view.
pub(super) fn open_toml(app: &mut App, steps: &str, input: &[u8]) {
    let text = format!("id = \"t\"\nname = \"T\"\n{steps}");
    let recipe = hexe_core::recipe::Recipe::from_toml(text.as_bytes()).expect("parses");
    app.request(AppRequest::OpenRecipe {
        recipe: Some(Box::new(hexe_core::recipe::ShelfRecipe {
            stem: "t".into(),
            recipe,
            stamp: hexe_core::recipe::FileStamp::of(b"t"),
        })),
        input: input.to_vec(),
    });
    app.settle();
}

/// TX-REV #2: inside two forks the stepper walks every inner branch of
/// every outer branch, names the path, and previews exactly that one.
#[test]
fn the_branch_stepper_follows_the_full_path_in_nested_forks() {
    let mut app = recipe_app(120, 40);
    open_toml(
        &mut app,
        "[[steps]]\nop = \"fork\"\nsplit = ','\njoin = ','\n\
         [[steps]]\nop = \"fork\"\nsplit = ';'\njoin = ';'\n\
         [[steps]]\nop = \"hex-encode\"\n",
        b"a;b,c;d;e",
    );
    assert_eq!(output(&app), "61;62,63;64;65");
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 2,
        part: StepPart::Grip,
    })));
    app.act(rc(RecipeCmd::PreviewStep));
    assert!(app.screen().contains("all 5"), "{}", app.screen());
    let mut seen = Vec::new();
    for _ in 0..5 {
        app.act(rc(RecipeCmd::BranchNext));
        seen.push(output(&app));
    }
    assert_eq!(seen, ["61", "62", "63", "64", "65"]);
    assert!(
        app.screen().contains("branch 2.3 · 5 of 5"),
        "{}",
        app.screen()
    );
    app.act(rc(RecipeCmd::BranchPrev));
    assert_eq!(output(&app), "64");
    assert!(
        app.screen().contains("branch 2.2 · 4 of 5"),
        "{}",
        app.screen()
    );
}

/// TX-REV #1/#2: a fork closed before the previewed step stays whole; one
/// fork deep the stepper reads as before.
#[test]
fn one_fork_deep_the_stepper_still_reads_branch_n_of_m() {
    let mut app = recipe_app(120, 40);
    open_toml(
        &mut app,
        "[[steps]]\nop = \"fork\"\nsplit = ','\njoin = ','\n\
         [[steps]]\nop = \"merge\"\n\
         [[steps]]\nop = \"fork\"\nsplit = ';'\njoin = ';'\n\
         [[steps]]\nop = \"hex-encode\"\n",
        b"a,b;c",
    );
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 3,
        part: StepPart::Grip,
    })));
    app.act(rc(RecipeCmd::PreviewStep));
    app.act(rc(RecipeCmd::BranchNext));
    // The first fork (closed) stays whole: `a,b` then `c`.
    assert_eq!(output(&app), "612c62");
    app.act(rc(RecipeCmd::BranchNext));
    assert_eq!(output(&app), "63");
    assert!(app.screen().contains("branch 2 of 2"), "{}", app.screen());
}

/// TX-REV #6: a later failed bake clears the final output the tutorial
/// check reads; so does a recipe that does not build.
#[test]
fn a_failed_or_unbuildable_bake_clears_the_final_output() {
    let mut app = recipe_app(100, 30);
    prefs(&mut app);
    assert!(view(&app).final_digest().is_some());
    app.act(rc(RecipeCmd::Add("hex-decode")));
    assert!(view(&app).run().is_some_and(|r| !r.status.is_complete()));
    assert_eq!(view(&app).final_digest(), None, "a failed bake");
    app.act(rc(RecipeCmd::Undo));
    assert!(
        view(&app).final_digest().is_some(),
        "undone: it bakes again"
    );
    // HMAC without its required key: the recipe does not build.
    app.act(rc(RecipeCmd::Add("hmac")));
    app.keys("esc");
    assert!(view(&app).run().is_none(), "nothing ran");
    assert_eq!(
        view(&app).final_digest(),
        None,
        "a recipe that does not build"
    );
}

/// TX-REV #5: with Suggest open, the wheel outside the overlay (the
/// status bar) does not move its highlight; over it, it does.
#[test]
fn the_wheel_moves_an_overlay_only_from_inside_it() {
    let mut app = recipe_app(120, 40);
    send(&mut app, LAYERED.as_bytes());
    app.act(rc(RecipeCmd::Suggest));
    land(&mut app, magic_report(LAYERED.as_bytes()));
    assert_eq!(view(&app).suggest().map(|s| s.sel), Some(0));
    // The status bar, the last row.
    app.wheel(10, 39, 1);
    assert_eq!(view(&app).suggest().map(|s| s.sel), Some(0), "status bar");
    let (x, y) = app.find_text("▸ Base64 decode → Hex decode");
    app.wheel(x + 4, y, 1);
    assert_eq!(view(&app).suggest().map(|s| s.sel), Some(1), "over it");
}

/// TX-REV #2: a step that failed in a kept branch opens its preview on
/// the first failed branch of its block.
#[test]
fn a_step_failed_in_a_branch_previews_that_branch() {
    let mut app = recipe_app(120, 40);
    open_toml(
        &mut app,
        "[[steps]]\nop = \"fork\"\nsplit = ','\njoin = ','\non_error = 'keep'\n\
         [[steps]]\nop = \"hex-decode\"\n",
        b"61,zz,62",
    );
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 1,
        part: StepPart::Problem,
    })));
    assert_eq!(view(&app).preview().and_then(|p| p.branch), Some(1));
    assert!(app.screen().contains("branch 2 of 3"), "{}", app.screen());
}

/// UX-02-01 (ux-loop iter 2): two single clicks on an operation (select,
/// click again) add it, as Enter does; one click only selects; a double
/// click adds it once.
#[test]
fn a_second_click_on_the_selected_operation_adds_it() {
    let mut app = recipe_app(120, 40);
    send(&mut app, b"hi");
    app.act(rc(RecipeCmd::AddOp));
    app.type_text("hex enc");
    let (x, y) = app.find_text("Hex encode");
    app.click(x, y);
    assert!(
        view(&app).recipe().operations.is_empty(),
        "one click selects"
    );
    let (x, y) = app.find_text("Hex encode");
    app.click(x, y);
    assert_eq!(
        view(&app).recipe().operations.len(),
        1,
        "a second click adds"
    );
    assert_eq!(output(&app), "6869");
}

/// PT042-A P6: Input has find and replace (a replace bakes again), Output
/// find only.
#[test]
fn input_has_find_and_replace_and_output_find_only() {
    let mut app = recipe_app(160, 45);
    send(&mut app, b"one two one");
    app.act(rc(RecipeCmd::Add("base64-encode"))).settle();
    let (x, y) = app.find_text("one two one");
    app.click(x, y);
    app.keys("ctrl+f")
        .type_text("one")
        .keys("tab")
        .type_text("1");
    app.act(Action::Find(crate::action::FindCmd::ReplaceAll))
        .settle();
    assert_eq!(view(&app).input_bytes(), b"1 two 1");
    assert_eq!(output(&app), "MSB0d28gMQ==");
    assert_screen!(app, "recipe_find");
    app.act(Action::PaneFind {
        response: true,
        cmd: crate::action::FindCmd::Open,
    });
    app.type_text("0d2");
    assert_eq!(view(&app).focused_title(), "Output");
    assert!(view(&app).bar_typing(super::OUTPUT));
    assert!(app.screen().contains("1/1"), "{}", app.screen());
}
