//! Transmuter › **recipe view** (TX-T8). Spec: `docs/ux/transmuter-recipe.md`.
//!
//! The tab's second view: a recipe (an ordered list of steps, each one
//! operation with its arguments and an on/off switch) baked over Input on
//! every change, with per-step results. Four panes in reading order —
//! Operations (`catalog`), Recipe, Input, Output. Operations is a page on
//! the left bar ([`shelf`]) while the bar shows it, else the picker, an
//! overlay; the body is Recipe │ Input over Output, stacked under 80 cells
//! beside the page and decks under 80 without it (§1).
//!
//! # State
//!
//! The working recipe is session-only (decision 2 of the spec's open
//! questions); its last saved form decides `•`. Every recipe edit is a pure
//! state change followed by a rebuild (a [`Profile::Workbench`] build, the
//! problems, and a [`Profile::Payload`] build per step for the `⊘` marks)
//! and, with auto-bake on, a bake.
//!
//! # Baking (§5)
//!
//! A bake inside the inline budget ([`BuiltRecipe::run_inline`]) finishes
//! in the same frame. Anything larger is debounced (120 ms) and sent to the
//! engine ([`RecipeApi::recipe_run`], the blocking pool); one bake is in
//! flight, the latest wins and a superseded one is cancelled. Rendering
//! reads the last [`RunOutput`].
//!
//! # Input
//!
//! Every control is an [`Action`]: `transmuter.recipe.*` (palette, menus,
//! no default chords), the reused `nav.*`, `focus.*`, editor actions, and
//! [`Click`]s carried by the hit regions. The argument form and the
//! Operations search are text entry; their keys arrive as
//! [`Action::Key`].

pub mod cmd;
mod dialog;
pub mod model;
mod render;
pub(super) mod shelf;
#[cfg(test)]
mod shelf_tests;
mod suggest;
#[cfg(test)]
mod tests;
pub(crate) mod tree;

use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::http::{HttpMessage, Span};
use hexe_core::ops::{
    ArgKind, ArgSpec, ByteFormat, CatalogEntry, OpGroup, OpLookup, OpRegistry, SECRET_PLACEHOLDER,
};
use hexe_core::recipe::{
    BuiltRecipe, FileStamp, LibraryScan, Profile, Recipe, RecipeErrors, RecipeOp, RunLimits,
    RunOutput, RunStatus,
};
use ratatui::layout::{Position, Rect};
use serde_json::{Map, Value};

use self::cmd::{Click, DialogPart, FieldPart, RecipeCmd, StepPart};
use self::dialog::{Dialog, DialogKind};
use self::model::{Problems, Row};
use self::suggest::{Suggest, SuggestFocus, SuggestState};
use super::actions::TransmuterCmd;
use super::size_label;
use crate::action::{Action, MouseAt};
use crate::editor::{
    Editor, EditorOptions, EditorOutcome, EditorView, Overlay, OverlayKind, ViewMode,
};
use crate::engine::recipe_run::{LibraryOp, LibraryReply, MagicJob, RecipeJob, SaveFailure};
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::Context;
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::tab::TabId;
use crate::tools::{AppRequest, Hint, PaneSet, PaneSpec, Split, ToolCx};
use crate::ui::roles::message::find::{Bars, Meta as FindMeta};
use crate::ui::roles::message::Find;
use crate::ui::roles::reorder::{Carried, Drop, Held, Reorder, Rows, Words};

/// Pane index of Operations.
pub const CATALOG: usize = 0;
/// Pane index of Recipe.
pub const RECIPE: usize = 1;
/// Pane index of Input.
pub const INPUT: usize = 2;
/// Pane index of Output.
pub const OUTPUT: usize = 3;

/// How long edits must pause before an off-thread bake is sent.
const DEBOUNCE: Duration = Duration::from_millis(120);
/// How often the `↻ baking 1.4 s` rule is refreshed.
const BAKING_TICK: Duration = Duration::from_millis(100);
/// A bake slower than this puts `auto-bake off` first in the hints.
pub const SLOW_BAKE: Duration = Duration::from_secs(1);
/// Recipe undo steps kept (cauldron.md §3.3).
const MAX_UNDO: usize = 100;
/// Layout-note slot of the whole tool area.
pub(super) const SLOT_AREA: usize = 199;
/// Layout-note slot of the Recipe pane's list area.
pub(super) const SLOT_RECIPE_AREA: usize = 201;
/// Layout-note slot of the Input editor.
pub(super) const SLOT_INPUT: usize = 202;
/// Layout-note slot of the Output editor.
pub(super) const SLOT_OUTPUT: usize = 203;
/// Layout-note slot of the catalog list area.
pub(super) const SLOT_CATALOG_AREA: usize = 204;
/// Layout-note slot recorded while the left bar shows the Operations page.
pub(super) const SLOT_PAGE: usize = 205;

/// A second release on the highlighted operation this soon after one that
/// added it (or a second press on a star) is the end of the same double
/// click, not another step.
const ADD_AGAIN: Duration = Duration::from_millis(400);

/// What the recipe's drags are called (the reorder role's words).
pub(super) const WORDS: Words = Words {
    item: "step",
    list: "the recipe",
};

/// Operations that are slow on purpose (`slow` tag, §2): key derivation
/// and brute force.
const SLOW_OPS: &[&str] = &["pbkdf2", "bcrypt", "scrypt", "argon2", "xor-brute-force"];

const CATALOG_EMPTY: &[&str] = &[];
const RECIPE_EMPTY: &[&str] = &[
    "No steps yet",
    "{transmuter.recipe.add_op} picks an operation",
    "{transmuter.recipe.open} loads a saved one",
];
/// The same with some input: Suggest can guess the layers (UX TX-T17 U8).
pub(super) const RECIPE_EMPTY_INPUT: &[&str] = &[
    "No steps yet",
    "{transmuter.recipe.add_op} picks an operation",
    "{transmuter.recipe.open} loads a saved one",
    "{transmuter.recipe.suggest} guesses the Input's layers",
];
/// The empty recipe beside the Operations page: the list is on screen.
pub(super) const RECIPE_EMPTY_PAGE: &[&str] = &[
    "No steps yet",
    "Drag or double-click an operation",
    "{transmuter.recipe.open} loads a saved one",
];
/// The same with some input.
pub(super) const RECIPE_EMPTY_PAGE_INPUT: &[&str] = &[
    "No steps yet",
    "Drag or double-click an operation",
    "{transmuter.recipe.suggest} guesses the Input's layers",
];
const INPUT_EMPTY: &[&str] = &[
    "No input yet",
    "Type or paste here",
    "{transmuter.send_to} sends a selection from any message",
];
const OUTPUT_EMPTY: &[&str] = &["No output yet", "It bakes as you type in Input"];

const fn spec(title: &'static str, context: Context, empty: &'static [&'static str]) -> PaneSpec {
    PaneSpec {
        title,
        context,
        empty,
        hints: &[],
    }
}

/// The four panes, in reading (and Tab) order.
const PANES: &[PaneSpec] = &[
    spec("Operations", Context::TransmuterCatalog, CATALOG_EMPTY),
    spec("Recipe", Context::TransmuterSteps, RECIPE_EMPTY),
    spec("Input", Context::Editor, INPUT_EMPTY),
    spec("Output", Context::Editor, OUTPUT_EMPTY),
];

const fn rc(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

// The recipe actions ship unbound (keys rule): the status bar drops a hint
// with no key, so every set leads with keys that are bound by default —
// Enter (edit, done, add), Esc, Tab and the menu, whose rows reach the rest
// (UX TX-T8 U1). A user's binding brings the other hints in.
const H_EDIT: Hint = Hint::typed(Action::Confirm, "edit", "enter");
const H_TOGGLE: Hint = Hint::new(rc(RecipeCmd::ToggleStep), "on/off");
const H_MOVE: Hint = Hint::new(rc(RecipeCmd::MoveDown), "move");
const H_PREVIEW: Hint = Hint::new(rc(RecipeCmd::PreviewStep), "preview");
const H_ADD: Hint = Hint::new(rc(RecipeCmd::AddOp), "add step");
const H_OPEN: Hint = Hint::new(rc(RecipeCmd::Open), "open");
const H_PROBLEM: Hint = Hint::new(rc(RecipeCmd::NextError), "next problem");
const H_DONE: Hint = Hint::typed(Action::Confirm, "done", "enter");
const H_REVERT: Hint = Hint::new(Action::Cancel, "revert");
const H_NEXT_FIELD: Hint = Hint::new(Action::FocusNext, "next field");
const H_FORMAT: Hint = Hint::new(rc(RecipeCmd::ArgFormat), "format");
const H_REVEAL: Hint = Hint::new(rc(RecipeCmd::ArgReveal), "reveal");
const H_ADD_OP: Hint = Hint::typed(Action::Confirm, "add", "enter");
const H_DESCRIBE: Hint = Hint::new(rc(RecipeCmd::OpHelp), "describe");
const H_CLEAR: Hint = Hint::new(Action::Cancel, "clear");
const H_BACK: Hint = Hint::new(Action::Cancel, "back");
const H_FINAL: Hint = Hint::new(Action::Cancel, "final");
const H_BRANCH: Hint = Hint::new(rc(RecipeCmd::BranchNext), "branch");
const H_CANCEL: Hint = Hint::new(Action::Cancel, "cancel bake");
const H_ADD_FIRST: Hint = Hint::typed(Action::Confirm, "add step", "enter");
const H_AUTO_OFF: Hint = Hint::new(rc(RecipeCmd::AutoBake), "auto-bake off");

const HINTS_STEP: &[Hint] = &[H_EDIT, H_TOGGLE, H_MOVE, H_PREVIEW, H_ADD];
const HINTS_STEP_NO_ARGS: &[Hint] = &[H_TOGGLE, H_MOVE, H_PREVIEW, H_ADD];
const HINTS_STEP_PROBLEM: &[Hint] = &[H_PROBLEM, H_EDIT, H_TOGGLE, H_MOVE, H_PREVIEW];
const HINTS_EMPTY: &[Hint] = &[H_ADD_FIRST, H_OPEN];
const HINTS_ARGS: &[Hint] = &[H_DONE, H_REVERT, H_NEXT_FIELD];
const HINTS_ARGS_BYTES: &[Hint] = &[H_DONE, H_REVERT, H_NEXT_FIELD, H_FORMAT];
const HINTS_ARGS_SECRET: &[Hint] = &[H_DONE, H_REVERT, H_NEXT_FIELD, H_REVEAL];
const HINTS_CATALOG: &[Hint] = &[H_ADD_OP, H_BACK, H_DESCRIBE];
const HINTS_CATALOG_QUERY: &[Hint] = &[H_CLEAR, H_ADD_OP, H_DESCRIBE];
const HINTS_PREVIEW: &[Hint] = &[H_FINAL, H_BRANCH];
const HINTS_BAKING: &[Hint] = &[H_CANCEL, H_EDIT];
const HINTS_SLOW: &[Hint] = &[H_CANCEL, H_AUTO_OFF];
const HINTS_NONE: &[Hint] = &[];

/// What the recipe view needs from the engine, as a trait so tests can
/// answer with a fake ([`EngineHandle`] is the real one).
pub trait RecipeApi {
    /// Bakes `job` off the UI thread ([`EngineNotice::RecipeBaked`]).
    fn recipe_run(&self, job: RecipeJob) -> RequestId;
    /// Cancels bake `id`.
    fn recipe_cancel(&self, id: RequestId);
    /// Runs a library operation ([`EngineNotice::RecipeLibrary`]).
    fn recipe_library(&self, op: LibraryOp) -> RequestId;
    /// Runs a Magic search off the UI thread
    /// ([`EngineNotice::MagicSuggested`]; cancelled by `recipe_cancel`).
    fn recipe_magic(&self, job: MagicJob) -> RequestId;
    /// Asks for the completion of the typed path `typed`, off the UI
    /// thread (a Path argument's Tab, rule 12); answered by
    /// [`EngineNotice::Assets`]. `None`: nothing can complete it.
    fn complete_path(&self, _typed: String) -> Option<RequestId> {
        None
    }
}

impl RecipeApi for EngineHandle {
    fn recipe_run(&self, job: RecipeJob) -> RequestId {
        EngineHandle::recipe_run(self, job)
    }

    fn recipe_cancel(&self, id: RequestId) {
        EngineHandle::recipe_cancel(self, id);
    }

    fn recipe_magic(&self, job: MagicJob) -> RequestId {
        EngineHandle::recipe_magic(self, job)
    }

    fn recipe_library(&self, op: LibraryOp) -> RequestId {
        EngineHandle::recipe_library(self, op)
    }

    fn complete_path(&self, typed: String) -> Option<RequestId> {
        Some(self.assets().complete(typed))
    }
}

/// The layout form, by the tool area's width and whether the left bar
/// shows the Operations page (§1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Form {
    /// Beside the Operations page, or from 100 cells without it: Recipe │
    /// Input over Output (one column under 80 cells).
    Shelf,
    /// 80–99 without the page: Recipe │ Input over Output, a narrower
    /// Recipe.
    #[default]
    Two,
    /// Under 80 without the page: `[Recipe │ Input]` over `[Output]`.
    Decks,
}

/// The forms whose layout is saved, in `layout_views` order after the
/// panels view (TX-T9): the decks follow the two-column form's sizes.
pub const SAVED_FORMS: [Form; 2] = [Form::Shelf, Form::Two];

impl Form {
    /// The form for a tool area `width` cells wide; `page`: the left bar
    /// shows Operations.
    pub fn of(width: u16, page: bool) -> Self {
        match width {
            _ if page => Form::Shelf,
            w if w >= 100 => Form::Shelf,
            w if w >= 80 => Form::Two,
            _ => Form::Decks,
        }
    }

    /// Meta words shorten (`not run` → `·`).
    pub fn narrow(self) -> bool {
        self == Form::Decks
    }
}

/// How the Output shows its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutView {
    /// Text; invalid bytes as `\xNN`.
    #[default]
    Text,
    /// The editor's hex dump.
    Hex,
}

/// A recipe undo step.
#[derive(Debug, Clone)]
struct Snap {
    recipe: Recipe,
    sel: Option<usize>,
    /// Who pushed it: a field session finds its own entry by this, never
    /// by position (QA TX-T8 #6).
    id: u64,
}

/// The per-step preview (§4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    /// The previewed step (0-based).
    pub step: usize,
    /// The one branch followed, `None` for all: an index (0-based; drawn
    /// from 1) into every branch of the step's innermost block over all
    /// its runs, outer branches first ([`RecipeView::branch_path`] turns
    /// it into the core's focus path).
    pub branch: Option<u32>,
}

/// Where the bakes stand.
#[derive(Debug, Default)]
struct Bakes {
    /// Bumped by every bake asked for; a result applies only if it carries
    /// the latest.
    gen: u64,
    /// The bake on the engine: its id, generation and start.
    in_flight: Option<(RequestId, u64, Instant)>,
    /// A bake waiting for the debounce (its generation).
    wanted: Option<u64>,
    /// When `wanted` may be sent.
    due: Option<Instant>,
    /// How long the bake in flight has run (refreshed on tick).
    running_for: Duration,
    /// How long the last off-thread bake took.
    last_took: Duration,
    /// The user cancelled the last bake (`cancelled · last bake shown`).
    cancelled: bool,
    /// The recipe or input changed since the shown bake (auto-bake off, or
    /// the bake asked for came to nothing).
    stale: bool,
}

/// The library file the recipe was opened from or saved to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Saved {
    file: String,
    stamp: FileStamp,
}

/// A library request waiting for its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LibWait {
    Scan,
    Load,
    Save,
    Export,
    Import,
}

/// The expanded step's argument form.
#[derive(Debug)]
struct Form_ {
    /// The step.
    step: usize,
    /// The focused field.
    field: usize,
    /// The form has the keyboard (else the row does).
    focused: bool,
    /// The focused field's text while it is a text-like field.
    input: Option<LineInput>,
    /// The focused path field's Tab completion (rule 12); reset with each
    /// field session.
    complete: crate::ui::kit::form::PathComplete,
    /// The field's wire value when its session began (revert).
    before: Option<Value>,
    /// The undo entry pushed for this session, if any.
    pushed: Option<u64>,
    /// A masked secret is being typed (`•` per character).
    masked: bool,
    /// The note under the focused field (`must be 1 to 10,000`).
    note: Option<String>,
}

/// One catalog line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatLine {
    /// A muted, unselectable group heading with its count.
    Heading(OpGroup, usize),
    /// The heading of the Favourites, with their count.
    Favourites(usize),
    /// An operation; `matched` are the title's matched char indices.
    Op {
        /// The registry entry.
        entry: CatalogEntry,
        /// Matched characters of the title.
        matched: Vec<usize>,
        /// The alias that matched, shown muted after the title.
        alias: Option<String>,
    },
}

/// The operation picker's state (§2).
#[derive(Debug, Default)]
struct Catalog {
    query: LineInput,
    /// The highlighted operation (index into the selectable lines).
    sel: usize,
    /// The footer shows the description paragraph.
    help: bool,
    /// First list line drawn.
    top: usize,
    /// The highlight moved by key or search: the next layout brings it on
    /// screen (a wheel scroll leaves it where it is).
    reveal: bool,
}

/// The recipe view.
#[derive(Debug)]
pub struct RecipeView {
    /// When a release on the highlighted catalog row last added it: the
    /// second release of a double click does not add it twice (UX-02-01).
    picked_at: Option<Instant>,
    /// When a star was last pressed: the second press of a double click
    /// would hit the row that moved under the pointer.
    starred_at: Option<Instant>,
    /// The catalog row the last click selected (a keyboard move does not
    /// count, so a first click never adds the preselected row).
    click_row: Option<usize>,
    recipe: Recipe,
    /// The recipe as last opened, saved or made new (decides `•`).
    clean: Recipe,
    saved: Option<Saved>,
    undo: Vec<Snap>,
    /// The last undo entry's id.
    next_snap: u64,
    redo: Vec<Snap>,
    sel: Option<usize>,
    form: Option<Form_>,
    revealed: bool,
    catalog: Catalog,
    /// The picker overlay is open (A < 100).
    picker: bool,
    input: Editor,
    output: Editor,
    /// Find (and replace, in Input) over Input and Output (PT042-A P6, the
    /// message role's bars: Input is the request's side).
    bars: Bars,
    out_view: OutView,
    /// The bake shown.
    run: Option<RunOutput>,
    /// The steps `run` was made from. Reports go by position, so they are
    /// read only while the recipe still has these
    /// ([`RecipeView::own_run`]).
    run_ops: Vec<RecipeOp>,
    /// The steps the last bake was asked for with.
    asked_ops: Vec<RecipeOp>,
    /// The registry generation `run` was made with: after a plugin was
    /// reloaded the same step may make something else.
    run_ops_gen: u64,
    /// The registry generation of the last bake asked for.
    asked_ops_gen: u64,
    /// The input's revision `run` was made from.
    run_input: u64,
    /// The input's revision of the last bake asked for.
    asked_input: u64,
    /// The shown bake was a preview.
    run_preview: Option<Preview>,
    /// The output of the last completed final bake (the tutorial's
    /// `recipe output is`).
    final_output: Option<(usize, u64)>,
    /// Each step's block runs (path and branch count) from the last bake
    /// that ran every branch (a one-branch preview has none): the
    /// stepper's `n` and the paths it names.
    block_runs: Vec<Vec<hexe_core::recipe::BlockRun>>,
    /// The recipe or input changed since `block_runs`: there may be more or
    /// fewer branches now, so no count is told as the current one.
    block_runs_old: bool,
    built: Option<Result<Arc<BuiltRecipe>, RecipeErrors>>,
    problems: Problems,
    bakes: Bakes,
    preview: Option<Preview>,
    auto_bake: bool,
    panes: PaneSet,
    shape: Form,
    dialog: Option<Dialog>,
    /// The Suggest recipe overlay (TX-T17).
    suggest: Option<Suggest>,
    library: Option<LibraryScan>,
    lib_wait: Vec<(RequestId, LibWait)>,
    /// The save out and the recipe it writes.
    saving: Option<(RequestId, Recipe)>,
    /// The drag of a step, or of an operation into the recipe.
    drag: Reorder<&'static str>,
    /// The left bar showed the Operations page last frame.
    page: bool,
    /// `← Places` was pressed: the left bar shows the places until the
    /// view is left or `transmuter.recipe.add_op`.
    places: bool,
    /// `[transmutations] favourites`: the operations listed first.
    favourites: Vec<String>,
    /// The step the last drop put down, until the next action (eye candy
    /// lights its row once).
    landed: Option<usize>,
    /// First recipe line drawn.
    top: usize,
    /// The recipe rows drawn last frame: screen row → (step, is detail).
    row_map: Vec<(u16, usize)>,
    recipe_area: Option<Rect>,
    catalog_area: Option<Rect>,
    views: [Option<EditorView>; 2],
    /// The tool area's width at the last frame.
    width: u16,
    /// The form (and deck member) the pane set's tree is for.
    tree_for: Option<(Form, usize)>,
    /// The preview the last bake was asked for (the selection moves it).
    asked: Option<Preview>,
    /// `Replace …?` questions out (TX-T9): the recipe and its file.
    replace_asked: crate::dialog::Questions<(Recipe, Option<String>)>,
    /// The trees of the other forms, as the user left them this session.
    trees: Vec<((Form, usize), crate::tools::layout::LayoutTree)>,
    /// What the recipe list was last scrolled to show (the selection and
    /// the focused field): a wheel scroll is kept until either changes.
    kept: Option<KeptKey>,
    /// The operations the view lists and builds with (TX-T10): the
    /// engine's live registry once attached, else the built-ins.
    ops: OpRegistry,
    /// The registry generation the build and problems are of.
    ops_gen: u64,
    /// The operations changed and no bake was asked for with them yet
    /// (a tick notices the change but asks for none).
    ops_changed: bool,
}

fn editor_options(mode: ViewMode, read_only: bool) -> EditorOptions {
    EditorOptions {
        line_numbers: false,
        wrap: true,
        show_status: false,
        mode,
        read_only,
        // No message: vim mode is for those.
        modal: false,
        ..EditorOptions::default()
    }
}

impl Default for RecipeView {
    fn default() -> Self {
        let mut v = Self {
            picked_at: None,
            starred_at: None,
            click_row: None,
            recipe: Recipe::default(),
            clean: Recipe::default(),
            saved: None,
            undo: Vec::new(),
            next_snap: 0,
            redo: Vec::new(),
            sel: None,
            form: None,
            revealed: false,
            catalog: Catalog::default(),
            picker: false,
            input: Editor::new(HttpMessage::request(Vec::new()))
                .with_options(editor_options(ViewMode::Text, false)),
            output: Editor::new(HttpMessage::request(Vec::new()))
                .with_options(editor_options(ViewMode::Text, true)),
            bars: Bars::default(),
            out_view: OutView::Text,
            run: None,
            run_ops: Vec::new(),
            asked_ops: Vec::new(),
            run_ops_gen: 0,
            asked_ops_gen: 0,
            run_input: 0,
            asked_input: 0,
            run_preview: None,
            final_output: None,
            block_runs: Vec::new(),
            block_runs_old: false,
            built: None,
            problems: Problems::default(),
            bakes: Bakes::default(),
            preview: None,
            auto_bake: true,
            panes: PaneSet::new(PANES, Split::Cols(&[40, 60])),
            shape: Form::Two,
            dialog: None,
            suggest: None,
            library: None,
            lib_wait: Vec::new(),
            saving: None,
            drag: Reorder::default(),
            page: false,
            places: false,
            favourites: crate::config::settings::TransmutationsConfig::default().favourites,
            landed: None,
            top: 0,
            row_map: Vec::new(),
            recipe_area: None,
            catalog_area: None,
            views: [None, None],
            width: 0,
            tree_for: None,
            // Every saved form keeps a tree from the start, so its layout
            // can be restored before it is first shown (TX-T9).
            replace_asked: crate::dialog::Questions::default(),
            trees: SAVED_FORMS
                .iter()
                .map(|f| ((*f, RECIPE), render::tree(*f, RECIPE)))
                .collect(),
            asked: None,
            kept: None,
            ops: OpRegistry::default(),
            ops_gen: 0,
            ops_changed: false,
        };
        v.sync_tree();
        v.panes.set_focus(RECIPE);
        v.rebuild();
        v
    }
}

/// The engine as a [`RecipeApi`].
fn api_of(cx: &ToolCx) -> Option<EngineHandle> {
    cx.engine().cloned()
}

/// `n step`/`n steps`.
pub fn steps_word(n: usize) -> String {
    if n == 1 {
        "1 step".to_owned()
    } else {
        format!("{n} steps")
    }
}

impl RecipeView {
    // ---- reads ------------------------------------------------------------

    /// The working recipe.
    pub fn recipe(&self) -> &Recipe {
        &self.recipe
    }

    /// The recipe differs from its library file, or has none (and steps).
    pub fn dirty(&self) -> bool {
        self.recipe != self.clean || (self.saved.is_none() && !self.recipe.operations.is_empty())
    }

    /// The input bytes.
    pub fn input_bytes(&self) -> &[u8] {
        self.input.message().as_bytes()
    }

    /// The output bytes shown.
    pub fn output_bytes(&self) -> &[u8] {
        self.output.message().as_bytes()
    }

    /// The output of the last completed final bake.
    pub fn final_digest(&self) -> Option<(usize, u64)> {
        self.final_output
    }

    /// The selected step.
    pub fn selected(&self) -> Option<usize> {
        self.sel
    }

    /// The step whose form is expanded.
    #[cfg(test)]
    pub fn expanded(&self) -> Option<usize> {
        self.form.as_ref().map(|f| f.step)
    }

    /// The focused field of the expanded form.
    #[cfg(test)]
    pub fn expanded_field(&self) -> Option<usize> {
        self.form.as_ref().map(|f| f.field)
    }

    /// The problems of the last build.
    pub fn problems(&self) -> &Problems {
        &self.problems
    }

    /// The layout form of the last frame.
    pub fn shape(&self) -> Form {
        self.shape
    }

    /// The pane set.
    pub fn panes(&self) -> &PaneSet {
        &self.panes
    }

    /// The pane set, mutably.
    pub fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    /// A bake is on the engine or waiting for its debounce.
    pub fn baking(&self) -> bool {
        self.bakes.in_flight.is_some() || self.bakes.wanted.is_some()
    }

    /// The shown bake.
    pub fn run(&self) -> Option<&RunOutput> {
        self.run.as_ref()
    }

    /// The preview asked for.
    pub fn preview(&self) -> Option<Preview> {
        self.preview
    }

    /// The preview the shown bytes belong to (`None`: the final output).
    pub fn shown_preview(&self) -> Option<Preview> {
        self.run_preview
    }

    /// A tool-drawn modal is open (a dialog or the picker overlay).
    pub fn modal_open(&self) -> bool {
        self.dialog.is_some() || self.picker || self.suggest.is_some()
    }

    /// The Suggest recipe overlay, when open.
    pub fn suggest(&self) -> Option<&Suggest> {
        self.suggest.as_ref()
    }

    /// The operations the view lists and builds with (TX-T10).
    pub fn ops(&self) -> &OpRegistry {
        &self.ops
    }

    /// Reads `ops` from now on: the engine's live registry, so plugin
    /// operations come and go with their plugins (TX-T10).
    pub fn set_ops(&mut self, ops: OpRegistry) {
        self.ops = ops;
        self.ops_gen = self.ops.generation();
        self.rebuild();
        if self.run.is_some() && self.run_ops_gen != self.ops_gen {
            self.ops_changed = true;
            self.bakes.stale = true;
        }
    }

    /// Builds again when a plugin's operations came or went since the
    /// last build, so rows, problems and the next bake follow the live
    /// registry. True when it did.
    pub fn sync_ops(&mut self) -> bool {
        let now = self.ops.generation();
        if now == self.ops_gen {
            return false;
        }
        self.ops_gen = now;
        self.rebuild();
        self.ops_changed = true;
        // The shown bake was made with the operations as they were.
        self.bakes.stale |= self.run.is_some();
        true
    }

    /// [`sync_ops`](Self::sync_ops), then a bake (or `stale`) when the
    /// build changed, now or on a tick since the last bake asked for.
    fn follow_ops(&mut self, cx: &mut ToolCx) {
        self.sync_ops();
        if std::mem::take(&mut self.ops_changed) {
            self.want_bake(false, cx);
        }
    }

    /// The rows of the recipe pane.
    pub fn rows(&self) -> Vec<Row> {
        model::rows(&self.recipe, &self.ops, self.own_run())
    }

    /// The shown bake, while it is of the recipe and the operations as they
    /// are now: its reports go by position, so after a step moved, came,
    /// went or changed they would tell one step's result as another's, and
    /// a reloaded plugin may make something else. Compares the steps: ask
    /// once per frame, not once per row.
    pub(super) fn own_run(&self) -> Option<&RunOutput> {
        self.run.as_ref().filter(|_| {
            matches!(self.built, Some(Ok(_)))
                && self.run_ops_gen == self.ops_gen
                && self.run_ops == self.recipe.operations
        })
    }

    /// Why a step of a recipe that would run has no result to show yet.
    /// `None` when there is nothing to wait for.
    pub(super) fn waiting(&self) -> Option<&'static str> {
        if !matches!(self.built, Some(Ok(_))) || self.input_bytes().is_empty() {
            return None;
        }
        Some(if self.baking() {
            "↻ baking"
        } else {
            "not baked yet"
        })
    }

    /// Every row's state.
    pub fn states(&self) -> Vec<model::State> {
        // `own_run` answers for the steps and operations as they are: what
        // is left to be old is the input.
        let stale = self.run_input != self.input.revision();
        model::states(
            &self.recipe,
            &self.problems,
            self.own_run(),
            stale,
            self.shape.narrow(),
        )
    }

    fn focus(&self) -> usize {
        self.panes.focus()
    }

    /// The panes Tab visits in this form.
    fn tab_order(&self) -> &'static [usize] {
        if self.page {
            &[CATALOG, RECIPE, INPUT, OUTPUT]
        } else {
            &[RECIPE, INPUT, OUTPUT]
        }
    }

    /// The focus chain (innermost first) of pane `pane`.
    pub fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if self.dialog.is_some() || self.suggest.is_some() {
            return vec![Context::TextInput, Context::TransmuterRecipe];
        }
        if self.picker {
            return vec![Context::TransmuterCatalog, Context::TransmuterRecipe];
        }
        match pane {
            CATALOG => vec![Context::TransmuterCatalog, Context::TransmuterRecipe],
            RECIPE if self.form.as_ref().is_some_and(|f| f.focused) => {
                vec![Context::TransmuterArgs, Context::TransmuterRecipe]
            }
            RECIPE => vec![
                Context::List,
                Context::TransmuterSteps,
                Context::TransmuterRecipe,
            ],
            INPUT | OUTPUT if self.bar_typing(pane) => {
                vec![Context::TextInput, Context::TransmuterRecipe]
            }
            _ => vec![Context::Editor, Context::TransmuterRecipe],
        }
    }

    /// The find bar of `pane` and what it says; `None` while the pane has
    /// nothing to search.
    pub(super) fn bar(&self, pane: usize) -> Option<(&Find, FindMeta)> {
        let bytes = if pane == INPUT {
            self.input_bytes()
        } else {
            self.output_bytes()
        };
        (!bytes.is_empty()).then(|| {
            let meta = FindMeta {
                size: bytes.len(),
                time: None,
            };
            (self.bars.get(pane == OUTPUT), meta)
        })
    }

    /// A field of `pane`'s find bar has the keys.
    pub(super) fn bar_typing(&self, pane: usize) -> bool {
        self.bar(pane).is_some_and(|(f, _)| f.typing())
    }

    /// The find bars: a press names its side and takes the focus there, a
    /// `find.*` command goes to the focused pane, and so does typing while
    /// a field of its bar has the keys. A replace in Input is an edit like
    /// a typed one (it bakes again).
    fn find_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let focused = match self.focus() {
            INPUT => Some(false),
            OUTPUT => Some(true),
            _ => None,
        };
        let Some(out) = self.bars.side(action, focused) else {
            return false;
        };
        let pane = if out { OUTPUT } else { INPUT };
        if self.bar(pane).is_none() {
            return false;
        }
        if matches!(action, Action::PaneFind { .. }) {
            self.panes.set_focus(pane);
        }
        let ed = if out {
            &mut self.output
        } else {
            &mut self.input
        };
        let before = ed.revision();
        let took = self.bars.handle(out, action, ed, cx);
        if !out && self.input.revision() != before {
            self.want_bake(false, cx);
        }
        took
    }

    /// The one-line text field with the keys.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        if self.dialog.is_some() {
            return self.dialog.as_mut()?.text_field();
        }
        if self.suggest.is_some() {
            let s = self.suggest.as_mut()?;
            return (s.focus == SuggestFocus::Crib)
                .then(|| TextField::new(&mut s.crib, help::FIND));
        }
        if self.picker || self.focus() == CATALOG {
            return Some(TextField::new(&mut self.catalog.query, help::SEARCH));
        }
        if matches!(self.focus(), INPUT | OUTPUT) {
            let pane = self.focus();
            if !self.bar_typing(pane) {
                return None;
            }
            return self.bars.text_field(pane == OUTPUT);
        }
        let f = self.form.as_mut().filter(|f| f.focused)?;
        f.input.as_mut().map(TextField::from)
    }

    /// The status-bar title of the focused pane.
    pub fn focused_title(&self) -> &'static str {
        if self.picker {
            return "Operations";
        }
        match self.focus() {
            CATALOG => "Operations",
            INPUT => "Input",
            OUTPUT => "Output",
            _ => "Recipe",
        }
    }

    /// The editor of the focused pane, if it is one.
    pub fn focused_editor(&self) -> Option<&Editor> {
        if self.modal_open() {
            return None;
        }
        match self.focus() {
            INPUT => Some(&self.input),
            OUTPUT => Some(&self.output),
            _ => None,
        }
    }

    /// Status hints (§11).
    pub fn hints(&self) -> &'static [Hint] {
        if self.dialog.is_some() || self.suggest.is_some() {
            return HINTS_NONE;
        }
        if self.bakes.in_flight.is_some() && matches!(self.focus(), RECIPE | OUTPUT) {
            return if self.bakes.last_took > SLOW_BAKE {
                HINTS_SLOW
            } else {
                HINTS_BAKING
            };
        }
        if self.picker || self.focus() == CATALOG {
            return if self.catalog.query.text().is_empty() {
                HINTS_CATALOG
            } else {
                HINTS_CATALOG_QUERY
            };
        }
        match self.focus() {
            RECIPE => {
                if let Some(f) = self.form.as_ref().filter(|f| f.focused) {
                    let spec = self.field_spec(f.step, f.field);
                    return match spec {
                        Some(s) if s.secret => HINTS_ARGS_SECRET,
                        Some(ArgSpec {
                            kind: ArgKind::Bytes { .. } | ArgKind::Toggle { .. },
                            ..
                        }) => HINTS_ARGS_BYTES,
                        _ => HINTS_ARGS,
                    };
                }
                if self.recipe.operations.is_empty() {
                    HINTS_EMPTY
                } else if !self.problems.problem_steps().is_empty() {
                    HINTS_STEP_PROBLEM
                } else if self
                    .sel
                    .and_then(|i| self.recipe.operations.get(i))
                    .is_some_and(|o| model::fields(&self.ops, o).is_empty())
                {
                    HINTS_STEP_NO_ARGS
                } else {
                    HINTS_STEP
                }
            }
            OUTPUT if self.preview.is_some() => HINTS_PREVIEW,
            _ => HINTS_NONE,
        }
    }

    // ---- rebuild and bake -------------------------------------------------

    /// Builds the recipe for the workbench and gathers its problems (after
    /// every edit).
    fn rebuild(&mut self) {
        let ops = &self.ops.clone();
        let built = self.recipe.build(ops, Profile::Workbench).map(Arc::new);
        self.problems = model::problems(&self.recipe, ops, built.as_ref().err());
        self.built = Some(built);
        // The selection and the form follow the steps there are.
        let n = self.recipe.operations.len();
        if self.sel.is_some_and(|s| s >= n) {
            self.sel = n.checked_sub(1);
        }
        if self.form.as_ref().is_some_and(|f| f.step >= n) {
            self.form = None;
        }
        if self.preview.is_some_and(|p| p.step >= n) {
            self.preview = None;
        }
    }

    /// After a recipe edit: rebuild, mark `•`, bake (or mark stale).
    fn changed(&mut self, cx: &mut ToolCx) {
        self.rebuild();
        self.want_bake(false, cx);
    }

    /// Bakes now when auto-bake is on (or `force`), else marks the output
    /// stale.
    fn want_bake(&mut self, force: bool, cx: &mut ToolCx) {
        // A forced bake is a preview or `bake`: nothing changed.
        self.block_runs_old |= !force;
        if !self.auto_bake && !force {
            // Every edit is a new generation: a bake already out answers
            // for the recipe as it was and must not clear `stale`
            // (QA TX-T8 #1); it is of no use, so it is cancelled.
            self.bakes.gen += 1;
            self.bakes.wanted = None;
            self.bakes.due = None;
            self.cancel_in_flight(cx);
            self.bakes.stale = true;
            return;
        }
        self.bake(cx);
    }

    /// The limits of the bake asked for (the preview's).
    fn limits(&self) -> RunLimits {
        match self.preview {
            Some(p) => RunLimits {
                stop_after: Some(p.step + 1),
                // One entry per block around the step (TX-REV #2).
                focus: p
                    .branch
                    .and_then(|b| self.branch_path(p.step, b))
                    .unwrap_or_default(),
                ..RunLimits::default()
            },
            None => RunLimits::default(),
        }
    }

    /// Runs the bake: inline if it fits, else off-thread after the
    /// debounce.
    fn bake(&mut self, cx: &mut ToolCx) {
        self.asked = self.preview;
        self.asked_ops.clone_from(&self.recipe.operations);
        self.asked_ops_gen = self.ops_gen;
        self.asked_input = self.input.revision();
        self.ops_changed = false;
        self.bakes.cancelled = false;
        self.bakes.gen += 1;
        let built = match &self.built {
            Some(Ok(b)) => b.clone(),
            _ => {
                // Nothing to run: the problems say why.
                self.final_output = None;
                self.cancel_in_flight(cx);
                self.bakes.wanted = None;
                self.bakes.due = None;
                self.bakes.stale = false;
                self.run = None;
                self.run_preview = None;
                self.output_set(Vec::new());
                return;
            }
        };
        let limits = self.limits();
        if let Some(out) = built.run_inline(self.input_bytes(), &limits) {
            self.cancel_in_flight(cx);
            self.bakes.wanted = None;
            self.bakes.due = None;
            self.apply_run(out, self.preview);
            return;
        }
        // Over the inline budget: not an error, not announced (§8.3).
        self.bakes.wanted = Some(self.bakes.gen);
        self.bakes.due = Some(cx.now() + DEBOUNCE);
    }

    fn cancel_in_flight(&mut self, cx: &ToolCx) {
        if let Some((id, _, _)) = self.bakes.in_flight.take() {
            if let Some(api) = api_of(cx) {
                api.recipe_cancel(id);
            }
        }
    }

    /// Shows `out` (the bake of `preview`).
    fn apply_run(&mut self, mut out: RunOutput, preview: Option<Preview>) {
        // The bytes move into the Output editor; the report keeps none
        // (QA TX-T8 #9: one copy of a large result, not four).
        let bytes = std::mem::take(&mut out.output);
        self.bakes.stale = false;
        // A final bake that did not complete has no output the tutorial
        // may check (TX-REV #6).
        if preview.is_none() {
            self.final_output = out
                .status
                .is_complete()
                .then(|| crate::tutorial::check::digest(&bytes));
        }
        if preview.is_none_or(|p| p.branch.is_none()) {
            self.block_runs = out.steps.iter().map(|s| s.block_runs.clone()).collect();
            self.block_runs_old = false;
        }
        self.output_set(bytes);
        // The byte at the error's offset is marked and scrolled to.
        let marks = match model::error_offset(&out.status) {
            Some(at) if at < self.output_bytes().len() => {
                self.output.set_cursor(at);
                vec![Overlay {
                    span: Span::new(at, at + 1),
                    kind: OverlayKind::Custom(ratatui::style::Style::default().add_modifier(
                        ratatui::style::Modifier::UNDERLINED | ratatui::style::Modifier::REVERSED,
                    )),
                }]
            }
            _ => Vec::new(),
        };
        self.output.set_marks(marks);
        // A failed step's stepper opens on its first failed branch.
        self.run = Some(out);
        self.run_ops.clone_from(&self.asked_ops);
        self.run_ops_gen = self.asked_ops_gen;
        self.run_input = self.asked_input;
        self.run_preview = preview;
    }

    fn output_set(&mut self, bytes: Vec<u8>) {
        if self.output_bytes() != bytes.as_slice() {
            self.output.set_message(HttpMessage::request(bytes));
        }
    }

    /// Sends the waiting bake (after the debounce).
    fn dispatch(&mut self, now: Instant, api: Option<&dyn RecipeApi>) {
        let Some(gen) = self.bakes.wanted else {
            return;
        };
        if self.bakes.due.is_some_and(|d| d > now) {
            return;
        }
        let Some(api) = api else {
            self.bakes.due = None;
            return;
        };
        let Some(Ok(built)) = &self.built else {
            self.bakes.wanted = None;
            return;
        };
        // Latest wins: the superseded bake is cancelled.
        if let Some((id, _, _)) = self.bakes.in_flight.take() {
            api.recipe_cancel(id);
        }
        let job = RecipeJob {
            recipe: built.clone(),
            input: Arc::new(self.input_bytes().to_vec()),
            limits: self.limits(),
        };
        let id = api.recipe_run(job);
        // The build sent is the current one, also when the operations
        // changed during the debounce.
        self.asked_ops_gen = self.ops_gen;
        self.asked_input = self.input.revision();
        self.ops_changed = false;
        self.bakes.in_flight = Some((id, gen, now));
        self.bakes.running_for = Duration::ZERO;
        self.bakes.wanted = None;
        self.bakes.due = None;
    }

    /// The engine answered bake `id`.
    pub fn on_baked(
        &mut self,
        id: RequestId,
        result: &Result<Box<RunOutput>, String>,
        now: Instant,
        cx: &mut ToolCx,
    ) {
        let Some((current, gen, started)) = self.bakes.in_flight else {
            return;
        };
        if current != id {
            return;
        }
        self.bakes.in_flight = None;
        self.bakes.last_took = now.saturating_duration_since(started);
        if gen != self.bakes.gen {
            return; // superseded
        }
        match result {
            Ok(out) => {
                if matches!(out.status, RunStatus::Cancelled { .. }) {
                    self.bakes.cancelled = true;
                    return;
                }
                self.apply_run((**out).clone(), self.preview);
            }
            Err(e) => {
                // Nothing answers for the recipe as it is: the old bytes
                // must not look current, and `bake` tries again.
                self.bakes.stale = true;
                cx.toast(format!("Bake failed · {e}"), ToastLevel::Error);
            }
        }
    }

    /// Timers: the debounced bake and the `baking 1.4 s` rule.
    pub fn tick(&mut self, now: Instant, api: Option<&dyn RecipeApi>) {
        // Rows and problems follow the live registry (a bake follows on
        // the next action or engine notice).
        self.sync_ops();
        self.input.tick();
        self.output.tick();
        if let Some((_, _, started)) = self.bakes.in_flight {
            self.bakes.running_for = now.saturating_duration_since(started);
        }
        self.dispatch(now, api);
        self.dispatch_suggest(now, api);
    }

    /// When the view wants a tick.
    pub fn deadline(&self) -> Option<Instant> {
        let due = self.bakes.due;
        // From the bake's start, so it comes due (QA-TX8-T7: `now + tick`
        // was always in the future and the timer stayed at 0.0 s).
        let baking = self
            .bakes
            .in_flight
            .map(|(_, _, started)| started + self.bakes.running_for + BAKING_TICK);
        [
            due,
            baking,
            self.suggest.as_ref().and_then(|s| s.due),
            self.input.next_deadline(),
            self.output.next_deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// How long the bake in flight has run.
    pub fn running_for(&self) -> Option<Duration> {
        self.bakes.in_flight.map(|_| self.bakes.running_for)
    }

    /// The bake was cancelled (`cancelled · last bake shown`).
    pub fn cancelled(&self) -> bool {
        self.bakes.cancelled
    }

    /// The shown bake no longer matches (auto-bake off, recipe changed).
    pub fn stale(&self) -> bool {
        self.bakes.stale
    }

    /// Auto-bake is on.
    pub fn auto_bake(&self) -> bool {
        self.auto_bake
    }

    // ---- undo -------------------------------------------------------------

    fn snap(&mut self) -> Snap {
        self.next_snap += 1;
        Snap {
            recipe: self.recipe.clone(),
            sel: self.sel,
            id: self.next_snap,
        }
    }

    /// Records the recipe before a change (one undo step); its id.
    fn push_undo(&mut self) -> u64 {
        let snap = self.snap();
        let id = snap.id;
        self.undo.push(snap);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        id
    }

    /// Ends the open field's session keeping its value, and collapses the
    /// form (another step is the subject now; QA TX-T8 #5, UX U3).
    fn leave_form(&mut self) {
        self.end_form(true);
        self.form = None;
        self.revealed = false;
    }

    fn undo(&mut self, cx: &mut ToolCx) {
        self.leave_form();
        let Some(s) = self.undo.pop() else {
            cx.toast("Nothing to undo", ToastLevel::Info);
            return;
        };
        let now = self.snap();
        self.redo.push(now);
        self.recipe = s.recipe;
        self.sel = s.sel;
        self.changed(cx);
    }

    fn redo(&mut self, cx: &mut ToolCx) {
        self.leave_form();
        let Some(s) = self.redo.pop() else {
            cx.toast("Nothing to redo", ToastLevel::Info);
            return;
        };
        let now = self.snap();
        self.undo.push(now);
        self.recipe = s.recipe;
        self.sel = s.sel;
        self.changed(cx);
    }

    /// Replaces the whole recipe (New, Open, Import, From panels): one
    /// undo step.
    fn replace(&mut self, recipe: Recipe, clean: Option<(Recipe, Option<Saved>)>, cx: &mut ToolCx) {
        // The form belonged to the old recipe (QA-TX8-T2).
        self.leave_form();
        self.push_undo();
        self.recipe = recipe;
        if let Some((c, saved)) = clean {
            self.clean = c;
            self.saved = saved;
        }
        self.sel = (!self.recipe.operations.is_empty()).then_some(0);
        self.preview = None;
        self.top = 0;
        self.changed(cx);
    }

    // ---- steps ------------------------------------------------------------

    /// Where an added step goes: after the selected one (inside its block),
    /// at the end without one.
    fn insert_at(&self) -> usize {
        self.sel
            .map_or(self.recipe.operations.len(), |s| s + 1)
            .min(self.recipe.operations.len())
    }

    /// Adds operation `op` at `at` (§2 Adding).
    fn add(&mut self, op: &str, at: usize, cx: &mut ToolCx) -> bool {
        let Some(def) = self.ops.lookup(op) else {
            return false;
        };
        if self.recipe.operations.len() >= hexe_core::recipe::MAX_OPERATIONS {
            cx.toast(
                format!("A recipe holds {} steps", hexe_core::recipe::MAX_OPERATIONS),
                ToastLevel::Info,
            );
            return false;
        }
        // The new step is the subject: the open form collapses (UX U3).
        self.leave_form();
        self.push_undo();
        let at = at.min(self.recipe.operations.len());
        self.recipe
            .operations
            .insert(at, RecipeOp::new(def.meta().id));
        self.sel = Some(at);
        self.preview = self.preview.map(|_| Preview {
            step: at,
            branch: None,
        });
        self.changed(cx);
        // An operation with a required argument opens on its first one.
        if let Some(k) = def.meta().args.iter().position(|a| a.required) {
            self.open_form(at, Some(k));
            self.picker = false;
            self.panes.set_focus(RECIPE);
        }
        true
    }

    fn selected_op(&self) -> Option<&RecipeOp> {
        self.sel.and_then(|i| self.recipe.operations.get(i))
    }

    fn move_step(&mut self, from: usize, to: usize, cx: &mut ToolCx) {
        let n = self.recipe.operations.len();
        if from >= n || to >= n || from == to {
            return;
        }
        self.end_form(true);
        // The form follows its step; another step's form collapses.
        match self.form.as_mut() {
            Some(f) if f.step == from => f.step = to,
            Some(_) => self.leave_form(),
            None => {}
        }
        self.push_undo();
        let op = self.recipe.operations.remove(from);
        self.recipe.operations.insert(to, op);
        self.sel = Some(to);
        self.changed(cx);
    }

    fn toggle(&mut self, i: usize, cx: &mut ToolCx) {
        if i >= self.recipe.operations.len() {
            return;
        }
        // A mouse edit ends the open field's session first (QA TX-T8 #6);
        // the form stays only on its own step.
        if self.form.as_ref().is_some_and(|f| f.step != i) {
            self.leave_form();
        } else {
            self.end_form(true);
        }
        self.push_undo();
        if let Some(op) = self.recipe.operations.get_mut(i) {
            op.enabled = !op.enabled;
        }
        self.sel = Some(i);
        self.changed(cx);
    }

    fn delete(&mut self, i: usize, cx: &mut ToolCx) {
        let Some(op) = self.recipe.operations.get(i) else {
            return;
        };
        let title = op.title().to_owned();
        // A field being typed in keeps what was typed (QA TX-T8 #5).
        self.leave_form();
        self.push_undo();
        self.recipe.operations.remove(i);
        self.sel = if self.recipe.operations.is_empty() {
            None
        } else {
            Some(i.min(self.recipe.operations.len() - 1))
        };
        self.changed(cx);
        cx.toast_keys(
            format!("Deleted {title} · {{transmuter.recipe.undo}} restores it"),
            ToastLevel::Info,
        );
    }

    fn duplicate(&mut self, i: usize, cx: &mut ToolCx) {
        let Some(op) = self.recipe.operations.get(i).cloned() else {
            return;
        };
        if self.recipe.operations.len() >= hexe_core::recipe::MAX_OPERATIONS {
            return;
        }
        self.leave_form();
        self.push_undo();
        self.recipe.operations.insert(i + 1, op);
        self.sel = Some(i + 1);
        self.changed(cx);
    }

    /// Selects step `i` (collapsing another's form, masking secrets).
    fn select(&mut self, i: usize) {
        if i >= self.recipe.operations.len() {
            return;
        }
        if self.form.as_ref().is_some_and(|f| f.step != i) {
            self.end_form(true);
            self.form = None;
            self.revealed = false;
        }
        self.sel = Some(i);
        if self.preview.is_some() {
            self.preview = Some(Preview {
                step: i,
                branch: self.first_failed(i),
            });
        }
    }

    /// For a step that failed in some branch: the stepper's index of the
    /// first failed branch of its innermost block.
    fn first_failed(&self, i: usize) -> Option<u32> {
        let failed = self
            .own_run()
            .and_then(|r| r.steps.get(i))
            .is_some_and(|s| s.failed > 0);
        if !failed {
            return None;
        }
        let mut offset = 0u32;
        for run in self.runs_around(i) {
            if let Some(f) = run.first_failed {
                return Some(offset.saturating_add(f));
            }
            offset = offset.saturating_add(run.branches);
        }
        None
    }

    fn step_nav(&mut self, delta: isize) {
        let n = self.recipe.operations.len();
        if n == 0 {
            return;
        }
        let cur = self.sel.unwrap_or(0);
        let next = cur.saturating_add_signed(delta).min(n - 1);
        self.select(next);
    }

    // ---- the argument form -------------------------------------------------

    fn field_spec(&self, step: usize, field: usize) -> Option<ArgSpec<'static>> {
        let op = self.recipe.operations.get(step)?;
        self.ops.op(&op.op)?.static_args()?.get(field).copied()
    }

    /// Expands step `step` with the form focused on field `field` (the
    /// first required-and-missing one when `None`).
    fn open_form(&mut self, step: usize, field: Option<usize>) {
        let Some(op) = self.recipe.operations.get(step) else {
            return;
        };
        let fields = model::fields(&self.ops, op);
        if fields.is_empty() {
            return;
        }
        let first = field.unwrap_or_else(|| {
            self.problems
                .fill_of(step)
                .and_then(|k| fields.iter().position(|(s, _)| s.key == k))
                .unwrap_or(0)
        });
        self.sel = Some(step);
        self.form = Some(Form_ {
            step,
            field: first.min(fields.len() - 1),
            focused: true,
            input: None,
            complete: crate::ui::kit::form::PathComplete::default(),
            before: None,
            pushed: None,
            masked: false,
            note: None,
        });
        self.begin_field();
    }

    /// Starts the focused field's session: its text into an input, its
    /// value kept for a revert.
    fn begin_field(&mut self) {
        let Some(f) = self.form.as_ref() else { return };
        let (step, field) = (f.step, f.field);
        let Some(spec) = self.field_spec(step, field) else {
            return;
        };
        let value = self
            .recipe
            .operations
            .get(step)
            .and_then(|o| o.args.get(spec.key))
            .cloned();
        let placeholder = value
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(SECRET_PLACEHOLDER));
        let masked = spec.secret && !self.revealed;
        let text = match (&spec.kind, &value) {
            (ArgKind::Bool { .. } | ArgKind::Choice { .. }, _) => None,
            _ if masked || placeholder => Some(String::new()),
            (ArgKind::Int { default, .. }, v) => Some(
                v.as_ref()
                    .and_then(Value::as_i64)
                    .unwrap_or(*default)
                    .to_string(),
            ),
            (ArgKind::Text { default, .. }, v) => Some(
                v.as_ref()
                    .and_then(Value::as_str)
                    .unwrap_or(default)
                    .to_owned(),
            ),
            (ArgKind::Bytes { default, .. } | ArgKind::Toggle { default, .. }, v) => Some(
                model::source_of(v.as_ref())
                    .map_or(*default, |(_, s)| s)
                    .to_owned(),
            ),
            // A number or a path is typed (the shared field widget's
            // text for it); a list or a table has no editor here.
            (ArgKind::Float { .. } | ArgKind::Path { .. }, v) => {
                let field = hexe_core::field::FieldSpec::from(&spec);
                let value = v
                    .as_ref()
                    .and_then(|v| field.parse_json(v).ok())
                    .unwrap_or_else(|| field.default_value());
                Some(crate::ui::kit::form::input_text(&field.kind, &value))
            }
            (ArgKind::List { .. } | ArgKind::Map { .. }, _) => None,
        };
        if let Some(f) = self.form.as_mut() {
            f.input = text.map(|t| {
                if masked {
                    LineInput::secret()
                } else {
                    LineInput::new(&t)
                }
            });
            f.complete = crate::ui::kit::form::PathComplete::default();
            f.before = value;
            f.pushed = None;
            f.masked = masked;
            f.note = None;
        }
    }

    /// Ends the focused field's session (`keep`: its value stays; else it
    /// is reverted). The form stays expanded.
    fn end_form(&mut self, keep: bool) {
        let Some(f) = self.form.as_mut() else { return };
        if let Some(i) = f.input.as_mut() {
            if f.masked {
                i.wipe();
            }
        }
        if let (false, Some(id)) = (keep, f.pushed) {
            let (step, field, before) = (f.step, f.field, f.before.clone());
            if let Some(spec) = self.field_spec(step, field) {
                if let Some(op) = self.recipe.operations.get_mut(step) {
                    match before {
                        Some(v) => {
                            op.args.insert(spec.key.to_owned(), v);
                        }
                        None => {
                            op.args.remove(spec.key);
                        }
                    }
                }
            }
            // The session's own undo step is dropped with it.
            self.undo.retain(|u| u.id != id);
        }
        if let Some(f) = self.form.as_mut() {
            f.input = None;
            f.pushed = None;
            f.note = None;
        }
    }

    /// Writes `value` (`None`: remove, the default) as the focused field's
    /// value: live, one undo step per session.
    fn set_field(&mut self, value: Option<Value>, cx: &mut ToolCx) {
        let Some(f) = self.form.as_ref() else { return };
        let (step, field, pushed) = (f.step, f.field, f.pushed);
        let Some(spec) = self.field_spec(step, field) else {
            return;
        };
        if pushed.is_none() {
            let id = self.push_undo();
            if let Some(f) = self.form.as_mut() {
                f.pushed = Some(id);
            }
        }
        if let Some(op) = self.recipe.operations.get_mut(step) {
            match value {
                Some(v) => {
                    op.args.insert(spec.key.to_owned(), v);
                }
                None => {
                    op.args.remove(spec.key);
                }
            }
        }
        self.changed(cx);
    }

    /// The focused field's text changed: write it as the value.
    fn field_text_changed(&mut self, cx: &mut ToolCx) {
        let Some(f) = self.form.as_ref() else { return };
        let Some(spec) = self.field_spec(f.step, f.field) else {
            return;
        };
        let text = f
            .input
            .as_ref()
            .map(|i| i.text().to_owned())
            .unwrap_or_default();
        let current = self
            .recipe
            .operations
            .get(f.step)
            .and_then(|o| o.args.get(spec.key))
            .cloned();
        let mut note = None;
        let value = match spec.kind {
            ArgKind::Int { min, max, .. } => match text.trim().parse::<i64>() {
                Ok(n) if (min..=max).contains(&n) => Some(Value::Number(n.into())),
                _ => {
                    note = Some(format!(
                        "must be {} to {}",
                        model::thousands(u64::try_from(min).unwrap_or(0)),
                        model::thousands(u64::try_from(max).unwrap_or(u64::MAX))
                    ));
                    None
                }
            },
            ArgKind::Text { max, .. } => {
                if text.len() > max {
                    note = Some(format!(
                        "at most {} characters",
                        model::thousands(max as u64)
                    ));
                    None
                } else {
                    Some(Value::String(text.clone()))
                }
            }
            ArgKind::Bytes {
                default_format,
                formats,
                ..
            } => {
                let format = format_of(current.as_ref(), default_format, formats);
                if f.masked && text.is_empty() {
                    None
                } else {
                    if let Err(e) = format.decode(&text) {
                        note = Some(e);
                    }
                    Some(wrap_value(format.name(), &text, format == default_format))
                }
            }
            ArgKind::Toggle { default_option, .. } => {
                let option = model::source_of(current.as_ref())
                    .and_then(|(k, _)| k)
                    .unwrap_or(default_option)
                    .to_owned();
                if f.masked && text.is_empty() {
                    None
                } else {
                    Some(wrap_value(&option, &text, option == default_option))
                }
            }
            ArgKind::Bool { .. } | ArgKind::Choice { .. } => None,
            // A number or a path: checked by the shared field widget
            // (the one validator), written as its wire value.
            ArgKind::Float { .. } | ArgKind::Path { .. } => {
                let field = hexe_core::field::FieldSpec::from(&spec);
                match crate::ui::kit::form::parse_input(&field, &text) {
                    Ok(v) => Some(v.to_json()),
                    Err(reason) => {
                        note = Some(reason);
                        None
                    }
                }
            }
            // A list or a table: never written from this form.
            ArgKind::List { .. } | ArgKind::Map { .. } => {
                note = Some(model::UNSUPPORTED_FIELD.to_owned());
                None
            }
        };
        if let Some(f) = self.form.as_mut() {
            f.note = note;
        }
        if let Some(v) = value {
            if current.as_ref() != Some(&v) {
                self.set_field(Some(v), cx);
            }
        }
    }

    /// A key in the form (text entry): the field's own keys (§3.4).
    fn form_key(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let Some(f) = self.form.as_ref() else {
            return false;
        };
        let Some(spec) = self.field_spec(f.step, f.field) else {
            return false;
        };
        // Rule 12: a path argument is a `Field(Path)`, so Tab completes it
        // like every other path field (QA-3069); with nothing to complete
        // (an empty field, no engine, or the last answer changed nothing)
        // Tab moves on as in any other field.
        if matches!(spec.kind, ArgKind::Path { .. })
            && crate::dispatch::completes(&crate::ui::roles::field::PATH, action)
        {
            let text = f
                .input
                .as_ref()
                .map(|i| i.text().to_owned())
                .unwrap_or_default();
            let engine = api_of(cx);
            let asked = match self.form.as_mut() {
                Some(form) => form
                    .complete
                    .ask(&text, |t| engine.as_ref().and_then(|a| a.complete_path(t))),
                None => false,
            };
            if asked {
                return true;
            }
            self.next_field(1);
            return true;
        }
        let key = match action {
            Action::Key(c) => Some((c.key, c.mods)),
            _ => None,
        };
        match spec.kind {
            ArgKind::Bool { default } => {
                if matches!(key, Some((Key::Char(' '), _))) {
                    let on = self
                        .recipe
                        .operations
                        .get(f.step)
                        .and_then(|o| o.args.get(spec.key))
                        .and_then(Value::as_bool)
                        .unwrap_or(default);
                    self.set_field(Some(Value::Bool(!on)), cx);
                    return true;
                }
                false
            }
            ArgKind::Choice { .. } => match key {
                Some((Key::Left, _)) => {
                    self.cycle_choice(-1, cx);
                    true
                }
                Some((Key::Right, _)) => {
                    self.cycle_choice(1, cx);
                    true
                }
                // Space lists every choice (UX TX-T8 U9).
                Some((Key::Char(' '), _)) => {
                    self.choice_menu(cx);
                    true
                }
                _ => false,
            },
            _ => {
                if let ArgKind::Int { .. } = spec.kind {
                    let delta = match key {
                        Some((Key::Up, _)) => 1,
                        Some((Key::Down, _)) => -1,
                        _ => 0,
                    };
                    if delta != 0 {
                        self.step_int(delta, cx);
                        return true;
                    }
                }
                let Some(input) = self.form.as_mut().and_then(|f| f.input.as_mut()) else {
                    return false;
                };
                match input.handle(action) {
                    InputOutcome::Edited => {
                        self.field_text_changed(cx);
                        true
                    }
                    InputOutcome::Commit => {
                        self.arg_done();
                        true
                    }
                    InputOutcome::Cancel => {
                        self.arg_revert(cx);
                        true
                    }
                    InputOutcome::Ignored => false,
                }
            }
        }
    }

    fn step_int(&mut self, delta: i64, cx: &mut ToolCx) {
        let Some(f) = self.form.as_ref() else { return };
        let Some(spec) = self.field_spec(f.step, f.field) else {
            return;
        };
        let ArgKind::Int { min, max, default } = spec.kind else {
            return;
        };
        let now = self
            .recipe
            .operations
            .get(f.step)
            .and_then(|o| o.args.get(spec.key))
            .and_then(Value::as_i64)
            .unwrap_or(default);
        let next = now.saturating_add(delta).clamp(min, max);
        if let Some(i) = self.form.as_mut().and_then(|f| f.input.as_mut()) {
            *i = LineInput::new(&next.to_string());
        }
        self.set_field(Some(Value::Number(next.into())), cx);
    }

    /// Opens the menu of every choice of the focused Choice field.
    fn choice_menu(&mut self, cx: &mut ToolCx) {
        let Some(f) = self.form.as_ref() else { return };
        let Some(spec) = self.field_spec(f.step, f.field) else {
            return;
        };
        let ArgKind::Choice { choices, default } = spec.kind else {
            return;
        };
        let now = self
            .recipe
            .operations
            .get(f.step)
            .and_then(|o| o.args.get(spec.key))
            .and_then(Value::as_str)
            .unwrap_or(default)
            .to_owned();
        let (step, field) = (
            u16::try_from(f.step).unwrap_or(u16::MAX),
            u8::try_from(f.field).unwrap_or(u8::MAX),
        );
        let entries = choices
            .iter()
            .enumerate()
            .map(|(n, c)| {
                Item::new(rc(RecipeCmd::Click(Click::Choice {
                    step,
                    field,
                    n: u8::try_from(n).unwrap_or(u8::MAX),
                })))
                .label(c.label)
                .checked(c.value == now)
                .into()
            })
            .collect();
        cx.request(crate::tools::AppRequest::OpenMenu(entries));
    }

    fn cycle_choice(&mut self, delta: isize, cx: &mut ToolCx) {
        let Some(f) = self.form.as_ref() else { return };
        let Some(spec) = self.field_spec(f.step, f.field) else {
            return;
        };
        let ArgKind::Choice { choices, default } = spec.kind else {
            return;
        };
        if choices.is_empty() {
            return;
        }
        let now = self
            .recipe
            .operations
            .get(f.step)
            .and_then(|o| o.args.get(spec.key))
            .and_then(Value::as_str)
            .unwrap_or(default);
        let i = choices.iter().position(|c| c.value == now).unwrap_or(0);
        let n = choices.len();
        let next = (i + n).saturating_add_signed(delta) % n;
        let value = choices.get(next).map_or(default, |c| c.value);
        self.set_field(Some(Value::String(value.to_owned())), cx);
    }

    /// `transmuter.recipe.arg_done`: back to the row.
    fn arg_done(&mut self) {
        self.end_form(true);
        if let Some(f) = self.form.as_mut() {
            f.focused = false;
        }
        self.revealed = false;
    }

    /// `transmuter.recipe.arg_revert`: the value from the session's start,
    /// then back to the row.
    fn arg_revert(&mut self, cx: &mut ToolCx) {
        let pushed = self.form.as_ref().is_some_and(|f| f.pushed.is_some());
        self.end_form(false);
        if let Some(f) = self.form.as_mut() {
            f.focused = false;
        }
        self.revealed = false;
        if pushed {
            self.changed(cx);
        }
    }

    /// Moves the form's focus by `delta` fields.
    fn next_field(&mut self, delta: isize) {
        let Some(f) = self.form.as_ref() else { return };
        let n = self
            .recipe
            .operations
            .get(f.step)
            .map_or(0, |o| model::fields(&self.ops, o).len());
        if n == 0 {
            return;
        }
        let next = (f.field + n).saturating_add_signed(delta) % n;
        self.end_form(true);
        if let Some(f) = self.form.as_mut() {
            f.field = next;
            f.focused = true;
        }
        self.begin_field();
    }

    /// `transmuter.recipe.arg_format`: the next byte format (keeping the
    /// bytes) or toggle option.
    fn arg_format(&mut self, cx: &mut ToolCx) {
        let Some(f) = self.form.as_ref() else {
            cx.toast("No argument is being edited", ToastLevel::Info);
            return;
        };
        let Some(spec) = self.field_spec(f.step, f.field) else {
            return;
        };
        let current = self
            .recipe
            .operations
            .get(f.step)
            .and_then(|o| o.args.get(spec.key))
            .cloned();
        match spec.kind {
            ArgKind::Bytes {
                formats,
                default_format,
                default,
                ..
            } => {
                if formats.len() < 2 {
                    cx.toast("This argument has one format", ToastLevel::Info);
                    return;
                }
                let format = format_of(current.as_ref(), default_format, formats);
                let source = model::source_of(current.as_ref()).map_or(default, |(_, s)| s);
                let Ok(bytes) = format.decode(source) else {
                    self.set_note(format!("{} · fix it first", "the text does not decode"));
                    return;
                };
                let i = formats.iter().position(|x| *x == format).unwrap_or(0);
                let next = formats
                    .get((i + 1) % formats.len())
                    .copied()
                    .unwrap_or(default_format);
                // Text with control characters cannot be shown or edited in
                // the field (QA-TX8-T3): a format that would need them is
                // passed over for the next one that can write the bytes.
                let writable = |f: ByteFormat| {
                    f.encode(&bytes)
                        .ok()
                        .filter(|t| !t.chars().any(char::is_control))
                };
                let found = (1..formats.len())
                    .filter_map(|k| formats.get((i + k) % formats.len()).copied())
                    .find_map(|f| writable(f).map(|t| (f, t)));
                let (next, encoded) = match found {
                    Some((f, t)) => (f, Ok(t)),
                    None => (next, next.encode(&bytes)),
                };
                match encoded {
                    Ok(text) => {
                        if let Some(input) = self.form.as_mut().and_then(|f| f.input.as_mut()) {
                            if !self.revealed && spec.secret {
                                input.wipe();
                            } else {
                                *input = LineInput::new(&text);
                            }
                        }
                        self.set_field(
                            Some(wrap_value(next.name(), &text, next == default_format)),
                            cx,
                        );
                    }
                    Err(e) => self.set_note(format!("{e} · stays {}", format.name())),
                }
            }
            ArgKind::Toggle {
                options,
                default_option,
                default,
                ..
            } => {
                let (option, text) = model::source_of(current.as_ref())
                    .map_or((default_option, default), |(k, s)| {
                        (k.unwrap_or(default_option), s)
                    });
                let i = options.iter().position(|o| o.value == option).unwrap_or(0);
                let next = options
                    .get((i + 1) % options.len().max(1))
                    .map_or(default_option, |o| o.value);
                let text = text.to_owned();
                self.set_field(Some(wrap_value(next, &text, next == default_option)), cx);
            }
            ArgKind::Choice { .. } => self.choice_menu(cx),
            _ => cx.toast(
                "Only byte and search arguments have formats",
                ToastLevel::Info,
            ),
        }
    }

    fn set_note(&mut self, note: String) {
        if let Some(f) = self.form.as_mut() {
            f.note = Some(note);
        }
    }

    /// `transmuter.recipe.arg_random`: fills the focused byte field once.
    fn arg_random(&mut self, cx: &mut ToolCx) {
        let Some(f) = self.form.as_ref() else {
            cx.toast("No argument is being edited", ToastLevel::Info);
            return;
        };
        let Some(spec) = self.field_spec(f.step, f.field) else {
            return;
        };
        let (
            Some(len),
            ArgKind::Bytes {
                formats,
                default_format,
                ..
            },
        ) = (spec.random_len, spec.kind)
        else {
            cx.toast("This argument is not filled at random", ToastLevel::Info);
            return;
        };
        let current = self
            .recipe
            .operations
            .get(f.step)
            .and_then(|o| o.args.get(spec.key))
            .cloned();
        let mut format = format_of(current.as_ref(), default_format, formats);
        let Some(bytes) = hexe_core::ops::random_fill(len) else {
            cx.toast("The system's random generator failed", ToastLevel::Error);
            return;
        };
        let text = match format.encode(&bytes) {
            Ok(t) => t,
            Err(_) => {
                format = ByteFormat::Hex;
                ByteFormat::Hex.encode(&bytes).unwrap_or_default()
            }
        };
        if let Some(input) = self.form.as_mut().and_then(|f| f.input.as_mut()) {
            *input = LineInput::new(&text);
        }
        self.set_field(
            Some(wrap_value(format.name(), &text, format == default_format)),
            cx,
        );
        // One step of its own: the next edit starts a new session.
        if let Some(f) = self.form.as_mut() {
            f.pushed = None;
            f.before = self
                .recipe
                .operations
                .get(f.step)
                .and_then(|o| o.args.get(spec.key))
                .cloned();
        }
    }

    // ---- the catalog --------------------------------------------------------

    /// The catalog's lines for the current query (§2).
    pub fn catalog_lines(&self) -> Vec<CatLine> {
        let q = self.catalog.query.text().trim();
        let reg = &self.ops;
        if q.is_empty() {
            let all = reg.catalog();
            let mut out = Vec::with_capacity(all.len() + 32);
            let favs: Vec<&CatalogEntry> = self
                .favourites
                .iter()
                .filter_map(|f| all.iter().find(|e| e.id == *f))
                .collect();
            if !favs.is_empty() {
                out.push(CatLine::Favourites(favs.len()));
                out.extend(favs.into_iter().map(|e| CatLine::Op {
                    entry: e.clone(),
                    matched: Vec::new(),
                    alias: None,
                }));
            }
            for g in OpGroup::ALL {
                let n = all.iter().filter(|e| e.group == g).count();
                if n == 0 {
                    continue;
                }
                out.push(CatLine::Heading(g, n));
                for e in all.iter().filter(|e| e.group == g) {
                    out.push(CatLine::Op {
                        entry: e.clone(),
                        matched: Vec::new(),
                        alias: None,
                    });
                }
            }
            return out;
        }
        reg.search(q)
            .into_iter()
            .map(|h| {
                let alias = (h.tier == hexe_core::ops::MatchTier::Alias)
                    .then(|| {
                        h.entry
                            .aliases
                            .iter()
                            .find(|a| hexe_core::fuzzy::fuzzy_match(q, a).is_some())
                            .cloned()
                    })
                    .flatten();
                let matched = if h.tier == hexe_core::ops::MatchTier::Title {
                    h.matched
                } else {
                    Vec::new()
                };
                CatLine::Op {
                    entry: h.entry,
                    matched,
                    alias,
                }
            })
            .collect()
    }

    /// The selectable operations of the catalog, in order.
    fn catalog_ops(&self) -> Vec<CatalogEntry> {
        self.catalog_lines()
            .into_iter()
            .filter_map(|l| match l {
                CatLine::Op { entry, .. } => Some(entry),
                CatLine::Heading(..) | CatLine::Favourites(..) => None,
            })
            .collect()
    }

    /// How many of the first operations are the Favourites section's (none
    /// while a search is typed: its list is ranked).
    pub fn favourite_rows(&self) -> usize {
        match self.catalog_lines().first() {
            Some(CatLine::Favourites(n)) => *n,
            _ => 0,
        }
    }

    /// `op` is a favourite.
    pub fn is_favourite(&self, op: &str) -> bool {
        self.favourites.iter().any(|f| f == op)
    }

    /// Takes the favourites of the config (a start, a reload), keeping the
    /// highlight on its operation.
    pub fn set_favourites(&mut self, list: &[String]) {
        let mut seen = std::collections::HashSet::new();
        let list: Vec<String> = list
            .iter()
            .filter(|f| seen.insert(f.as_str()))
            .cloned()
            .collect();
        if self.favourites != list {
            self.with_highlight_kept(|v| v.favourites = list);
        }
    }

    /// Marks or unmarks `op` and asks the app to save the list.
    fn toggle_favourite(&mut self, op: &str, cx: &mut ToolCx) {
        let title = self
            .ops
            .lookup(op)
            .map_or_else(|| op.to_owned(), |d| d.meta().title.to_owned());
        let mut list = self.favourites.clone();
        let said = match list.iter().position(|f| f == op) {
            Some(i) => {
                list.remove(i);
                "is no favourite now"
            }
            None => {
                list.push(op.to_owned());
                "is a favourite"
            }
        };
        self.with_highlight_kept(|v| v.favourites.clone_from(&list));
        cx.request(AppRequest::TransmuterFavourites {
            list,
            said: format!("{} {said}", crate::ui::ellipsize(&title, 24)),
        });
    }

    /// Runs `change` on the catalog's rows with the highlight kept on the
    /// operation it is on, in the section it is in (or the operation's
    /// group when it left the Favourites).
    fn with_highlight_kept(&mut self, change: impl FnOnce(&mut Self)) {
        let held = self.catalog_selected().map(|e| e.id);
        let favs_before = self.favourite_rows();
        let lines_before = self.catalog_lines().len();
        let in_favs = self.catalog.sel < favs_before;
        change(self);
        self.click_row = None;
        let ops = self.catalog_ops();
        let favs = self.favourite_rows();
        let (from, upto) = if in_favs {
            (0, favs)
        } else {
            (favs, ops.len())
        };
        let found = held.and_then(|id| {
            ops.iter()
                .enumerate()
                .take(upto)
                .skip(from)
                .find(|(_, e)| e.id == id)
                .map(|(i, _)| i)
        });
        // A favourite just unmarked leaves the highlight to its neighbour.
        let last = if in_favs && favs > 0 { favs } else { ops.len() }.saturating_sub(1);
        self.catalog.sel = found.unwrap_or(self.catalog.sel.min(last));
        // Scrolled past the Favourites, the rows on screen stay put.
        if self.catalog.top > favs_before {
            let lines = self.catalog_lines().len();
            self.catalog.top = (self.catalog.top + lines).saturating_sub(lines_before);
        }
    }

    /// The highlighted operation.
    pub fn catalog_selected(&self) -> Option<CatalogEntry> {
        self.catalog_ops().into_iter().nth(self.catalog.sel)
    }

    /// The catalog row a click selected and a further click adds.
    pub(super) fn clicked_row(&self) -> Option<usize> {
        self.click_row.filter(|r| *r == self.catalog.sel)
    }

    /// The left bar showed the Operations page last frame.
    pub fn page_on(&self) -> bool {
        self.page
    }

    /// The Operations page is offered to the left bar.
    pub fn page_offered(&self) -> bool {
        !self.places
    }

    /// The highlighted index among the selectable operations.
    pub fn catalog_sel(&self) -> usize {
        self.catalog.sel
    }

    /// The catalog's query.
    pub fn catalog_query(&self) -> &LineInput {
        &self.catalog.query
    }

    /// The catalog's footer shows the description.
    pub fn catalog_help(&self) -> bool {
        self.catalog.help
    }

    /// The first catalog line drawn.
    pub fn catalog_top(&self) -> usize {
        self.catalog.top
    }

    /// The first recipe line drawn.
    pub fn recipe_top(&self) -> usize {
        self.top
    }

    /// The picker overlay is open.
    pub fn picker_open(&self) -> bool {
        self.picker
    }

    /// The tags of an operation (`key`, `slow`, `flow`).
    pub fn tags(&self, entry: &CatalogEntry) -> Vec<&'static str> {
        let mut t = Vec::new();
        if let Some(def) = self.ops.lookup(&entry.id) {
            if def.meta().args.iter().any(|a| a.required) {
                t.push("key");
            }
        }
        if SLOW_OPS.contains(&entry.id.as_str()) {
            t.push("slow");
        }
        if entry.group == OpGroup::Flow {
            t.push("flow");
        }
        t
    }

    fn catalog_move(&mut self, delta: isize) {
        let n = self.catalog_ops().len();
        if n == 0 {
            self.catalog.sel = 0;
            return;
        }
        self.catalog.sel = self.catalog.sel.saturating_add_signed(delta).min(n - 1);
        self.catalog.help = false;
        self.catalog.reveal = true;
    }

    /// Adds the highlighted operation (§2 Adding).
    fn catalog_add(&mut self, cx: &mut ToolCx) {
        let Some(e) = self.catalog_selected() else {
            cx.toast("No operation matches", ToastLevel::Info);
            return;
        };
        let Some(op) = cmd::add_for(&e) else { return };
        let at = self.insert_at();
        if self.add(op, at, cx) && self.form.is_none() {
            // The query stays, selected, so the next name replaces it.
            self.catalog.query.select_all();
        }
    }

    /// `transmuter.recipe.add_op`: focus Operations, or open the picker.
    fn add_op(&mut self) {
        self.catalog.reveal = true;
        self.end_form(true);
        if let Some(f) = self.form.as_mut() {
            f.focused = false;
        }
        self.show_operations();
        self.catalog.query.select_all();
    }

    /// Gives the keys to Operations: the page on the left bar, or the
    /// picker where the bar does not show it. After `← Places` the page
    /// comes back; until a frame has drawn it the picker is what is open,
    /// and [`Self::on_layout`] hands over.
    fn show_operations(&mut self) {
        if self.page && !self.places {
            self.panes.set_focus(CATALOG);
        } else {
            self.picker = true;
        }
        self.places = false;
    }

    fn catalog_key(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        match action {
            Action::Confirm => {
                self.catalog_add(cx);
                true
            }
            Action::Cancel => {
                if self.catalog.help {
                    self.catalog.help = false;
                } else if !self.catalog.query.text().is_empty() {
                    self.catalog.query = LineInput::default();
                    self.catalog.sel = 0;
                    self.catalog.top = 0;
                } else if self.picker {
                    self.picker = false;
                } else {
                    self.panes.set_focus(RECIPE);
                }
                true
            }
            Action::ScrollUp => {
                self.catalog_move(-1);
                true
            }
            Action::ScrollDown => {
                self.catalog_move(1);
                true
            }
            Action::PageUp => {
                self.catalog_move(-10);
                true
            }
            Action::PageDown => {
                self.catalog_move(10);
                true
            }
            Action::Key(c) if matches!(c.key, Key::Up | Key::Down) => {
                self.catalog_move(if c.key == Key::Up { -1 } else { 1 });
                true
            }
            Action::Key(c) if c.key == Key::Enter => {
                self.catalog_add(cx);
                true
            }
            _ => {
                let before = self.catalog.query.text().to_owned();
                match self.catalog.query.handle(action) {
                    InputOutcome::Edited => {
                        // The empty paste: the larger editor put its text in.
                        let put = matches!(action, Action::Paste(t) if t.is_empty());
                        if put || self.catalog.query.text() != before {
                            self.catalog.sel = 0;
                            self.catalog.top = 0;
                            self.catalog.help = false;
                            self.catalog.reveal = true;
                        }
                        true
                    }
                    InputOutcome::Commit => {
                        self.catalog_add(cx);
                        true
                    }
                    InputOutcome::Cancel => self.catalog_key(&Action::Cancel, cx),
                    InputOutcome::Ignored => false,
                }
            }
        }
    }

    // ---- library ------------------------------------------------------------

    /// Sends a library request; its id, or `None` (said) with no engine.
    fn lib(&mut self, op: LibraryOp, wait: LibWait, cx: &mut ToolCx) -> Option<RequestId> {
        let Some(api) = api_of(cx) else {
            // The first read (the view shown) waits for the engine quietly.
            if wait != LibWait::Scan {
                cx.toast("The engine is still starting", ToastLevel::Info);
            }
            return None;
        };
        let id = RecipeApi::recipe_library(&api, op);
        self.lib_wait.push((id, wait));
        Some(id)
    }

    /// Sends a save of `recipe` (one at a time); true if it went out.
    fn send_save(
        &mut self,
        recipe: Recipe,
        file_name: Option<String>,
        mode: hexe_core::recipe::SaveMode,
        cx: &mut ToolCx,
    ) -> bool {
        if self.saving.is_some() {
            cx.toast("Still saving · wait for it", ToastLevel::Info);
            return false;
        }
        let op = LibraryOp::Save {
            recipe: Box::new(recipe.clone()),
            file_name,
            mode,
        };
        match self.lib(op, LibWait::Save, cx) {
            Some(id) => {
                // What is written is what `•` compares with once it lands,
                // not the recipe as it is then (QA TX-T8 #2).
                self.saving = Some((id, recipe));
                true
            }
            None => false,
        }
    }

    fn save(&mut self, cx: &mut ToolCx) {
        if self.recipe.operations.is_empty() {
            cx.toast("Nothing to save · add a step first", ToastLevel::Info);
            return;
        }
        match self.saved.clone() {
            Some(s) => {
                let recipe = self.recipe.clone();
                self.send_save(
                    recipe,
                    Some(s.file),
                    hexe_core::recipe::SaveMode::Replace {
                        expected: Some(s.stamp),
                    },
                    cx,
                );
            }
            None => self.open_dialog(DialogKind::SaveAs),
        }
    }

    fn open_dialog(&mut self, kind: DialogKind) {
        self.end_form(true);
        self.picker = false;
        self.dialog = Some(Dialog::new(kind, &self.recipe, self.library.as_ref()));
    }

    /// Says a library refusal in the dialog's help line, else as a toast.
    fn refuse(&mut self, why: String, cx: &mut ToolCx) {
        match self.dialog.as_mut() {
            Some(d) => d.refuse(why),
            None => cx.toast(why, ToastLevel::Warn),
        }
    }

    /// The library answered.
    fn on_library(&mut self, id: RequestId, reply: &LibraryReply, cx: &mut ToolCx) {
        let Some(i) = self.lib_wait.iter().position(|(r, _)| *r == id) else {
            return;
        };
        self.lib_wait.remove(i);
        match reply {
            LibraryReply::Scanned(r) => match r {
                Ok(scan) => {
                    self.library = Some(scan.clone());
                    if let Some(d) = self.dialog.as_mut() {
                        d.library(scan);
                    }
                }
                Err(e) => cx.toast(format!("Recipe library · {e}"), ToastLevel::Warn),
            },
            LibraryReply::Loaded(r) => match r {
                Ok((recipe, stamp, file)) => {
                    let name = recipe.name.clone();
                    self.replace(
                        recipe.clone(),
                        Some((
                            recipe.clone(),
                            Some(Saved {
                                file: file.clone(),
                                stamp: *stamp,
                            }),
                        )),
                        cx,
                    );
                    self.dialog = None;
                    cx.toast_keys(
                        format!("Opened {name} · {{transmuter.recipe.undo}} goes back"),
                        ToastLevel::Success,
                    );
                }
                Err(e) => self.refuse(format!("Not opened · {e}"), cx),
            },
            LibraryReply::Saved(r) => {
                let written = match self.saving.take() {
                    Some((sid, recipe)) if sid == id => recipe,
                    other => {
                        self.saving = other;
                        return;
                    }
                };
                match r {
                    Ok((file, stamp)) => {
                        self.saved = Some(Saved {
                            file: file.clone(),
                            stamp: *stamp,
                        });
                        // Save as names the working recipe as it was written.
                        self.recipe.name.clone_from(&written.name);
                        self.recipe.description.clone_from(&written.description);
                        cx.toast(format!("Saved {}", written.name), ToastLevel::Success);
                        self.clean = written;
                        self.dialog = None;
                        self.lib(LibraryOp::Scan, LibWait::Scan, cx);
                    }
                    Err(e) => {
                        let name = &written.name;
                        let why = match e {
                            SaveFailure::Exists => format!(
                                "Not saved · {name} already exists · Save as… picks another name"
                            ),
                            SaveFailure::ChangedOnDisk => {
                                format!("Not saved · {name} changed on disk · Save as… keeps both")
                            }
                            SaveFailure::Other(e) => format!("Not saved · {e}"),
                        };
                        // TX-T9 (`cauldron.md` §3.7): a taken name or a
                        // file changed on disk asks before writing over it;
                        // Cancel leaves the refusal in place.
                        if matches!(e, SaveFailure::Exists | SaveFailure::ChangedOnDisk) {
                            self.ask_replace(written.clone(), *e == SaveFailure::Exists, cx);
                        }
                        self.refuse(why, cx);
                    }
                }
            }
            LibraryReply::Exported(r) => match r {
                Ok(path) => {
                    self.dialog = None;
                    cx.toast(
                        format!("Exported to {}", path.display()),
                        ToastLevel::Success,
                    );
                }
                Err(e) => self.refuse(format!("Not exported · {e}"), cx),
            },
            // The app's library list (TX-T9), never asked by the view.
            LibraryReply::Shelf(_) | LibraryReply::Resolved(_) => {}
            LibraryReply::Imported(r) => match r {
                Ok(recipe) => {
                    self.dialog = None;
                    self.imported(recipe.clone(), cx);
                }
                Err(e) => self.refuse(format!("Not imported · {e}"), cx),
            },
        }
    }

    /// `Replace "<name>"?` (`cauldron.md` §3.7): Cancel is the default.
    fn ask_replace(&mut self, recipe: Recipe, taken: bool, cx: &mut ToolCx) {
        let file = match (&self.saved, taken) {
            (Some(s), false) => s.file.clone(),
            _ => hexe_core::recipe::file_name_for(&recipe.name),
        };
        let (title, line) = if taken {
            (
                format!("Replace \"{}\"?", crate::ui::ellipsize(&recipe.name, 40)),
                format!("{file} in the library will be overwritten"),
            )
        } else {
            (
                format!("Replace {}?", crate::ui::ellipsize(&file, 40)),
                "It changed on disk after you opened it".to_owned(),
            )
        };
        let mut d = crate::dialog::Dialog::confirm(
            crate::tools::ToolId::Transmuter,
            title,
            vec![line],
            "Y replaces it · Esc keeps it".to_owned(),
            "Replace",
            true,
        );
        d.selected = crate::dialog::Button::Cancel;
        self.replace_asked.ask(&d, (recipe, Some(file)));
        cx.request(crate::tools::AppRequest::Confirm(Box::new(d)));
    }

    /// The answer to [`Self::ask_replace`]: Replace writes over the file.
    pub fn on_dialog(&mut self, id: crate::dialog::DialogId, confirmed: bool, cx: &mut ToolCx) {
        let Some((recipe, file)) = self.replace_asked.answer(id) else {
            return;
        };
        if !confirmed {
            return;
        }
        if let Some(d) = self.dialog.as_mut() {
            d.note = None;
        }
        let sent = self.send_save(
            recipe,
            file,
            hexe_core::recipe::SaveMode::Replace { expected: None },
            cx,
        );
        self.dialog_sent(sent, "saved");
    }

    /// An imported recipe replaces the current one (undoable), unsaved.
    fn imported(&mut self, recipe: Recipe, cx: &mut ToolCx) {
        let name = recipe.name.clone();
        self.replace(recipe, Some((Recipe::default(), None)), cx);
        let fill = self.problems.to_fill();
        if fill > 0 {
            cx.toast(
                format!("Imported {name} · {fill} to fill in"),
                ToastLevel::Success,
            );
        } else {
            cx.toast(format!("Imported {name}"), ToastLevel::Success);
        }
    }

    /// Marks the dialog busy when its request went out, else says why
    /// (QA TX-T8 #7: never `Working…` for a request that was not sent).
    fn dialog_sent(&mut self, sent: bool, verb: &str) {
        if let Some(d) = self.dialog.as_mut() {
            if sent {
                d.busy = true;
            } else {
                d.refuse(format!("Not {verb} · the engine is still starting"));
            }
        }
    }

    /// A dialog's confirm. One request per dialog: while it is out, later
    /// confirms are ignored (QA TX-T8 #3).
    fn dialog_confirm(&mut self, cx: &mut ToolCx) {
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        if d.busy {
            cx.toast("Still working · wait for the answer", ToastLevel::Info);
            return;
        }
        match d.kind {
            DialogKind::SaveAs => {
                let name = d.field(0).trim().to_owned();
                let description = d.field(1).trim().to_owned();
                if let Some(e) = hexe_core::recipe::name_problem(&name) {
                    d.refuse(capitalise(&e.to_string()));
                    return;
                }
                let mut r = self.recipe.clone();
                r.name = name;
                r.description = (!description.is_empty()).then_some(description);
                let sent = self.send_save(r, None, hexe_core::recipe::SaveMode::CreateNew, cx);
                self.dialog_sent(sent, "saved");
            }
            DialogKind::Details => {
                let name = d.field(0).trim().to_owned();
                let description = d.field(1).trim().to_owned();
                if let Some(e) = hexe_core::recipe::name_problem(&name) {
                    d.refuse(capitalise(&e.to_string()));
                    return;
                }
                self.dialog = None;
                if name != self.recipe.name
                    || self.recipe.description.as_deref().unwrap_or("") != description
                {
                    self.push_undo();
                    self.recipe.name = name;
                    self.recipe.description = (!description.is_empty()).then_some(description);
                    self.rebuild();
                }
            }
            DialogKind::Share => {
                let with = d.check;
                self.dialog = None;
                self.share(with, cx);
            }
            DialogKind::Export => {
                let path = d.field(0).trim().to_owned();
                if path.is_empty() {
                    d.refuse("Not exported · give a file".to_owned());
                    return;
                }
                let secrets = if d.check {
                    hexe_core::recipe::Secrets::Include
                } else {
                    hexe_core::recipe::Secrets::Strip
                };
                let recipe = Box::new(self.recipe.clone());
                let op = LibraryOp::Export {
                    path,
                    recipe,
                    secrets,
                };
                let sent = self.lib(op, LibWait::Export, cx).is_some();
                self.dialog_sent(sent, "exported");
            }
            DialogKind::Import => {
                // The field keeps at most `MAX_INPUT_CHARS`: a longer paste
                // was cut, so nothing cut is ever decoded (QA TX-T8 #10).
                if d.field_truncated(0) {
                    d.refuse(
                        "Not imported · too long to paste · save it as a file and import that"
                            .to_owned(),
                    );
                    return;
                }
                let text = d.field(0).trim().to_owned();
                if text.is_empty() {
                    d.refuse("Not imported · paste a share string or give a file".to_owned());
                    return;
                }
                if text.starts_with("hexe:transmutation:") {
                    match hexe_core::recipe::share::decode_recipe(&text) {
                        Ok(r) => {
                            self.dialog = None;
                            self.imported(r, cx);
                        }
                        Err(e) => d.refuse(format!("Not imported · {e}")),
                    }
                } else {
                    let op = LibraryOp::Import { path: text };
                    let sent = self.lib(op, LibWait::Import, cx).is_some();
                    self.dialog_sent(sent, "imported");
                }
            }
            DialogKind::Open => {
                let Some(entry) = d.open_selected() else {
                    return;
                };
                match &entry.recipe {
                    Ok(_) => {
                        let op = LibraryOp::Load {
                            path: entry.path.clone(),
                        };
                        let sent = self.lib(op, LibWait::Load, cx).is_some();
                        self.dialog_sent(sent, "opened");
                    }
                    Err(e) => d.refuse(format!("Not opened · {e}")),
                }
            }
        }
    }
    /// Copies the share string (`Share…`).
    fn share(&mut self, with_secrets: bool, cx: &mut ToolCx) {
        let ops = &self.ops.clone();
        let secrets = if with_secrets {
            hexe_core::recipe::Secrets::Include
        } else {
            hexe_core::recipe::Secrets::Strip
        };
        let n = secret_count(&self.recipe);
        let text = hexe_core::recipe::share::encode_recipe_with(&self.recipe, ops, secrets);
        cx.request(crate::tools::AppRequest::Copy {
            text,
            what: "share string",
        });
        let msg = match (n, with_secrets) {
            (0, _) => "Share string copied".to_owned(),
            (n, false) => format!("Share string copied · {} left out", secrets_word(n)),
            (n, true) => format!("Share string copied · with {}", secrets_word(n)),
        };
        cx.toast(msg, ToastLevel::Success);
    }

    // ---- outputs ------------------------------------------------------------

    fn copy_output(&mut self, cx: &mut ToolCx) {
        let bytes = self.output_bytes();
        if bytes.is_empty() {
            cx.toast("Nothing to copy · the output is empty", ToastLevel::Info);
            return;
        }
        let text = String::from_utf8_lossy(bytes).into_owned();
        let lossy = std::str::from_utf8(bytes).is_err();
        cx.request(crate::tools::AppRequest::Copy {
            text,
            what: "output",
        });
        if lossy {
            cx.toast("non-UTF-8 bytes became U+FFFD", ToastLevel::Warn);
        }
    }

    /// Replaces the input with `bytes` as one editor edit (an empty input
    /// gets no undo step).
    pub fn set_input(&mut self, bytes: &[u8]) {
        let len = self.input_bytes().len();
        if len == 0 || self.input_bytes() == bytes {
            if self.input_bytes() != bytes {
                self.input.set_message(HttpMessage::request(bytes.to_vec()));
            }
            return;
        }
        if self.input.apply_edit(Span::new(0, len), bytes).is_err() {
            self.input.set_message(HttpMessage::request(bytes.to_vec()));
        }
    }

    /// Bytes sent to the recipe view (`transmuter.send_to`, §9.1).
    pub fn receive_input(&mut self, bytes: &[u8], cx: &mut ToolCx) {
        self.set_input(bytes);
        self.want_bake(false, cx);
    }

    /// To Transmuter from `Transmute with recipe…` (TX-T9): the saved
    /// `recipe` replaces the working one **as itself** (QA-TX9-T5: its
    /// library file and stamp, clean until edited, Save writes back to the
    /// same file), and `input` the Input; both undoable.
    pub fn open_with(
        &mut self,
        recipe: Option<hexe_core::recipe::ShelfRecipe>,
        input: &[u8],
        cx: &mut ToolCx,
    ) {
        if let Some(r) = recipe {
            let saved = Saved {
                file: format!("{}.toml", r.stem),
                stamp: r.stamp,
            };
            self.replace(r.recipe.clone(), Some((r.recipe, Some(saved))), cx);
        }
        self.set_input(input);
        self.want_bake(false, cx);
    }

    /// A new recipe from the panels view's chain (`from_panels`).
    pub fn load_chain(
        &mut self,
        input: &[u8],
        chain: &[hexe_core::transmuter::Transform],
        cx: &mut ToolCx,
    ) {
        let recipe = Recipe::from_chain(chain);
        let n = recipe.operations.len();
        self.replace(recipe, Some((Recipe::default(), None)), cx);
        self.set_input(input);
        self.want_bake(false, cx);
        cx.toast_keys(
            format!(
                "Recipe from {} panel {} · {{transmuter.recipe.undo}} goes back",
                n,
                if n == 1 { "step" } else { "steps" }
            ),
            ToastLevel::Success,
        );
    }

    /// The tab or view was left: secrets are masked again.
    pub fn hidden(&mut self) {
        self.revealed = false;
        self.end_form(true);
        if let Some(f) = self.form.as_mut() {
            f.focused = false;
        }
        self.places = false;
        self.drag.pressed();
    }

    /// Reads the library when the view is first shown.
    pub fn shown(&mut self, cx: &mut ToolCx) {
        self.follow_ops(cx);
        if self.library.is_none() && !self.lib_wait.iter().any(|(_, w)| *w == LibWait::Scan) {
            self.lib(LibraryOp::Scan, LibWait::Scan, cx);
        }
    }

    // ---- the action choke point -----------------------------------------------

    /// Handles `action` while the recipe view is shown. True if it was taken.
    pub fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        self.follow_ops(cx);
        if !matches!(action, Action::PointerMoved(_)) {
            self.landed = None;
        }
        let taken = self.handle_inner(action, cx);
        // The preview follows the selection: a step newly previewed is
        // baked, so the bytes always belong to the step the rule names
        // (QA-TX8-T4).
        if self.preview.is_some() && self.preview != self.asked {
            self.want_bake(true, cx);
        }
        taken
    }

    fn handle_inner(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if self.dialog.is_some() {
            return self.dialog_action(action, cx);
        }
        if self.suggest.is_some() {
            return self.suggest_action(action, cx);
        }
        if let Action::Transmuter(TransmuterCmd::Recipe(c)) = action {
            // The button went up on the control the press began on: the
            // drag ends as its drop line said, the control does not fire.
            if matches!(c, RecipeCmd::Click(_)) {
                if let Some(drop) = self.drag.settle(self.recipe.operations.len()) {
                    self.dropped(drop, cx);
                    return true;
                }
            }
            self.command(*c, cx);
            return true;
        }
        if matches!(
            action,
            Action::Click(_) | Action::DoubleClick(_) | Action::TripleClick(_)
        ) {
            self.drag.pressed();
        }
        match action {
            Action::Drag { from, to } => return self.drag(from, to, false, cx),
            Action::DragEnd { from, to } => return self.drag(from, to, true, cx),
            Action::Click(at) | Action::DoubleClick(at)
                if self.click(at, matches!(action, Action::DoubleClick(_)), cx) =>
            {
                return true;
            }
            _ => {}
        }
        if *action == Action::Cancel && self.drag.cancel() {
            return true;
        }
        if self.picker {
            if matches!(action, Action::FocusNext | Action::FocusPrev) {
                return true;
            }
            return self.catalog_key(action, cx);
        }
        if self.find_action(action, cx) {
            return true;
        }
        match action {
            Action::FocusNext | Action::FocusPrev => {
                let fwd = *action == Action::FocusNext;
                if self.form.as_ref().is_some_and(|f| f.focused) {
                    self.next_field(if fwd { 1 } else { -1 });
                } else {
                    self.cycle_focus(fwd);
                }
                return true;
            }
            _ => {}
        }
        match self.focus() {
            CATALOG => self.catalog_key(action, cx),
            RECIPE if self.form.as_ref().is_some_and(|f| f.focused) => match action {
                Action::Confirm => {
                    self.arg_done();
                    true
                }
                Action::Cancel => {
                    self.arg_revert(cx);
                    true
                }
                Action::Key(c) if c.key == Key::Enter => {
                    self.arg_done();
                    true
                }
                _ => self.form_key(action, cx),
            },
            RECIPE => self.steps_key(action, cx),
            INPUT => self.editor_action(INPUT, action, cx),
            OUTPUT => {
                if *action == Action::Cancel && self.baking() {
                    self.command(RecipeCmd::Cancel, cx);
                    return true;
                }
                if *action == Action::Cancel && self.preview.is_some() {
                    self.toggle_preview(cx);
                    return true;
                }
                self.editor_action(OUTPUT, action, cx)
            }
            _ => false,
        }
    }

    fn cycle_focus(&mut self, forward: bool) {
        let order = self.tab_order();
        let cur = order.iter().position(|p| *p == self.focus()).unwrap_or(0);
        let n = order.len();
        let next = if forward {
            (cur + 1) % n
        } else {
            (cur + n - 1) % n
        };
        if let Some(p) = order.get(next) {
            self.panes.set_focus(*p);
        }
        self.sync_tree();
    }

    /// Focuses pane `pane` (a click); false if it is not on screen.
    pub fn focus_pane(&mut self, pane: usize) -> bool {
        if !self.tab_order().contains(&pane) {
            return false;
        }
        if pane != RECIPE {
            if let Some(f) = self.form.as_mut() {
                f.focused = false;
            }
        }
        self.panes.set_focus(pane)
    }

    /// True if `Tab` would leave the last pane (`forward`) or the first.
    pub fn focus_at_edge(&self, forward: bool) -> bool {
        let order = self.tab_order();
        let first = order.first().copied();
        let last = order.last().copied();
        if forward {
            Some(self.focus()) == last
        } else {
            Some(self.focus()) == first
        }
    }

    fn steps_key(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        match action {
            Action::ScrollUp => self.step_nav(-1),
            Action::ScrollDown => self.step_nav(1),
            Action::ScrollTop => self.step_nav(-(isize::MAX / 2)),
            Action::ScrollBottom => self.step_nav(isize::MAX / 2),
            Action::PageUp => self.step_nav(-10),
            Action::PageDown => self.step_nav(10),
            // An empty recipe: Enter picks the first step (QA-TX8-T8).
            Action::Confirm if self.recipe.operations.is_empty() => {
                self.command(RecipeCmd::AddOp, cx);
            }
            Action::Confirm => self.command(RecipeCmd::EditArg, cx),
            Action::Cancel if self.baking() && self.form.is_none() => {
                self.command(RecipeCmd::Cancel, cx);
            }
            Action::Cancel => {
                if self.form.is_some() {
                    self.form = None;
                    self.revealed = false;
                } else if self.preview.is_some() {
                    self.toggle_preview(cx);
                } else {
                    return false;
                }
            }
            Action::Undo => self.undo(cx),
            Action::Redo => self.redo(cx),
            _ => return false,
        }
        true
    }

    fn editor_action(&mut self, pane: usize, action: &Action, cx: &mut ToolCx) -> bool {
        let ed = if pane == INPUT {
            &mut self.input
        } else {
            &mut self.output
        };
        match ed.handle(action) {
            EditorOutcome::Edited => {
                if pane == INPUT {
                    self.want_bake(false, cx);
                }
                true
            }
            EditorOutcome::Handled => true,
            EditorOutcome::Rejected(r) => {
                if pane == OUTPUT && r == crate::editor::Rejection::ReadOnly {
                    cx.toast("Output is read-only · edit Input", ToastLevel::Info);
                } else {
                    cx.toast(r.message(), ToastLevel::Info);
                }
                true
            }
            EditorOutcome::Ignored => false,
        }
    }

    fn toggle_preview(&mut self, cx: &mut ToolCx) {
        if self.preview.is_some() {
            self.preview = None;
        } else {
            let Some(i) = self.sel else {
                cx.toast("Select a step to preview", ToastLevel::Info);
                return;
            };
            self.preview = Some(Preview {
                step: i,
                branch: self.first_failed(i),
            });
        }
        self.want_bake(true, cx);
    }

    fn branch_step(&mut self, delta: i64, cx: &mut ToolCx) {
        let Some(p) = self.preview else {
            cx.toast("Preview a step inside a Fork first", ToastLevel::Info);
            return;
        };
        let total = self.branch_total(p.step);
        if total == 0 {
            cx.toast(
                "This step is not inside a Fork or Subsection",
                ToastLevel::Info,
            );
            return;
        }
        // all, 1 … n, all (the branch kept 0-based, as the core counts).
        let cur = p.branch.map_or(0, |b| i64::from(b) + 1);
        let n = i64::from(total) + 1;
        let next = (cur + delta).rem_euclid(n);
        self.preview = Some(Preview {
            step: p.step,
            branch: u32::try_from(next - 1).ok(),
        });
        self.want_bake(true, cx);
    }

    /// The runs of the innermost block around step `i` in the last bake
    /// that ran every branch (none outside a block).
    fn runs_around(&self, i: usize) -> &[hexe_core::recipe::BlockRun] {
        self.runs_in(&self.rows(), i)
    }

    /// The branch `value` (of step `i`) was made in, as the stepper counts
    /// them, and how many there are; `None` outside a block and in one of a
    /// single branch, and while the counts are from before a change.
    pub(super) fn value_branch(
        &self,
        rows: &[Row],
        i: usize,
        value: &hexe_core::recipe::StepValue,
    ) -> Option<(u32, u32)> {
        if self.block_runs_old {
            return None;
        }
        let (last, outer) = value.branch.split_last()?;
        let runs = self.runs_in(rows, i);
        let mut before = 0u32;
        let mut at = None;
        for run in runs {
            if run.path == outer && *last < run.branches {
                at = Some(before.saturating_add(*last));
                break;
            }
            before = before.saturating_add(run.branches);
        }
        let total = runs.iter().fold(0u32, |n, r| n.saturating_add(r.branches));
        at.filter(|_| total > 1).map(|b| (b, total))
    }

    fn runs_in(&self, rows: &[Row], i: usize) -> &[hexe_core::recipe::BlockRun] {
        let Some(depth) = rows.get(i).map(|r| r.depth) else {
            return &[];
        };
        if depth == 0 {
            return &[];
        }
        // The opener: the nearest fork/subsection above at depth - 1.
        (0..i)
            .rev()
            .find(|k| {
                rows.get(*k).is_some_and(|r| r.depth == depth - 1)
                    && self
                        .recipe
                        .operations
                        .get(*k)
                        .is_some_and(|o| matches!(o.op.as_str(), "fork" | "subsection"))
            })
            .and_then(|k| self.block_runs.get(k))
            .map_or(&[], Vec::as_slice)
    }

    /// Branches of the innermost block around step `i` in the last bake,
    /// over all its runs (one fork: its branches; a fork in a fork: every
    /// inner branch of every outer one).
    pub fn branch_total(&self, i: usize) -> u32 {
        self.runs_around(i)
            .iter()
            .fold(0u32, |n, r| n.saturating_add(r.branches))
    }

    /// False while the branches were counted before the recipe or input
    /// changed (one branch is previewed, so no bake has run them all).
    pub(super) fn branches_counted(&self) -> bool {
        !self.block_runs_old
    }

    /// The core's focus path (one branch per block around step `i`,
    /// outermost first) of the stepper's branch `index`; `None` past the
    /// last.
    pub fn branch_path(&self, i: usize, index: u32) -> Option<Vec<u32>> {
        let mut left = index;
        for run in self.runs_around(i) {
            if left < run.branches {
                let mut path = run.path.clone();
                path.push(left);
                return Some(path);
            }
            left -= run.branches;
        }
        None
    }

    /// Runs a recipe command.
    pub fn command(&mut self, c: RecipeCmd, cx: &mut ToolCx) {
        use RecipeCmd as C;
        self.follow_ops(cx);
        match c {
            C::AddOp => self.add_op(),
            C::Add(op) => {
                // A plugin operation whose plugin went away since the row
                // was listed (TX-T10).
                if self.ops.lookup(op).is_none() {
                    if let Some(plugin) = hexe_core::ops::plugin_of(op) {
                        cx.toast(
                            crate::ui::ellipsize(&format!("Plugin not loaded · {plugin}"), 44),
                            ToastLevel::Info,
                        );
                    }
                    return;
                }
                let at = self.insert_at();
                self.add(op, at, cx);
            }
            C::OpHelp => {
                if self.picker || self.focus() == CATALOG {
                    self.catalog.help = !self.catalog.help;
                } else if let Some(op) = self.selected_op() {
                    let id = op.op.clone();
                    let lines = self.catalog_ops();
                    if let Some(i) = lines.iter().position(|e| e.id == id) {
                        self.catalog.query = LineInput::default();
                        let all = self.catalog_ops();
                        self.catalog.sel = all.iter().position(|e| e.id == id).unwrap_or(i);
                        self.catalog.reveal = true;
                    }
                    self.show_operations();
                    self.catalog.help = true;
                } else {
                    cx.toast("Select a step or an operation", ToastLevel::Info);
                }
            }
            C::EditArg => match self.sel {
                Some(i) => {
                    let has_args = self
                        .recipe
                        .operations
                        .get(i)
                        .is_some_and(|o| !model::fields(&self.ops, o).is_empty());
                    if self
                        .recipe
                        .operations
                        .get(i)
                        .is_some_and(|o| o.op == "comment")
                    {
                        self.open_form(i, Some(0));
                    } else if !has_args {
                        cx.toast("This step has no arguments", ToastLevel::Info);
                    } else if self
                        .form
                        .as_ref()
                        .is_some_and(|f| f.step == i && !f.focused)
                    {
                        if let Some(f) = self.form.as_mut() {
                            f.focused = true;
                        }
                        self.begin_field();
                    } else {
                        self.open_form(i, None);
                    }
                    self.panes.set_focus(RECIPE);
                }
                None => cx.toast("Select a step first", ToastLevel::Info),
            },
            C::ArgDone => self.arg_done(),
            C::ArgRevert => self.arg_revert(cx),
            C::ArgFormat => self.arg_format(cx),
            C::ArgReveal => {
                if self.form.is_none() {
                    cx.toast("Expand a step with a secret first", ToastLevel::Info);
                    return;
                }
                self.end_form(true);
                self.revealed = !self.revealed;
                self.begin_field();
            }
            C::ArgRandom => self.arg_random(cx),
            C::MoveUp | C::MoveDown => {
                let Some(i) = self.sel else {
                    cx.toast("Select a step first", ToastLevel::Info);
                    return;
                };
                if c == C::MoveUp && i == 0 {
                    cx.toast("Already first", ToastLevel::Info);
                } else if c == C::MoveDown && i + 1 >= self.recipe.operations.len() {
                    cx.toast("Already last", ToastLevel::Info);
                } else {
                    let to = if c == C::MoveUp { i - 1 } else { i + 1 };
                    self.move_step(i, to, cx);
                }
            }
            C::ToggleStep => match self.sel {
                Some(i) => self.toggle(i, cx),
                None => cx.toast("Select a step first", ToastLevel::Info),
            },
            C::DeleteStep => match self.sel {
                Some(i) => self.delete(i, cx),
                None => cx.toast("Select a step first", ToastLevel::Info),
            },
            C::DuplicateStep => match self.sel {
                Some(i) => self.duplicate(i, cx),
                None => cx.toast("Select a step first", ToastLevel::Info),
            },
            C::NextError => {
                let steps = self.problems.problem_steps();
                let from = self.sel.map_or(0, |s| s + 1);
                let next = steps
                    .iter()
                    .find(|s| **s >= from)
                    .or_else(|| steps.first())
                    .copied();
                match next {
                    Some(i) => {
                        self.panes.set_focus(RECIPE);
                        self.select(i);
                        if self.problems.fill_of(i).is_some() {
                            self.open_form(i, None);
                        }
                    }
                    None => cx.toast("No problem steps", ToastLevel::Info),
                }
            }
            C::NextRefused => {
                let steps: Vec<usize> = self.problems.refused.iter().map(|(i, _)| *i).collect();
                let from = self.sel.map_or(0, |s| s + 1);
                match steps.iter().find(|s| **s >= from).or_else(|| steps.first()) {
                    Some(i) => {
                        self.panes.set_focus(RECIPE);
                        self.select(*i);
                    }
                    None => cx.toast("Every step works in payloads", ToastLevel::Info),
                }
            }
            C::PreviewStep => self.toggle_preview(cx),
            C::BranchNext => self.branch_step(1, cx),
            C::BranchPrev => self.branch_step(-1, cx),
            C::Bake => self.want_bake(true, cx),
            C::AutoBake => {
                self.auto_bake = !self.auto_bake;
                // Whatever left the shown bake behind: an edit while it was
                // off, or a bake the user cancelled.
                let b = &self.bakes;
                if self.auto_bake && !self.baking() && (b.stale || b.cancelled) {
                    self.bake(cx);
                }
                cx.toast(
                    if self.auto_bake {
                        "Auto-bake on"
                    } else {
                        "Auto-bake off · bake by hand"
                    },
                    ToastLevel::Info,
                );
            }
            C::Cancel => {
                if self.bakes.in_flight.is_some() || self.bakes.wanted.is_some() {
                    self.cancel_in_flight(cx);
                    self.bakes.wanted = None;
                    self.bakes.due = None;
                    self.bakes.cancelled = true;
                    cx.toast("Bake cancelled", ToastLevel::Info);
                } else {
                    cx.toast("Nothing is baking", ToastLevel::Info);
                }
            }
            C::Undo => self.undo(cx),
            C::Redo => self.redo(cx),
            C::New => {
                if self.recipe.operations.is_empty()
                    && self.recipe.name == hexe_core::recipe::UNTITLED
                {
                    cx.toast("Recipe is already empty", ToastLevel::Info);
                    return;
                }
                self.replace(Recipe::default(), Some((Recipe::default(), None)), cx);
                cx.toast_keys(
                    "New recipe · {transmuter.recipe.undo} goes back",
                    ToastLevel::Info,
                );
            }
            C::Open => {
                self.open_dialog(DialogKind::Open);
                if self.lib(LibraryOp::Scan, LibWait::Scan, cx).is_none() {
                    self.refuse("The engine is still starting".to_owned(), cx);
                }
            }
            C::Save => self.save(cx),
            C::SaveAs => {
                if self.recipe.operations.is_empty() {
                    cx.toast("Nothing to save · add a step first", ToastLevel::Info);
                } else {
                    self.open_dialog(DialogKind::SaveAs);
                }
            }
            C::Details => self.open_dialog(DialogKind::Details),
            C::Share => {
                if self.recipe.operations.is_empty() {
                    cx.toast("Nothing to share · add a step first", ToastLevel::Info);
                } else if secret_count(&self.recipe) == 0 {
                    self.share(false, cx);
                } else {
                    self.open_dialog(DialogKind::Share);
                }
            }
            C::Import => self.open_dialog(DialogKind::Import),
            C::Export => {
                if self.recipe.operations.is_empty() {
                    cx.toast("Nothing to export · add a step first", ToastLevel::Info);
                } else {
                    self.open_dialog(DialogKind::Export);
                }
            }
            C::ReloadLibrary => {
                if self.lib(LibraryOp::Scan, LibWait::Scan, cx).is_some() {
                    cx.toast("Reloading the recipe library", ToastLevel::Info);
                } else {
                    cx.toast("The engine is still starting", ToastLevel::Info);
                }
            }
            // Handled by the tool (it holds the panels chain).
            C::Suggest => self.open_suggest(cx),
            C::Favourite => {
                let op = if self.picker || self.focus() == CATALOG {
                    self.catalog_selected().map(|e| e.id)
                } else {
                    self.selected_op().map(|o| o.op.clone())
                };
                match op {
                    Some(op) if self.ops.lookup(&op).is_some() => self.toggle_favourite(&op, cx),
                    _ => cx.toast("Select a step or an operation", ToastLevel::Info),
                }
            }
            C::Places => {
                if !self.page {
                    cx.toast("Operations is not on the left bar", ToastLevel::Info);
                    return;
                }
                self.places = true;
                if self.focus() == CATALOG {
                    self.panes.set_focus(RECIPE);
                }
            }
            C::FromPanels | C::OnSelection => {}
            C::OutputView => {
                let hex = self.out_view == OutView::Text;
                self.set_out_view(hex);
            }
            C::CopyOutput => self.copy_output(cx),
            C::UseOutput => {
                let out = self.output_bytes().to_vec();
                if out.is_empty() {
                    cx.toast("Nothing to use · the output is empty", ToastLevel::Info);
                    return;
                }
                self.set_input(&out);
                self.want_bake(false, cx);
                cx.toast_keys(
                    "Output is the input now · {editor.undo} in Input undoes",
                    ToastLevel::Success,
                );
            }
            C::ClearInput => {
                self.set_input(&[]);
                self.want_bake(false, cx);
            }
            C::Click(click) => self.on_click(click, cx),
        }
    }

    fn set_out_view(&mut self, hex: bool) {
        self.out_view = if hex { OutView::Hex } else { OutView::Text };
        let mut o = self.output.options();
        o.mode = if hex { ViewMode::Hex } else { ViewMode::Text };
        self.output.set_options(o);
    }

    /// The output view.
    pub fn out_view(&self) -> OutView {
        self.out_view
    }

    fn on_click(&mut self, click: Click, cx: &mut ToolCx) {
        match click {
            Click::Suggest(part) => self.suggest_click(part, cx),
            Click::Step { step, part } => {
                let i = usize::from(step);
                if i >= self.recipe.operations.len() {
                    return;
                }
                self.panes.set_focus(RECIPE);
                match part {
                    StepPart::Grip => {
                        self.select(i);
                        if let Some(f) = self.form.as_mut() {
                            if f.step == i {
                                f.focused = false;
                            }
                        }
                    }
                    StepPart::Switch => self.toggle(i, cx),
                    StepPart::Delete => self.delete(i, cx),
                    StepPart::Title => {
                        if self.form.as_ref().is_some_and(|f| f.step == i) {
                            self.end_form(true);
                            self.form = None;
                            self.revealed = false;
                            self.sel = Some(i);
                        } else {
                            self.select(i);
                            self.command(RecipeCmd::EditArg, cx);
                        }
                    }
                    StepPart::Value => {
                        let shown = self.preview.is_some_and(|p| p.step == i);
                        self.select(i);
                        // Inside a block: the branch the row shows.
                        let own = self
                            .own_run()
                            .and_then(|r| r.steps.get(i)?.value.as_ref())
                            .and_then(|s| self.value_branch(&self.rows(), i, s))
                            .map(|(b, _)| b);
                        self.preview = (!shown).then(|| Preview {
                            step: i,
                            branch: own.or_else(|| self.first_failed(i)),
                        });
                        self.want_bake(true, cx);
                    }
                    StepPart::Problem => {
                        self.select(i);
                        if self.problems.fill_of(i).is_some()
                            || self.problems.errors.iter().any(|(s, _)| *s == i)
                        {
                            self.open_form(i, None);
                        } else {
                            self.preview = Some(Preview {
                                step: i,
                                branch: self.first_failed(i),
                            });
                            self.want_bake(true, cx);
                        }
                    }
                }
            }
            Click::Field { step, field, part } => {
                let (i, k) = (usize::from(step), usize::from(field));
                if self.form.as_ref().is_none_or(|f| f.step != i) {
                    self.open_form(i, Some(k));
                } else if self
                    .form
                    .as_ref()
                    .is_some_and(|f| f.field != k || !f.focused)
                {
                    self.end_form(true);
                    if let Some(f) = self.form.as_mut() {
                        f.field = k;
                        f.focused = true;
                    }
                    self.begin_field();
                }
                self.panes.set_focus(RECIPE);
                match part {
                    FieldPart::Value => {
                        if let Some(s) = self.field_spec(i, k) {
                            match s.kind {
                                ArgKind::Bool { .. } => {
                                    self.form_key(
                                        &Action::Key(crate::keymap::KeyChord::new(
                                            crate::keymap::Mods::NONE,
                                            Key::Char(' '),
                                        )),
                                        cx,
                                    );
                                }
                                ArgKind::Choice { .. } => self.choice_menu(cx),
                                _ => {}
                            }
                        }
                    }
                    FieldPart::Prev => self.cycle_choice(-1, cx),
                    FieldPart::Next => self.cycle_choice(1, cx),
                    FieldPart::Format => self.arg_format(cx),
                    FieldPart::Reveal => self.command(RecipeCmd::ArgReveal, cx),
                    FieldPart::Random => self.arg_random(cx),
                }
            }
            Click::AddAt { op, after } => {
                let at = after.map_or(self.recipe.operations.len(), |a| usize::from(a) + 1);
                self.add(op, at, cx);
            }
            Click::Description => self.open_dialog(DialogKind::Details),
            Click::ClearSearch => {
                self.catalog.query = LineInput::default();
                self.catalog.sel = 0;
                self.catalog.top = 0;
            }
            Click::Final => {
                if self.preview.is_some() {
                    self.toggle_preview(cx);
                }
            }
            Click::Dialog(part) => {
                self.dialog_click(part, cx);
            }
            Click::OutputHex(hex) => self.set_out_view(hex),
            Click::Choice { step, field, n } => {
                let (i, k) = (usize::from(step), usize::from(field));
                if self
                    .form
                    .as_ref()
                    .is_none_or(|f| f.step != i || f.field != k)
                {
                    self.open_form(i, Some(k));
                }
                let value = self.field_spec(i, k).and_then(|s| match s.kind {
                    ArgKind::Choice { choices, .. } => {
                        choices.get(usize::from(n)).map(|c| c.value.to_owned())
                    }
                    _ => None,
                });
                if let Some(v) = value {
                    self.set_field(Some(Value::String(v)), cx);
                }
            }
            Click::Show(p) => {
                self.focus_pane(usize::from(p));
                self.sync_tree();
            }
            Click::Pick(op) => {
                let now = cx.now();
                let again = self
                    .picked_at
                    .is_some_and(|t| now.saturating_duration_since(t) < ADD_AGAIN);
                self.picked_at = Some(now);
                if again {
                    return;
                }
                if !self.picker {
                    self.panes.set_focus(CATALOG);
                }
                // The row pressed is the highlighted one; a list that
                // changed under the press adds what was pressed.
                if self.catalog_selected().is_some_and(|e| e.id == op) {
                    self.catalog_add(cx);
                } else {
                    let at = self.insert_at();
                    self.add(op, at, cx);
                }
            }
            Click::Fav(op) => {
                let now = cx.now();
                let again = self
                    .starred_at
                    .is_some_and(|t| now.saturating_duration_since(t) < ADD_AGAIN);
                self.starred_at = Some(now);
                if !again {
                    self.toggle_favourite(op, cx);
                }
            }
            Click::Move { step, up } => {
                let i = usize::from(step);
                let to = if up { i.checked_sub(1) } else { Some(i + 1) };
                if let Some(to) = to {
                    self.move_step(i, to, cx);
                }
            }
        }
    }

    // ---- mouse ----------------------------------------------------------------

    /// A click on a row target (`HitTarget::Row`): catalog rows select (a
    /// double click adds, and so does a click on the row the last click
    /// selected: that one is a [`Click::Pick`]), recipe rows select (a
    /// double click expands).
    fn click(&mut self, at: &MouseAt, double: bool, cx: &mut ToolCx) -> bool {
        let Some(HitTarget::Row { pane, row, .. }) = at.target else {
            // An editor click: focus moved by the app; the editor acts.
            if let Some(p) = self.editor_at(at) {
                self.panes.set_focus(p);
                let action = if double {
                    Action::DoubleClick(at.clone())
                } else {
                    Action::Click(at.clone())
                };
                return self.editor_action(p, &action, cx);
            }
            return false;
        };
        let row = usize::try_from(row).unwrap_or(usize::MAX);
        match pane {
            CATALOG => {
                self.click_row = Some(row);
                if !self.picker {
                    self.panes.set_focus(CATALOG);
                }
                self.catalog.sel = row;
                self.catalog.help = false;
                if double {
                    self.catalog_add(cx);
                    self.picked_at = Some(cx.now());
                }
                true
            }
            RECIPE => {
                self.panes.set_focus(RECIPE);
                self.select(row);
                if let Some(f) = self.form.as_mut() {
                    f.focused = false;
                }
                if double {
                    self.on_click(
                        Click::Step {
                            step: u16::try_from(row).unwrap_or(u16::MAX),
                            part: StepPart::Title,
                        },
                        cx,
                    );
                }
                true
            }
            _ => false,
        }
    }

    fn editor_at(&self, at: &MouseAt) -> Option<usize> {
        let p = Position::new(at.column, at.row);
        if let Some(HitTarget::Pane { pane, .. }) = at.target {
            if pane == INPUT || pane == OUTPUT {
                return Some(pane);
            }
        }
        [(INPUT, 0), (OUTPUT, 1)]
            .into_iter()
            .find(|(_, k)| {
                self.views
                    .get(*k)
                    .copied()
                    .flatten()
                    .is_some_and(|v| v.area.contains(p))
            })
            .map(|(p, _)| p)
    }

    /// What a drag that began at `from` carries: the step whose row was
    /// pressed (the whole row is the grip, but not its `✕`: sliding off
    /// that cancels it), or an operation of the catalog.
    fn carried(&self, from: &MouseAt) -> Option<Carried<&'static str>> {
        match from.target.as_ref()? {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => match **a {
                Action::Transmuter(TransmuterCmd::Recipe(RecipeCmd::Click(c))) => match c {
                    Click::Step {
                        part: StepPart::Delete,
                        ..
                    } => None,
                    Click::Step { step, .. } => Some(Carried::Item(usize::from(step))),
                    Click::Pick(op) => Some(Carried::New(op)),
                    _ => None,
                },
                _ => None,
            },
            HitTarget::Row {
                pane: RECIPE, row, ..
            } => usize::try_from(*row).ok().map(Carried::Item),
            HitTarget::Row {
                pane: CATALOG, row, ..
            } => self
                .catalog_ops()
                .get(usize::try_from(*row).unwrap_or(usize::MAX))
                .and_then(|e| cmd::add_for(e))
                .map(Carried::New),
            _ => None,
        }
    }

    /// Does what letting go did (the reorder role's outcome).
    fn dropped(&mut self, drop: Drop<&'static str>, cx: &mut ToolCx) {
        match drop {
            Drop::Move { from, to } => {
                self.move_step(from, to, cx);
                self.landed = Some(to);
            }
            Drop::Insert { what, at } => {
                if self.add(what, at, cx) {
                    self.panes.set_focus(RECIPE);
                    self.picker = false;
                    self.landed = Some(at);
                }
            }
            Drop::Out(i) => self.delete(i, cx),
            Drop::Nothing => {}
        }
    }

    /// The step a drop just put down (eye candy lights its row).
    pub fn landed(&self) -> Option<usize> {
        self.landed
    }

    /// The drag under way, for the renderer.
    pub(super) fn in_hand(&self) -> Option<&Held<&'static str>> {
        self.drag.held()
    }

    /// Step `i` is in the air: `Some(over the recipe)`.
    pub(super) fn lifted(&self, i: usize) -> Option<bool> {
        self.drag.lifted(i)
    }

    /// The title of what is dragged, for the drop line and the chip.
    pub(super) fn held_title(&self) -> String {
        let title = match self.drag.held().map(|h| h.what) {
            Some(Carried::Item(i)) => self.rows().get(i).map(|r| r.title.clone()),
            Some(Carried::New(op)) => self.ops.lookup(op).map(|d| d.meta().title.to_owned()),
            None => None,
        };
        // A comment's title is the user's or a file's text.
        crate::ui::ellipsize(
            &crate::ui::escape::escaped_text(&title.unwrap_or_default()),
            32,
        )
    }

    /// A drag (§7.3): a step's row moves the step, or takes it out when it
    /// is let go outside the recipe; an operation is added at the drop
    /// line; an editor drag selects text.
    fn drag(&mut self, from: &MouseAt, to: &MouseAt, end: bool, cx: &mut ToolCx) -> bool {
        // The picker lies over the recipe: there is nowhere to drop.
        if self.picker {
            return true;
        }
        let dragged = self.carried(from);
        let Some(dragged) = dragged else {
            // An editor drag selects text.
            if let Some(p) = self.editor_at(from) {
                let action = if end {
                    Action::DragEnd {
                        from: from.clone(),
                        to: to.clone(),
                    }
                } else {
                    Action::Drag {
                        from: from.clone(),
                        to: to.clone(),
                    }
                };
                return self.editor_action(p, &action, cx);
            }
            return false;
        };
        let at = (to.column, to.row);
        // Esc cancelled this drag: the rest of it does nothing (QA-TX8-T5);
        // the role keeps that.
        let list = Rows {
            area: self.recipe_area,
            rows: &self.row_map,
            items: self.recipe.operations.len(),
        };
        if end {
            let drop = self.drag.release(at, &list);
            self.dropped(drop, cx);
            return true;
        }
        if self.drag.over(dragged, at, &list) {
            if let Carried::Item(i) = dragged {
                self.panes.set_focus(RECIPE);
                self.select(i);
                if let Some(f) = self.form.as_mut() {
                    f.focused = false;
                }
            }
        }
        // Autoscroll at the list's edges.
        if let Some(area) = self.recipe_area.filter(|_| self.drag.gap().is_some()) {
            if to.row <= area.y && self.top > 0 {
                self.top -= 1;
            } else if to.row + 1 >= area.bottom() {
                self.top += 1;
            }
        }
        true
    }

    /// The drop line being dragged: the gap index.
    pub fn drop_line(&self) -> Option<usize> {
        self.drag.gap()
    }

    /// Steps as [`Rows`]' screen rows: tests aim their pointer with it.
    #[cfg(test)]
    pub fn step_rows(&self) -> &[(u16, usize)] {
        &self.row_map
    }

    // ---- dialogs ----------------------------------------------------------------

    fn dialog_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let Some(d) = self.dialog.as_mut() else {
            return false;
        };
        match action {
            Action::Transmuter(TransmuterCmd::Recipe(RecipeCmd::Click(Click::Dialog(part)))) => {
                self.dialog_click(*part, cx);
            }
            Action::Confirm => self.dialog_enter(cx),
            Action::Cancel => self.dialog = None,
            Action::FocusNext => d.next_field(1),
            Action::FocusPrev => d.next_field(-1),
            Action::ScrollUp => d.open_move(-1),
            Action::ScrollDown => d.open_move(1),
            Action::Key(c) if c.key == Key::Up => d.open_move(-1),
            Action::Key(c) if c.key == Key::Down => d.open_move(1),
            Action::Key(c) if c.key == Key::Char(' ') && d.on_check() => d.toggle_check(),
            _ => match d.input_action(action) {
                InputOutcome::Commit => self.dialog_enter(cx),
                InputOutcome::Cancel => self.dialog = None,
                InputOutcome::Edited | InputOutcome::Ignored => {}
            },
        }
        // Every action stays in the dialog (it is modal).
        true
    }

    /// Enter in a dialog: the focused button, else the default one (Cancel
    /// once a sensitive choice is ticked).
    fn dialog_enter(&mut self, cx: &mut ToolCx) {
        match self.dialog.as_ref().map(Dialog::enter_confirms) {
            Some(true) => self.dialog_confirm(cx),
            Some(false) => self.dialog = None,
            None => {}
        }
    }

    /// The status line's keys of the open dialog.
    pub fn dialog_keys(&self) -> Option<&'static str> {
        self.dialog
            .as_ref()
            .map(Dialog::keys)
            .or_else(|| self.suggest.as_ref().map(Suggest::keys))
    }

    fn dialog_click(&mut self, part: DialogPart, cx: &mut ToolCx) {
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        match part {
            DialogPart::Confirm => self.dialog_confirm(cx),
            DialogPart::Cancel => self.dialog = None,
            DialogPart::Check => d.toggle_check(),
            DialogPart::Field(n) => d.focus_field(usize::from(n)),
            DialogPart::Row(n) => {
                let again = d.open_sel() == Some(usize::from(n));
                d.open_select(usize::from(n));
                if again {
                    self.dialog_confirm(cx);
                }
            }
        }
    }

    /// The open dialog.
    pub fn dialog(&self) -> Option<&Dialog> {
        self.dialog.as_ref()
    }

    /// The open dialog, mutably.
    #[cfg(test)]
    pub fn dialog_mut(&mut self) -> Option<&mut Dialog> {
        self.dialog.as_mut()
    }

    // ---- context menus -------------------------------------------------------

    /// The context menu of the focused pane, or of what is under the
    /// pointer (§7.4).
    pub fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.modal_open() {
            return None;
        }
        let (pane, row) = match at {
            MenuTarget::Pointer(p) => match &p.target {
                Some(HitTarget::Row { pane, row, .. }) => (*pane, usize::try_from(*row).ok()),
                Some(HitTarget::Pane { pane, .. }) => (*pane, None),
                Some(HitTarget::Button(a) | HitTarget::ReleaseButton(a)) => match **a {
                    Action::Transmuter(TransmuterCmd::Recipe(c)) => match c {
                        RecipeCmd::Click(Click::Step { step, .. }) => {
                            (RECIPE, Some(usize::from(step)))
                        }
                        RecipeCmd::Click(Click::Pick(_) | Click::Fav(_)) => (CATALOG, None),
                        // The empty recipe, and `+ add step…`.
                        RecipeCmd::AddOp => (RECIPE, None),
                        _ => return None,
                    },
                    _ => return None,
                },
                _ => return None,
            },
            // The keyboard menu is the selected step's; a click on empty space
            // is the recipe's (New, Import, Export; QA-TX8-T12).
            MenuTarget::Keyboard => (self.focus(), self.sel),
        };
        match pane {
            RECIPE => Some(self.recipe_menu(row)),
            CATALOG => Some(self.catalog_menu()),
            OUTPUT => Some(self.output_menu()),
            INPUT => Some(self.input_menu()),
            _ => None,
        }
    }

    fn recipe_menu(&self, row: Option<usize>) -> Menu {
        let item = |c: RecipeCmd| Item::new(rc(c));
        let empty = self.recipe.operations.is_empty();
        let mut entries: Vec<Entry> = Vec::new();
        if let Some((i, op)) = row.and_then(|i| self.recipe.operations.get(i).map(|op| (i, op))) {
            let has_args = !model::fields(&self.ops, op).is_empty();
            let n = self.recipe.operations.len();
            entries.extend([
                item(RecipeCmd::EditArg)
                    .label("Edit arguments")
                    .enabled_if(has_args, "no arguments")
                    .into(),
                item(RecipeCmd::ToggleStep)
                    .label(if op.enabled { "Turn off" } else { "Turn on" })
                    .into(),
                item(RecipeCmd::PreviewStep)
                    .label(if self.preview.is_some() {
                        "Show final output"
                    } else {
                        "Preview output after this step"
                    })
                    .into(),
                item(RecipeCmd::MoveUp)
                    .label("Move up")
                    .enabled_if(i > 0, "already first")
                    .into(),
                item(RecipeCmd::MoveDown)
                    .label("Move down")
                    .enabled_if(i + 1 < n, "already last")
                    .into(),
                item(RecipeCmd::DuplicateStep).label("Duplicate").into(),
                item(RecipeCmd::DeleteStep).label("Delete").into(),
                Entry::Separator,
                item(RecipeCmd::AddOp).label("Add step after…").into(),
                item(RecipeCmd::Suggest)
                    .label("Suggest steps after…")
                    .into(),
                Entry::Separator,
                item(RecipeCmd::Undo)
                    .label("Undo")
                    .enabled_if(!self.undo.is_empty(), "nothing to undo")
                    .into(),
                item(RecipeCmd::Redo)
                    .label("Redo")
                    .enabled_if(!self.redo.is_empty(), "nothing to redo")
                    .into(),
                Entry::Separator,
                item(RecipeCmd::OpHelp).label("Describe operation").into(),
                item(RecipeCmd::Favourite)
                    .label(if self.is_favourite(&op.op) {
                        "Remove from favourites"
                    } else {
                        "Add to favourites"
                    })
                    .into(),
            ]);
        } else {
            entries.extend([
                item(RecipeCmd::AddOp).label("Add step…").into(),
                item(RecipeCmd::Suggest).label("Suggest recipe…").into(),
                Entry::Separator,
                item(RecipeCmd::New).label("New").into(),
                item(RecipeCmd::Open).label("Open…").into(),
                item(RecipeCmd::Save)
                    .label("Save")
                    .enabled_if(!empty, "empty recipe")
                    .into(),
                item(RecipeCmd::SaveAs)
                    .label("Save as…")
                    .enabled_if(!empty, "empty recipe")
                    .into(),
                item(RecipeCmd::Details).label("Details…").into(),
                item(RecipeCmd::Share)
                    .label("Share…")
                    .enabled_if(!empty, "empty recipe")
                    .into(),
                item(RecipeCmd::Import).label("Import…").into(),
                item(RecipeCmd::Export)
                    .label("Export…")
                    .enabled_if(!empty, "empty recipe")
                    .into(),
            ]);
        }
        Menu::new(entries)
    }

    fn catalog_menu(&self) -> Menu {
        let op = self.catalog_selected().and_then(|e| cmd::add_for(&e));
        let mut entries: Vec<Entry> = Vec::new();
        if let Some(op) = op {
            let after = self.sel.map(|s| u16::try_from(s).unwrap_or(u16::MAX));
            let label = match self.sel {
                Some(s) => format!("Add after step {}", s + 1),
                None => "Add".to_owned(),
            };
            entries.push(
                Item::new(rc(RecipeCmd::Click(Click::AddAt { op, after })))
                    .label(label)
                    .into(),
            );
            entries.push(
                Item::new(rc(RecipeCmd::Click(Click::AddAt { op, after: None })))
                    .label("Add at the end")
                    .into(),
            );
            entries.push(
                Item::new(rc(RecipeCmd::Favourite))
                    .label(if self.is_favourite(op) {
                        "Remove from favourites"
                    } else {
                        "Add to favourites"
                    })
                    .into(),
            );
            entries.push(Entry::Separator);
        }
        entries.push(
            Item::new(rc(RecipeCmd::OpHelp))
                .label("Describe operation")
                .into(),
        );
        entries.push(
            Item::new(rc(RecipeCmd::Click(Click::ClearSearch)))
                .label("Clear search")
                .enabled_if(!self.catalog.query.text().is_empty(), "no search")
                .into(),
        );
        Menu::new(entries)
    }

    fn output_menu(&self) -> Menu {
        let has = !self.output_bytes().is_empty();
        let selected = self.output.selection().is_some();
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::Copy)
                .label("Copy")
                .enabled_if(selected, crate::menu::NO_SELECTION)
                .into(),
            Item::new(Action::SelectAll).into(),
            Entry::Separator,
            Item::new(rc(RecipeCmd::CopyOutput))
                .enabled_if(has, "empty")
                .into(),
            Item::new(rc(RecipeCmd::UseOutput))
                .label("Use output as input")
                .enabled_if(has, "empty")
                .into(),
            Item::new(Action::SendToScry)
                .label("Send to Scry")
                .enabled_if(has, "empty")
                .into(),
        ];
        if self.preview.is_some() {
            entries.push(Entry::Separator);
            entries.push(
                Item::new(rc(RecipeCmd::PreviewStep))
                    .label("Show final output")
                    .into(),
            );
        }
        entries.push(Entry::Separator);
        entries.push(
            crate::menu::Submenu::new(
                "View",
                vec![
                    Item::new(rc(RecipeCmd::Click(Click::OutputHex(false))))
                        .label("Text")
                        .checked(self.out_view == OutView::Text)
                        .into(),
                    Item::new(rc(RecipeCmd::Click(Click::OutputHex(true))))
                        .label("Hex")
                        .checked(self.out_view == OutView::Hex)
                        .into(),
                ],
            )
            .into(),
        );
        Menu::new(entries)
    }

    fn input_menu(&self) -> Menu {
        let selected = self.input.selection().is_some();
        Menu::new(vec![
            Item::new(Action::Cut)
                .label("Cut")
                .enabled_if(selected, crate::menu::NO_SELECTION)
                .into(),
            Item::new(Action::Copy)
                .label("Copy")
                .enabled_if(selected, crate::menu::NO_SELECTION)
                .into(),
            Item::new(Action::PasteClipboard).label("Paste").into(),
            Item::new(Action::SelectAll).into(),
            Entry::Separator,
            Item::new(rc(RecipeCmd::ClearInput))
                .enabled_if(!self.input_bytes().is_empty(), "empty")
                .into(),
        ])
    }

    // ---- layout feedback --------------------------------------------------------

    /// Takes the geometry the last frame noted.
    pub fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let before = (self.shape, self.top, self.page, self.picker);
        self.row_map.clear();
        self.drag.drew_line(None);
        self.page = hits.notes_for(index).any(|(slot, _)| slot == SLOT_PAGE);
        if self.page {
            // The page has what the picker had: its keys go there.
            if std::mem::take(&mut self.picker) {
                self.panes.set_focus(CATALOG);
            }
        } else if self.focus() == CATALOG {
            self.panes.set_focus(RECIPE);
        }
        self.recipe_area = None;
        self.catalog_area = None;
        self.views = [None, None];
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (SLOT_AREA, LayoutNote::Area(r)) => {
                    self.width = r.width;
                    self.shape = Form::of(r.width, self.page);
                }
                (SLOT_RECIPE_AREA, LayoutNote::Area(r)) => self.recipe_area = Some(r),
                (SLOT_CATALOG_AREA, LayoutNote::Area(r)) => self.catalog_area = Some(r),
                (SLOT_INPUT, LayoutNote::Editor(v)) => {
                    self.input.set_view(v);
                    self.views[0] = Some(v);
                }
                (SLOT_OUTPUT, LayoutNote::Editor(v)) => {
                    self.output.set_view(v);
                    self.views[1] = Some(v);
                }
                _ => {}
            }
        }
        if let Some(area) = self.recipe_area {
            // Each screen row's step, from the same lines the frame drew.
            let lines = render::recipe_lines(self);
            for (n, line) in lines.iter().skip(self.top).enumerate() {
                let Ok(dy) = u16::try_from(n) else { break };
                if dy >= area.height {
                    break;
                }
                if line.kind == render::LineKind::Drop {
                    self.drag.drew_line(Some(area.y + dy));
                }
                if let Some(step) = line.owner {
                    self.row_map.push((area.y + dy, step));
                }
            }
        }
        self.sync_tree();
        self.keep_in_view();
        let cat_before = self.catalog.top;
        self.keep_catalog_in_view();
        let found = self.bars.sync(&mut self.input, Some(&mut self.output));
        found
            || (self.shape, self.top, self.page, self.picker) != before
            || cat_before != self.catalog.top
    }

    /// The layout tree of `form` (shown or kept), as saved in
    /// `[layout.transmuter.<view>]` (TX-T9); the decks keep none.
    pub fn form_tree(&self, form: Form) -> Option<&crate::tools::layout::LayoutTree> {
        if self.tree_for == Some((form, RECIPE)) {
            return Some(self.panes.layout());
        }
        self.trees
            .iter()
            .find(|(k, _)| *k == (form, RECIPE))
            .map(|(_, t)| t)
    }

    /// [`Self::form_tree`], mutably (a saved layout applied at start).
    pub fn form_tree_mut(&mut self, form: Form) -> Option<&mut crate::tools::layout::LayoutTree> {
        if self.tree_for == Some((form, RECIPE)) {
            return Some(self.panes.layout_mut());
        }
        self.trees
            .iter_mut()
            .find(|(k, _)| *k == (form, RECIPE))
            .map(|(_, t)| t)
    }

    /// Puts the form's layout tree in the pane set (a new form, or the
    /// deck's shown member changed under 80 columns).
    fn sync_tree(&mut self) {
        let top = if self.focus() == INPUT { INPUT } else { RECIPE };
        let want = (
            self.shape,
            if self.shape == Form::Decks {
                top
            } else {
                RECIPE
            },
        );
        if self.tree_for != Some(want) {
            // The form left keeps its resizes for when it comes back.
            let next = match self.trees.iter().position(|(k, _)| *k == want) {
                Some(i) => self.trees.remove(i).1,
                None => render::tree(want.0, want.1),
            };
            let old = std::mem::replace(self.panes.layout_mut(), next);
            if let Some(k) = self.tree_for {
                self.trees.push((k, old));
            }
            self.tree_for = Some(want);
        }
    }

    /// Scrolls the catalog so a highlight moved by key or search shows.
    fn keep_catalog_in_view(&mut self) {
        let lines = self.catalog_lines();
        self.catalog.top = self.catalog.top.min(lines.len().saturating_sub(1));
        if !std::mem::take(&mut self.catalog.reveal) {
            return;
        }
        let Some(area) = self.catalog_area else {
            return;
        };
        let h = usize::from(area.height.max(1));
        let mut ops = 0usize;
        let Some(line) = lines.iter().position(|l| {
            let hit = matches!(l, CatLine::Op { .. }) && ops == self.catalog.sel;
            if matches!(l, CatLine::Op { .. }) {
                ops += 1;
            }
            hit
        }) else {
            return;
        };
        if line < self.catalog.top {
            // A heading right above the first operation of its group shows too.
            self.catalog.top = line.saturating_sub(1);
        } else if line >= self.catalog.top + h {
            self.catalog.top = line + 1 - h;
        }
    }

    /// Scrolls the recipe list so the selection (and the focused field) is
    /// on screen.
    fn keep_in_view(&mut self) {
        let Some(area) = self.recipe_area else { return };
        let lines = render::recipe_lines(self);
        // Never scrolled past the last line: no blank rows under a short list.
        let h = usize::from(area.height.max(1));
        self.top = self.top.min(lines.len().saturating_sub(h));
        let Some(sel) = self.sel else {
            self.top = 0;
            return;
        };
        let key = (
            sel,
            self.form.as_ref().map(|f| (f.step, f.field, f.focused)),
        );
        if self.kept == Some(key) {
            return;
        }
        self.kept = Some(key);
        let Some(first) = lines.iter().position(|l| l.step == Some(sel)) else {
            return;
        };
        let last = lines
            .iter()
            .rposition(|l| l.step == Some(sel) || l.owner == Some(sel))
            .unwrap_or(first);
        if first < self.top {
            self.top = first;
        } else if last >= self.top + h {
            self.top = (last + 1).saturating_sub(h).min(first);
        }
    }

    /// Wheel over a pane.
    pub fn scroll(&mut self, pane: usize, delta: i32, wheel: &Action) {
        // The wheel goes to the topmost overlay, never to the pane behind it
        // (QA-TX17-T2).
        if let Some(s) = self.suggest.as_mut() {
            s.step(delta.signum() as isize);
            return;
        }
        if let Some(d) = self.dialog.as_mut() {
            d.open_move(delta.signum() as isize);
            return;
        }
        match pane {
            RECIPE => {
                self.top = self.top.saturating_add_signed(delta as isize);
                let n = render::recipe_lines(self).len();
                self.top = self.top.min(n.saturating_sub(1));
            }
            CATALOG => {
                self.catalog.top = self.catalog.top.saturating_add_signed(delta as isize);
                let n = self.catalog_lines().len();
                self.catalog.top = self.catalog.top.min(n.saturating_sub(1));
            }
            INPUT => {
                self.input.handle(wheel);
            }
            OUTPUT => {
                self.output.handle(wheel);
            }
            _ => {}
        }
    }

    /// A right press: the row under the pointer is selected first.
    pub fn point_at(&mut self, at: &MouseAt) {
        match &at.target {
            Some(HitTarget::Row {
                pane: RECIPE, row, ..
            }) => {
                self.select(usize::try_from(*row).unwrap_or(usize::MAX));
            }
            // A step row's parts are buttons: the step under the pointer is
            // the menu's subject, so it is selected first (QA-TX17-T1).
            Some(HitTarget::Button(a) | HitTarget::ReleaseButton(a)) => {
                if let Action::Transmuter(TransmuterCmd::Recipe(RecipeCmd::Click(c))) = **a {
                    match c {
                        Click::Step { step, .. } => self.select(usize::from(step)),
                        // The star of another row: its operation is the
                        // menu's subject.
                        Click::Fav(op) => {
                            let ops = self.catalog_ops();
                            if self.catalog_selected().is_none_or(|e| e.id != op) {
                                if let Some(i) = ops.iter().position(|e| e.id == op) {
                                    self.catalog.sel = i;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some(HitTarget::Row {
                pane: CATALOG, row, ..
            }) => {
                self.catalog.sel = usize::try_from(*row).unwrap_or(0);
            }
            _ => {
                if let Some(p) = self.editor_at(at) {
                    let ed = if p == INPUT {
                        &mut self.input
                    } else {
                        &mut self.output
                    };
                    ed.point_at(at.column, at.row);
                }
            }
        }
    }

    /// The engine notices this view answers.
    pub fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        // A plugin loaded, unloaded, reloaded or was turned off: its
        // operations came or went (TX-T10).
        self.follow_ops(cx);
        match notice {
            EngineNotice::Find { .. } => {
                let before = self.input.revision();
                self.bars
                    .on_engine(notice, &mut self.input, Some(&mut self.output));
                if self.input.revision() != before {
                    self.want_bake(false, cx);
                }
            }
            EngineNotice::RecipeBaked { request, result } => {
                let now = cx.now();
                self.on_baked(*request, result, now, cx);
            }
            EngineNotice::RecipeLibrary { request, reply } => self.on_library(*request, reply, cx),
            EngineNotice::MagicSuggested { request, result } => {
                self.on_suggested(*request, result);
            }
            // A path argument's Tab completion (a stale answer is dropped).
            EngineNotice::Assets { request, result } => {
                let mut changed = None;
                if let Some(f) = self.form.as_mut() {
                    if let Some(i) = f.input.as_mut() {
                        changed = f.complete.on_notice(*request, result, i);
                    }
                }
                if changed == Some(true) {
                    // The completed text is the field's text now: write it
                    // as the value, as a typed edit would.
                    self.field_text_changed(cx);
                }
            }
            _ => {}
        }
    }

    /// The working recipe has unsaved changes (the quit dialog names it).
    pub fn held(&self) -> Option<String> {
        self.dirty()
            .then(|| "An unsaved recipe will be lost".to_owned())
    }

    /// The input editor (render).
    pub(super) fn input_editor(&self) -> &Editor {
        &self.input
    }

    /// The output editor (render).
    pub(super) fn output_editor(&self) -> &Editor {
        &self.output
    }

    /// The form state for the renderer: (step, field, focused, input, note,
    /// masked).
    pub(super) fn form_view(&self) -> Option<FormView<'_>> {
        self.form.as_ref().map(|f| FormView {
            step: f.step,
            field: f.field,
            focused: f.focused,
            input: f.input.as_ref(),
            complete: Some(&f.complete),
            note: f.note.as_deref(),
            masked: f.masked,
            revealed: self.revealed,
        })
    }

    /// The saved file name (`key in file` uses it).
    pub fn saved_file(&self) -> Option<&str> {
        self.saved.as_ref().map(|s| s.file.as_str())
    }

    /// The library as last read.
    #[cfg(test)]
    pub fn library(&self) -> Option<&LibraryScan> {
        self.library.as_ref()
    }

    /// Recipe undo steps kept.
    #[cfg(test)]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }
}

/// Draws the recipe view into `area` (the body under the strip row).
pub fn render_view(
    v: &RecipeView,
    index: TabId,
    area: Rect,
    frame: &mut ratatui::Frame,
    hits: &mut HitMap,
    cx: &crate::tools::RenderCx,
) {
    render::render(v, index, area, frame, hits, cx);
}

impl RecipeView {
    /// The panes' rectangles in `area` (the body), by pane index.
    pub fn pane_rects(&self, area: Rect, geo: crate::shell::Geometry) -> Vec<Rect> {
        self.panes.fit(area, geo).rects
    }
}

/// What the recipe list was scrolled to show: the selected step and the
/// form's (step, field, focused).
type KeptKey = (usize, Option<(usize, usize, bool)>);

/// What the renderer reads of the form.
#[derive(Debug, Clone, Copy)]
pub(super) struct FormView<'a> {
    pub step: usize,
    pub field: usize,
    pub focused: bool,
    pub input: Option<&'a LineInput>,
    /// The focused field's Tab completion (a path field's, rule 12).
    pub complete: Option<&'a crate::ui::kit::form::PathComplete>,
    pub note: Option<&'a str>,
    pub masked: bool,
    pub revealed: bool,
}

/// The format a byte argument's value is written in.
fn format_of(value: Option<&Value>, default: ByteFormat, formats: &[ByteFormat]) -> ByteFormat {
    model::source_of(value)
        .and_then(|(k, _)| k)
        .and_then(ByteFormat::from_name)
        .filter(|f| formats.contains(f) || *f == default)
        .unwrap_or(default)
}

/// A byte or toggle value: a plain string in the default format/option,
/// else a one-key table naming it.
fn wrap_value(key: &str, text: &str, plain: bool) -> Value {
    if plain {
        Value::String(text.to_owned())
    } else {
        let mut m = Map::new();
        m.insert(key.to_owned(), Value::String(text.to_owned()));
        Value::Object(m)
    }
}

/// Secrets with a value in `recipe` (not withheld).
pub fn secret_count(recipe: &Recipe) -> usize {
    dialog::secret_labels(recipe).len()
}

fn secrets_word(n: usize) -> String {
    dialog::secrets_word(n)
}

fn capitalise(s: &str) -> String {
    // Core names the file key; the dialog's field is Name (QA-TX8-T13).
    let s = &s.replace("\"id\"", "Name");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// `size_label`, re-exported for the renderer.
pub(super) fn size(n: usize) -> String {
    size_label(n)
}

// ---- Suggest recipe (TX-T17) -------------------------------------------------

/// Debounce of a crib edit before the search is sent again.
const SUGGEST_DEBOUNCE: Duration = Duration::from_millis(250);

impl RecipeView {
    /// Opens the Suggest recipe overlay over the bytes at the insertion
    /// point and sends the search (design §16).
    fn open_suggest(&mut self, cx: &mut ToolCx) {
        let at = self.insert_at();
        if at == 0 && self.input_bytes().is_empty() {
            cx.toast("Nothing to examine · the Input is empty", ToastLevel::Info);
            return;
        }
        if at > 0 && !matches!(self.built, Some(Ok(_))) {
            cx.toast(
                "Fix the recipe first · Suggest runs the steps above",
                ToastLevel::Info,
            );
            return;
        }
        self.leave_form();
        self.picker = false;
        let mut s = Suggest::new(at);
        s.block = self.block_at(at);
        // Sent on the next tick (with the engine the tick is given).
        s.due = Some(cx.now());
        self.suggest = Some(s);
    }

    /// The innermost fork or subsection a step inserted at `at` would be in
    /// (`fork 1`: the fork at step 1).
    fn block_at(&self, at: usize) -> Option<String> {
        let rows = self.rows();
        let mut open: Vec<(usize, &str)> = Vec::new();
        for (i, op) in self.recipe.operations.iter().enumerate().take(at) {
            let closes = rows.get(i).map_or(0, |r| r.closes);
            for _ in 0..closes {
                open.pop();
            }
            if op.enabled && matches!(op.op.as_str(), "fork" | "subsection") {
                open.push((
                    i + 1,
                    if op.op == "fork" {
                        "fork"
                    } else {
                        "subsection"
                    },
                ));
            }
        }
        open.last().map(|(pos, kind)| format!("{kind} {pos}"))
    }

    /// Sends the search the overlay's controls say (cancelling the one
    /// out): latest wins.
    fn send_suggest(&mut self, api: Option<&dyn RecipeApi>) {
        let built = match &self.built {
            Some(Ok(b)) => Some(b.clone()),
            _ => None,
        };
        let input = Arc::new(self.input_bytes().to_vec());
        let n = self.recipe.operations.len();
        let Some(s) = self.suggest.as_mut() else {
            return;
        };
        s.due = None;
        let Some(api) = api else {
            s.state = SuggestState::Failed("The engine is still starting · try again".to_owned());
            return;
        };
        if let Some(id) = s.request.take() {
            api.recipe_cancel(id);
        }
        s.restart();
        let job = MagicJob {
            recipe: built.filter(|_| s.at > 0),
            input,
            stop_after: (s.at < n).then_some(s.at),
            options: s.options(),
        };
        s.request = Some(api.recipe_magic(job));
    }

    /// The debounced search after a crib edit.
    fn dispatch_suggest(&mut self, now: Instant, api: Option<&dyn RecipeApi>) {
        if self
            .suggest
            .as_ref()
            .and_then(|s| s.due)
            .is_some_and(|d| d <= now)
        {
            self.send_suggest(api);
        }
    }

    /// The engine answered search `id`.
    pub fn on_suggested(
        &mut self,
        id: RequestId,
        result: &Result<Box<hexe_core::ops::magic::MagicReport>, String>,
    ) {
        let Some(s) = self.suggest.as_mut() else {
            return;
        };
        if s.request != Some(id) {
            return; // superseded or closed
        }
        s.request = None;
        s.sel = 0;
        s.state = match result {
            Ok(r) => SuggestState::Done(r.clone()),
            Err(e) => SuggestState::Failed(e.clone()),
        };
    }

    /// Closes the overlay, cancelling its search.
    fn close_suggest(&mut self, cx: &ToolCx) {
        if let Some(id) = self.suggest.take().and_then(|s| s.request) {
            if let Some(api) = api_of(cx) {
                api.recipe_cancel(id);
            }
        }
    }

    /// Inserts the highlighted candidate's steps at the overlay's place as
    /// one undo step, and closes it.
    fn suggest_insert(&mut self, cx: &mut ToolCx) {
        let Some(s) = self.suggest.as_ref() else {
            return;
        };
        let Some(c) = s.selected() else {
            cx.toast("Nothing to insert", ToastLevel::Info);
            return;
        };
        let steps: Vec<RecipeOp> = c
            .steps
            .iter()
            .map(|m| RecipeOp::new(&m.op).with_args(m.args.clone()))
            .collect();
        let at = s.at.min(self.recipe.operations.len());
        let max = hexe_core::recipe::MAX_OPERATIONS;
        if self.recipe.operations.len() + steps.len() > max {
            cx.toast(format!("A recipe holds {max} steps"), ToastLevel::Info);
            return;
        }
        self.close_suggest(cx);
        self.push_undo();
        let n = steps.len();
        let later = at < self.recipe.operations.len();
        for (k, op) in steps.into_iter().enumerate() {
            self.recipe.operations.insert(at + k, op);
        }
        self.sel = Some(at + n - 1);
        self.preview = None;
        self.panes.set_focus(RECIPE);
        self.changed(cx);
        // Steps after the place now read the inserted steps' result (UX
        // TX-T17 U9).
        if later {
            cx.toast(
                format!(
                    "Inserted {} · later steps now run on its result",
                    steps_word(n)
                ),
                ToastLevel::Info,
            );
        } else {
            cx.toast_keys(
                format!(
                    "Inserted {} · {{transmuter.recipe.undo}} goes back",
                    steps_word(n)
                ),
                ToastLevel::Info,
            );
        }
    }

    fn suggest_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let Some(s) = self.suggest.as_mut() else {
            return false;
        };
        match action {
            Action::Transmuter(TransmuterCmd::Recipe(RecipeCmd::Click(Click::Suggest(part)))) => {
                self.suggest_click(*part, cx);
            }
            Action::Confirm => {
                if s.enter_inserts() {
                    self.suggest_insert(cx);
                } else {
                    self.close_suggest(cx);
                }
            }
            Action::Cancel => self.close_suggest(cx),
            Action::FocusNext => s.next_focus(true),
            Action::FocusPrev => s.next_focus(false),
            Action::ScrollUp => s.step(-1),
            Action::ScrollDown => s.step(1),
            Action::Key(c) if c.key == Key::Up => s.step(-1),
            Action::Key(c) if c.key == Key::Down => s.step(1),
            Action::Key(c) if c.key == Key::PageUp => s.step(-10),
            Action::Key(c) if c.key == Key::PageDown => s.step(10),
            Action::Key(c) if c.key == Key::Char(' ') && s.focus == SuggestFocus::Intensive => {
                self.suggest_toggle_intensive(cx);
            }
            _ if s.focus == SuggestFocus::Crib => match s.crib_action(action) {
                (InputOutcome::Commit, _) => self.suggest_insert(cx),
                (InputOutcome::Cancel, _) => self.close_suggest(cx),
                (_, true) => {
                    // The search out answers for the old crib: cancelled,
                    // and its reply ignored.
                    if let (Some(id), Some(api)) = (s.request.take(), api_of(cx)) {
                        api.recipe_cancel(id);
                    }
                    s.restart();
                    s.due = Some(cx.now() + SUGGEST_DEBOUNCE);
                }
                _ => {}
            },
            Action::Key(c) if c.key == Key::Enter => {
                if s.enter_inserts() {
                    self.suggest_insert(cx);
                } else {
                    self.close_suggest(cx);
                }
            }
            _ => {}
        }
        // Every action stays in the overlay (it is modal).
        true
    }

    fn suggest_toggle_intensive(&mut self, cx: &mut ToolCx) {
        if let Some(s) = self.suggest.as_mut() {
            s.intensive = !s.intensive;
            s.focus = SuggestFocus::Intensive;
            if let (Some(id), Some(api)) = (s.request.take(), api_of(cx)) {
                api.recipe_cancel(id);
            }
            s.restart();
            s.due = Some(cx.now());
        }
    }

    fn suggest_click(&mut self, part: DialogPart, cx: &mut ToolCx) {
        let Some(s) = self.suggest.as_mut() else {
            return;
        };
        match part {
            DialogPart::Confirm => self.suggest_insert(cx),
            DialogPart::Cancel => self.close_suggest(cx),
            DialogPart::Check => self.suggest_toggle_intensive(cx),
            DialogPart::Field(_) => s.focus = SuggestFocus::Crib,
            DialogPart::Row(n) => {
                if s.select(usize::from(n)) {
                    self.suggest_insert(cx);
                }
            }
        }
    }
}
