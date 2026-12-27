//! The recipe view's actions (`docs/ux/transmuter-recipe.md` §7.2): every
//! `transmuter.recipe.*` id, one runtime `transmuter.recipe.add.<op-id>`
//! per registry operation, and the mouse-only clicks the view's hit
//! regions carry. No default chords (keys rule, `keybindings.md` §3.11).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, PoisonError, RwLock};

use hexe_core::ops::{CatalogEntry, OpRegistry};

use crate::action::Category;

/// A part of a step row a click lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepPart {
    /// The `≡` grip: select, and the press a drag-reorder starts from.
    Grip,
    /// The `[x]` switch.
    Switch,
    /// The title: expand or collapse.
    Title,
    /// The `✕` (fires on release).
    Delete,
    /// The meta or the detail line: select and go to the problem.
    Problem,
    /// The value line: show the whole value in Output (again: the final
    /// output).
    Value,
}

/// A part of an argument field a click lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldPart {
    /// The value: start editing it (a checkbox toggles).
    Value,
    /// `‹` of a choice.
    Prev,
    /// `›` of a choice.
    Next,
    /// The format or option chip (`hex ▾`).
    Format,
    /// `reveal` / `hide`.
    Reveal,
    /// `random`.
    Random,
}

/// A button of the view's own dialogs (Save as, Details, Share, Export,
/// Import, Open).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DialogPart {
    /// The confirming button.
    Confirm,
    /// Cancel.
    Cancel,
    /// The checkbox (Include secrets).
    Check,
    /// Text field `n`.
    Field(u8),
    /// Row `n` of the Open picker's list.
    Row(u16),
}

/// A click on the view (runtime only: a hit region carries it; never bound).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Click {
    /// Step `step` (0-based), on `part`.
    Step {
        /// 0-based step index.
        step: u16,
        /// Where.
        part: StepPart,
    },
    /// Field `field` of the expanded step `step`, on `part`.
    Field {
        /// 0-based step index.
        step: u16,
        /// 0-based field (argument) index.
        field: u8,
        /// Where.
        part: FieldPart,
    },
    /// Add operation `op` after step `after` (`None`: at the end), from a
    /// menu row.
    AddAt {
        /// The operation's id.
        op: &'static str,
        /// The step it goes after.
        after: Option<u16>,
    },
    /// The recipe's description (opens Details).
    Description,
    /// Clear the catalog's search (its menu).
    ClearSearch,
    /// Show the final output again (the Output rule's `final`).
    Final,
    /// A dialog control.
    Dialog(DialogPart),
    /// A control of the Suggest recipe overlay (`Confirm` inserts,
    /// `Cancel` closes, `Check` is Intensive, `Field(0)` the crib, `Row(n)`
    /// a candidate).
    Suggest(DialogPart),
    /// Show the output as hex (`true`) or text.
    OutputHex(bool),
    /// Show and focus pane `n` (a deck's other member in its rule).
    Show(u8),
    /// The highlighted catalog row, clicked again: add operation `op`
    /// (fires on release, so the row can be dragged too).
    Pick(&'static str),
    /// Mark operation `op` as a favourite, or take the mark away.
    Fav(&'static str),
    /// Step `step` one place up or down (the moves of the reorder role as
    /// node actions).
    Move {
        /// 0-based step index.
        step: u16,
        /// Up (else down).
        up: bool,
    },
    /// Choice `n` of field `field` of step `step` (a row of the choices
    /// menu).
    Choice {
        /// 0-based step index.
        step: u16,
        /// 0-based field index.
        field: u8,
        /// 0-based choice index.
        n: u8,
    },
}

/// A recipe-view command (`transmuter.recipe.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecipeCmd {
    /// Add step… (opens or focuses Operations).
    AddOp,
    /// Add this registry operation after the selected step (palette rows
    /// `Add step: Base64 decode`).
    Add(&'static str),
    /// Describe the highlighted (or selected) operation.
    OpHelp,
    /// Expand the selected step and edit its first field (again: collapse).
    EditArg,
    /// Done editing the field.
    ArgDone,
    /// Put the field back and stop editing.
    ArgRevert,
    /// Next byte format or toggle option of the field.
    ArgFormat,
    /// Reveal or hide the secret of the expanded step.
    ArgReveal,
    /// Fill the field with random bytes (once).
    ArgRandom,
    /// Move the selected step up.
    MoveUp,
    /// Move the selected step down.
    MoveDown,
    /// Turn the selected step on or off.
    ToggleStep,
    /// Delete the selected step.
    DeleteStep,
    /// Duplicate the selected step.
    DuplicateStep,
    /// Go to the next step with an error or a field to fill in.
    NextError,
    /// Go to the next step a payload context refuses.
    NextRefused,
    /// Preview the output after the selected step (again: final).
    PreviewStep,
    /// Next branch of the previewed block.
    BranchNext,
    /// Previous branch of the previewed block.
    BranchPrev,
    /// Bake now.
    Bake,
    /// Turn auto-bake on or off.
    AutoBake,
    /// Cancel the bake in flight.
    Cancel,
    /// Undo the last recipe change.
    Undo,
    /// Redo it.
    Redo,
    /// New, empty recipe.
    New,
    /// Open a recipe from the library.
    Open,
    /// Save the recipe.
    Save,
    /// Save under a new name.
    SaveAs,
    /// Edit the name and description.
    Details,
    /// Copy the share string.
    Share,
    /// Import a share string or file.
    Import,
    /// Export to a file.
    Export,
    /// Read the library again.
    ReloadLibrary,
    /// New recipe from the panels view's chain.
    FromPanels,
    /// Switch the output between text and hex.
    OutputView,
    /// Copy the output.
    CopyOutput,
    /// The output becomes the input.
    UseOutput,
    /// Empty the input.
    ClearInput,
    /// Transmute a selection with a recipe… (TX-T9 entry point).
    OnSelection,
    /// Suggest a recipe for the bytes at the insertion point (Magic,
    /// TX-T17).
    Suggest,
    /// Mark the highlighted (or the selected step's) operation as a
    /// favourite, or take the mark away.
    Favourite,
    /// `← Places`: the left bar shows the places instead of Operations.
    Places,
    /// A click on the view (mouse only).
    Click(Click),
}

/// `(id, palette title)` of `transmuter.recipe.add.<op-id>` per registry
/// operation, in catalog order.
static ADD: LazyLock<Vec<(&'static str, &'static str, &'static str)>> = LazyLock::new(|| {
    OpRegistry::builtin()
        .catalog()
        .into_iter()
        .map(|e| {
            // Leaked once per registry operation for the life of the process
            // (action ids are `&'static str`); the registry is built in.
            let op: &'static str = Box::leak(e.id.clone().into_boxed_str());
            let id: &'static str =
                Box::leak(format!("transmuter.recipe.add.{}", e.id).into_boxed_str());
            let title: &'static str = Box::leak(format!("Add step: {}", e.title).into_boxed_str());
            (op, id, title)
        })
        .collect()
});

/// Most plugin operations the `Add step` actions are ever kept for in one
/// session (each kept once, whatever is loaded and unloaded).
const MAX_PLUGIN_ADDS: usize = 4096;

/// `(op, id, palette title)` of the `transmuter.recipe.add.<op-id>`
/// actions of plugin operations seen so far (TX-T10). Action ids are
/// `&'static str`, so each is kept for the session once its operation is
/// first listed; whether its row shows is the live registry's say
/// ([`plugin_adds`]).
/// How many times a plugin operation's `Add step:` title was kept again
/// after a rename (bounded like the table).
static RETITLED: AtomicUsize = AtomicUsize::new(0);

static PLUGIN_ADD: RwLock<Vec<(&'static str, &'static str, &'static str)>> =
    RwLock::new(Vec::new());

/// The interned id of operation `op` (for [`RecipeCmd::Add`]), if it is a
/// built-in or a plugin operation seen this session.
pub fn op_id(op: &str) -> Option<&'static str> {
    ADD.iter()
        .find(|(o, _, _)| *o == op)
        .map(|(o, _, _)| *o)
        .or_else(|| {
            PLUGIN_ADD
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .find(|(o, _, _)| *o == op)
                .map(|(o, _, _)| *o)
        })
}

/// The interned id of `entry`'s operation, keeping a plugin operation's
/// action the first time it is seen.
pub fn add_for(entry: &CatalogEntry) -> Option<&'static str> {
    if !entry.plugin {
        return op_id(&entry.id);
    }
    let mut table = PLUGIN_ADD.write().unwrap_or_else(PoisonError::into_inner);
    let title = format!("Add step: {}", entry.title);
    if let Some(row) = table.iter_mut().find(|(o, _, _)| *o == entry.id) {
        // A reload that renamed the operation: the new title (QA-TX10 #5),
        // while the session's bound on kept titles allows.
        if row.2 != title && RETITLED.fetch_add(1, Ordering::Relaxed) < MAX_PLUGIN_ADDS {
            row.2 = Box::leak(title.into_boxed_str());
        }
        return Some(row.0);
    }
    if table.len() >= MAX_PLUGIN_ADDS {
        return None;
    }
    // Leaked once per plugin operation id for the session, bounded by
    // MAX_PLUGIN_ADDS (action ids are `&'static str`).
    let op: &'static str = Box::leak(entry.id.clone().into_boxed_str());
    let id: &'static str = Box::leak(format!("transmuter.recipe.add.{op}").into_boxed_str());
    let title: &'static str = Box::leak(title.into_boxed_str());
    table.push((op, id, title));
    Some(op)
}

/// The `Add step: …` palette rows of the plugin operations `ops` lists
/// now, with their labels (TX-T10): they come and go with their plugins.
/// Shown, like the built-ins' rows, only for a query in the recipe view.
pub fn plugin_adds(ops: &OpRegistry, mark: &str) -> Vec<(RecipeCmd, String)> {
    ops.catalog()
        .into_iter()
        .filter(|e| e.plugin)
        .filter_map(|e| {
            let op = add_for(&e)?;
            let plugin = hexe_core::ops::plugin_of(&e.id).unwrap_or_default();
            Some((
                RecipeCmd::Add(op),
                format!("Transmuter: Add step: {} {mark} {plugin}", e.title),
            ))
        })
        .collect()
}

impl RecipeCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<RecipeCmd> {
        use RecipeCmd as C;
        let mut v = vec![
            C::AddOp,
            C::OpHelp,
            C::EditArg,
            C::ArgDone,
            C::ArgRevert,
            C::ArgFormat,
            C::ArgReveal,
            C::ArgRandom,
            C::MoveUp,
            C::MoveDown,
            C::ToggleStep,
            C::DeleteStep,
            C::DuplicateStep,
            C::NextError,
            C::NextRefused,
            C::PreviewStep,
            C::BranchNext,
            C::BranchPrev,
            C::Bake,
            C::AutoBake,
            C::Cancel,
            C::Undo,
            C::Redo,
            C::New,
            C::Open,
            C::Save,
            C::SaveAs,
            C::Details,
            C::Share,
            C::Import,
            C::Export,
            C::ReloadLibrary,
            C::FromPanels,
            C::OutputView,
            C::CopyOutput,
            C::UseOutput,
            C::ClearInput,
            C::OnSelection,
            C::Suggest,
            C::Favourite,
            C::Places,
        ];
        v.extend(ADD.iter().map(|(op, _, _)| C::Add(op)));
        v
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        use RecipeCmd as C;
        let (id, title) = match self {
            C::AddOp => ("transmuter.recipe.add_op", "Add step…"),
            C::Add(op) => ADD
                .iter()
                .find(|(o, _, _)| *o == op)
                .map(|(_, id, title)| (*id, *title))
                .or_else(|| {
                    PLUGIN_ADD
                        .read()
                        .unwrap_or_else(PoisonError::into_inner)
                        .iter()
                        .find(|(o, _, _)| *o == op)
                        .map(|(_, id, title)| (*id, *title))
                })
                .unwrap_or(("transmuter.recipe.add", "Add step")),
            C::OpHelp => ("transmuter.recipe.op_help", "Describe operation"),
            C::EditArg => ("transmuter.recipe.edit_arg", "Edit step arguments"),
            C::ArgDone => ("transmuter.recipe.arg_done", "Done editing argument"),
            C::ArgRevert => ("transmuter.recipe.arg_revert", "Revert argument"),
            C::ArgFormat => (
                "transmuter.recipe.arg_format",
                "Change byte format or option",
            ),
            C::ArgReveal => ("transmuter.recipe.arg_reveal", "Reveal or hide secret"),
            C::ArgRandom => ("transmuter.recipe.arg_random", "Fill with random bytes"),
            C::MoveUp => ("transmuter.recipe.move_up", "Move step up"),
            C::MoveDown => ("transmuter.recipe.move_down", "Move step down"),
            C::ToggleStep => ("transmuter.recipe.toggle_step", "Turn step on or off"),
            C::DeleteStep => ("transmuter.recipe.delete_step", "Delete step"),
            C::DuplicateStep => ("transmuter.recipe.duplicate_step", "Duplicate step"),
            C::NextError => (
                "transmuter.recipe.next_error",
                "Go to next problem step (error or fill in)",
            ),
            C::NextRefused => (
                "transmuter.recipe.next_refused",
                "Go to next step refused in payloads",
            ),
            C::PreviewStep => ("transmuter.recipe.preview_step", "Preview step output"),
            C::BranchNext => ("transmuter.recipe.branch_next", "Next branch"),
            C::BranchPrev => ("transmuter.recipe.branch_prev", "Previous branch"),
            C::Bake => ("transmuter.recipe.bake", "Bake now"),
            C::AutoBake => ("transmuter.recipe.auto_bake", "Turn auto-bake on or off"),
            C::Cancel => ("transmuter.recipe.cancel", "Cancel bake"),
            C::Undo => ("transmuter.recipe.undo", "Undo recipe change"),
            C::Redo => ("transmuter.recipe.redo", "Redo recipe change"),
            C::New => ("transmuter.recipe.new", "New recipe"),
            C::Open => ("transmuter.recipe.open", "Open recipe from library"),
            C::Save => ("transmuter.recipe.save", "Save recipe"),
            C::SaveAs => ("transmuter.recipe.save_as", "Save recipe as"),
            C::Details => (
                "transmuter.recipe.details",
                "Edit recipe name and description",
            ),
            C::Share => ("transmuter.recipe.share", "Copy recipe share string"),
            C::Import => (
                "transmuter.recipe.import",
                "Import recipe (share string or file)",
            ),
            C::Export => ("transmuter.recipe.export", "Export recipe to file"),
            C::ReloadLibrary => ("transmuter.recipe.reload_library", "Reload recipe library"),
            C::FromPanels => ("transmuter.recipe.from_panels", "Recipe from panels"),
            C::OutputView => (
                "transmuter.recipe.output_view",
                "Switch output text and hex",
            ),
            C::CopyOutput => ("transmuter.recipe.copy_output", "Copy output"),
            C::UseOutput => ("transmuter.recipe.use_output", "Use output as input"),
            C::ClearInput => ("transmuter.recipe.clear_input", "Clear input"),
            C::OnSelection => ("transmuter.recipe.on_selection", "Transmute with recipe…"),
            C::Suggest => ("transmuter.recipe.suggest", "Suggest recipe (Magic)…"),
            C::Favourite => (
                "transmuter.recipe.favourite",
                "Add or remove favourite operation",
            ),
            C::Places => (
                "transmuter.recipe.places",
                "Show places instead of operations",
            ),
            C::Click(_) => {
                return (
                    "mouse.transmuter_recipe",
                    "Transmuter recipe control",
                    Category::Mouse,
                )
            }
        };
        (id, title, Category::Transmuter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registry_operation_has_an_add_action() {
        let n = OpRegistry::builtin().catalog().len();
        let adds: Vec<_> = RecipeCmd::all()
            .into_iter()
            .filter(|c| matches!(c, RecipeCmd::Add(_)))
            .collect();
        assert_eq!(adds.len(), n);
        assert_eq!(
            RecipeCmd::Add("base64-decode").meta(),
            (
                "transmuter.recipe.add.base64-decode",
                "Add step: Base64 decode",
                Category::Transmuter
            )
        );
        assert_eq!(op_id("base64-decode"), Some("base64-decode"));
        assert_eq!(op_id("no-such"), None);
    }

    #[test]
    fn ids_are_unique_and_under_the_one_prefix() {
        let mut seen = std::collections::HashSet::new();
        for c in RecipeCmd::all() {
            let (id, title, cat) = c.meta();
            assert!(id.starts_with("transmuter.recipe."), "{id}");
            assert!(!title.is_empty());
            assert_eq!(cat, Category::Transmuter);
            assert!(seen.insert(id), "duplicate {id}");
        }
    }
}
