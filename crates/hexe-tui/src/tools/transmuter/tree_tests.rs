//! ST5: Transmuter's semantic tree (`tree.rs`, `recipe/tree.rs`, schema in
//! `docs/ux/transmuter.md` and `docs/ux/transmuter-recipe.md` "Tree
//! schema"): tree snapshots per state, the chain the dispatcher reads from
//! the focus path (the pane chain exactly), key parity, the resolve table,
//! agent exposure, and the layout map the frame fills (every click region
//! is a node).

use std::sync::Arc;

use hexe_core::ops::{OpDef, OpRegistry};
use hexe_core::tree::{AgentExposure, Origin};

use super::actions::{PanelCmd, PanelView, TransmuterCmd};
use super::recipe::cmd::{Click, RecipeCmd, StepPart};
use super::Transmuter;
use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::{Context, Keymap};
use crate::testkit::ops::{PathArgOp, PATH_ARG_OP_ID};
use crate::testkit::App;
use crate::tools::{AppRequest, ToolId, ToolView};
use crate::tree::{snapshot, TreeBuilder};

fn rc(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

fn tx(app: &App) -> &Transmuter {
    match app
        .state
        .tools
        .get(ToolId::Transmuter.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Transmuter>())
    {
        Some(t) => t,
        None => panic!("no transmuter"),
    }
}

fn app(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app
}

fn send(app: &mut App, bytes: &[u8]) {
    app.request(AppRequest::SendToTransmuter {
        bytes: bytes.to_vec(),
        from_transmuter: false,
    });
}

/// The tree as the dispatcher reads it, with its checks: no build
/// problem, HEXE labels, every action resolves, agents only get a panel's
/// view switch; the chain from the focus path is the pane chain; every
/// chord along it dispatches what the keymap says.
fn checked(app: &App) -> String {
    let t = tx(app);
    let lens = t.tree();
    let resolve = lens.resolve.clone();
    let root = hexe_core::tree::NodeSpec::new(
        crate::dispatch::root_key(),
        hexe_core::tree::Role::Window,
        hexe_core::tree::TreeText::hexe("HEXE"),
    )
    .child(lens.spec.clone());
    let tree = TreeBuilder::new().build(root);
    assert_eq!(tree.problems(), [], "build problems");
    for n in tree.nodes() {
        assert_eq!(n.label.origin, Origin::Hexe, "label of {:?}", n.key);
        for a in &n.actions {
            let act = resolve
                .iter()
                .find(|(id, name, _)| *id == n.id && name.as_str() == a.name.as_str())
                .map(|(_, _, act)| act);
            assert!(act.is_some(), "{} on {:?} does not resolve", a.name, n.key);
            // The message role's find bar: finding is `read`.
            if crate::ui::roles::message::find::agent_readable(a.name.as_str()) {
                continue;
            }
            if a.agent != AgentExposure::Never {
                assert!(
                    matches!(
                        act,
                        Some(Action::Transmuter(TransmuterCmd::On {
                            cmd: PanelCmd::View(_),
                            ..
                        }))
                    ),
                    "{} is agent-exposed",
                    a.name
                );
            }
        }
    }
    let view = crate::dispatch::View::ported(lens);
    let chain = view.chain();
    assert_eq!(chain, t.focus_chain(), "chain from the focus path");
    assert_eq!(app.chain().first(), chain.first(), "the app's chain");
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let mut seen = 0;
    for c in chain.iter().copied().chain([Context::Global]) {
        for (_, chords) in km.entries_in(c) {
            for chord in chords {
                let Some(want) = km.lookup(&chain, chord) else {
                    continue;
                };
                assert_eq!(&view.key(want.clone()), want, "{chord:?} in {c:?}");
                seen += 1;
            }
        }
    }
    assert!(seen > 0, "no binding checked");
    snapshot(&tree)
}

fn pin(name: &str, app: &App) {
    insta::assert_snapshot!(format!("tree__transmuter__{name}"), checked(app));
}

/// Every click region Transmuter draws is a node with the press it had.
fn all_nodes(name: &str, app: &App) {
    let hits = app.hits();
    let tab = ToolId::Transmuter.tab();
    let (_, h) = app.size();
    for (r, t) in hits.regions() {
        if r.y + 1 >= h {
            continue;
        }
        let bare = match t {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => matches!(
                **a,
                Action::Transmuter(TransmuterCmd::On { .. })
                    | Action::Transmuter(TransmuterCmd::Recipe(
                        RecipeCmd::Click(_)
                            | RecipeCmd::Cancel
                            | RecipeCmd::Bake
                            | RecipeCmd::BranchNext
                            | RecipeCmd::BranchPrev
                    ))
            ),
            HitTarget::Row { tool, .. } | HitTarget::Pane { tool, .. } => {
                *tool == tab && !hits.layout().iter().any(|(at, _, _)| at == r)
            }
            HitTarget::Overlay => !hits.layout().iter().any(|(at, _, _)| at == r),
            _ => false,
        };
        assert!(!bare, "{name}: {t:?} at {r:?} is not a node");
    }
    assert!(hits.layout().len() > 3, "{name}: nodes placed");
}

// ---- panels ---------------------------------------------------------------

#[test]
fn panels_empty() {
    let app = app(80, 24);
    pin("panels-empty", &app);
    all_nodes("panels-empty", &app);
}

#[test]
fn panels_chain_with_a_scrolled_stack() {
    let mut app = app(60, 16);
    send(&mut app, b"V0VMQ09NRQ==");
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        hexe_core::transmuter::Transform::Base64Decode,
    )));
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        hexe_core::transmuter::Transform::Base64Decode,
    )));
    app.settle();
    pin("panels-chain", &app);
    all_nodes("panels-chain", &app);
}

#[test]
fn a_panel_button_runs_through_its_node() {
    let mut app = app(80, 24);
    send(&mut app, b"V0VMQ09NRQ==");
    app.settle();
    let id = super::tree::Ids::bar_button(0, PanelCmd::View(PanelView::Hex));
    let Some((rect, _, _)) = app
        .hits()
        .layout()
        .iter()
        .find(|(_, n, _)| *n == id)
        .copied()
    else {
        panic!("the Hex chip is not placed")
    };
    app.click(rect.x, rect.y);
    assert_eq!(tx(&app).panels()[0].view(), PanelView::Hex);
}

// ---- recipe ---------------------------------------------------------------

fn recipe(w: u16, h: u16) -> App {
    let mut a = app(w, h);
    a.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    a.settle();
    a
}

fn steps(app: &mut App) {
    send(app, b"bGlnaHQ=");
    app.act(rc(RecipeCmd::Add("base64-decode")));
    app.act(rc(RecipeCmd::Add("find-replace")));
    app.settle();
}

#[test]
fn recipe_empty() {
    let app = recipe(120, 40);
    pin("recipe-empty", &app);
    all_nodes("recipe-empty", &app);
}

#[test]
fn recipe_steps_and_arguments() {
    let mut app = recipe(120, 40);
    steps(&mut app);
    // Focus the steps, then open the form on the selected step.
    app.act(rc(RecipeCmd::Click(Click::Step {
        step: 1,
        part: StepPart::Title,
    })));
    app.settle();
    checked(&app);
    all_nodes("steps", &app);
    app.act(rc(RecipeCmd::EditArg));
    app.settle();
    pin("recipe-arguments", &app);
    all_nodes("arguments", &app);
}

/// QA-3069: a recipe step's Path argument is a `Field(Path)` offering the
/// role's completion, and Tab on it is that action (rule 12). With no
/// engine there is nothing to complete, so Tab moves on as in any field.
#[test]
fn recipe_path_argument_offers_the_role_completion() {
    let mut app = recipe(120, 40);
    // No built-in operation declares a Path argument (only plugin
    // operations can), so a test op's registry is injected (TX-T10's way).
    let op: Arc<dyn OpDef> = Arc::new(PathArgOp);
    let registry = OpRegistry::with(vec![op]).expect("the fixture registry");
    app.state
        .tools
        .builtin_mut(ToolId::Transmuter)
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Transmuter>())
        .map(Transmuter::recipe_view_mut)
        .expect("the transmuter")
        .set_ops(registry);
    app.act(rc(RecipeCmd::Add(PATH_ARG_OP_ID)));
    app.act(rc(RecipeCmd::EditArg));
    app.settle();
    // The form opens on the path argument, focused; the dispatcher's Tab
    // on it is the role's completion, not a plain focus move.
    assert_eq!(tx(&app).recipe_view().expanded_field(), Some(0));
    let view = crate::dispatch::View::ported(tx(&app).tree());
    assert_eq!(view.key(Action::FocusNext), Action::FieldComplete);
    // Through the real key path: no engine, so nothing to complete and
    // Tab moves on to the next field, as in any other field.
    app.keys("tab");
    app.settle();
    assert_eq!(tx(&app).recipe_view().expanded_field(), Some(1));
    // Pinned with the focus off the path field: checked()'s parity check
    // reads every chord as the keymap says it, and a focused path field
    // owns its Tab (rule 12).
    pin("recipe-path-arg", &app);
}

#[test]
fn recipe_input_and_output_chains() {
    let mut app = recipe(120, 40);
    steps(&mut app);
    for pane in [super::recipe::INPUT, super::recipe::OUTPUT] {
        let Some(t) = app.state.tools.get_mut(ToolId::Transmuter.index()) else {
            panic!("no tool")
        };
        assert!(t.focus_pane(pane));
        app.settle();
        checked(&app);
        all_nodes("pane", &app);
    }
    // Operations is the left bar's page: its nodes and its keys are the
    // bar entry's, not the place's.
    app.act(rc(RecipeCmd::AddOp));
    app.settle();
    assert_eq!(
        app.chain().get(..2),
        Some(&[Context::TransmuterCatalog, Context::TransmuterRecipe][..])
    );
    all_nodes("page", &app);
}

#[test]
fn recipe_picker_and_decks() {
    let mut app = recipe(70, 24);
    steps(&mut app);
    app.act(rc(RecipeCmd::AddOp));
    app.settle();
    pin("recipe-picker", &app);
    all_nodes("picker", &app);
}

#[test]
fn recipe_dialogs() {
    let mut app = recipe(120, 40);
    steps(&mut app);
    app.act(rc(RecipeCmd::SaveAs));
    app.settle();
    pin("recipe-save", &app);
    all_nodes("save", &app);
    app.keys("esc");
    app.act(rc(RecipeCmd::Open));
    app.settle();
    checked(&app);
    all_nodes("open", &app);
    app.keys("esc");
    app.act(rc(RecipeCmd::Suggest));
    app.settle();
    checked(&app);
    all_nodes("suggest", &app);
}

/// A step's grip, switch and delete are its nodes; a switch click still
/// turns the step off.
#[test]
fn a_step_switch_runs_through_its_node() {
    let mut app = recipe(120, 40);
    steps(&mut app);
    let Some(id) = super::recipe::tree::Ids::click(Click::Step {
        step: 0,
        part: StepPart::Switch,
    }) else {
        panic!("no id")
    };
    let Some((rect, _, _)) = app
        .hits()
        .layout()
        .iter()
        .find(|(_, n, _)| *n == id)
        .copied()
    else {
        panic!("the switch is not placed")
    };
    app.click(rect.x, rect.y);
    app.settle();
    assert!(!tx(&app).recipe_view().recipe().operations[0].enabled);
}
