//! Command palette state: a fuzzy filter over [`Action::all`].
//!
//! Rows read `Category: Title` (UX spec section 2) and are ranked by match
//! score, with pure navigation primitives (`Move up`, `Confirm`, …) always
//! last because running them from the palette does nothing useful. With an
//! empty query the rows are grouped instead (shell spec section 7): the
//! active tool's category, Message, Navigation, the other tools,
//! Application with `Quit hexe` last, then the primitives. So the default
//! row is never Quit. The matcher is a small dependency-free subsequence
//! scorer.
//!
//! J1 polish (shell spec section 7, R13): a `Go to <Tool>` tab switch and
//! another action titled `Go to <Tool>` are one row ([`Entry::also`]) carrying
//! both actions' chords, and rows whose action has no binding in the
//! chain the palette opened over ([`Palette::unbound_here`]: palette-only
//! actions, and those bound in other contexts, drawn dimmed as `Ctrl+Space
//! in Recast`) rank after the rows bound here within each group.
//!
//! ST3 (`semantic-tree.md` §7): over a view drawn from the semantic tree
//! (Recast) the rows its focus path offers are grouped by node like the
//! help overlay's: they read `Recast · Request: Title` and, with an empty
//! query, lead deepest node first ([`Palette::nodes`]).

use std::collections::BTreeSet;

use crate::action::{Action, Category, HistoryAction, ScrollDir, ScryCmd};
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::line_input::LineInput;

pub use hexe_core::fuzzy::fuzzy_match;

/// Rows moved by page up / page down.
const PAGE: usize = 8;
/// Longest query kept (paste can be huge).
const MAX_QUERY_CHARS: usize = 120;

/// The text a palette row shows and is matched against, for a palette
/// opened over the tool in `home`: the shared history/table actions take
/// that tool's category (QA-104); `None` uses each action's own category.
pub fn row_label_in(action: &Action, home: Option<Category>) -> String {
    let category = display_category(action, home).title();
    let title = action.title();
    // A title that already names its category (`Settings: Mouse`) is not
    // prefixed twice (QA-2713).
    if title
        .strip_prefix(category)
        .is_some_and(|rest| rest.starts_with(": "))
    {
        return title.to_string();
    }
    format!("{category}: {title}")
}

/// The category a palette row shows for `action`. QA-104: the history
/// filter/sort/MIME actions are defined under Proxy, but the Logger is a
/// view over the same history store and runs them too, so over the Logger
/// they read `Logger:` instead of the misleading `Proxy:`.
fn display_category(action: &Action, home: Option<Category>) -> Category {
    match action {
        Action::History(_) if home == Some(Category::Logger) => Category::Logger,
        _ => action.category(),
    }
}

/// `Recast · Request: Title`; a title that names the view already keeps it
/// once (`Replay as: send …`).
fn node_label(node: &str, title: &str) -> String {
    let view = node.split(" · ").next().unwrap_or(node);
    let own = title.strip_prefix(view).and_then(|t| t.strip_prefix(": "));
    format!("{node}: {}", own.unwrap_or(title))
}

/// One visible palette row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// What runs on Enter / click.
    pub action: Action,
    /// `Category: Title`.
    pub label: String,
    /// Char indices of `label` matched by the query (for highlighting).
    pub matched: Vec<usize>,
    /// A second action doing the same thing, merged into this row (its
    /// chords are shown too): `Go to Recast` under `Go to Recast (tool
    /// 3)`.
    pub also: Option<Action>,
}

/// Other words a user may type for `action` (not shown on the row):
/// `switch` and `workspace` find Open project… (`projects.md` §10 #14).
fn keywords(action: &Action) -> &'static [&'static str] {
    match action {
        Action::ProjectOpen => &["switch project", "workspace"],
        Action::ProjectSaveAs => &["keep temporary project"],
        // Not `practice` (QA-2055): Practice tasks is its own row now.
        Action::ExampleOpen => &["demo shop", "tutorial"],
        Action::ExampleClose => &["demo shop", "leave example"],
        // H3 UX #8: Scry is where a diff is made.
        Action::Scry(ScryCmd::Compare(_) | ScryCmd::NextDiff | ScryCmd::PrevDiff)
        | Action::SendToScry
        | Action::SendResponseToScry => &["diff"],
        // C5 UX #2: the copy says "cast"; habit says "send".
        Action::RecastAutoContentLength => &["fix content-length on send"],
        // K1: the words people look for.
        Action::RecastMakeVariable => &["placeholder template recorded text fill"],
        Action::RecastMethodMenu => &["get post put patch delete head options verb"],
        // P-DE-9: what people call taking a request to another tool.
        Action::CopyAsCurl | Action::CopyAsHttp => &["export request"],
        Action::Save(c) if *c == crate::menu::SAVE_REQUEST => {
            &["export request", "sqlmap -r request file"]
        }
        // LEFTBAR: what its button does, and what others call the panel.
        Action::Shell(crate::shell::quick_menu::ShellCmd::RailToggle) => {
            &["collapse left panel", "restore sidebar"]
        }
        Action::Save(c) if c.response => &["export response"],
        Action::Save(_) => &["export request part"],
        _ => &[],
    }
}

/// Pairs of rows merged into one: a `Go to <Tool>` tab switch and the
/// other action titled `Go to <Tool>`, as `(kept, merged)`.
pub(crate) fn merged_pairs(all: &[Action]) -> Vec<(Action, Action)> {
    all.iter()
        .filter(|a| matches!(a, Action::SelectTab(_)))
        .filter_map(|tab| {
            let base = tab.title();
            all.iter()
                .find(|a| !matches!(a, Action::SelectTab(_)) && a.title() == base)
                .map(|twin| (tab.clone(), twin.clone()))
        })
        .collect()
}

/// Result of feeding the palette an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open (state may have changed).
    Open,
    /// Close without running anything.
    Close,
    /// Close and run this action.
    Run(Action),
    /// Close and run [`Action::Quit`] (opens the quit dialog).
    Quit,
}

/// Command palette state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Palette {
    /// The filter text.
    pub query: LineInput,
    /// Selected row (index into [`Palette::entries`]).
    pub selected: usize,
    /// Category of the tool the palette was opened over; its actions come
    /// first while the query is empty.
    pub home: Option<Category>,
    /// Ids of actions with no binding in the chain the palette opened
    /// over; they rank after the bound rows of their group (R13).
    pub unbound_here: BTreeSet<&'static str>,
    /// Ids of actions unbound here but bound in another context (`Ctrl+Space
    /// in Recast`); with a query they rank before the unbound ones.
    pub bound_elsewhere: BTreeSet<&'static str>,
    /// Rows that exist only now, after the static ones, each with its
    /// whole label (TV3: `Plugin · <plugin>: Go to <Title>` per plugin
    /// tab). Their actions are not in [`Action::all`].
    pub runtime: Vec<(Action, String)>,
    /// The Transmuter recipe view is shown: its one-per-operation `Add
    /// step: …` rows match a query (TX-T8 U11). Never with an empty query
    /// nor elsewhere: the Operations picker is the way in.
    pub recipe_adds: bool,
    /// UX-03-03 #1: rows shown disabled with their reason (`Save project
    /// as…` in the example project): a disabled row is listed but never
    /// runs; Enter or a click says why.
    pub disabled: Vec<(&'static str, &'static str)>,
    /// PC6 §13.13: titles that name what the action would act on now
    /// (`Revoke secrets of acme.oast`), by action id, in place of the
    /// static title. The category prefix stays hexe's.
    pub titles: Vec<(&'static str, String)>,
    /// PC3: what the plugin command rows show beside their label (the
    /// hint, `suggests F5`, the reason a row cannot run). Their actions
    /// are among [`Palette::runtime`].
    pub commands: Vec<PaletteCmd>,
    /// ST3: the focus path's node groups, deepest first: each title
    /// (`Recast · Request`) and the action ids its rows are (the node's
    /// own actions and its context's bindings, each id in one group).
    pub nodes: Vec<(String, Vec<String>)>,
    /// The actions the open view's own node offers, by id: with a query
    /// they lead their match tier (`send` over Replay as finds its Send
    /// before the many `Send to …`).
    pub view: BTreeSet<String>,
}

/// One plugin command row of the palette (PC3, `plugin-views.md` §12.2),
/// with what it shows beside its label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCmd {
    /// What runs.
    pub action: Action,
    /// The hint, cleaned (may be empty): ` · <hint>` while room is left.
    pub hint: String,
    /// The suggested key, as hexe labels it, when it is usable and not
    /// bound: drawn `suggests F5` in the key column, muted.
    pub suggests: Option<String>,
    /// Why the row cannot run now (drawn disabled, the reason in the hint
    /// place; Enter toasts it and the palette stays open).
    pub disabled: Option<&'static str>,
}

/// One of the recipe view's `Add step: <operation>` rows.
fn is_recipe_add(action: &Action) -> bool {
    matches!(
        action,
        Action::Transmuter(crate::action::TransmuterCmd::Recipe(
            crate::tools::transmuter::recipe::cmd::RecipeCmd::Add(_)
        ))
    )
}

/// True if every whitespace-separated word of `query` occurs in `text`
/// (case-insensitively) as a run starting at a word start: `rep` in
/// `Send to Recast`, not `r…e…p` scattered.
fn word_start_run(query: &str, text: &str) -> bool {
    let lower1 = |c: char| c.to_lowercase().next().unwrap_or(c);
    let t: Vec<char> = text.chars().collect();
    let low: Vec<char> = t.iter().map(|c| lower1(*c)).collect();
    let mut words = query.split_whitespace().peekable();
    if words.peek().is_none() {
        return false;
    }
    words.all(|w| {
        let w: Vec<char> = w.chars().map(lower1).collect();
        (0..low.len()).any(|i| {
            let start = i == 0 || t.get(i - 1).is_some_and(|p| !p.is_alphanumeric());
            start && low.get(i..).is_some_and(|rest| rest.starts_with(&w))
        })
    })
}

/// Group of `action` in the empty-query order (lower comes first).
fn empty_query_group(action: &Action, home: Option<Category>) -> u8 {
    if action.is_navigation_primitive() {
        return 6;
    }
    // The many history filter and column switches would fill the first
    // page; they rank with the other tools' actions.
    if matches!(
        action,
        Action::History(
            HistoryAction::Filter(_)
                | HistoryAction::ToggleColumn(_)
                | HistoryAction::CrumbMenu
                | HistoryAction::AllHosts
                | HistoryAction::HostMenu
                | HistoryAction::Page
                | HistoryAction::Places
                | HistoryAction::SizeBar
                | HistoryAction::Derived
                | HistoryAction::Unfold(_)
                | HistoryAction::CopyFolded(_)
                | HistoryAction::SortBy(_)
                | HistoryAction::SetHighlight(_)
        )
    ) {
        return 3;
    }
    match action.category() {
        c if Some(c) == home => 0,
        Category::Message => 1,
        Category::Navigation => 2,
        Category::App if *action == Action::Quit => 5,
        Category::App => 4,
        _ => 3,
    }
}

impl Palette {
    /// A fresh palette with an empty query and no home tool.
    #[allow(dead_code)] // tests; the app opens it with `for_tool`
    pub fn new() -> Self {
        Self::default()
    }

    /// A fresh palette opened over a tool whose actions are in `home`.
    pub fn for_tool(home: Option<Category>) -> Self {
        Self {
            home,
            ..Self::default()
        }
    }

    /// Ranks the `unbound` actions after the bound ones (see
    /// [`Palette::unbound_here`]).
    pub fn with_unbound_here(mut self, unbound: BTreeSet<&'static str>) -> Self {
        self.unbound_here = unbound;
        self
    }

    /// The plugin command rows' extras (PC3).
    pub fn with_commands(mut self, commands: Vec<PaletteCmd>) -> Self {
        self.commands = commands;
        self
    }

    /// The extras of a plugin command row (PC3).
    pub fn command(&self, action: &Action) -> Option<&PaletteCmd> {
        matches!(action, Action::PluginCommand { .. })
            .then(|| self.commands.iter().find(|c| c.action == *action))
            .flatten()
    }

    /// True when command `command` of `plugin` is listed and cannot run
    /// now (PC3: Enter toasts why and the palette stays open).
    pub fn command_disabled(&self, plugin: &str, command: &str) -> bool {
        self.commands.iter().any(|c| {
            c.disabled.is_some()
                && matches!(&c.action, Action::PluginCommand { plugin: p, command: id }
                    if p == plugin && id == command)
        })
    }

    /// Rows shown disabled with a reason (UX-03-03 #1).
    pub fn with_disabled(mut self, disabled: Vec<(&'static str, &'static str)>) -> Self {
        self.disabled = disabled;
        self
    }

    /// Titles for now, by action id (see [`Palette::titles`]).
    pub fn with_titles(mut self, titles: Vec<(&'static str, String)>) -> Self {
        self.titles = titles;
        self
    }

    /// The row label of `action` with its title for now, when it has one.
    fn titled(&self, action: &Action) -> Option<String> {
        let id = action.id();
        let (_, title) = self.titles.iter().find(|(t, _)| *t == id)?;
        Some(format!("{}: {title}", action.category().title()))
    }

    /// Why `action`'s row is disabled, if it is (UX-03-03 #1).
    pub fn disabled_reason(&self, action: &Action) -> Option<&'static str> {
        let id = action.id();
        self.disabled
            .iter()
            .find(|(d, _)| *d == id)
            .map(|(_, why)| *why)
    }

    /// Records which actions are bound only in other contexts (a subset of
    /// [`Palette::unbound_here`]): with a query they rank between the rows
    /// bound here and the unbound ones (J1 UX review, R13).
    pub fn with_bound_elsewhere(mut self, elsewhere: BTreeSet<&'static str>) -> Self {
        self.bound_elsewhere = elsewhere;
        self
    }

    /// Lists the recipe view's `Add step: …` rows for a query (see
    /// [`Palette::recipe_adds`]).
    pub fn with_recipe_adds(mut self, on: bool) -> Self {
        self.recipe_adds = on;
        self
    }

    /// Groups the focus path's rows by node (see [`Palette::nodes`]).
    pub fn with_nodes(mut self, nodes: Vec<(String, Vec<String>)>) -> Self {
        self.nodes = nodes;
        self
    }

    /// The actions the open view's own node offers (see [`Palette::view`]).
    pub fn with_view(mut self, ids: BTreeSet<String>) -> Self {
        self.view = ids;
        self
    }

    /// The node group `action`'s row is in, by index, and its title.
    fn node_of(&self, action: &Action) -> Option<(usize, &str)> {
        let id = action.id();
        self.nodes
            .iter()
            .enumerate()
            .find(|(_, (_, ids))| ids.iter().any(|i| i == id))
            .map(|(k, (title, _))| (k, title.as_str()))
    }

    /// Adds rows that exist only now (see [`Palette::runtime`]).
    pub fn with_runtime(mut self, rows: Vec<(Action, String)>) -> Self {
        self.runtime = rows;
        self
    }

    /// Binding tier of a row: 0 bound here, 1 bound only elsewhere, 2
    /// unbound. A merged row takes the better of its two actions.
    fn binding_tier(&self, action: &Action, also: Option<&Action>) -> u8 {
        let tier = |a: &Action| {
            if !self.unbound_here.contains(a.id()) {
                0
            } else if self.bound_elsewhere.contains(a.id()) {
                1
            } else {
                2
            }
        };
        also.map_or(tier(action), |t| tier(action).min(tier(t)))
    }

    /// Rows matching the query, best first, navigation primitives last;
    /// with an empty query, grouped as described in the module docs.
    ///
    /// With a query the order is (shell spec §6, J1 UX review): group
    /// (navigation primitives last), match tier (every query word found
    /// as a run at a word start beats a scattered subsequence), binding
    /// tier (here, elsewhere, unbound), score, palette order. With an empty
    /// query: group, bound here before not, palette order.
    pub fn entries(&self) -> Vec<Entry> {
        let empty = self.query.chars().all(char::is_whitespace);
        let all = Action::all();
        let merged = merged_pairs(&all);
        // The static rows, then the runtime ones with their own labels.
        let rows = all
            .into_iter()
            .map(|a| (a, None))
            .chain(self.runtime.iter().cloned().map(|(a, l)| (a, Some(l))));
        // (group, match tier, binding tier, score, order, entry)
        type Scored = (u8, u8, u8, i32, usize, Entry);
        let mut scored: Vec<Scored> = rows
            .enumerate()
            .filter(|(_, (a, _))| !merged.iter().any(|(_, twin)| twin == a))
            .filter(|(_, (a, _))| !is_recipe_add(a) || (self.recipe_adds && !empty))
            .filter_map(|(order, (action, own))| {
                // ST3: a row of a focus-path node reads under the node.
                let node = if own.is_none() && !action.is_navigation_primitive() {
                    self.node_of(&action)
                } else {
                    None
                };
                let label = own
                    .or_else(|| self.titled(&action))
                    .or_else(|| node.map(|(_, title)| node_label(title, action.title())))
                    .unwrap_or_else(|| row_label_in(&action, self.home));
                // A keyword match ranks like a title match but highlights
                // nothing (the word is not on the row).
                let (score, matched, tier) = match fuzzy_match(&self.query, &label) {
                    Some((s, m)) => (s, m, u8::from(!word_start_run(&self.query, &label))),
                    None => keywords(&action)
                        .iter()
                        .filter_map(|k| {
                            fuzzy_match(&self.query, k).map(|(s, _)| {
                                (s, Vec::new(), u8::from(!word_start_run(&self.query, k)))
                            })
                        })
                        .min_by_key(|(s, _, t)| (*t, std::cmp::Reverse(*s)))?,
                };
                let nodes = u8::try_from(self.nodes.len()).unwrap_or(u8::MAX);
                let group = if empty {
                    match node {
                        Some((k, _)) => u8::try_from(k).unwrap_or(u8::MAX),
                        None => nodes.saturating_add(empty_query_group(&action, self.home)),
                    }
                } else {
                    u8::from(action.is_navigation_primitive())
                };
                let also = merged
                    .iter()
                    .find(|(kept, _)| *kept == action)
                    .map(|(_, twin)| twin.clone());
                // What the open view itself does comes before what is bound
                // here: most of it has no key, and it is why one looks.
                let bound = if !empty && self.view.contains(action.id()) {
                    0
                } else {
                    self.binding_tier(&action, also.as_ref()) + 1
                };
                // Empty query: as before, only "bound here or not" counts.
                let (tier, bound) = if empty {
                    (0, u8::from(bound > 1))
                } else {
                    (tier, bound)
                };
                Some((
                    group,
                    // In the recipe view a query ranks Transmuter rows first within
                    // a match tier (QA-TX8-T13: `import recipe`).
                    tier * 2
                        + u8::from(
                            self.recipe_adds && !empty && action.category() != Category::Transmuter,
                        ),
                    bound,
                    score,
                    order,
                    Entry {
                        action,
                        label,
                        matched,
                        also,
                    },
                ))
            })
            .collect();
        scored.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(b.3.cmp(&a.3))
                .then(a.4.cmp(&b.4))
        });
        scored.into_iter().map(|(_, _, _, _, _, e)| e).collect()
    }

    /// The selected row's action, if any row matches.
    pub fn selected_action(&self) -> Option<Action> {
        self.entries()
            .into_iter()
            .nth(self.selected)
            .map(|e| e.action)
    }

    fn move_by(&mut self, delta: isize) {
        let n = self.entries().len();
        if n == 0 {
            self.selected = 0;
            return;
        }
        let cur = isize::try_from(self.selected.min(n - 1)).unwrap_or(0);
        let max = isize::try_from(n - 1).unwrap_or(0);
        self.selected = usize::try_from((cur + delta).clamp(0, max)).unwrap_or(0);
    }

    fn push_text(&mut self, text: &str) {
        // Controls, bidi overrides and zero-width characters never match a
        // label and would garble the query line (QA J1).
        let shown = |c: &char| !hexe_core::http::display::is_hidden_char(*c);
        let clean: String = text.chars().filter(shown).collect();
        self.query.limit(MAX_QUERY_CHARS);
        self.query.insert(&clean);
        self.selected = 0;
    }

    /// An editing key for the query line (the shared one-line input, E8);
    /// a changed query starts the list at its top again.
    fn edit_key(&mut self, chord: &crate::keymap::KeyChord) {
        if let Some(c) = chord.text() {
            // Typed characters go through the query's own filter.
            self.push_text(c.encode_utf8(&mut [0; 4]));
        } else if self.query.key(chord) == Some(true) {
            self.selected = 0;
        }
    }

    /// Handles an action while the palette is open; it traps everything.
    /// `scroll_lines` is the wheel step.
    pub fn handle(&mut self, action: &Action, scroll_lines: u16) -> Outcome {
        let wheel = isize::try_from(scroll_lines).unwrap_or(1).max(1);
        let page = isize::try_from(PAGE).unwrap_or(1);
        match action {
            Action::Cancel | Action::CommandPalette => return Outcome::Close,
            Action::Quit => return Outcome::Quit,
            Action::Confirm => {
                return match self.selected_action() {
                    Some(a) => Outcome::Run(a),
                    None => Outcome::Open,
                }
            }
            Action::ScrollUp | Action::FocusPrev => self.move_by(-1),
            Action::ScrollDown | Action::FocusNext => self.move_by(1),
            Action::PageUp => self.move_by(-page),
            Action::PageDown => self.move_by(page),
            Action::Paste(text) => self.push_text(text),
            Action::SelectAll => self.query.select_all(),
            Action::Key(chord) => match chord.key {
                // Home and End move in the list (the query has Ctrl+A,
                // Ctrl+E and the arrows).
                Key::Home if chord.mods == Mods::NONE => self.selected = 0,
                Key::End if chord.mods == Mods::NONE => self.move_by(isize::MAX / 2),
                _ => self.edit_key(chord),
            },
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                match at.target {
                    // UX-01-11: a press on a row leaves the selection (and so
                    // the list's scroll) alone; its release runs that row
                    // (`ActivateRow`). Selecting on the press scrolled the
                    // list under the pointer, so the release missed it and a
                    // second click hit another row.
                    Some(HitTarget::PaletteRow(_)) => {}
                    Some(HitTarget::Backdrop) => return Outcome::Close,
                    _ => {}
                }
            }
            Action::ActivateRow(i) => {
                return match self.entries().into_iter().nth(*i) {
                    Some(e) => {
                        self.selected = *i;
                        Outcome::Run(e.action)
                    }
                    None => Outcome::Open,
                }
            }
            // A3: the list shows the rows that end at the selection, so
            // its scroll bar moves the selection to the last row of the
            // page asked for.
            Action::ScrollTo { offset, view, .. } => {
                let n = self.entries().len();
                self.selected = offset
                    .saturating_add(view.saturating_sub(1))
                    .min(n.saturating_sub(1));
            }
            Action::Scroll { at, dir } => {
                if matches!(
                    at.target,
                    Some(HitTarget::PaletteRow(_) | HitTarget::Overlay)
                ) {
                    match dir {
                        ScrollDir::Up => self.move_by(-wheel),
                        ScrollDir::Down => self.move_by(wheel),
                        ScrollDir::Left | ScrollDir::Right => {}
                    }
                }
            }
            _ => {}
        }
        Outcome::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{MouseAt, ScannerCmd};
    use crate::keymap::KeyChord;
    use crate::tools::tab::TabId;

    fn typed(p: &mut Palette, s: &str) {
        for c in s.chars() {
            p.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Char(c))), 3);
        }
    }

    fn at(target: HitTarget) -> MouseAt {
        MouseAt {
            column: 0,
            row: 0,
            target: Some(target),
            mods: Mods::NONE,
        }
    }

    /// QA-2713: a title that names its category is not prefixed again.
    #[test]
    fn a_title_naming_its_category_is_not_doubled() {
        use crate::tools::settings::actions::SettingsCmd;
        let open = Action::Settings(SettingsCmd::OpenPlugin(0));
        assert_eq!(row_label_in(&open, None), "Settings: ◇ plugin section");
        let edit = Action::Settings(SettingsCmd::Edit);
        assert_eq!(row_label_in(&edit, None), "Settings: Edit setting");
    }

    /// QA-104: over the Logger, the shared history filter/MIME/sort actions
    /// read `Logger:`, not the misleading `Proxy:`; over the Proxy (or with
    /// no home) they stay `Proxy:`.
    #[test]
    fn history_actions_take_the_home_tool_category() {
        let act = Action::History(HistoryAction::Filter(
            crate::tools::proxy::actions::FilterToggle::HideStatic,
        ));
        assert_eq!(
            row_label_in(&act, Some(Category::Logger)),
            "Logger: Toggle history filter: hide static assets"
        );
        assert_eq!(
            row_label_in(&act, Some(Category::Proxy)),
            "Proxy: Toggle history filter: hide static assets"
        );
        assert!(row_label_in(&act, None).starts_with("Proxy:"));
        // A non-history action keeps its own category even over the Logger.
        assert!(row_label_in(&Action::CastRequest, Some(Category::Logger)).starts_with("Recast:"));
    }

    /// LEFTBAR: the word for what the panel's button does finds it.
    #[test]
    fn collapse_finds_the_left_panels_toggle() {
        let mut p = Palette::new();
        typed(&mut p, "collapse left");
        let toggle = Action::Shell(crate::shell::quick_menu::ShellCmd::RailToggle);
        assert_eq!(p.selected_action(), Some(toggle));
    }

    /// QA-2055: `practice` runs Practice tasks (Open example project, which
    /// once carried the keyword, comes after it).
    #[test]
    fn practice_finds_practice_tasks_first() {
        let mut p = Palette::new();
        typed(&mut p, "practice");
        let rows: Vec<Action> = p.entries().into_iter().map(|e| e.action).collect();
        let pos = |a: &Action| rows.iter().position(|r| r == a);
        let practice = pos(&Action::Tutorial(crate::tutorial::TutorialCmd::Practice));
        assert_eq!(practice, Some(0), "{rows:?}");
        assert!(pos(&Action::ExampleOpen).is_none_or(|e| e > 0), "{rows:?}");
    }

    #[test]
    fn matcher_is_case_insensitive_subsequence() {
        assert!(fuzzy_match("srec", "Message: Send to Recast").is_some());
        assert!(fuzzy_match("CAST", "Recast: Cast request").is_some());
        assert!(fuzzy_match("zz", "Recast: Cast request").is_none());
        assert_eq!(fuzzy_match("", "x"), Some((0, Vec::new())));
        assert_eq!(fuzzy_match("  ", "x"), Some((0, Vec::new())));
        let (_, idx) = fuzzy_match("ab", "xaxb").unwrap_or_default();
        assert_eq!(idx, [1, 3]);
    }

    #[test]
    fn matcher_prefers_word_starts_and_runs() {
        let score = |q, t| fuzzy_match(q, t).map_or(i32::MIN, |(s, _)| s);
        assert!(
            score("rec", "Recast: Cast request") > score("rec", "Proxy: Drop intercepted message")
        );
        assert!(score("quit", "Application: Quit hexe") > score("quit", "Q u i t"));
        // The best alignment is kept, not the first one found.
        let (_, idx) = fuzzy_match("tr", "Atr: tr").unwrap_or_default();
        assert_eq!(idx, [5, 6]);
    }

    #[test]
    fn matcher_handles_unicode_without_panicking() {
        assert!(fuzzy_match("ß", "Straße").is_some());
        assert!(fuzzy_match("İ", "x").is_none());
        let _ = fuzzy_match("ǅ", "ǆǅ");
    }

    #[test]
    fn empty_query_lists_every_action_with_navigation_last() {
        let p = Palette::new();
        let entries = p.entries();
        // `Go to Recast` (recast.switch_to) is merged into the tab switch
        // `Go to Recast` and `Go to Scanner` likewise (M6): two merges.
        // The recipe view's `Add step: …` rows need a query (TX-T8 U11).
        let adds = Action::all().iter().filter(|a| is_recipe_add(a)).count();
        assert!(adds > 50);
        assert_eq!(entries.len(), Action::all().len() - 2 - adds);
        let first_nav = entries
            .iter()
            .position(|e| e.action.is_navigation_primitive())
            .unwrap_or(entries.len());
        assert!(entries[first_nav..]
            .iter()
            .all(|e| e.action.is_navigation_primitive()));
        // Quit is last among the non-primitives, never the default row.
        assert_eq!(entries[first_nav - 1].action, Action::Quit);
        assert_eq!(entries[first_nav - 1].label, "Application: Quit hexe");
        assert_eq!(entries[0].action.category(), Category::Message);
    }

    #[test]
    fn empty_query_puts_the_home_tool_first_then_message_navigation_tools_app() {
        let p = Palette::for_tool(Some(Category::Recast));
        let cats: Vec<Category> = p
            .entries()
            .iter()
            .filter(|e| !e.action.is_navigation_primitive())
            .map(|e| e.action.category())
            .collect();
        let mut seen: Vec<Category> = Vec::new();
        for c in &cats {
            if seen.last() != Some(c) {
                seen.push(*c);
            }
        }
        assert_eq!(
            seen,
            [
                Category::Recast,
                Category::Message,
                Category::Navigation,
                Category::Ritual,
                Category::Proxy,
                Category::Editor,
                Category::Oracle,
                Category::Canary,
                Category::Scanner,
                Category::Target,
                Category::Transmuter,
                Category::Scry,
                Category::Logger,
                Category::Findings,
                Category::Tools,
                Category::Settings,
                Category::Extensions,
                Category::Apprentice,
                Category::App
            ]
        );
        assert_eq!(p.selected_action(), Some(Action::CastRequest));
        let rows = p.entries();
        let quit = rows.iter().position(|e| e.action == Action::Quit);
        let help = rows.iter().position(|e| e.action == Action::Help);
        assert!(help < quit, "Quit is last among the app rows");
        // A query ranks by score again: the home grouping is off.
        let mut p = Palette::for_tool(Some(Category::Recast));
        typed(&mut p, "quit");
        assert_eq!(p.selected_action(), Some(Action::Quit));
    }

    #[test]
    fn go_to_rows_with_a_twin_are_merged() {
        let all = Action::all();
        assert_eq!(
            merged_pairs(&all),
            [
                (Action::SelectTab(TabId(2)), Action::SwitchToRecast),
                (
                    Action::SelectTab(TabId(5)),
                    Action::Scanner(ScannerCmd::Show)
                ),
            ]
        );
        let mut p = Palette::new();
        typed(&mut p, "go to recast");
        let rows = p.entries();
        assert_eq!(rows[0].action, Action::SelectTab(TabId(2)));
        assert_eq!(rows[0].also, Some(Action::SwitchToRecast));
        assert!(rows.iter().all(|e| e.action != Action::SwitchToRecast));
        // The only other merged switch is Scanner's; every other stays single.
        assert!(rows.iter().all(|e| matches!(
            e.action,
            Action::SelectTab(TabId(2)) | Action::SelectTab(TabId(5))
        ) || e.also.is_none()));
    }

    #[test]
    fn rows_unbound_here_rank_after_bound_ones() {
        let away: BTreeSet<&'static str> = [Action::Quit.id(), Action::Help.id()].into();
        let p = Palette::new().with_unbound_here(away);
        let rows = p.entries();
        let pos = |a: Action| rows.iter().position(|e| e.action == a);
        // Within the App group: the palette row (bound here) first.
        assert!(pos(Action::CommandPalette) < pos(Action::Help));
        // Quit is still its own last group among the non-primitives.
        assert!(pos(Action::Help) < pos(Action::Quit));
        // With a query the score still decides first.
        let mut p = Palette::new().with_unbound_here([Action::Quit.id()].into());
        typed(&mut p, "quit");
        assert_eq!(p.selected_action(), Some(Action::Quit));
    }

    /// P-DE-9: the words people type for it find it.
    #[test]
    fn export_and_sqlmap_find_the_ways_out() {
        let found = |q: &str| -> Vec<Action> {
            let mut p = Palette::default();
            p.query.insert_str(q);
            p.entries().into_iter().map(|e| e.action).collect()
        };
        let save = Action::Save(crate::menu::SAVE_REQUEST);
        let export = found("export");
        for a in [Action::CopyAsCurl, Action::CopyAsHttp, save.clone()] {
            assert!(export.contains(&a), "{a:?} in {export:?}");
        }
        assert_eq!(found("sqlmap").first(), Some(&save));
    }

    #[test]
    fn filter_ranks_best_match_first_and_nav_last() {
        let mut p = Palette::new();
        typed(&mut p, "send");
        let entries = p.entries();
        assert!(!entries.is_empty());
        // Whole-word "Send" matches beat scattered ones.
        assert!(
            matches!(
                entries[0].action,
                Action::CastRequest
                    | Action::SendToRecast
                    | Action::SendToRitual
                    // `Scry: send both to the Scry tab`: whole-word too, and
                    // no longer pushed down by a doubled `Scry: ` (QA-2713).
                    | Action::ScryOverlay(crate::scry::ScryOverlayCmd::ToTab)
            ),
            "{entries:#?}"
        );
        // Every row matches on its label or on a keyword (C5: "Fix
        // Content-Length on cast" is found by "send").
        assert!(entries.iter().all(|e| {
            fuzzy_match("send", &e.label).is_some()
                || keywords(&e.action)
                    .iter()
                    .any(|k| fuzzy_match("send", k).is_some())
        }));
        // "move" matches nav primitives only; "o" matches many, nav last.
        let mut p = Palette::new();
        typed(&mut p, "o");
        let entries = p.entries();
        let nav_pos: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.action.is_navigation_primitive())
            .map(|(i, _)| i)
            .collect();
        assert!(!nav_pos.is_empty());
        assert!(nav_pos.iter().all(|&i| i >= entries.len() - nav_pos.len()));
    }

    #[test]
    fn typing_editing_and_selection() {
        let mut p = Palette::new();
        // `quit`, not `qui`: Quick Cast… (QC1) also starts with `qui`.
        typed(&mut p, "quitX");
        assert_eq!(p.query, "quitX");
        p.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Backspace)), 3);
        assert_eq!(p.query, "quit");
        assert_eq!(p.handle(&Action::Confirm, 3), Outcome::Run(Action::Quit));
        let mut p = Palette::new();
        typed(&mut p, "qui");
        // Shifted letters are typed uppercase.
        p.handle(
            &Action::Key(KeyChord::new(
                Mods {
                    shift: true,
                    ..Mods::NONE
                },
                Key::Char('t'),
            )),
            3,
        );
        assert_eq!(p.query, "quiT");
        // Chords with ctrl/alt are not text.
        p.handle(
            &Action::Key(KeyChord::new(
                Mods {
                    alt: true,
                    ..Mods::NONE
                },
                Key::Char('x'),
            )),
            3,
        );
        assert_eq!(p.query, "quiT");
        // Not `zz`: "Quick Cast… (fuzz selection)" would match `quiTzz`.
        p.handle(&Action::Paste("\n\u{7}#%".into()), 3);
        assert_eq!(p.query, "quiT#%");
        assert_eq!(p.handle(&Action::Confirm, 3), Outcome::Open, "no match");
        p.handle(
            &Action::Key(KeyChord::new(
                Mods {
                    ctrl: true,
                    ..Mods::NONE
                },
                Key::Backspace,
            )),
            3,
        );
        assert_eq!(p.query, "");
        p.handle(&Action::Paste("x".repeat(10_000)), 3);
        assert_eq!(p.query.chars().count(), MAX_QUERY_CHARS);
    }

    #[test]
    fn navigation_is_clamped_and_traps_tab() {
        let mut p = Palette::new();
        p.handle(&Action::ScrollUp, 3);
        assert_eq!(p.selected, 0);
        p.handle(&Action::FocusNext, 3);
        assert_eq!(p.selected, 1);
        p.handle(&Action::FocusPrev, 3);
        assert_eq!(p.selected, 0);
        p.handle(&Action::PageDown, 3);
        assert_eq!(p.selected, PAGE);
        let n = p.entries().len();
        p.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::End)), 3);
        assert_eq!(p.selected, n - 1);
        p.handle(&Action::ScrollDown, 3);
        assert_eq!(p.selected, n - 1);
        p.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Home)), 3);
        assert_eq!(p.selected, 0);
        // Other actions are swallowed while open.
        assert_eq!(p.handle(&Action::SendToRecast, 3), Outcome::Open);
        assert_eq!(p.handle(&Action::Cancel, 3), Outcome::Close);
        assert_eq!(p.handle(&Action::CommandPalette, 3), Outcome::Close);
        assert_eq!(p.handle(&Action::Quit, 3), Outcome::Quit);
    }

    #[test]
    fn mouse_selects_scrolls_and_backdrop_closes() {
        let mut p = Palette::new();
        // UX-01-11: a press never moves the selection (the list must not
        // scroll under the pointer); the release runs the row.
        p.handle(&Action::Click(at(HitTarget::PaletteRow(4))), 3);
        assert_eq!(p.selected, 0);
        let want = p.entries()[4].action.clone();
        assert_eq!(p.handle(&Action::ActivateRow(4), 3), Outcome::Run(want));
        assert_eq!(p.selected, 4);
        p.selected = 2;
        p.handle(
            &Action::Scroll {
                at: at(HitTarget::PaletteRow(0)),
                dir: ScrollDir::Down,
            },
            3,
        );
        assert_eq!(p.selected, 5);
        p.handle(
            &Action::Scroll {
                at: at(HitTarget::Backdrop),
                dir: ScrollDir::Down,
            },
            3,
        );
        assert_eq!(p.selected, 5, "wheel outside the palette does nothing");
        let want = p.selected_action();
        assert!(want.is_some());
        assert_eq!(
            p.handle(&Action::Confirm, 3),
            Outcome::Run(want.unwrap_or(Action::Quit))
        );
        assert_eq!(
            p.handle(&Action::Click(at(HitTarget::Backdrop)), 3),
            Outcome::Close
        );
    }

    #[test]
    fn activate_row_runs_that_row_not_the_selection() {
        let mut p = Palette::new();
        let want = p.entries()[3].action.clone();
        p.handle(&Action::Click(at(HitTarget::PaletteRow(3))), 3);
        p.selected = 3;
        // The wheel moves the selection while the button is held.
        p.handle(
            &Action::Scroll {
                at: at(HitTarget::PaletteRow(3)),
                dir: ScrollDir::Down,
            },
            3,
        );
        assert_eq!(p.selected, 6);
        assert_eq!(p.handle(&Action::ActivateRow(3), 3), Outcome::Run(want));
        // A stale index runs nothing.
        assert_eq!(p.handle(&Action::ActivateRow(10_000), 3), Outcome::Open);
    }
}
