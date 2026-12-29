//! A plugin's tab (TV3, `docs/arch/tabs-and-views.md` section 6.7,
//! `docs/ux/plugin-views.md`): one generic [`ToolView`] that draws whatever
//! view a plugin declared, from the model the engine sends.
//!
//! The plugin draws nothing. The tab caches the newest
//! [`ViewModel`](hexe_core::plugin::ViewModel) (clamped in core before it
//! left the engine) and renders its panes: List, Table, Text, KeyValue.
//! Pane focus, the selected row and the scroll position are state of the
//! tab, moved by the ordinary pane and list navigation [`Action`]s and by
//! the hit targets the render records ([`HitTarget::Pane`],
//! [`HitTarget::Row`]). Every string a plugin sent goes through the escape
//! model ([`text`]) before it reaches a cell, and the chrome that says whose
//! tab this is (the `◇` marker, the plugin id, every state notice) is
//! hexe's, outside anything the plugin controls.
//!
//! The tab is interactive (TV4). What the user does goes to the plugin as
//! a [`ViewEvent`], queued to the engine
//! ([`ViewsApi::event`](crate::engine::plugin_views::ViewsApi::event)) and
//! run on the plugin's own worker: a selection that moved (`Select`),
//! Enter or a double click on a row (`Activate`), an action (`Invoke`),
//! and the tab being shown or left (`Opened`, `Closed`). Every action of
//! the view is the one [`Action::PluginView`], reached from the strip's
//! buttons, the actions menu ([`Action::PluginViewActions`]), the row's
//! context menu, the palette and the keys of the view's own keymap table.
//! What the plugin answers comes back as notices: its new model here, its
//! effects to the app, which carries them out for the tab on screen only.
//!
//! The tab's split is the user's to resize in both of its forms (the
//! view's own split, and the stack the lens shell shows below 100 cells),
//! and both are saved and restored like a built-in tab's (TV5):
//! `[layout.plugin-<plugin>-<view>.main]` and `….stacked`, a `tree` each,
//! through the app's ordinary layout paths ([`crate::tools::Resizable::layout_views`]).
//!
//! A `Rows` pane (plugin API 1.9, ST6.4) draws as a list or a table, but
//! its rows have the plugin's keys: the selection stays on its key when a
//! new model moves the row, the plugin hears `RowSelect`, `RowActivate`
//! and `RowInvoke` with the key, and a row's actions are its node's, its
//! context menu's and the palette's ([`Action::PluginRow`]). A row with an
//! entity pivots through HEXE's general pivot step; the plugin hears
//! nothing of it.
//!
//! The tab is on the semantic tree (ST6.1, [`tree`]): the dispatcher reads
//! its `Place(plugin)` subtree ([`ToolView::tree`]) and every press the
//! frame draws is placed as its node; the screen is drawn as before.
//!
//! `handle` and `render` do no I/O: queueing an event or asking for the
//! model ([`ViewsApi::model`](crate::engine::plugin_views::ViewsApi::model))
//! returns at once, and nothing here ever calls plugin code.

mod render;
pub(crate) mod text;
pub(crate) mod tree;

#[cfg(test)]
pub(crate) mod corpus_pins;
#[cfg(test)]
mod corpus_tree_pins;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod tests_pc3;
#[cfg(test)]
mod tests_tv5;

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::plugin::view::{
    ActionDecl, PaneModel, RowsPane, SplitAxis, ViewEvent, ViewModel, ViewSpec, MAX_LABEL_CHARS,
    MAX_PANES, MAX_PANE_TITLE_CHARS, MAX_TITLE_CHARS,
};
use ratatui::layout::Rect;
use ratatui::Frame;

use crate::action::{Action, MouseAt};
use crate::engine::plugin_views::{ViewRow, ViewUpdate};
use crate::engine::EngineNotice;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::shell::context_line::ContextLine;
use crate::toast::ToastLevel;
use crate::tools::descriptor::{Count, GoList, PaletteEntry, TabDescriptor};
use crate::tools::layout::LayoutTree;
use crate::tools::tab::TabId;
use crate::tools::{
    handle_pane_navigation, AppRequest, Handled, Hint, Orientation, PaneSet, PaneSpec, RenderCx,
    ToolCx, ToolId, ToolView, PAGE_LINES,
};

pub(crate) use text::{clean_label, clean_title};

/// The plugin marker (`docs/ux/plugin-views.md` section 2): hollow, where
/// the project label's is solid.
pub(crate) const MARKER: &str = "◇";
/// [`MARKER`] in plain glyphs (`[ui] glyphs = "plain"`).
pub(crate) const MARKER_PLAIN: &str = "~";
/// Cells a plugin id takes in a state notice (`<plugin> failed`).
pub(crate) const PLUGIN_CELLS: u16 = 16;
/// Cells a plugin tab's title takes in the tab bar and the lens chip.
pub(crate) const TITLE_CELLS: u16 = 24;
/// Most cells of a view's title in the status line (`plugin-views.md`
/// section 2: "status left 20").
pub(crate) const STATUS_TITLE_CELLS: u16 = 20;
/// Most plugin tabs the navigation menu lists before `+N more`
/// (`plugin-views.md` section 7).
pub(crate) const MENU_PLACES: usize = 4;
/// Fewest screen rows at which the navigation menu lists the plugin tabs
/// (`plugin-views.md` section 7: at 60×16 the block gives way).
pub(crate) const MENU_MIN_ROWS: u16 = 20;
/// Most cells of a toast about a plugin (`plugin-views.md` section 5.1).
pub(crate) const TOAST_CELLS: u16 = 44;
/// Where a plugin tab's row sorts among the places (after the built-ins).
const PLACE_RANK: u8 = 200;
/// How long a plugin may stay silent before the strip names the way out
/// (`plugin-views.md` section 10, question 5): Extensions, to disable it.
pub(crate) const WAITING_LONG: Duration = Duration::from_secs(30);
/// Cells an action's label takes in a button.
pub(crate) const BUTTON_CELLS: u16 = 24;
/// What a disabled action says when the model gives no reason.
const NO_REASON: &str = "unavailable";
/// The layout view of the stacked form (`[layout.<key>.stacked]`).
pub(crate) const STACKED_VIEW: &str = "stacked";
/// The layout views of every plugin tab: its own split, and the stack.
const LAYOUT_VIEWS: &[&str] = &[crate::tools::layout::MAIN_VIEW, STACKED_VIEW];
/// The layout note a frame leaves when it drew the stacked form (the
/// pane bodies are notes `0..MAX_PANES`).
pub(crate) const STACKED_NOTE: usize = MAX_PANES;
/// The status-bar hint of a plugin tab: its actions menu (shown when the
/// user bound it).
const HINTS: &[Hint] = &[Hint::new(Action::PluginViewActions, "actions")];

/// The marker for `theme`'s glyphs.
pub(crate) fn marker(theme: &crate::theme::Theme) -> &'static str {
    marker_for(theme.glyphs == crate::shell::glyphs::Glyphs::Plain)
}

/// The marker in plain glyphs (`plain`) or in the usual ones.
pub(crate) fn marker_for(plain: bool) -> &'static str {
    if plain {
        MARKER_PLAIN
    } else {
        MARKER
    }
}

/// The title of a help or palette group over a plugin's view (ST6.1):
/// `◇ <plugin> · <Title>`, as the help's plugin section heads it. The
/// marker and the id lead, so the plugin's title never reads as a HEXE
/// group of its own.
pub(crate) fn group_title(marker: &str, plugin: &str, title: &str) -> String {
    format!(
        "{marker} {} · {title}",
        crate::ui::ellipsize(&clean_title(plugin, 64), PLUGIN_CELLS)
    )
}

/// What a plugin itself says (a `Notify`, a finding's title), as a
/// toast: `◇ <plugin>: <text>`. Here the words are the plugin's own, so
/// the id stays whole (to [`PLUGIN_CELLS`]) and the end of the text is
/// what [`TOAST_CELLS`] cuts. The text is shown by the rule of a list row
/// ([`text::row_text`], QA-2560): hidden characters and the glyphs hexe
/// draws as structure (`│`, `◇`, …) as escapes, every run of blanks one
/// space, so a host name reads the same in the toast as in its row.
pub(crate) fn notice(marker: &str, plugin: &str, text: &str) -> String {
    let name = crate::ui::ellipsize(&clean_title(plugin, 64), PLUGIN_CELLS);
    crate::ui::ellipsize(
        &format!("{marker} {name}: {}", text::row_text(text)),
        TOAST_CELLS,
    )
}

/// Fewest cells of a plugin's id or of an action's label a toast keeps
/// when it has to cut them (the `…` included).
const TOAST_NAME_MIN: u16 = 4;

/// What hexe says about a plugin, as a toast (`plugin-views.md` section
/// 5.4, QA-2551): `◇ <plugin>: <label> <text>`, the label only when the
/// toast is about one action. The marker and the id come first, so words
/// a plugin chose (a label, a reason) can never read as hexe's own.
///
/// `label` and `text` are already cleaned or escaped by the caller; the
/// id is cleaned here. Over [`TOAST_CELLS`] the **label** is cut first
/// (down to [`TOAST_NAME_MIN`] cells), then the **id** (to the same, then
/// to its first letter), and only then the end of the text: the plugin's
/// name says whose toast it is and stays whole while it can, and the
/// reason, or the key that leads on, is what the user needs to read (TV5;
/// TV4 cut the id first).
pub(crate) fn attributed(marker: &str, plugin: &str, label: Option<&str>, text: &str) -> String {
    attributed_in(TOAST_CELLS, marker, plugin, label, text)
}

/// [`attributed`] for a toast of at most `cells` cells.
pub(crate) fn attributed_in(
    cells: u16,
    marker: &str,
    plugin: &str,
    label: Option<&str>,
    text: &str,
) -> String {
    use crate::ui::{ellipsize, width};
    let name = clean_title(plugin, 64);
    let build = |name_cells: u16, label_cells: u16| {
        let head = format!("{marker} {}: ", ellipsize(&name, name_cells));
        match label {
            Some(l) => format!("{head}{} {text}", ellipsize(l, label_cells)),
            None => format!("{head}{text}"),
        }
    };
    let shrink = |have: u16, over: u16, least: u16| have.saturating_sub(over).max(least.min(have));
    let mut name_cells = width(&name).min(PLUGIN_CELLS);
    let mut label_cells = label.map_or(0, |l| width(l).min(BUTTON_CELLS));
    let mut out = build(name_cells, label_cells);
    // The label gives way first, and only as far as needed.
    let over = width(&out).saturating_sub(cells);
    if over > 0 && label.is_some() {
        label_cells = shrink(label_cells, over, TOAST_NAME_MIN);
        out = build(name_cells, label_cells);
    }
    // Then the id, last of the names.
    let over = width(&out).saturating_sub(cells);
    if over > 0 {
        name_cells = shrink(name_cells, over, TOAST_NAME_MIN);
        out = build(name_cells, label_cells);
    }
    // Before the text loses its end (a key, the last word of a reason),
    // the id goes down to its first letter.
    let over = width(&out).saturating_sub(cells);
    if over > 0 {
        name_cells = shrink(name_cells, over, 2);
        out = build(name_cells, label_cells);
    }
    ellipsize(&out, cells)
}

/// The static pane descriptions a plugin tab's [`PaneSet`] stands on (it
/// needs `'static` ones): one per possible pane. The titles a user sees
/// come from the view, the keymap context from [`pane_context`].
const SPECS: [PaneSpec; MAX_PANES] = [PaneSpec {
    title: "Pane",
    context: Context::List,
    empty: &[],
    hints: &[],
}; MAX_PANES];

/// Equal shares for one to four panes (a layout tree needs `'static`
/// defaults; the view's own shares are set over them).
const EQUAL: [&[u16]; MAX_PANES + 1] =
    [&[100], &[100], &[50, 50], &[34, 33, 33], &[25, 25, 25, 25]];

/// Most distinct declared splits kept for the session ([`static_shares`]).
const MAX_KEPT_SHARES: usize = 256;

/// `shares` (normalised to 100) as a `'static` slice, which a layout
/// tree's default sizing needs. Each distinct split is leaked once and
/// kept in a process-wide table of at most [`MAX_KEPT_SHARES`] entries
/// (a few bytes each); past that a view falls back to equal shares
/// (`None`), so no number of reloads grows the table further.
fn static_shares(shares: &[u16]) -> Option<&'static [u16]> {
    static KEPT: std::sync::Mutex<Vec<&'static [u16]>> = std::sync::Mutex::new(Vec::new());
    let want = crate::tools::layout::normalize_ratio(shares);
    let mut kept = KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(found) = kept.iter().find(|k| **k == want.as_slice()) {
        return Some(found);
    }
    if kept.len() >= MAX_KEPT_SHARES {
        return None;
    }
    let leaked: &'static [u16] = Box::leak(want.into_boxed_slice());
    kept.push(leaked);
    Some(leaked)
}

/// The keymap context of a pane by what it shows: the catalogue of design
/// section 6.5. Every widget is driven by the list keys (rows move the
/// selection, text scrolls). Text and key/value panes are no editor
/// widgets, so they have no caret or selection of their own: the ordinary
/// copy action copies the whole pane as shown.
fn pane_context(_pane: Option<&PaneModel>) -> Context {
    Context::List
}

/// The pane contexts a plugin view's keymap table must give way to
/// (`keymap::plugin`): every context [`pane_context`] can answer.
pub(crate) const PANE_CONTEXTS: &[Context] = &[Context::List];

/// An action as hexe's chrome shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShownAction {
    /// The plugin's id for it.
    pub id: String,
    /// Its cleaned label (the id when nothing is left of it).
    pub label: String,
    /// Why it cannot run now, if it cannot.
    pub blocked: Option<String>,
}

/// A view's title for hexe's chrome: cleaned and cut; the view id when
/// nothing is left of it.
pub(crate) fn display_title(spec: &ViewSpec) -> String {
    let title = clean_title(&spec.title, MAX_TITLE_CHARS);
    if title.is_empty() {
        spec.id.as_str().to_owned()
    } else {
        title
    }
}

/// The lens a view asks to be listed under (`ViewSpec::lens_hint`), when a
/// lens has that name (any case): `Traffic`, `Held`, `Map`, `Findings`,
/// `Signals`, `Jobs`, `Apprentice`. `None` for no hint and for a name no
/// lens has: the view is then a place only, and the Extensions tab says
/// the name is unknown (`plugin-views.md` sections 7 and 8).
pub(crate) fn hinted_lens(spec: &ViewSpec) -> Option<crate::shell::lens::Lens> {
    let hint = spec.lens_hint.as_ref()?;
    crate::shell::lens::Lens::ALL
        .into_iter()
        .find(|l| l.title().eq_ignore_ascii_case(hint.as_str()))
}

/// What the app knows about a plugin view's tab: its title from the
/// **spec** (never from a model, which could change it at will), no keymap
/// context of its own yet, the bare config key as its layout key, no lens
/// (a place), and one `Go to <title>` row, completed by the app with the
/// tab's id once it is registered.
pub(crate) fn descriptor(row: &ViewRow) -> TabDescriptor {
    TabDescriptor {
        title: Cow::Owned(display_title(&row.spec)),
        keymap_context: None,
        layout_key: Cow::Owned(row.key.clone()),
        category: None,
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(&[]),
    }
}

/// The `Go to <title>` row of a registered plugin tab.
pub(crate) fn place_row(title: &str, id: TabId) -> PaletteEntry {
    PaletteEntry {
        list: GoList::Place,
        rank: PLACE_RANK,
        label: Cow::Owned(title.to_owned()),
        action: Action::SelectTab(id),
        count: Count::None,
    }
}

/// A scroll position in a pane of wrapped lines: a line of the model and a
/// wrapped row within it. Wrapping one line is cheap; wrapping all of them
/// to count rows on every frame is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) struct Pos {
    /// The model's line (or key/value pair).
    pub line: usize,
    /// The wrapped row within it.
    pub sub: usize,
}

/// A pane's own state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PaneState {
    /// The selected row (lists and tables).
    sel: usize,
    /// The first row shown (lists and tables).
    top: usize,
    /// The first wrapped row shown (text and key/value panes).
    pos: Pos,
    /// The selection moved by key or click: keep it on screen.
    follow: bool,
    /// The rows the pane's body had in the last frame.
    rows: u16,
    /// The cells its body was wide.
    cols: u16,
}

/// A plugin view's tab.
#[derive(Debug)]
pub struct PluginTab {
    plugin: String,
    view: String,
    /// The cleaned title (tab bar, chip).
    tab_title: String,
    /// `<plugin>: <Title>` for the status line (which leads it with the
    /// marker).
    status_title: String,
    spec: ViewSpec,
    panes: PaneSet,
    /// The same panes stacked (the lens shell's one-column form).
    stacked: LayoutTree,
    /// The last frame drew the stacked form: the gutters the user drags
    /// and the keys that resize act on [`Self::stacked`].
    narrow: bool,
    model: Option<Arc<ViewModel>>,
    /// Which registration of the view the tab stands for: a reloaded
    /// plugin's view has another, and gets a new tab.
    generation: u64,
    /// Why the plugin failed; the body is the error pane while set.
    fault: Option<String>,
    /// The provider has not answered for two seconds.
    waiting: bool,
    /// The model was asked for.
    asked: bool,
    state: Vec<PaneState>,
    /// Each pane's cleaned title (the focused one is in the status line).
    titles: Vec<String>,
    /// The tab's own id, once the app registered it: what its
    /// [`Action::PluginView`]s carry.
    id: Option<TabId>,
    /// The view's keymap context (`[plugin-<plugin>-<view>]`), behind the
    /// pane's in the chain.
    ctx: Option<Context>,
    /// The plugin was told the tab is shown (`Opened`).
    shown: bool,
    /// When the provider turned overdue.
    waiting_since: Option<Instant>,
    /// It has been overdue for [`WAITING_LONG`].
    waiting_long: bool,
    /// The app draws plain glyphs (`[ui] glyphs = "plain"`): the marker
    /// in this tab's toasts and menu headings is `~`. Set by the app
    /// before it hands the tab an action ([`Self::set_plain_glyphs`]).
    plain: bool,
    /// The events queued for the plugin, oldest first (tests read what
    /// the user's keys and clicks became).
    #[cfg(test)]
    pub(crate) sent: Vec<ViewEvent>,
}

impl PluginTab {
    /// The tab of the view `row` announces.
    pub fn new(row: &ViewRow) -> Self {
        let spec = row.spec.clone();
        let n = spec.panes.len().clamp(1, MAX_PANES);
        let axis = match spec.split.axis {
            SplitAxis::Cols => Orientation::Cols,
            SplitAxis::Rows => Orientation::Rows,
        };
        let equal = EQUAL.get(n).copied().unwrap_or(&[100]);
        let specs = SPECS.get(..n).unwrap_or(&SPECS);
        // The view's declared split is the trees' default: what a reset
        // goes back to, and nothing to save until the user changes it.
        let shares = if spec.split.shares.len() == n {
            static_shares(&spec.split.shares).unwrap_or(equal)
        } else {
            equal
        };
        let tree = LayoutTree::flat(axis, shares, n);
        let stacked = LayoutTree::flat(Orientation::Rows, shares, n);
        let title = display_title(&spec);
        let mut tab = Self {
            plugin: row.plugin.clone(),
            view: row.view.clone(),
            status_title: format!(
                "{}: {}",
                crate::ui::ellipsize(&clean_title(&row.plugin, 64), PLUGIN_CELLS),
                crate::ui::ellipsize(&title, STATUS_TITLE_CELLS)
            ),
            tab_title: title,
            spec,
            panes: PaneSet::with_layout(specs, tree),
            stacked,
            narrow: false,
            model: None,
            generation: row.generation,
            fault: row.fault.clone(),
            waiting: false,
            asked: false,
            state: vec![PaneState::default(); n],
            titles: Vec::new(),
            id: None,
            ctx: None,
            shown: false,
            waiting_since: None,
            waiting_long: false,
            plain: false,
            #[cfg(test)]
            sent: Vec::new(),
        };
        tab.retitle();
        tab
    }

    /// The plugin's id.
    pub(crate) fn title_text(&self) -> &str {
        &self.tab_title
    }

    /// The plugin that owns the tab.
    pub(crate) fn plugin(&self) -> &str {
        &self.plugin
    }

    /// The lens the view is listed under, when its hint names one.
    pub(crate) fn lens(&self) -> Option<crate::shell::lens::Lens> {
        hinted_lens(&self.spec)
    }

    /// Which registration of the view this tab stands for.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Tells the tab which tab it is and which keymap context is its own
    /// (the app, once the tab is registered).
    pub(crate) fn bind(&mut self, id: TabId, ctx: Option<Context>) {
        self.id = Some(id);
        self.ctx = ctx;
    }

    /// The layout tree the screen shows: the stack under the lens shell
    /// below 100 cells, else the view's own split.
    fn shown_tree(&self) -> &LayoutTree {
        if self.narrow {
            &self.stacked
        } else {
            self.panes.layout()
        }
    }

    /// [`Self::shown_tree`], mutably.
    fn shown_tree_mut(&mut self) -> &mut LayoutTree {
        if self.narrow {
            &mut self.stacked
        } else {
            self.panes.layout_mut()
        }
    }

    /// Tells the tab which marker the app draws (plain glyphs or not), so
    /// what the tab says and lists carries the same one.
    pub(crate) fn set_plain_glyphs(&mut self, plain: bool) {
        self.plain = plain;
    }

    /// The view's keymap context.
    pub(crate) fn keymap_context(&self) -> Option<Context> {
        self.ctx
    }

    /// True once the provider has been overdue for [`WAITING_LONG`].
    pub(crate) fn waiting_long(&self) -> bool {
        self.waiting && self.waiting_long
    }

    /// The view's actions as the chrome shows them, in the model's order:
    /// none while the plugin is faulted or before the first model. An id
    /// the model names twice is listed once (the first), so a button, a
    /// menu row and a key always mean the same action.
    pub(crate) fn actions(&self) -> Vec<ShownAction> {
        if self.fault.is_some() {
            return Vec::new();
        }
        let Some(model) = &self.model else {
            return Vec::new();
        };
        let mut out: Vec<ShownAction> = Vec::new();
        for a in &model.actions {
            if out.iter().any(|o| o.id == a.id.as_str()) {
                continue;
            }
            out.push(ShownAction {
                id: a.id.as_str().to_owned(),
                label: Self::label_of(a),
                blocked: self.blocked(a),
            });
        }
        out
    }

    /// True when the engine dropped actions past the cap.
    pub(crate) fn actions_truncated(&self) -> bool {
        self.model.as_ref().is_some_and(|m| m.actions_truncated)
    }

    /// An action's label for hexe's chrome: cleaned (no hidden character,
    /// nothing that reads as a button's or a menu's own frame); its id
    /// when nothing is left.
    fn label_of(a: &ActionDecl) -> String {
        let label = clean_label(&a.label, MAX_LABEL_CHARS);
        if label.is_empty() {
            a.id.as_str().to_owned()
        } else {
            label
        }
    }

    /// Why `a` cannot run now: the plugin is not answering, or the model
    /// says so (its reason cleaned; `unavailable` when it gives none).
    fn blocked(&self, a: &ActionDecl) -> Option<String> {
        if self.waiting {
            return Some(format!("{} is not answering", self.plugin_short()));
        }
        if a.enabled {
            return None;
        }
        let reason = a
            .reason
            .as_deref()
            .map(|r| clean_label(r, MAX_LABEL_CHARS))
            .unwrap_or_default();
        Some(if reason.is_empty() {
            NO_REASON.to_owned()
        } else {
            reason
        })
    }

    /// The action of this tab that runs the plugin's `id`.
    pub(crate) fn run_action(&self, id: &str) -> Option<Action> {
        self.id.map(|tab| Action::PluginView {
            tab,
            action: id.to_owned(),
        })
    }

    /// Queues `event` for the plugin. Returns at once: the engine runs it
    /// on the plugin's worker. Nothing is sent to a faulted plugin.
    fn tell(&mut self, event: ViewEvent, cx: &mut ToolCx) {
        if self.fault.is_some() {
            return;
        }
        #[cfg(test)]
        self.sent.push(event.clone());
        if let Some(engine) = cx.engine() {
            engine.plugin_views().event(&self.plugin, &self.view, event);
        }
    }

    /// A toast about this tab's plugin (about its action `label`, if
    /// one), attributed and cut to the toast budget ([`attributed`]).
    fn say(&self, label: Option<&str>, text: &str, cx: &mut ToolCx) {
        cx.toast(
            attributed(marker_for(self.plain), &self.plugin, label, text),
            ToastLevel::Info,
        );
    }

    /// What running the action `id` would say now if it cannot run (the
    /// toast of its button), with `marker`; `None` when it can run or the
    /// view has no such action.
    pub(crate) fn why_not(&self, id: &str, marker: &str) -> Option<String> {
        let a = self.actions().into_iter().find(|a| a.id == id)?;
        let reason = a.blocked?;
        let text = if reason == NO_REASON {
            NO_REASON.to_owned()
        } else {
            format!("· {reason}")
        };
        Some(attributed(marker, &self.plugin, Some(&a.label), &text))
    }

    /// What running the action `label` says while it cannot run, for
    /// `reason`: `◇ <plugin>: <label> · <reason>`. The reason says that
    /// it cannot run, so the word `unavailable` only stands where the
    /// model gave none (TV5: it cost the names their room).
    fn unavailable(&self, label: &str, reason: &str) -> String {
        let text = if reason == NO_REASON {
            NO_REASON.to_owned()
        } else {
            format!("· {reason}")
        };
        attributed(marker_for(self.plain), &self.plugin, Some(label), &text)
    }

    /// Pane `pane` as a `Rows` pane, if it is one.
    pub(crate) fn rows_pane(&self, pane: usize) -> Option<&RowsPane> {
        match self.pane(pane)? {
            PaneModel::Rows(r) => Some(r),
            _ => None,
        }
    }

    /// The key of row `n` of a `Rows` pane, when it has a usable one.
    pub(crate) fn row_key(&self, pane: usize, n: usize) -> Option<&str> {
        let row = self.rows_pane(pane)?.rows.get(n)?;
        row.is_keyed().then_some(row.key.as_str())
    }

    /// The view actions row `n` of a `Rows` pane offers, in the row's
    /// order, as the chrome shows them (a blocked one keeps its reason).
    /// None for a row without a key: the plugin could not be told which.
    pub(crate) fn row_actions(&self, pane: usize, n: usize) -> Vec<ShownAction> {
        let Some(row) = self.rows_pane(pane).and_then(|r| r.rows.get(n)) else {
            return Vec::new();
        };
        if !row.is_keyed() {
            return Vec::new();
        }
        let shown = self.actions();
        row.actions
            .iter()
            .filter_map(|id| shown.iter().find(|a| a.id == id.as_str()).cloned())
            .collect()
    }

    /// The action of this tab that runs the view action `id` on the row
    /// keyed `key` of pane `pane`.
    pub(crate) fn row_action(&self, pane: usize, key: &str, id: &str) -> Option<Action> {
        self.id.map(|tab| Action::PluginRow {
            tab,
            pane,
            key: key.to_owned(),
            action: id.to_owned(),
        })
    }

    /// The selected row's actions with what runs each (the row menu and
    /// the palette): the focused pane's, when it is a `Rows` pane.
    pub(crate) fn selected_row_actions(&self) -> Vec<(Action, ShownAction)> {
        let pane = self.panes.focus();
        let n = self.selected(pane);
        let Some(key) = self.row_key(pane, n) else {
            return Vec::new();
        };
        self.row_actions(pane, n)
            .into_iter()
            .filter_map(|a| Some((self.row_action(pane, key, &a.id)?, a)))
            .collect()
    }

    /// Runs the view action `id` on the row keyed `key` of pane `pane`: a
    /// `RowInvoke` event, unless the row is gone, does not offer it, or it
    /// cannot run now, which a toast says.
    fn run_row(&mut self, pane: usize, key: &str, id: &str, cx: &mut ToolCx) -> Handled {
        if self.waiting && self.fault.is_none() {
            self.say(None, "not answering", cx);
            return Handled::Yes;
        }
        let Some(n) = self.rows_pane(pane).and_then(|r| r.position(key)) else {
            self.say(None, "· that row is gone", cx);
            return Handled::Yes;
        };
        match self.row_actions(pane, n).into_iter().find(|a| a.id == id) {
            None => self.say(
                Some(&crate::ui::escape::escaped_text(id)),
                "· not offered on this row",
                cx,
            ),
            Some(ShownAction {
                label,
                blocked: Some(reason),
                ..
            }) => cx.toast(self.unavailable(&label, &reason), ToastLevel::Info),
            Some(a) => self.tell(
                ViewEvent::RowInvoke {
                    pane,
                    key: key.to_owned(),
                    action: hexe_core::plugin::view::ActionId(a.id),
                },
                cx,
            ),
        }
        Handled::Yes
    }

    /// The selected row's actions as menu rows, under a heading that says
    /// whose they are and that they act on the row.
    fn row_entries(&self) -> Vec<Entry> {
        let actions = self.selected_row_actions();
        if actions.is_empty() {
            return Vec::new();
        }
        let mut entries = vec![Entry::Header(format!(
            "{} {} · row",
            marker_for(self.plain),
            self.plugin_short()
        ))];
        for (action, a) in actions {
            let mut item = Item::new(action).label(crate::ui::ellipsize(&a.label, 40));
            if let Some(reason) = a.blocked {
                let says = self.unavailable(&a.label, &reason);
                item = item.disabled_because(reason).says(says);
            }
            entries.push(item.into());
        }
        entries
    }

    /// Runs the plugin's action `id`: an `Invoke` event, unless the view
    /// has no such action now or it cannot run, which a toast says.
    fn invoke(&mut self, id: &str, cx: &mut ToolCx) -> Handled {
        // Nothing is queued behind a call that does not return: the one
        // reason, short enough to be read whole.
        if self.waiting && self.fault.is_none() {
            self.say(None, "not answering", cx);
            return Handled::Yes;
        }
        let found = self.actions().into_iter().find(|a| a.id == id);
        match found {
            None => self.say(
                Some(&crate::ui::escape::escaped_text(id)),
                "· no such action",
                cx,
            ),
            Some(ShownAction {
                label,
                blocked: Some(reason),
                ..
            }) => cx.toast(self.unavailable(&label, &reason), ToastLevel::Info),
            Some(a) => self.tell(
                ViewEvent::Invoke {
                    action: hexe_core::plugin::view::ActionId(a.id),
                },
                cx,
            ),
        }
        Handled::Yes
    }

    /// Enter or a double click: activates the selected row of the focused
    /// pane, when it has rows.
    fn activate(&mut self, cx: &mut ToolCx) -> Handled {
        let pane = self.panes.focus();
        if self.fault.is_some()
            || !self.selectable(pane)
            || self.pane(pane).is_none_or(PaneModel::is_empty)
        {
            return Handled::No;
        }
        if self.waiting {
            self.say(None, "not answering", cx);
            return Handled::Yes;
        }
        let row = self.selected(pane);
        if self.rows_pane(pane).is_some() {
            // A row without a key cannot be named to the plugin.
            if let Some(key) = self.row_key(pane, row).map(str::to_owned) {
                self.tell(ViewEvent::RowActivate { pane, key }, cx);
            }
            return Handled::Yes;
        }
        self.tell(ViewEvent::Activate { pane, row }, cx);
        Handled::Yes
    }

    /// The rows the plugin's actions take in a menu: a muted heading that
    /// says whose they are, then one row per action (a disabled one keeps
    /// its reason), and the notice when the engine dropped some.
    fn action_entries(&self) -> Vec<Entry> {
        let actions = self.actions();
        if actions.is_empty() {
            return Vec::new();
        }
        let mut entries = vec![Entry::Header(format!(
            "{} {}",
            marker_for(self.plain),
            self.plugin_short()
        ))];
        for a in actions {
            let Some(action) = self.run_action(&a.id) else {
                continue;
            };
            let mut item = Item::new(action).label(crate::ui::ellipsize(&a.label, 40));
            if let Some(reason) = a.blocked {
                // Chosen anyway, the row says why in the words the
                // button uses, which name the plugin (QA-2551): the
                // menu's own `<label>: <reason>` would read as hexe's.
                // The menu stays open, as for every disabled row
                // (interaction.md §8 #6).
                let says = self.unavailable(&a.label, &reason);
                item = item.disabled_because(reason).says(says);
            }
            entries.push(item.into());
        }
        if self.actions_truncated() {
            entries.push(Entry::Header("! first 32 actions shown".to_owned()));
        }
        entries
    }

    /// Opens the actions menu, or says there is none.
    fn open_actions_menu(&mut self, cx: &mut ToolCx) -> Handled {
        let entries = self.action_entries();
        if entries.is_empty() {
            let why = if self.fault.is_some() {
                "it failed"
            } else {
                "it offers none"
            };
            self.say(None, &format!("no actions · {why}"), cx);
        } else {
            cx.request(AppRequest::OpenMenu(entries));
        }
        Handled::Yes
    }

    /// Reloads the plugin that owns this tab (the error pane's way out):
    /// the Extensions tab asks the engine, which clears the fault and
    /// registers the plugin again. The tab comes back under the same key.
    fn reload(&mut self, cx: &mut ToolCx) -> Handled {
        if cx.engine().is_none() {
            cx.toast(
                "Plugins unavailable · hexe is still starting",
                ToastLevel::Info,
            );
            return Handled::Yes;
        }
        cx.request(AppRequest::ExtensionsPlugin {
            cmd: crate::tools::extensions::actions::ExtensionsCmd::Reload,
            plugin: self.plugin.clone(),
        });
        self.say(None, "reloading…", cx);
        Handled::Yes
    }

    /// What the focused pane shows, as text: the selected row of a list
    /// or table, the whole of a text or key/value pane. As drawn: hidden
    /// characters are the escapes the pane shows, never the characters.
    pub(crate) fn shown_text(&self) -> Option<(String, &'static str)> {
        let pane = self.panes.focus();
        let line = |l: &hexe_core::plugin::view::StyledLine| -> String {
            text::cells(l).iter().map(|c| c.text.as_str()).collect()
        };
        let row = |l: &hexe_core::plugin::view::StyledLine| -> String {
            text::row_cells(l).iter().map(|c| c.text.as_str()).collect()
        };
        match self.pane(pane)? {
            PaneModel::List { rows, .. } => {
                rows.get(self.selected(pane)).map(|r| (row(r), "row text"))
            }
            PaneModel::Table { rows, .. } => rows.get(self.selected(pane)).map(|r| {
                let cells: Vec<String> = r.iter().map(row).collect();
                (cells.join("  "), "row text")
            }),
            PaneModel::Rows(r) => r.rows.get(self.selected(pane)).map(|r| {
                let cells: Vec<String> = r.cells.iter().map(row).collect();
                (cells.join("  "), "row text")
            }),
            PaneModel::Text { lines, .. } if !lines.is_empty() => {
                let all: Vec<String> = lines.iter().map(line).collect();
                Some((all.join("\n"), "pane text"))
            }
            PaneModel::KeyValue { pairs, .. } if !pairs.is_empty() => {
                let all: Vec<String> = pairs
                    .iter()
                    .map(|(k, v)| {
                        let label: String = text::plain_cells(k, Default::default())
                            .iter()
                            .map(|c| c.text.as_str())
                            .collect();
                        format!("{label}  {}", line(v))
                    })
                    .collect();
                Some((all.join("\n"), "pane text"))
            }
            _ => None,
        }
    }

    /// What the copy action would copy from the focused pane, without
    /// building it (the status bar asks on every frame): a row's text, a
    /// whole pane's, or nothing.
    fn copy_what(&self) -> Option<&'static str> {
        let pane = self.panes.focus();
        match self.pane(pane)? {
            p @ (PaneModel::List { .. } | PaneModel::Table { .. } | PaneModel::Rows(_))
                if !p.is_empty() =>
            {
                Some("row text")
            }
            p @ (PaneModel::Text { .. } | PaneModel::KeyValue { .. }) if !p.is_empty() => {
                Some("pane text")
            }
            _ => None,
        }
    }

    /// True when the view offers an action now.
    fn has_actions(&self) -> bool {
        self.fault.is_none() && self.model.as_ref().is_some_and(|m| !m.actions.is_empty())
    }

    /// The copy action on a plugin pane.
    fn copy(&mut self, cx: &mut ToolCx) -> Handled {
        if self.fault.is_some() {
            return Handled::No;
        }
        match self.shown_text() {
            Some((text, what)) => cx.request(AppRequest::Copy { text, what }),
            None => cx.toast("Nothing to copy here", ToastLevel::Info),
        }
        Handled::Yes
    }

    /// The model on screen.
    pub(crate) fn model(&self) -> Option<&ViewModel> {
        self.model.as_deref()
    }

    /// Why the plugin failed, while it is faulted.
    pub(crate) fn fault(&self) -> Option<&str> {
        self.fault.as_deref()
    }

    /// True while the provider is overdue.
    pub(crate) fn is_waiting(&self) -> bool {
        self.waiting
    }

    /// The selected row of pane `pane`.
    pub(crate) fn selected(&self, pane: usize) -> usize {
        self.state.get(pane).map_or(0, |s| s.sel)
    }

    /// The plugin id as a state notice names it (16 cells at most).
    fn plugin_short(&self) -> String {
        crate::ui::ellipsize(&clean_title(&self.plugin, 64), PLUGIN_CELLS)
    }

    /// Panes the view declares (1 to 4).
    fn pane_count(&self) -> usize {
        self.state.len()
    }

    /// The model of pane `pane`, if the model has one.
    fn pane(&self, pane: usize) -> Option<&PaneModel> {
        self.model.as_ref()?.panes.get(pane)
    }

    /// Recomputes the cleaned pane titles (the model may replace a
    /// declared one).
    fn retitle(&mut self) {
        self.titles = (0..self.pane_count())
            .map(|i| {
                let declared = self.spec.panes.get(i).map(|p| p.title.as_str());
                let raw = self
                    .pane(i)
                    .and_then(PaneModel::title)
                    .or(declared)
                    .unwrap_or_default();
                let title = clean_title(raw, MAX_PANE_TITLE_CHARS);
                if title.is_empty() {
                    format!("Pane {}", i + 1)
                } else {
                    title
                }
            })
            .collect();
    }

    /// The cleaned title of pane `pane`.
    fn pane_title(&self, pane: usize) -> &str {
        self.titles.get(pane).map_or("", String::as_str)
    }

    /// Asks the engine for the model, once, unless the plugin is faulted.
    fn ask(&mut self, cx: &mut ToolCx) {
        if self.asked || self.fault.is_some() {
            return;
        }
        if let Some(engine) = cx.engine() {
            engine.plugin_views().model(&self.plugin, &self.view);
            self.asked = true;
        }
    }

    /// Takes a new model: the selection stays on its row index, clamped;
    /// in a `Rows` pane on its row's key while the new model has it.
    fn set_model(&mut self, model: Arc<ViewModel>) {
        // An older model than the one shown is a late answer: skip it.
        if self.model.as_ref().is_some_and(|m| m.rev > model.rev) {
            return;
        }
        let keys: Vec<Option<String>> = (0..self.pane_count())
            .map(|i| self.row_key(i, self.selected(i)).map(str::to_owned))
            .collect();
        self.model = Some(model);
        for (i, key) in keys.into_iter().enumerate() {
            let at = key.and_then(|k| self.rows_pane(i).and_then(|r| r.position(&k)));
            if let (Some(at), Some(st)) = (at, self.state.get_mut(i)) {
                if st.sel != at {
                    st.sel = at;
                    st.follow = true;
                }
            }
        }
        self.waiting = false;
        self.waiting_since = None;
        self.waiting_long = false;
        for i in 0..self.pane_count() {
            let len = self.pane(i).map_or(0, PaneModel::len);
            if let Some(st) = self.state.get_mut(i) {
                st.sel = st.sel.min(len.saturating_sub(1));
                st.top = st.top.min(len.saturating_sub(1));
                st.pos.line = st.pos.line.min(len.saturating_sub(1));
            }
        }
        self.retitle();
    }

    /// Follows the engine's word on this view.
    fn on_views(&mut self, row: &ViewRow, cx: &mut ToolCx) {
        let was_faulted = self.fault.is_some();
        self.fault = row.fault.clone();
        if self.fault.is_some() {
            self.waiting = false;
            self.waiting_since = None;
            self.waiting_long = false;
        } else if was_faulted {
            // Reloaded: what is cached is from before the fault.
            self.asked = false;
        }
        self.ask(cx);
    }

    /// True when pane `pane` has rows to select.
    fn selectable(&self, pane: usize) -> bool {
        matches!(
            self.pane(pane),
            Some(PaneModel::List { .. } | PaneModel::Table { .. } | PaneModel::Rows(_))
        )
    }

    /// The first row a list or table of `len` rows shows in `rows` rows.
    fn list_top(&self, pane: usize, len: usize, rows: usize) -> usize {
        let Some(st) = self.state.get(pane) else {
            return 0;
        };
        let mut top = st.top.min(len.saturating_sub(rows.max(1)));
        if st.follow && rows > 0 {
            if st.sel < top {
                top = st.sel;
            } else if st.sel >= top + rows {
                top = st.sel + 1 - rows;
            }
        }
        top
    }

    /// Wrapped rows line `line` of pane `pane` takes at `cols` cells.
    fn rows_of(&self, pane: usize, line: usize, cols: u16) -> usize {
        match self.pane(pane) {
            Some(PaneModel::Text { lines, .. }) => lines
                .get(line)
                .map_or(1, |l| text::wrap(&text::cells(l), cols).len()),
            Some(PaneModel::KeyValue { pairs, .. }) => {
                let (_, value) = render::key_value_widths(pairs, cols);
                pairs
                    .get(line)
                    .map_or(1, |(_, v)| text::wrap(&render::value_cells(v), value).len())
            }
            _ => 1,
        }
    }

    /// The last position a wrapped pane can scroll to: the one that puts
    /// its last row on the body's last row.
    fn max_pos(&self, pane: usize, rows: u16, cols: u16) -> Pos {
        let len = self.pane(pane).map_or(0, PaneModel::len);
        let mut need = usize::from(rows.max(1));
        let mut line = len;
        while line > 0 {
            line -= 1;
            let r = self.rows_of(pane, line, cols).max(1);
            if r >= need {
                return Pos {
                    line,
                    sub: r - need,
                };
            }
            need -= r;
        }
        Pos::default()
    }

    /// Where a wrapped pane is scrolled to in a body of `rows` by `cols`.
    fn pos(&self, pane: usize, rows: u16, cols: u16) -> Pos {
        let at = self.state.get(pane).map_or(Pos::default(), |s| s.pos);
        at.min(self.max_pos(pane, rows, cols))
    }

    /// Scrolls a wrapped pane by `delta` rows.
    fn scroll_wrapped(&mut self, pane: usize, delta: i32) {
        let Some(st) = self.state.get(pane) else {
            return;
        };
        let (rows, cols) = (st.rows, st.cols);
        let max = self.max_pos(pane, rows, cols);
        let mut pos = st.pos.min(max);
        for _ in 0..delta.unsigned_abs().min(100_000) {
            if delta > 0 {
                if pos >= max {
                    break;
                }
                if pos.sub + 1 < self.rows_of(pane, pos.line, cols) {
                    pos.sub += 1;
                } else {
                    pos = Pos {
                        line: pos.line + 1,
                        sub: 0,
                    };
                }
            } else if pos.sub > 0 {
                pos.sub -= 1;
            } else if pos.line > 0 {
                pos.line -= 1;
                pos.sub = self.rows_of(pane, pos.line, cols).saturating_sub(1);
            } else {
                break;
            }
        }
        if let Some(st) = self.state.get_mut(pane) {
            st.pos = pos.min(max);
        }
    }

    /// Moves the selection of a list or table to `row` (clamped) and, if
    /// it moved, tells the plugin.
    fn select(&mut self, pane: usize, row: usize, cx: &mut ToolCx) {
        let len = self.pane(pane).map_or(0, PaneModel::len);
        let mut moved = None;
        if let Some(st) = self.state.get_mut(pane) {
            let next = row.min(len.saturating_sub(1));
            if next != st.sel && len > 0 {
                moved = Some(next);
            }
            st.sel = next;
            st.follow = true;
        }
        if let Some(row) = moved {
            if self.rows_pane(pane).is_some() {
                // A `Rows` pane names the row by its key (none: untold).
                if let Some(key) = self.row_key(pane, row).map(str::to_owned) {
                    self.tell(ViewEvent::RowSelect { pane, key }, cx);
                }
            } else {
                self.tell(ViewEvent::Select { pane, row }, cx);
            }
        }
    }

    /// Moves the focused pane by `delta` rows: the selection of a list or
    /// table, the scroll position of text.
    fn move_by(&mut self, delta: i32, cx: &mut ToolCx) -> Handled {
        let pane = self.panes.focus();
        if self.fault.is_some() || self.pane(pane).is_none() {
            return Handled::Yes;
        }
        if self.selectable(pane) {
            let sel = self.state.get(pane).map_or(0, |s| s.sel);
            let next = i64::try_from(sel)
                .unwrap_or(i64::MAX)
                .saturating_add(i64::from(delta))
                .max(0);
            self.select(pane, usize::try_from(next).unwrap_or(usize::MAX), cx);
        } else {
            self.scroll_wrapped(pane, delta);
        }
        Handled::Yes
    }

    /// Jumps the focused pane to its first (`top`) or last row.
    fn jump(&mut self, top: bool, cx: &mut ToolCx) -> Handled {
        let pane = self.panes.focus();
        if self.selectable(pane) {
            self.select(pane, if top { 0 } else { usize::MAX }, cx);
        } else if let Some(st) = self.state.get_mut(pane) {
            // The frame clamps the far end to what the pane holds.
            st.pos = if top {
                Pos::default()
            } else {
                Pos {
                    line: usize::MAX,
                    sub: usize::MAX,
                }
            };
        }
        Handled::Yes
    }

    /// A click: on a row it focuses the pane and selects the row, on a pane
    /// it focuses it. True when it was on a row.
    fn on_click(&mut self, at: &MouseAt, cx: &mut ToolCx) -> bool {
        if let Some(HitTarget::Row { pane, row, .. }) = &at.target {
            if self.fault.is_none() && self.panes.set_focus(*pane) {
                self.select(*pane, usize::try_from(*row).unwrap_or(usize::MAX), cx);
                return true;
            }
        }
        handle_pane_navigation(&mut self.panes, &Action::Click(at.clone()));
        false
    }
}

impl ToolView for PluginTab {
    /// A plugin tab is no built-in tool, and [`ToolId`] has no variant for
    /// one. It answers with the built-in that owns plugins; code that
    /// needs to know which **built-in** is active asks the registry's key
    /// (`AppState::active_builtin`), where a plugin tab is `None`.
    fn id(&self) -> ToolId {
        ToolId::Extensions
    }

    fn title(&self) -> &str {
        &self.status_title
    }

    fn plugin_spec(&self) -> Option<&ViewSpec> {
        Some(&self.spec)
    }

    fn plugin_tab(&self) -> Option<&PluginTab> {
        Some(self)
    }

    fn plugin_tab_mut(&mut self) -> Option<&mut PluginTab> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    // ---- the split: both forms resize, and both are saved (TV5) -----------

    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST6.1: the tab is on the semantic tree (`tree.rs`).
        tree::lens_tree(self)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        // The pane's keys first, then the view's own table: a plugin's key
        // never takes one the pane has.
        let mut chain = vec![pane_context(self.pane(pane))];
        chain.extend(self.ctx);
        chain
    }

    fn focused_title(&self) -> &str {
        if self.fault.is_some() {
            // The error pane is the whole body; no pane of the view shows.
            return "Error";
        }
        self.pane_title(self.panes.focus())
    }

    fn hints(&self) -> &'static [Hint] {
        if self.has_actions() {
            HINTS
        } else {
            &[]
        }
    }

    fn context_menu(&self, _at: &MenuTarget) -> Option<Menu> {
        if self.fault.is_some() || self.model.is_none() {
            return None;
        }
        // The selected row's actions lead, then the view's, each under a
        // heading that says whose they are; hexe's own rows follow (the
        // app puts a row's pivots first, from its entity).
        let mut entries = self.row_entries();
        entries.extend(self.action_entries());
        if let Some(what) = self.copy_what() {
            entries.push(Entry::Separator);
            entries.push(
                Item::new(Action::Copy)
                    .label(if what == "row text" {
                        "Copy row text"
                    } else {
                        "Copy pane text"
                    })
                    .into(),
            );
        }
        (!entries.is_empty()).then(|| Menu::new(entries))
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        // A right press on a row selects it first, so the menu and the
        // plugin agree on what it acts on.
        self.on_click(at, cx);
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            EngineNotice::PluginViews(update) => {
                let mine = update
                    .views
                    .iter()
                    .find(|v| v.plugin == self.plugin && v.view == self.view);
                if let Some(row) = mine {
                    self.on_views(row, cx);
                }
            }
            EngineNotice::PluginView {
                plugin,
                view,
                model,
                ..
            } if *plugin == self.plugin && *view == self.view => match model {
                ViewUpdate::Model(m) => self.set_model(Arc::clone(m)),
                ViewUpdate::Waiting => {
                    if self.fault.is_none() && !self.waiting {
                        self.waiting = true;
                        self.waiting_since = Some(cx.now());
                        self.waiting_long = false;
                    }
                }
                ViewUpdate::Failed(msg) => {
                    self.fault = Some(msg.clone());
                    self.waiting = false;
                    self.waiting_since = None;
                    self.waiting_long = false;
                }
            },
            _ => {}
        }
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        match action {
            Action::FocusNext | Action::FocusPrev => {
                handle_pane_navigation(&mut self.panes, action)
            }
            Action::ScrollUp => self.move_by(-1, cx),
            Action::ScrollDown => self.move_by(1, cx),
            Action::PageUp => self.move_by(-PAGE_LINES, cx),
            Action::PageDown => self.move_by(PAGE_LINES, cx),
            Action::ScrollTop => self.jump(true, cx),
            Action::ScrollBottom => self.jump(false, cx),
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE => match key {
                Key::Up => self.move_by(-1, cx),
                Key::Down => self.move_by(1, cx),
                Key::PageUp => self.move_by(-PAGE_LINES, cx),
                Key::PageDown => self.move_by(PAGE_LINES, cx),
                Key::Home => self.jump(true, cx),
                Key::End => self.jump(false, cx),
                _ => Handled::No,
            },
            Action::Click(at) | Action::TripleClick(at) => {
                self.on_click(at, cx);
                Handled::Yes
            }
            // A double click on a row is Enter on it.
            Action::DoubleClick(at) => {
                if self.on_click(at, cx) {
                    self.activate(cx);
                }
                Handled::Yes
            }
            Action::Confirm => self.activate(cx),
            // Only this tab's own actions: an action naming another tab
            // (a stale key, a stale button) is not this view's to run.
            Action::PluginView { tab, action } if Some(*tab) == self.id => self.invoke(action, cx),
            Action::PluginRow {
                tab,
                pane,
                key,
                action,
            } if Some(*tab) == self.id => self.run_row(*pane, key, action, cx),
            Action::PluginViewActions => self.open_actions_menu(cx),
            Action::PluginViewReload => self.reload(cx),
            Action::Copy => self.copy(cx),
            _ => Handled::No,
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        // A3: a text or key/value pane's bar is in lines: it shows line
        // `to` at the top.
        if let (false, Some((to, _))) = (
            self.selectable(pane),
            crate::ui::kit::scrollbar::asked(wheel),
        ) {
            if let Some(st) = self.state.get(pane) {
                let max = self.max_pos(pane, st.rows, st.cols);
                let to = Pos {
                    line: usize::try_from(to).unwrap_or(usize::MAX),
                    sub: 0,
                };
                if let Some(st) = self.state.get_mut(pane) {
                    st.pos = to.min(max);
                }
            }
            return;
        }
        if self.selectable(pane) {
            // The wheel moves the window, not the selection.
            let len = self.pane(pane).map_or(0, PaneModel::len);
            if let Some(st) = self.state.get_mut(pane) {
                let rows = usize::from(st.rows.max(1));
                let max = len.saturating_sub(rows);
                let next = i64::try_from(st.top)
                    .unwrap_or(i64::MAX)
                    .saturating_add(i64::from(delta))
                    .max(0);
                st.top = usize::try_from(next).unwrap_or(usize::MAX).min(max);
                st.follow = false;
            }
        } else {
            self.scroll_wrapped(pane, delta);
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        // Which form the frame drew: its gutters are the ones on screen.
        self.narrow = hits.notes_for(index).any(|(slot, _)| slot == STACKED_NOTE);
        // What the frame just drew becomes the stored state, so the next
        // key or wheel step starts from what is on screen.
        let notes: Vec<(usize, Rect)> = hits
            .notes_for(index)
            .filter_map(|(slot, note)| match note {
                LayoutNote::Area(r) if slot < MAX_PANES => Some((slot, r)),
                _ => None,
            })
            .collect();
        for (pane, body) in notes {
            let len = self.pane(pane).map_or(0, PaneModel::len);
            let selectable = self.selectable(pane);
            let top = self.list_top(pane, len, usize::from(body.height));
            let pos = self.pos(pane, body.height, body.width);
            if let Some(st) = self.state.get_mut(pane) {
                st.rows = body.height;
                st.cols = body.width;
                if selectable {
                    st.top = top;
                    st.follow = false;
                } else {
                    st.pos = pos;
                }
            }
        }
        false
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Lifecycle for PluginTab {
    fn on_show(&mut self, cx: &mut ToolCx) {
        self.shown = true;
        self.tell(ViewEvent::Opened, cx);
    }

    fn on_hide(&mut self, cx: &mut ToolCx) {
        if self.shown {
            self.shown = false;
            self.tell(ViewEvent::Closed, cx);
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.waiting_since
            .filter(|_| self.waiting && !self.waiting_long)
            .and_then(|since| since.checked_add(WAITING_LONG))
    }

    fn on_tick(&mut self, now: Instant, _cx: &mut ToolCx) {
        let overdue = self
            .waiting_since
            .is_some_and(|since| now.saturating_duration_since(since) >= WAITING_LONG);
        if self.waiting && overdue {
            self.waiting_long = true;
        }
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        self.ask(cx);
    }
}

impl crate::tools::LensData for PluginTab {
    fn strip_row(&self) -> bool {
        true
    }

    fn context_line<'a>(&'a self, _cx: &RenderCx) -> ContextLine<'a> {
        // The tab draws its own row 0: its chip carries a runtime title and
        // the plugin marker, which the shared line's `&'static` chip cannot.
        let mut line = ContextLine::chip("Plugin");
        line.owned = true;
        line
    }
}

impl crate::tools::Resizable for PluginTab {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    fn split_ratio(&self) -> Vec<u16> {
        self.shown_tree().snapshot()
    }

    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        self.shown_tree_mut().restore(ratio);
    }

    fn split_boundary_horizontal(&self, boundary: usize, area: Rect) -> bool {
        self.shown_tree().boundary_horizontal(boundary, area)
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        let _ = self.shown_tree_mut().resize(boundary, delta_cells, area);
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: Rect) {
        let focus = self.panes.focus();
        let _ = self.shown_tree_mut().resize_pane(focus, delta_cells, area);
    }

    fn toggle_split(&mut self) {
        // The stack is a stack: only the view's own split turns.
        if !self.narrow {
            let focus = self.panes.focus();
            let _ = self.panes.layout_mut().turn_pane(focus);
        }
    }

    fn reset_split(&mut self, boundary: usize) {
        let _ = self.shown_tree_mut().reset(boundary);
    }

    fn layout_views(&self) -> &'static [&'static str] {
        LAYOUT_VIEWS
    }

    fn view_tree(&self, view: usize) -> Option<&LayoutTree> {
        match view {
            0 => Some(self.panes.layout()),
            1 => Some(&self.stacked),
            _ => None,
        }
    }

    fn view_tree_mut(&mut self, view: usize) -> Option<&mut LayoutTree> {
        match view {
            0 => Some(self.panes.layout_mut()),
            1 => Some(&mut self.stacked),
            _ => None,
        }
    }
}
