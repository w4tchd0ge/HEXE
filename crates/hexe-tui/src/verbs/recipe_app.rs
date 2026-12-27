//! Transmute with recipe… (TX-T9, `docs/ux/transmuter-recipe.md` §14.2):
//! the selection verb that runs a saved (or the working) recipe over the
//! selection and previews the result, and the library list every recipe
//! picker reads (§14.1). A child of the app module, like the other verbs.
//!
//! Nothing here sends a request (rule 9). The bake runs on the engine
//! (`recipe_run`, the recipe view's path) whatever the size, so the UI
//! thread never runs a recipe; the preview opens when it lands.

use std::sync::Arc;

use hexe_core::http::{HttpMessage, Span};
use hexe_core::ops::OpRegistry;
use hexe_core::recipe::{Profile, Recipe, RunLimits, RunOutput, RunStatus, ShelfRecipe};

use super::{AppState, Overlay};
use crate::action::{Action, RecipePick};
use crate::engine::recipe_run::{LibraryOp, LibraryReply, RecipeJob};
use crate::engine::RequestId;
use crate::menu::{Entry, Item, Menu};
use crate::toast::ToastLevel;
use crate::tools::transmuter::size_label;
use crate::tools::{AppRequest, ToolId};
use crate::verbs::{Side, Subject};

/// Lines of the selection the preview shows.
const SELECTION_LINES: usize = 6;
/// Lines of the result the preview shows.
const RESULT_LINES: usize = 12;
/// Cells of one shown line.
const LINE_CHARS: usize = 200;
/// Cells of a recipe name in the preview's title.
const TITLE_NAME_CELLS: u16 = 20;

/// The insertion dropdown's recipe submenu row (TX-T9).
pub(crate) const INSERTION_RECIPE_LABEL: &str = "Checks with recipe";

/// The saved recipes as last read from the library (§14.1).
#[derive(Debug, Default)]
pub(crate) struct Shelf {
    /// The list; `None` until the first read lands.
    pub list: Option<Vec<ShelfRecipe>>,
    /// The read in flight.
    pub asked: Option<RequestId>,
    /// Why the last read failed (the folder is unreadable); the pickers
    /// say it instead of `No saved recipes`.
    pub error: Option<String>,
}

impl Shelf {
    /// The saved recipe of library name `stem`.
    pub fn get(&self, stem: &str) -> Option<&ShelfRecipe> {
        self.list.as_ref()?.iter().find(|r| r.stem == stem)
    }
}

/// An insertion quick scan waiting for its armed recipe (TX-T9, QA #5).
#[derive(Debug)]
pub(crate) struct ArmedFire {
    /// The library read in flight.
    pub request: RequestId,
    /// The request the point is in.
    pub on: Option<crate::tools::PointsOn>,
    /// The point it fires at.
    pub point: hexe_core::insertion::InsertionPoint,
    /// The check.
    pub check: Box<hexe_core::scanner::Check>,
    /// The recipe's library name.
    pub name: String,
}

/// A preview button, by what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    /// Put the result in place of the selection.
    Replace,
    /// Copy the result.
    Copy,
    /// Send the (read-only) request to Recast to edit it.
    Recast,
    /// Open the recipe and the selection in the recipe view.
    Transmuter,
}

/// How the preview was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecipeAnswer {
    /// The default button.
    Confirm,
    /// Extra button `n`.
    Extra(u8),
    /// Closed.
    Close,
}

/// A `Transmute with recipe…` run in hand: the captured selection, then
/// the bake, then its result while the preview is open.
#[derive(Debug, Clone)]
pub(crate) struct RecipeSel {
    /// The selected bytes (else the whole message), shared with the bake.
    pub bytes: Arc<Vec<u8>>,
    /// Where they are from.
    pub side: Side,
    /// The selection can be replaced: it is a selection in an editor that
    /// is not read-only.
    pub replaceable: bool,
    /// The tool, span and message the selection is in (the stale guard;
    /// a message clone shares its buffer).
    pub origin: Option<(ToolId, Span, HttpMessage)>,
    /// The tool and message a whole-message subject came from (To
    /// Recast's guard when nothing was selected).
    pub from: Option<(ToolId, HttpMessage)>,
    /// The bake in flight: its id and the recipe's shown name.
    pub bake: Option<(RequestId, String)>,
    /// The saved recipe picked (`None`: the working one), for To Transmuter.
    pub saved: Option<Box<ShelfRecipe>>,
    /// The result once the bake landed (`None`: it failed).
    pub output: Option<Vec<u8>>,
    /// The confirm button and the extras, in order.
    pub buttons: (Option<Button>, Vec<Button>),
}

/// `name · N steps` rows: the key column's words.
fn steps_note(n: usize) -> String {
    match n {
        1 => "1 step".to_owned(),
        n => format!("{n} steps"),
    }
}

/// Bytes as the preview shows them (valid UTF-8 as text, every other byte
/// as `\xNN`, so nothing is lost or drawn as `�`), in at most `max` cells: cut
/// between characters or escapes, never inside one (QA-TX9-T7: no `\xd`),
/// with `…` where it was cut.
pub(crate) fn shown_cut(bytes: &[u8], max: usize) -> String {
    let mut pieces: Vec<String> = Vec::new();
    let mut rest = bytes;
    let mut cells = 0usize;
    let mut cut = false;
    'outer: while !rest.is_empty() {
        let (good, n_bad) = match std::str::from_utf8(rest) {
            Ok(t) => (t, 0),
            Err(e) => {
                let good = rest.get(..e.valid_up_to()).unwrap_or_default();
                let n = e.error_len().unwrap_or(rest.len() - e.valid_up_to()).max(1);
                (std::str::from_utf8(good).unwrap_or_default(), n)
            }
        };
        for c in good.chars() {
            if cells + 1 > max {
                cut = true;
                break 'outer;
            }
            pieces.push(c.to_string());
            cells += 1;
        }
        let bad_start = good.len();
        for b in rest.iter().skip(bad_start).take(n_bad) {
            if cells + 4 > max {
                cut = true;
                break 'outer;
            }
            pieces.push(format!("\\x{b:02x}"));
            cells += 4;
        }
        rest = rest.get(bad_start + n_bad..).unwrap_or_default();
    }
    if cut {
        // Room for the mark: drop pieces until it fits.
        while cells + 1 > max {
            match pieces.pop() {
                Some(p) => cells -= p.chars().count(),
                None => break,
            }
        }
        pieces.push("…".to_owned());
    }
    pieces.concat()
}

/// The first `max` lines of `bytes` (each cut at [`LINE_CHARS`]), then
/// `… N more lines`. Bounded whatever the size (QA TX-T9 #1): only the
/// bytes of the lines shown are escaped (each at most [`LINE_CHARS`]
/// UTF-8 characters, 4 bytes each), and the rest is counted by its line
/// ends without a copy.
pub(crate) fn preview_rows(
    bytes: &[u8],
    max: usize,
    rows: &mut Vec<String>,
    exact: &mut Vec<usize>,
) {
    let mut rest = bytes;
    let mut done = false;
    for _ in 0..max {
        let end = rest.iter().position(|b| *b == b'\n');
        let (line, after) = match end {
            Some(i) => (rest.get(..i), rest.get(i + 1..)),
            None => (Some(rest), None),
        };
        let line = line.unwrap_or_default();
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let head = line.get(..LINE_CHARS * 4).unwrap_or(line);
        exact.push(rows.len());
        rows.push(shown_cut(head, LINE_CHARS));
        match after {
            Some(a) => rest = a,
            None => {
                done = true;
                break;
            }
        }
    }
    if done {
        return;
    }
    let more = rest.iter().filter(|b| **b == b'\n').count() + 1;
    rows.push(format!("… {more} more lines"));
}

/// Why a bake did not complete, one line (`Step 2 · Hex decode: …`).
/// One wording for every failure (QA-TX9-T7): `Step N · <title>: <why>`,
/// the title from the step's report when the status has none.
fn failure_line(status: &RunStatus, steps: &[hexe_core::recipe::StepReport]) -> String {
    let title_of = |position: usize| {
        position
            .checked_sub(1)
            .and_then(|i| steps.get(i))
            .map(|s| s.title.to_string())
    };
    match status {
        RunStatus::TimedOut { position } => match title_of(*position) {
            Some(t) => format!("Step {position} · {t}: timed out"),
            None => format!("Step {position}: timed out"),
        },
        RunStatus::Cancelled { position } => match title_of(*position) {
            Some(t) => format!("Step {position} · {t}: cancelled"),
            None => format!("Step {position}: cancelled"),
        },
        _ => crate::tools::transmuter::recipe::model::banner(status).map_or_else(
            || hexe_core::recipe::RunFailure(status.clone()).to_string(),
            |b| b.trim_start_matches("✗ ").to_owned(),
        ),
    }
}

/// The §8.4 reason `recipe` is refused for payloads (`not for payloads ·
/// step 2: loops are not allowed in payloads`), or `None` when it builds
/// with `Profile::Payload`.
pub(crate) fn payload_refusal(recipe: &Recipe) -> Option<String> {
    let err = recipe
        .build(&OpRegistry::installed(), Profile::Payload)
        .err()?;
    let refused =
        crate::tools::transmuter::recipe::model::payload_refusals(recipe, &OpRegistry::installed());
    Some(match refused.first() {
        Some((i, why)) => format!("not for payloads · step {}: {why}", i + 1),
        None => err.first().to_string(),
    })
}

/// `check` with the armed recipe `name` as read from the library when the
/// check fires (TX-T9, the insertion dropdown; `resolved` is that read),
/// built with `Profile::Payload` by `Check::with_recipe`. `Err` is the
/// toast: the recipe is gone or payloads refuse it; nothing is sent.
pub(crate) fn armed_check(
    check: hexe_core::scanner::Check,
    name: &str,
    resolved: Result<Recipe, String>,
) -> Result<hexe_core::scanner::Check, Refusal> {
    let recipe = resolved.map_err(|why| {
        let gone = why == hexe_core::recipe::missing_reference(name);
        Refusal::new(name, if gone { "is gone" } else { "unreadable" }, &why)
    })?;
    if let Some(why) = payload_refusal(&recipe) {
        return Err(Refusal::new(name, "not for payloads", &why));
    }
    check
        .with_recipe(Some(recipe))
        .map_err(|e| Refusal::new(name, "refused", &e.to_string()))
}

/// Why an armed insertion recipe fired nothing (QA-TX9-T1): a toast that
/// fits its 48 cells whole (`Not scanned · recipe "upper" is gone`), and
/// the full reason for the insertion legend and the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The short toast.
    pub toast: String,
    /// `Not scanned · recipe upper: <the core's reason>`.
    pub full: String,
}

impl Refusal {
    fn new(name: &str, short: &str, why: &str) -> Self {
        let fixed = crate::ui::width(&format!("Not scanned · recipe \"\" {short}"));
        let shown = crate::ui::ellipsize(name, 48u16.saturating_sub(fixed));
        Self {
            toast: format!("Not scanned · recipe \"{shown}\" {short}"),
            full: format!("Not scanned · recipe {name}: {why}"),
        }
    }
}

/// True when a saved recipe's library name is not the one its shown name
/// gives (`slug(name)`): a renamed file, so rows name it (U9).
pub(crate) fn stem_differs(r: &ShelfRecipe) -> bool {
    hexe_core::recipe::slug(&r.recipe.name) != r.stem
}

/// A saved recipe row's key column: its library name when that differs
/// from the shown name (TX-T9 review U9), then `rest`.
fn stem_note(r: &ShelfRecipe, rest: &str) -> String {
    if !stem_differs(r) {
        rest.to_owned()
    } else if rest.is_empty() {
        r.stem.clone()
    } else {
        format!("{} · {rest}", r.stem)
    }
}

/// The disabled row a picker shows when the library list is not there
/// (still loading, or unreadable), else `None`.
fn shelf_row(shelf: &Shelf, action: Action) -> Option<Entry> {
    match (&shelf.list, &shelf.error) {
        (_, Some(why)) => Some(Entry::Item(
            Item::new(action)
                .label("Recipe library unreadable")
                .disabled_because(why.clone())
                .says(crate::ui::ellipsize(why, 48)),
        )),
        (None, None) => Some(Entry::Item(
            Item::new(action)
                .label("Saved recipes")
                .enabled_if(false, "loading…"),
        )),
        (Some(_), None) => None,
    }
}

impl AppState {
    /// The insertion dropdown's `Checks with recipe ▸` row (TX-T9): `No
    /// recipe` and the saved recipes, payload refusals disabled with the
    /// reason; the key column names the armed recipe (or `none`).
    pub(crate) fn insertion_recipe_row(&self, armed: Option<&str>) -> Entry {
        let mut rows = vec![Entry::Item(
            Item::new(Action::InsertionRecipe { recipe: None })
                .label("No recipe")
                .checked(armed.is_none()),
        )];
        if let Some(row) = shelf_row(&self.shelf, Action::InsertionRecipe { recipe: None }) {
            rows.push(row);
        }
        for r in self.shelf.list.iter().flatten() {
            let mut item = Item::new(Action::InsertionRecipe {
                recipe: Some(r.stem.clone()),
            })
            .label(r.recipe.name.clone())
            .checked(armed == Some(r.stem.as_str()));
            let note = stem_note(r, "");
            if !note.is_empty() {
                item = item.note(note);
            }
            if let Some(why) = payload_refusal(&r.recipe) {
                item = item
                    .disabled_because(why.clone())
                    .says(crate::ui::ellipsize(&why, 48));
            }
            rows.push(Entry::Item(item));
        }
        let shown = armed.map_or_else(
            || "none".to_owned(),
            |stem| {
                self.shelf
                    .get(stem)
                    .map_or_else(|| stem.to_owned(), |r| r.recipe.name.clone())
            },
        );
        Entry::Submenu(crate::menu::Submenu::new(INSERTION_RECIPE_LABEL, rows).note(shown))
    }

    /// Opens a small menu of `entries` where the user is: under the
    /// pointer when it is on screen, else at the focused editor's caret.
    pub(crate) fn open_menu_here(&mut self, entries: Vec<Entry>) {
        if entries.is_empty() {
            return;
        }
        let mut menu = Menu::new(entries);
        menu.chain = self.chain();
        menu.anchor = self
            .pointer
            .as_ref()
            .map(|p| ratatui::layout::Position::new(p.column, p.row))
            .or_else(|| {
                self.active_tool()
                    .and_then(|t| t.focused_editor())
                    .and_then(|fe| fe.editor.caret_cell())
            });
        menu.select_first();
        self.overlay = Some(Overlay::Menu(menu));
        self.dirty = true;
    }

    /// The saved recipes a find bar's recipe replace can run (feedback
    /// F5b): one row per recipe (`current` checked), a recipe the payload
    /// profile refuses disabled with the reason. A row is an
    /// [`Action::FindPick`] the focused pane's bar takes. Runs nothing.
    pub(crate) fn open_find_recipes(&mut self, current: Option<&str>) {
        self.refresh_shelf();
        let pick = |stem: &str| Action::FindPick(crate::action::FindPick::Recipe(stem.to_owned()));
        let mut rows = Vec::new();
        if let Some(row) = shelf_row(&self.shelf, pick("")) {
            rows.push(row);
        }
        for r in self.shelf.list.iter().flatten() {
            let mut item = Item::new(pick(&r.stem))
                .label(r.recipe.name.clone())
                .checked(current == Some(r.stem.as_str()));
            let note = stem_note(r, &steps_note(r.recipe.operations.len()));
            if !note.is_empty() {
                item = item.note(note);
            }
            if let Some(why) = payload_refusal(&r.recipe) {
                item = item
                    .disabled_because(why.clone())
                    .says(crate::ui::ellipsize(&why, 48));
            }
            rows.push(Entry::Item(item));
        }
        if rows.is_empty() {
            rows.push(Entry::Item(
                Item::new(pick(""))
                    .label("No saved recipes")
                    .enabled_if(false, "save one in Transmuter › Recipe"),
            ));
        }
        self.open_menu_here(rows);
    }

    /// Asks the engine for the library list (§14.1); the answer lands in
    /// [`Self::shelf_landed`]. Nothing without an engine.
    pub(crate) fn refresh_shelf(&mut self) {
        if let Some(engine) = self.engine.as_ref() {
            self.shelf.asked = Some(engine.recipe_library(LibraryOp::Shelf));
        }
    }

    /// The engine's answer to a library request: the list, when it is
    /// ours; an open `Transmute with recipe…` menu shows it.
    pub(crate) fn shelf_landed(&mut self, request: RequestId, reply: &LibraryReply) {
        match reply {
            LibraryReply::Shelf(list) if self.shelf.asked == Some(request) => {
                self.shelf.asked = None;
                match list {
                    Ok(list) => {
                        self.shelf.list = Some(list.clone());
                        self.shelf.error = None;
                    }
                    // QA TX-T9 #4: an unreadable folder is said, never
                    // shown as an empty library.
                    Err(e) => {
                        tracing::warn!(error = %e, "recipe library not read");
                        self.shelf.list = Some(Vec::new());
                        self.shelf.error = Some(e.clone());
                    }
                }
                // QA-TX9-T2: an open insertion dropdown shows the new list
                // (unless its recipe submenu is open: that one keeps it).
                let dropdown = match &self.overlay {
                    Some(Overlay::Menu(m)) => m.levels().len() == 1
                        && m.entries().iter().any(
                            |e| matches!(e, Entry::Submenu(s) if s.label == INSERTION_RECIPE_LABEL),
                        ),
                    _ => false,
                };
                // In place: built anew it stood on its first row again, and
                // an Enter meant for the user's row ran that one (QA-MENU-3).
                if let Some(fresh) = dropdown.then(|| self.insertion_dropdown()).flatten() {
                    let clock = self.clock;
                    if let Some(Overlay::Menu(m)) = self.overlay.as_mut() {
                        m.clock = clock;
                        m.refresh(fresh);
                        self.dirty = true;
                    }
                }
                if self.recipe_sel.as_ref().is_some_and(|s| s.bake.is_none()) {
                    let fresh = self.recipe_menu();
                    if let Some(Overlay::Menu(m)) = self.overlay.as_mut() {
                        if m.title == fresh.title {
                            m.refresh(fresh);
                            self.dirty = true;
                        }
                    }
                }
            }
            // A save anywhere changes the list.
            LibraryReply::Saved(Ok(_)) => self.refresh_shelf(),
            LibraryReply::Resolved(r) => self.armed_resolved(request, r.clone()),
            _ => {}
        }
    }

    /// The working recipe of Transmuter's recipe view, if it has steps.
    fn working_recipe(&self) -> Option<Recipe> {
        self.tools
            .get(ToolId::Transmuter.index())
            .and_then(|t| t.working_recipe())
            .filter(|r| !r.operations.is_empty())
            .cloned()
    }

    /// `Transmute with recipe…` on `subject`: keeps it and opens the menu
    /// of recipes (§14.2). Runs nothing.
    pub(crate) fn open_recipe_menu(&mut self, subject: Subject<'static>) {
        let tool = self.active_builtin();
        let origin = match (tool, subject.span, &subject.message) {
            (Some(tool), Some(span), Some(message)) => Some((tool, span, message.as_ref().clone())),
            _ => None,
        };
        let from = match (tool, &subject.message) {
            (Some(tool), Some(message)) => Some((tool, message.as_ref().clone())),
            _ => None,
        };
        self.cancel_recipe_bake();
        self.recipe_sel = Some(RecipeSel {
            replaceable: subject.selected() && subject.editable && origin.is_some(),
            side: subject.side,
            origin,
            from,
            bytes: Arc::new(subject.bytes.into_owned()),
            bake: None,
            saved: None,
            output: None,
            buttons: (None, Vec::new()),
        });
        self.refresh_shelf();
        let mut menu = self.recipe_menu();
        menu.chain = self.chain();
        menu.anchor = self
            .active_tool()
            .and_then(|t| t.focused_editor())
            .and_then(|fe| fe.editor.caret_cell());
        menu.select_first();
        self.overlay = Some(Overlay::Menu(menu));
        self.dirty = true;
    }

    /// The menu of recipes for the captured selection.
    pub(crate) fn recipe_menu(&self) -> Menu {
        let size = self.recipe_sel.as_ref().map_or(0, |s| s.bytes.len());
        let mut entries: Vec<Entry> = Vec::new();
        if let Some(current) = self.working_recipe() {
            let mut item = Item::new(Action::TransmuteWith(RecipePick::Current))
                .label(format!("Current recipe · {}", current.name))
                .note(steps_note(current.operations.len()));
            if let Err(e) = current.build(&OpRegistry::installed(), Profile::Workbench) {
                let why = e.first().to_string();
                item = item
                    .disabled_because(why.clone())
                    .says(crate::ui::ellipsize(&why, 48));
            }
            entries.push(Entry::Item(item));
        }
        if let Some(row) = shelf_row(&self.shelf, Action::TransmuteWith(RecipePick::Open)) {
            entries.push(row);
        }
        if self
            .shelf
            .list
            .as_ref()
            .is_some_and(|l| l.is_empty() && self.shelf.error.is_none())
        {
            entries.push(Entry::Item(
                Item::new(Action::TransmuteWith(RecipePick::Open))
                    .label("No saved recipes")
                    .enabled_if(false, "save one in the recipe view"),
            ));
        }
        for r in self.shelf.list.iter().flatten() {
            // U5: a recipe with values to fill stays pickable: it opens in
            // the recipe view to fill them.
            let fill = r.recipe.missing_arguments(&OpRegistry::installed()).len();
            let rest = if fill > 0 {
                format!("{fill} to fill in")
            } else {
                steps_note(r.recipe.operations.len())
            };
            entries.push(Entry::Item(
                Item::new(Action::TransmuteWith(RecipePick::Saved(r.stem.clone())))
                    .label(r.recipe.name.clone())
                    .note(stem_note(r, &rest)),
            ));
        }
        entries.push(Entry::Separator);
        entries.push(Entry::Item(
            Item::new(Action::TransmuteWith(RecipePick::Open)).label("Open in the recipe view"),
        ));
        let mut menu = Menu::new(entries);
        menu.title = Some(format!("Transmute {} with", size_label(size)));
        menu
    }

    /// Cancels a bake still out (a new pick, or the menu opened again).
    fn cancel_recipe_bake(&mut self) {
        let bake = self.recipe_sel.as_mut().and_then(|s| s.bake.take());
        if let (Some((id, _)), Some(engine)) = (bake, self.engine.as_ref()) {
            engine.recipe_cancel(id);
        }
    }

    /// A row of the menu: bake the selection with that recipe (off the UI
    /// thread), or open it in the recipe view.
    pub(crate) fn transmute_with(&mut self, pick: &RecipePick) {
        let Some(bytes) = self.recipe_sel.as_ref().map(|s| Arc::clone(&s.bytes)) else {
            return;
        };
        let (recipe, saved) = match pick {
            RecipePick::Open => {
                self.recipe_sel = None;
                self.open_in_recipe_view(None, bytes.to_vec());
                return;
            }
            RecipePick::Current => match self.working_recipe() {
                Some(r) => (r, None),
                None => {
                    self.toast("The recipe view has no steps", ToastLevel::Info);
                    return;
                }
            },
            RecipePick::Saved(stem) => match self.shelf.get(stem) {
                Some(r)
                    if !r
                        .recipe
                        .missing_arguments(&OpRegistry::installed())
                        .is_empty() =>
                {
                    let n = r.recipe.missing_arguments(&OpRegistry::installed()).len();
                    let name = r.recipe.name.clone();
                    let recipe = Box::new(r.clone());
                    self.recipe_sel = None;
                    self.open_in_recipe_view(Some(recipe), bytes.to_vec());
                    self.toast(
                        crate::ui::ellipsize(&fill_toast(&name, n), 48),
                        ToastLevel::Info,
                    );
                    return;
                }
                Some(r) => (r.recipe.clone(), Some(Box::new(r.clone()))),
                None => {
                    let why = hexe_core::recipe::missing_reference(stem);
                    self.toast(crate::ui::ellipsize(&why, 48), ToastLevel::Warn);
                    return;
                }
            },
        };
        let built = match recipe.build(&OpRegistry::installed(), Profile::Workbench) {
            Ok(b) => b,
            Err(e) => {
                let why = format!("Not transmuted · {}", e.first());
                self.toast(crate::ui::ellipsize(&why, 48), ToastLevel::Warn);
                return;
            }
        };
        let Some(engine) = self.engine.clone() else {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        self.cancel_recipe_bake();
        let size = size_label(bytes.len());
        // QA TX-T9 #2: the bake reads the selection the run keeps (shared,
        // not copied).
        let job = RecipeJob {
            recipe: Arc::new(built),
            input: bytes,
            limits: RunLimits::default(),
        };
        let id = engine.recipe_run(job);
        let name = recipe.name.clone();
        if let Some(s) = self.recipe_sel.as_mut() {
            s.bake = Some((id, name.clone()));
            s.saved = saved;
            s.output = None;
        }
        let name = crate::ui::ellipsize(&name, TITLE_NAME_CELLS);
        self.toast(
            crate::ui::ellipsize(&format!("Transmuting {size} with {name}…"), 48),
            ToastLevel::Info,
        );
    }

    /// The selection (and a saved recipe, if one) into the recipe view,
    /// which shows.
    fn open_in_recipe_view(&mut self, recipe: Option<Box<ShelfRecipe>>, input: Vec<u8>) {
        self.select_tool(ToolId::Transmuter.tab());
        self.run_requests(vec![AppRequest::OpenRecipe { recipe, input }], 0);
    }

    /// The engine's answer to a bake: the preview (§14.2), unless another
    /// window opened meanwhile. An answer to a bake we gave up is dropped.
    /// True when `request` is the bake of the run in hand (its notice is
    /// then taken by value, not shown to the tools: QA TX-T9 #2).
    pub(crate) fn owns_recipe_bake(&self, request: RequestId) -> bool {
        self.recipe_sel
            .as_ref()
            .and_then(|s| s.bake.as_ref())
            .is_some_and(|(id, _)| *id == request)
    }

    pub(crate) fn recipe_baked(
        &mut self,
        request: RequestId,
        result: Result<Box<RunOutput>, String>,
    ) {
        let Some(sel) = self
            .recipe_sel
            .as_mut()
            .filter(|s| s.bake.as_ref().is_some_and(|(id, _)| *id == request))
        else {
            return;
        };
        let Some((_, name)) = sel.bake.take() else {
            return;
        };
        if self.overlay.is_some() {
            self.recipe_sel = None;
            self.toast(
                "Transmute ended under another window · not shown",
                ToastLevel::Warn,
            );
            return;
        }
        // The output moves into the run (never copied).
        let (output, failure) = match result {
            Ok(out) if out.status.is_complete() => (Some(out.output), None),
            Ok(out) => (None, Some(failure_line(&out.status, &out.steps))),
            Err(e) => (None, Some(e)),
        };
        sel.output = output;
        let output = sel.output.as_deref();
        // QA-TX9-T7: the `Transmuting …` toast is over.
        self.toast = None;
        let read_only = !sel.replaceable;
        let short = crate::ui::ellipsize(&name, TITLE_NAME_CELLS);
        let title = match output {
            Some(out) => format!(
                "Recipe {short} · {} → {}",
                size_label(sel.bytes.len()),
                size_label(out.len())
            ),
            None => format!("Recipe {short} · {}", size_label(sel.bytes.len())),
        };
        let mut rows = Vec::new();
        let mut exact = Vec::new();
        let warn = failure.as_ref().map(|why| {
            rows.push(format!("! {why}"));
            0u16
        });
        rows.push(format!(
            "Selection · {}{}",
            size_label(sel.bytes.len()),
            if read_only { " · read-only" } else { "" }
        ));
        preview_rows(&sel.bytes, SELECTION_LINES, &mut rows, &mut exact);
        let same = output == Some(sel.bytes.as_slice());
        if let Some(out) = output {
            // U8: a blank row between the two.
            rows.push(String::new());
            rows.push(format!("Result · {}", size_label(out.len())));
            if same {
                rows.push("Same as the selection".to_owned());
            } else {
                preview_rows(out, RESULT_LINES, &mut rows, &mut exact);
            }
        }
        let (confirm, extras, keys) = if failure.is_some() {
            (
                Button::Transmuter,
                Vec::new(),
                "Enter opens it in Transmuter · Esc closes",
            )
        } else if sel.replaceable && !same {
            (
                Button::Replace,
                vec![Button::Copy, Button::Transmuter],
                "Enter replaces the selection · Esc closes",
            )
        } else if read_only && sel.side == Side::Request {
            (
                Button::Copy,
                vec![Button::Recast, Button::Transmuter],
                "Read-only · Enter copies · To Recast edits a copy",
            )
        } else if read_only {
            (
                Button::Copy,
                vec![Button::Transmuter],
                "Read-only here · Enter copies · Esc closes",
            )
        } else {
            (
                Button::Copy,
                vec![Button::Transmuter],
                "Enter copies · Esc closes",
            )
        };
        sel.buttons = (Some(confirm), extras.clone());
        let label = |b: Button| match b {
            Button::Replace => ("Replace", 'r'),
            Button::Copy => ("Copy", 'c'),
            Button::Recast => ("To Recast", 'e'),
            Button::Transmuter => ("To Transmuter", 't'),
        };
        let (text, key) = label(confirm);
        let mut d = crate::dialog::Dialog::confirm(
            ToolId::Transmuter,
            title,
            Vec::new(),
            keys.to_owned(),
            text,
            false,
        )
        .with_confirm_key(key)
        // `Close`, as the Pipe result: four buttons fit the 56 inner
        // cells of the review dialog at 80 columns.
        .with_cancel("Close");
        for b in extras {
            let (text, key) = label(b);
            d = d.with_extra(text, key);
        }
        d.exact = exact;
        d.message = rows;
        d.warn = warn;
        d.purpose = crate::dialog::Purpose::TransmuteRecipe;
        d.paragraphs = true;
        d.review = true;
        self.arm_dialog(&mut d);
        self.show_dialog(d);
    }

    /// The preview's answer.
    pub(crate) fn recipe_answer(&mut self, answer: RecipeAnswer) {
        let Some(sel) = self.recipe_sel.take() else {
            return;
        };
        let button = match answer {
            RecipeAnswer::Close => return,
            RecipeAnswer::Confirm => sel.buttons.0,
            RecipeAnswer::Extra(n) => sel.buttons.1.get(usize::from(n)).copied(),
        };
        match button {
            None => {}
            Some(Button::Transmuter) => {
                let bytes = Arc::try_unwrap(sel.bytes).unwrap_or_else(|a| a.to_vec());
                self.open_in_recipe_view(sel.saved, bytes);
            }
            Some(Button::Recast) => {
                // QA TX-T9 #3: only the request the selection came from;
                // after a tab switch nothing else goes to Recast.
                let same = sel.from.as_ref().is_some_and(|(tool, message)| {
                    self.active_builtin() == Some(*tool)
                        && self
                            .active_tool()
                            .and_then(|t| t.focused_editor())
                            .is_some_and(|f| f.editor.message().as_bytes() == message.as_bytes())
                });
                if same {
                    self.apply(Action::SendToRecast);
                } else {
                    self.toast(
                        "Transmute · the request changed, nothing sent",
                        ToastLevel::Info,
                    );
                }
            }
            Some(Button::Copy) => {
                if let Some(out) = sel.output {
                    self.copy_result(out);
                }
            }
            Some(Button::Replace) => self.recipe_replace(sel),
        }
    }

    /// `[ Copy ]` (QA TX-T9 #8): text is copied as it is; a result that is
    /// not UTF-8 would be altered by the text clipboard, so it is copied as
    /// hex and the toast says so.
    fn copy_result(&mut self, out: Vec<u8>) {
        match String::from_utf8(out) {
            Ok(text) => self.copy_text(text, "Copied", "result"),
            Err(e) => {
                let hex = copy_hex(e.as_bytes());
                let (mut text, level) = self
                    .clipboard
                    .copy(hex)
                    .toast("Copied", "binary result as hex");
                // A short clipboard toast drops the `what`: the hex is
                // still said.
                if !text.contains("as hex") {
                    text = "Binary result · copied as hex".to_owned();
                }
                self.toast(text, level);
            }
        }
    }

    /// `[ Replace ]`: the result in place of the selection as one undoable
    /// edit, if the same tool still shows the same message with the same
    /// selection (the stale guard, `cauldron.md` §8.6).
    fn recipe_replace(&mut self, sel: RecipeSel) {
        let Some(out) = sel.output else {
            return;
        };
        let same = sel.origin.as_ref().is_some_and(|(tool, span, message)| {
            self.active_builtin() == Some(*tool)
                && self
                    .active_tool()
                    .and_then(|t| t.focused_editor())
                    .is_some_and(|f| {
                        f.editor.selection() == Some(*span)
                            && f.editor.message().as_bytes() == message.as_bytes()
                    })
        });
        if !same {
            self.toast(
                "Transmute · the selection changed, nothing replaced",
                ToastLevel::Info,
            );
            return;
        }
        let want = sel.origin.as_ref().and_then(|(_, span, message)| {
            let mut v = message.as_bytes().get(..span.start)?.to_vec();
            v.extend_from_slice(&out);
            v.extend_from_slice(message.as_bytes().get(span.end..)?);
            Some(v)
        });
        self.toast = None;
        self.apply(Action::ReplaceSelection(
            crate::external_editor::EditedBytes(out),
        ));
        let done = self
            .active_tool()
            .and_then(|t| t.focused_editor())
            .is_some_and(|f| want.as_deref() == Some(f.editor.message().as_bytes()));
        if !done && self.toast.is_none() {
            self.toast("Transmute · nothing replaced", ToastLevel::Warn);
        }
    }
}

/// Lower-case hex of `bytes`, how a binary result is copied.
pub(crate) fn copy_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// `prefs-dark needs 2 values · fill them in there` (U5).
pub(crate) fn fill_toast(name: &str, n: usize) -> String {
    if n == 1 {
        format!("{name} needs 1 value · fill it in there")
    } else {
        format!("{name} needs {n} values · fill them in there")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_cut_escapes_only_what_is_not_utf8_and_never_cuts_an_escape() {
        assert_eq!(shown_cut(b"caf\xc3\xa9", 200), "café");
        assert_eq!(shown_cut(b"a\xffb\xc3", 200), "a\\xffb\\xc3");
        assert_eq!(shown_cut(b"", 200), "");
        // QA-TX9-T7: 5 cells hold `a` and `\xd8` but not the mark too.
        assert_eq!(shown_cut(b"a\xd8\xd8", 5), "a…");
        assert_eq!(shown_cut(b"abcdef", 4), "abc…");
        assert_eq!(shown_cut(b"abcd", 4), "abcd");
    }

    #[test]
    fn preview_rows_cut_and_count_the_rest() {
        let (mut rows, mut exact) = (Vec::new(), Vec::new());
        preview_rows(b"1\n2\r\n3\n4", 2, &mut rows, &mut exact);
        assert_eq!(rows, ["1", "2", "… 2 more lines"]);
        assert_eq!(exact, [0, 1]);
    }
}
