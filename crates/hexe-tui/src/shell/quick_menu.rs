//! Quick menus (Q1, `docs/ux/shell.md` L19–L23): the overlay component
//! behind the navigation menu (` Go to `), the mode menu (` Mode `) and,
//! from U6, the Space menu; plus the shell commands they run and the two
//! list modes they open (Mark rows, Resize panes).
//!
//! A quick menu is data built from state on every frame (the counts are
//! live): a list of [`Row`]s in one or two columns, each an [`Action`] with
//! the key the menu's own keymap context binds to it. The overlay itself
//! ([`QuickMenu`]) only keeps which menu it is and the selected row, so
//! rendering stays a pure function of state.
//!
//! **Letters.** A row's key is the first chord its action has in the menu's
//! context (`[go_menu]`, `[mode_menu]`) that no earlier drawn row took
//! ([`assign_keys`]); a single letter inside the name is drawn highlighted
//! there ([`letter_at`]), any other key as a leading key cell. A rebinding
//! therefore moves the highlight, and a duplicate loses its letter instead
//! of shadowing a row.

use crate::action::{Action, Category};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Keymap};
use crate::tools::descriptor::{self, GoList};
use crate::tools::proxy::actions::{FilterToggle, HistoryAction};

/// Bench items the navigation menu can name by digit (`bench.open.1`…`9`).
pub const BENCH_SLOTS: usize = 9;

const BENCH_IDS: [&str; BENCH_SLOTS] = [
    "bench.open.1",
    "bench.open.2",
    "bench.open.3",
    "bench.open.4",
    "bench.open.5",
    "bench.open.6",
    "bench.open.7",
    "bench.open.8",
    "bench.open.9",
];

const BENCH_TITLES: [&str; BENCH_SLOTS] = [
    "Go to bench item 1",
    "Go to bench item 2",
    "Go to bench item 3",
    "Go to bench item 4",
    "Go to bench item 5",
    "Go to bench item 6",
    "Go to bench item 7",
    "Go to bench item 8",
    "Go to bench item 9",
];

/// A shell command (Q1): the quick menus, the rows they add, and the two
/// modes with their keys. Lives in [`Action::Shell`] so the palette and the
/// help list each one with its live binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellCmd {
    /// Open (or close) the navigation menu (` Go to `).
    GoMenu,
    /// Open (or close) the mode menu (` Mode `).
    ModeMenu,
    /// Move the quick-menu selection to the next column.
    ColumnNext,
    /// Move the quick-menu selection to the previous column.
    ColumnPrev,
    /// Go to Recast and open a blank item (sends nothing).
    RecastNew,
    /// Go to Ritual and open a blank attack (starts nothing).
    RitualNew,
    /// Go to the Extensions tool.
    Extensions,
    /// Open Bench row `n`, a tool (zero-based; `bench.open.1` is 0).
    /// Navigation only: it never creates an item.
    Bench(usize),
    /// Enter (or leave) the Mark rows mode on the focused list.
    MarkRows,
    /// Enter (or leave) the Resize panes mode.
    ResizePanes,
    /// Mark rows: mark or unmark the cursor row, then move down one.
    MarkToggle,
    /// Mark rows: mark every row shown.
    MarkAll,
    /// Mark rows: clear the marks (the mode stays).
    MarkClear,
    /// Mark rows: open `Act on N marked`.
    MarkAct,
    /// Resize panes: move the active split by a step (`dx`, `dy` in steps;
    /// `far` = the big step).
    ResizeMove {
        /// Horizontal steps (−1 left, +1 right).
        dx: i8,
        /// Vertical steps (−1 up, +1 down).
        dy: i8,
        /// The big step (`Shift` + arrow).
        far: bool,
    },
    /// Resize panes: the next split boundary.
    ResizeNext,
    /// Resize panes: the previous split boundary.
    ResizePrev,
    /// Resize panes: turn the split (side by side ⇄ stacked).
    ResizeTurn,
    /// Resize panes: reset the active split to its default.
    ResizeReset,
    /// Show or hide the rail (U5, L10; session only, no default chord).
    RailToggle,
    /// Move focus to the rail (U5; `Tab` reaches it too).
    RailFocus,
    /// Make the rail (the left panel) wider.
    RailWider,
    /// Make it narrower.
    RailNarrower,
    /// Give it back the width it has by itself.
    RailWidthReset,
    /// Open (or close) the Space menu (U6, ` Space `, shell.md L11).
    SpaceMenu,
    /// Open the `go to id…` prompt (U6, Space ▸ Find): selects the row with
    /// that id in the current Traffic view.
    GoToId,
    /// Search the request and response bodies too (U6, Space ▸ Find): opens
    /// the Traffic filter with body search on.
    SearchBodies,
    /// Copy the selection as… (U6, Space ▸ Act): the copy rows of the
    /// selection's context menu, as a small menu.
    CopyAs,
    /// Show the bench (U6, Space ▸ App): the rail with it when the rail is
    /// drawn, else the navigation menu's bench.
    BenchShow,
    /// Back to the shown view's top (UX-01-03): an opened exchange or a
    /// peek closes; the opened exchange's `‹ back` label runs it.
    Back,
    /// The project actions as one small menu (UX-03-08 #8: Open, New,
    /// Save as, Recent), the Space menu's `projects…`.
    Projects,
    /// Open (or close) the findings menu under the stats bar's
    /// `findings N` (lens shell): the scanner's active and passive issues.
    FindingsMenu,
    /// In the findings menu: the next filter (all, active, passive).
    FindingsFilter,
    /// Playtest E3: set `[ui] traffic_layout` (`None`: the next layout),
    /// for Traffic › proxy and Traffic › all alike; saved to config.toml.
    TrafficLayout(Option<crate::tools::traffic_layout::TrafficLayout>),
    /// Playtest E3: set `[ui] recast_layout` (`None`: the next layout),
    /// how Recast's request and response share its area; saved to
    /// config.toml.
    RecastLayout(Option<crate::tools::recast::layout::RecastLayout>),
}

impl ShellCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ShellCmd> {
        use ShellCmd::*;
        let mut v = vec![
            GoMenu, ModeMenu, ColumnNext, ColumnPrev, RecastNew, RitualNew, Extensions,
        ];
        v.extend((0..BENCH_SLOTS).map(Bench));
        v.extend([
            MarkRows,
            ResizePanes,
            MarkToggle,
            MarkAll,
            MarkClear,
            MarkAct,
        ]);
        for far in [false, true] {
            v.extend([
                ResizeMove { dx: -1, dy: 0, far },
                ResizeMove { dx: 1, dy: 0, far },
                ResizeMove { dx: 0, dy: -1, far },
                ResizeMove { dx: 0, dy: 1, far },
            ]);
        }
        v.extend([ResizeNext, ResizePrev, ResizeTurn, ResizeReset]);
        v.extend([
            RailToggle,
            RailFocus,
            RailWider,
            RailNarrower,
            RailWidthReset,
        ]);
        v.extend([
            SpaceMenu,
            GoToId,
            SearchBodies,
            CopyAs,
            BenchShow,
            Back,
            Projects,
            FindingsMenu,
            FindingsFilter,
        ]);
        v.push(TrafficLayout(None));
        v.extend(
            crate::tools::traffic_layout::TrafficLayout::ALL
                .into_iter()
                .map(|l| TrafficLayout(Some(l))),
        );
        v.push(RecastLayout(None));
        v.extend(
            crate::tools::recast::layout::RecastLayout::ALL
                .into_iter()
                .map(|l| RecastLayout(Some(l))),
        );
        v
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        use Category as C;
        use ShellCmd::*;
        let (id, title) = match self {
            GoMenu => ("shell.go_menu", "Open navigation menu"),
            ModeMenu => ("shell.mode_menu", "Open mode menu"),
            ColumnNext => ("quick_menu.column_next", "Menu: next column"),
            ColumnPrev => ("quick_menu.column_prev", "Menu: previous column"),
            RecastNew => ("recast.go_new", "Go to Recast, new item"),
            RitualNew => ("ritual.go_new", "Go to Ritual, new item"),
            Extensions => ("extensions.show", "Go to Extensions"),
            Bench(n) => match (BENCH_IDS.get(n), BENCH_TITLES.get(n)) {
                (Some(id), Some(title)) => (*id, *title),
                _ => ("bench.open", "Go to bench item"),
            },
            MarkRows => ("mode.mark_rows", "Mode: mark rows"),
            ResizePanes => ("mode.resize", "Mode: resize panes"),
            MarkToggle => ("mark.toggle", "Mark or unmark row"),
            MarkAll => ("mark.all", "Mark every row shown"),
            MarkClear => ("mark.clear", "Clear marks"),
            MarkAct => ("mark.act", "Act on marked rows"),
            ResizeMove { dx, dy, far } => match (dx, dy, far) {
                (-1, 0, false) => ("resize.left", "Resize: move split left"),
                (1, 0, false) => ("resize.right", "Resize: move split right"),
                (0, -1, false) => ("resize.up", "Resize: move split up"),
                (0, 1, false) => ("resize.down", "Resize: move split down"),
                (-1, 0, true) => ("resize.left_far", "Resize: move split far left"),
                (1, 0, true) => ("resize.right_far", "Resize: move split far right"),
                (0, -1, true) => ("resize.up_far", "Resize: move split far up"),
                (0, 1, true) => ("resize.down_far", "Resize: move split far down"),
                _ => ("resize.move", "Resize: move split"),
            },
            ResizeNext => ("resize.next", "Resize: next split"),
            ResizePrev => ("resize.prev", "Resize: previous split"),
            ResizeTurn => ("resize.turn", "Resize: turn the split"),
            ResizeReset => ("resize.reset", "Resize: reset the split"),
            RailToggle => ("shell.rail_toggle", "Show / hide left panel"),
            RailFocus => ("shell.rail_focus", "Focus the left panel"),
            RailWider => ("shell.rail_wider", "Widen the left panel"),
            RailNarrower => ("shell.rail_narrower", "Narrow the left panel"),
            RailWidthReset => ("shell.rail_width_reset", "Reset the left panel's width"),
            SpaceMenu => ("leader.open", "Open Space menu"),
            Projects => ("project.menu", "Projects…"),
            GoToId => ("find.go_to_id", "Go to request id…"),
            SearchBodies => ("find.search_bodies", "Search bodies"),
            CopyAs => ("act.copy_as", "Copy as…"),
            BenchShow => ("shell.bench", "Show the bench"),
            Back => ("shell.back", "Back to the list"),
            FindingsMenu => ("shell.findings_menu", "Open the findings menu"),
            FindingsFilter => ("findings_menu.filter", "Findings menu: next filter"),
            TrafficLayout(l) => {
                use crate::tools::traffic_layout::TrafficLayout as L;
                match l {
                    None => ("traffic.layout_next", "Traffic layout: next"),
                    Some(L::Auto) => ("traffic.layout_auto", "Traffic layout: auto (by width)"),
                    Some(L::Side) => ("traffic.layout_side", "Traffic layout: side by side"),
                    Some(L::Bottom) => (
                        "traffic.layout_bottom",
                        "Traffic layout: pair at the bottom",
                    ),
                }
            }
            RecastLayout(l) => {
                use crate::tools::recast::layout::RecastLayout as L;
                match l {
                    None => ("recast.layout_next", "Recast layout: next"),
                    Some(L::Auto) => ("recast.layout_auto", "Recast layout: auto (by size)"),
                    Some(L::Side) => ("recast.layout_side", "Recast layout: side by side"),
                    Some(L::Stacked) => ("recast.layout_stacked", "Recast layout: stacked"),
                    Some(L::Single) => ("recast.layout_single", "Recast layout: one at a time"),
                }
            }
        };
        (id, title, C::Navigation)
    }
}

/// A list mode of the mode menu while it is on (L22, L23). Insertion points
/// keep their own state ([`crate::app::AppState::insertion`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellMode {
    /// Mark rows: `space` marks rows of the focused list.
    MarkRows,
    /// Resize panes: arrows move split `boundary`; `changed` once one moved
    /// (saved when the mode ends).
    Resize {
        /// The active split boundary (as [`crate::hit::HitTarget::PaneGutter`]).
        boundary: usize,
        /// A split moved since the mode began.
        changed: bool,
        /// The last move did nothing: the split is at its clamp (L23:
        /// the status line adds `at minimum`).
        at_limit: bool,
    },
}

/// Which quick menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickKind {
    /// The navigation menu (` Go to `, L20).
    Go,
    /// The mode menu (` Mode `, L21).
    Mode,
    /// The Space menu (` Space `, L11, L24): four groups above the status
    /// line.
    Space,
}

impl QuickKind {
    /// The menu's title, drawn in its top edge and the status line.
    pub fn title(self) -> &'static str {
        match self {
            QuickKind::Go => "Go to",
            QuickKind::Mode => "Mode",
            QuickKind::Space => "Space",
        }
    }

    /// The keymap context its letters live in.
    pub fn context(self) -> Context {
        match self {
            QuickKind::Go => Context::GoMenu,
            QuickKind::Mode => Context::ModeMenu,
            QuickKind::Space => Context::Leader,
        }
    }
}

/// The open quick menu (the overlay's state): which menu, and the selected
/// row (an index into [`Menu::rows`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickMenu {
    /// Which menu.
    pub kind: QuickKind,
    /// The selected row; `None` until the first frame picks the first
    /// enabled one.
    pub selected: Option<usize>,
}

/// How a row shows its state at the right (a lens count, `now on`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trail {
    /// Nothing.
    None,
    /// A count (`23`; a zero is drawn `text_disabled`).
    Count(String, bool),
    /// The row's direct chord in the shell's `[global]` (`F9`, `^T`).
    Chord(String),
}

/// One row of a quick menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What it runs.
    pub action: Action,
    /// What it says (`Traffic`, `Recast, new item`).
    pub name: String,
    /// A few muted words (mode menu) or the bench item's state.
    pub description: Option<String>,
    /// The count or chord at the right.
    pub trail: Trail,
    /// Why it cannot run now; drawn instead of the description.
    pub disabled: Option<String>,
    /// The column (0 or 1) and whether a muted heading precedes it.
    pub column: u8,
    /// The key the menu's context binds to it (after [`assign_keys`]).
    pub key: Option<KeyChord>,
    /// A warning-coloured description (Intercept `now on`).
    pub warn: bool,
    /// The row's mode is the active one (`● on`).
    pub on: bool,
    /// Drawn `text_muted`: a lens not counted yet (U6 review; no `–`).
    pub dim: bool,
}

impl Row {
    /// A row running `action`, called `name`, in `column`.
    pub fn new(action: Action, name: impl Into<String>, column: u8) -> Self {
        Self {
            action,
            name: name.into(),
            description: None,
            trail: Trail::None,
            disabled: None,
            column,
            key: None,
            warn: false,
            on: false,
            dim: false,
        }
    }

    /// With a muted description.
    pub fn described(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }

    /// With a trail.
    pub fn trail(mut self, t: Trail) -> Self {
        self.trail = t;
        self
    }

    /// Disabled with `reason` when `why` is `Some`.
    pub fn disabled_if(mut self, why: Option<String>) -> Self {
        self.disabled = why;
        self
    }

    /// True if it can run.
    pub fn enabled(&self) -> bool {
        self.disabled.is_none()
    }
}

/// What a quick menu shows: its rows, the column headings, and a foot line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Menu {
    /// The rows, column 0 first then column 1, each in reading order.
    pub rows: Vec<Row>,
    /// A muted heading above each column (`Lenses`, `Tools and pages`).
    pub headings: Vec<String>,
    /// A heading inside column 1 before the row of that index (`Bench`),
    /// with a blank row before it.
    pub inner_heading: Option<(String, usize)>,
    /// A heading inside column 0 before the row of that index (`Learn`,
    /// Q7), with a blank row before it.
    pub left_heading: Option<(String, usize)>,
    /// A muted foot line (`Esc leaves any mode`).
    pub foot: Option<String>,
    /// More headings inside a column: `(column, row index, title)`, each
    /// drawn before the row of that index with a blank row before it
    /// (`Plugins` over the plugin tabs of the navigation menu, the plugin's
    /// name over its actions in the Space menu; TV5).
    pub group_headings: Vec<(u8, usize, String)>,
}

impl Menu {
    /// Rows of `column`, as `(index, row)`.
    pub fn column(&self, column: u8) -> impl Iterator<Item = (usize, &Row)> {
        self.rows
            .iter()
            .enumerate()
            .filter(move |(_, r)| r.column == column)
    }

    /// Number of columns in use (the Space menu has four, its groups).
    pub fn columns(&self) -> u8 {
        let rows = self.rows.iter().map(|r| r.column.saturating_add(1)).max();
        let heads = u8::try_from(self.headings.len()).unwrap_or(u8::MAX);
        rows.unwrap_or(1).max(heads).max(1)
    }

    /// The first enabled row, else the first row.
    pub fn first(&self) -> Option<usize> {
        self.rows
            .iter()
            .position(Row::enabled)
            .or((!self.rows.is_empty()).then_some(0))
    }

    /// `selected` clamped into the rows (the first enabled row when unset).
    pub fn clamp(&self, selected: Option<usize>) -> Option<usize> {
        match selected {
            Some(i) if i < self.rows.len() => Some(i),
            _ => self.first(),
        }
    }

    /// Reading order for `Tab`: column 0 then column 1 (the row order).
    pub fn step(&self, from: Option<usize>, forward: bool) -> Option<usize> {
        let n = self.rows.len();
        if n == 0 {
            return None;
        }
        let at = self.clamp(from)?;
        let mut i = at;
        for _ in 0..n {
            i = if forward {
                (i + 1) % n
            } else {
                (i + n - 1) % n
            };
            if self.rows.get(i).is_some_and(Row::enabled) {
                return Some(i);
            }
        }
        Some(at)
    }

    /// Up / down inside the selected row's column (wrapping).
    pub fn step_in_column(&self, from: Option<usize>, forward: bool) -> Option<usize> {
        let at = self.clamp(from)?;
        let col = self.rows.get(at)?.column;
        let ids: Vec<usize> = self
            .column(col)
            .filter(|(_, r)| r.enabled())
            .map(|(i, _)| i)
            .collect();
        let pos = ids.iter().position(|i| *i == at);
        let n = ids.len();
        if n == 0 {
            return Some(at);
        }
        let next = match (pos, forward) {
            (Some(p), true) => ids.get((p + 1) % n),
            (Some(p), false) => ids.get((p + n - 1) % n),
            (None, _) => ids.first(),
        };
        next.copied().or(Some(at))
    }

    /// The first or last enabled row.
    pub fn edge(&self, last: bool) -> Option<usize> {
        let mut it = self.rows.iter().enumerate().filter(|(_, r)| r.enabled());
        if last {
            it.next_back().map(|(i, _)| i)
        } else {
            it.next().map(|(i, _)| i)
        }
    }

    /// The row in the next (`forward`) or previous column at about the same
    /// height, wrapping; a column with no enabled row is skipped.
    pub fn column_step(&self, from: Option<usize>, forward: bool) -> Option<usize> {
        let at = self.clamp(from)?;
        let row = self.rows.get(at)?;
        let n = self.columns();
        if n < 2 {
            return Some(at);
        }
        let depth = self.column(row.column).position(|(i, _)| i == at)?;
        let mut col = row.column;
        for _ in 1..n {
            col = if forward {
                (col + 1) % n
            } else {
                (col + n - 1) % n
            };
            let others: Vec<(usize, &Row)> =
                self.column(col).filter(|(_, r)| r.enabled()).collect();
            if let Some((i, _)) = others.get(depth.min(others.len().saturating_sub(1))) {
                return Some(*i);
            }
        }
        Some(at)
    }

    /// The row whose key is one of `chords`.
    pub fn row_for(&self, chords: &[KeyChord]) -> Option<usize> {
        self.rows
            .iter()
            .position(|r| r.key.is_some_and(|k| chords.contains(&k)))
    }
}

/// The navigation menu's left column under the lens shell: the lenses
/// (L20), the Apprentice last (its lens, AP3; the window stays on
/// `apprentice.toggle`).
pub fn go_lens_rows() -> Vec<(Action, &'static str)> {
    crate::shell::lens::Lens::ALL
        .into_iter()
        .map(|l| (l.go_action(), l.title()))
        .collect()
}

/// The navigation menu's left column under the classic shell: the tools
/// (L20 "Classic shell"), from the tab descriptors.
pub fn go_tool_rows() -> Vec<(Action, &'static str)> {
    tab_rows(GoList::Tabs)
}

/// The navigation menu's right column (both shells): tools and pages, from
/// the tab descriptors.
pub fn go_page_rows() -> Vec<(Action, &'static str)> {
    tab_rows(GoList::Pages)
}

/// The rows the tab descriptors put in `list`, as action and name.
fn tab_rows(list: GoList) -> Vec<(Action, &'static str)> {
    descriptor::go_rows(list)
        .into_iter()
        .map(|(_, e)| (e.action.clone(), descriptor::text(&e.label)))
        .collect()
}

/// The navigation menu's `Learn` block (`shell.md` L20, Q7): the
/// tutorial and the example project (open, or close while in it). The
/// practice list joins it with Q8.
pub fn go_learn_rows(in_example: bool, paused: bool) -> Vec<(Action, &'static str)> {
    vec![
        (
            Action::Tutorial(crate::tutorial::TutorialCmd::Start),
            // UX-03-03 #3: the row says what the key does now.
            if paused {
                "Continue the tutorial"
            } else {
                "Start the tutorial"
            },
        ),
        (
            Action::Tutorial(crate::tutorial::TutorialCmd::Practice),
            "Practice tasks",
        ),
        if in_example {
            (Action::ExampleClose, "Close example project")
        } else {
            (Action::ExampleOpen, "Open example project")
        },
    ]
}

/// The navigation menu's row for HEXE's own browser (playtest B4): the
/// visible, lettered way to `browser.launch`, which has no chord of its
/// own (`keybindings.md` §3.11). It sits in the right column before
/// Settings.
pub fn go_browser_row() -> (Action, &'static str) {
    (
        Action::Browser(crate::tools::jobs::browser::BrowserCmd::Launch),
        "HEXE's browser",
    )
}

/// The `go to id…` prompt (U6, Space ▸ Find): a one-line field above the
/// status line and the reason the last `Enter` did not go.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GoToPrompt {
    /// The typed id (or, for [`PromptKind::Pipe`], the command line).
    pub input: crate::tools::proxy::filter::LineInput,
    /// Why the last `Enter` did not go (`not a number`, not in the filter).
    pub error: Option<String>,
    /// What the prompt asks for.
    pub kind: PromptKind,
    /// The prompt's command is running (P0.4): typing is off, `Esc` cancels.
    pub busy: bool,
    /// The note is news, not a problem (E7: what is being saved, the
    /// completion's matches): drawn muted.
    pub quiet: bool,
}

/// What the one-line prompt above the status line asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PromptKind {
    /// A request id (`go to id…`, U6).
    #[default]
    GoToId,
    /// A shell command line to pipe the selection to (P0.4).
    Pipe,
    /// The name of the variable the selection becomes (P0.2).
    VarName,
    /// The path a message part is saved to (playtest E7).
    SaveFile,
}

impl PromptKind {
    /// The prompt's title (its top edge and the status bar).
    pub fn title(self) -> &'static str {
        match self {
            PromptKind::GoToId => "Go to id",
            PromptKind::Pipe => "Pipe to shell",
            PromptKind::VarName => "Set variable",
            PromptKind::SaveFile => "Save to file",
        }
    }

    /// The cell before the field.
    pub fn sigil(self) -> &'static str {
        match self {
            PromptKind::GoToId => "  # ",
            PromptKind::Pipe => "  $ ",
            PromptKind::VarName => "  = ",
            PromptKind::SaveFile => "  > ",
        }
    }

    /// The role of the prompt's field (rule 12): the save path is a
    /// `Field(Path)` and completes on Tab; the rest are plain text.
    pub fn role(self) -> hexe_core::tree::Role {
        match self {
            PromptKind::SaveFile => crate::ui::roles::field::PATH,
            _ => hexe_core::tree::Role::TextInput,
        }
    }

    /// What an empty field says.
    pub fn placeholder(self) -> &'static str {
        match self {
            PromptKind::GoToId => "request id",
            PromptKind::Pipe => "command · stdin is the selection, else the message",
            PromptKind::VarName => "name · the selection becomes its value",
            PromptKind::SaveFile => "path · a folder takes the suggested name",
        }
    }
}

/// Reads a typed request id (`11`, `#11`, surrounding blanks): a positive
/// number that fits a row id, else why not.
pub fn parse_go_to_id(text: &str) -> Result<i64, &'static str> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t).trim();
    if t.is_empty() {
        return Err("type a request id");
    }
    if !t.chars().all(|c| c.is_ascii_digit()) {
        return Err("not a number");
    }
    match t.parse::<i64>() {
        Ok(0) => Err("ids start at 1"),
        Ok(n) => Ok(n),
        Err(_) => Err("no id is that large"),
    }
}

/// The copy rows `copy as…` gathers from the selection's menu (U6).
pub const COPY_AS: [Action; 3] = [Action::CopyUrl, Action::CopyAsCurl, Action::CopyAsHttp];

/// The Space menu's Act group (U6, L11): the verbs, in mock 7's order plus
/// `make a finding`. Each is looked up in the selection's context menu.
pub fn space_act_rows() -> Vec<(Action, &'static str)> {
    use crate::action::{FindingsCmd, InsertionCmd};
    vec![
        (Action::SendToRecast, "recast"),
        (Action::SendToRitual, "ritual"),
        (Action::Insertion(InsertionCmd::Toggle), "pick scan points…"),
        (Action::QuickCast, "cast a check…"),
        (Action::SendToScry, "compare with…"),
        (Action::SendToTransmuter, "transmute…"),
        (Action::PipeToShell, "pipe to shell…"),
        (Action::Shell(ShellCmd::CopyAs), "copy as…"),
        (Action::Findings(FindingsCmd::CreateFrom), "make a finding"),
    ]
}

/// Why a selection verb (`cast a check…`, `pipe to shell…`) cannot run on a
/// request row (CQ-17): it works on a message's text, so the message has
/// to be open and focused. Before, the row only said `not here`.
pub const OPEN_MESSAGE: &str = "open the message first";

/// A disabled Space-menu row's reason for a column too narrow for it, or
/// `None` when the reason has no short form (it is then left out; `Enter`
/// and the row's letter toast the whole reason).
pub fn space_short_reason(reason: &str) -> Option<&'static str> {
    if reason == OPEN_MESSAGE {
        // Seven cells are what a 25-cell column leaves beside `cast check`.
        Some("on text")
    } else if reason == "needs a request" {
        // What to do, where there is room for two words.
        Some("pick one")
    } else if reason.starts_with("not for ") {
        // U6 review: `not for a host` in a narrow column.
        Some("not here")
    } else {
        None
    }
}

/// A Space-menu row's shortest name: what a disabled row falls back to in
/// the narrowest column (80 cells: 20 each) so that its reason still fits
/// (`z cast…  on text`). `None`: the row has none.
pub fn space_shortest_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "pick scan points…" => "points…",
        "cast a check…" => "cast…",
        "compare with…" => "compare…",
        "transmute…" => "transmute",
        "make a finding" => "finding",
        _ => return None,
    })
}

/// A Space-menu row's name for a narrow column (60 cells: 15 a column),
/// short enough to be drawn whole with its letter inside (U6 review).
pub fn space_short_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "Apprentice" => "Apprent.",
        "pick scan points…" => "scan points",
        "cast a check…" => "cast check",
        "pipe to shell…" => "pipe…",
        "compare with…" => "compare…",
        "make a finding" => "make finding",
        "search bodies" => "in bodies",
        _ => return None,
    })
}

/// The navigation menu's rows for this session: the messages, and what
/// waits while something does (`docs/ux/no-dashboard.md`).
pub fn go_session_rows(waits: bool) -> Vec<(Action, &'static str)> {
    let mut rows = vec![(
        Action::Messages(crate::messages::MessagesCmd::Show),
        "Messages",
    )];
    if waits {
        rows.push((
            Action::Waiting(crate::shell::waiting::WaitingCmd::Show),
            "What waits",
        ));
    }
    rows
}

/// The Space menu's Find group (U6, L11, L17 item 1).
pub fn space_find_rows() -> Vec<(Action, &'static str)> {
    vec![
        (Action::Search, "filter"),
        (Action::Shell(ShellCmd::SearchBodies), "search bodies"),
        (Action::PivotOpen, "pivot"),
        (Action::Shell(ShellCmd::GoToId), "go to id…"),
        // No letter: every one is taken (keybindings.md section 3.11).
        (Action::Jump(crate::jump::JumpCmd::Start), "jump to…"),
        (Action::CommandPalette, "palette"),
        // Playtest E2: `since:5m` and `last:500` in one step (no letter
        // free in `[leader]`; keybindings.md section 3.11).
        (
            Action::History(HistoryAction::Filter(FilterToggle::Since)),
            "last 5 minutes",
        ),
        (
            Action::History(HistoryAction::Filter(FilterToggle::Last)),
            "newest 500",
        ),
    ]
}

/// The Space menu's row of the Messages panel.
const MESSAGES_ROW: Action = Action::Messages(crate::messages::MessagesCmd::Show);

/// The Space menu's App group (U6, L11, L13, L17 item 3).
pub fn space_app_rows() -> Vec<(Action, &'static str)> {
    let mut rows = vec![
        (Action::Shell(ShellCmd::BenchShow), "bench"),
        (MESSAGES_ROW, "messages"),
    ];
    // The tabs' own rows (`extensions`, `settings`).
    rows.extend(tab_rows(GoList::App));
    rows.extend([
        // P0.2: no `[leader]` letter is free, so the row has none yet
        // (keybindings.md section 3.11); it runs by click or Enter.
        (Action::VarsShow, "variables…"),
        // P0.3: no letter either (keybindings.md section 3.11).
        (Action::HooksShow, "hooks…"),
    ]);
    // UX-03-08 #8: Open, New, Save as, Recent in one menu (no letter free
    // in `[leader]`).
    rows.push((Action::Shell(ShellCmd::Projects), "projects…"));
    rows.extend([(Action::Help, "keys"), (Action::Quit, "quit")]);
    rows
}

/// The mode menu's rows (L21): action, name, description.
pub fn mode_rows() -> Vec<(Action, &'static str, &'static str)> {
    vec![
        (
            Action::Insertion(crate::action::InsertionCmd::Toggle),
            "Insertion points",
            "show where a payload can go",
        ),
        (
            Action::Shell(ShellCmd::MarkRows),
            "Mark rows",
            "pick several, act on all",
        ),
        (
            Action::Shell(ShellCmd::ResizePanes),
            "Resize panes",
            "arrows move the split",
        ),
        (Action::ToggleIntercept, "Intercept", "hold requests"),
    ]
}

/// The Space menu's Act rows for a Map row (U8, `map.md` §6; the Target
/// tool's `space_act_rows` under the lens shell).
pub const MAP_ACT_IDS: [&str; 4] = [
    "target.scope.include",
    "target.scope.exclude",
    "target.run_action",
    "map.show_in_traffic",
];

/// False when the rows `a` and `b` (action ids) of the quick menu whose
/// letters live in `context` (the navigation menu, the Space menu) are
/// never drawn together: one is a drawn row, the other a row only the
/// removed classic shell drew (ST0: its letters are still declared, so the
/// same letter on both is not a conflict).
pub fn share_a_menu(context: Context, a: &str, b: &str) -> bool {
    let ids = |rows: Vec<(Action, &'static str)>| -> Vec<&'static str> {
        rows.iter().map(|(a, _)| a.id()).collect()
    };
    let (lens, classic) = match context {
        Context::GoMenu => (ids(go_lens_rows()), ids(go_tool_rows())),
        // QA-2105: the Space menu's Go group follows the shell too, and
        // only the lens shell has its `bench` and `messages` rows.
        Context::Leader => {
            let mut lens = ids(go_lens_rows());
            lens.extend(ids(space_app_rows()));
            // U8: the Map's Act rows are drawn under the lens only (the
            // Map's surface tree).
            lens.extend(MAP_ACT_IDS);
            // The classic Space group: the App rows less the drawn-only
            // `bench`, `messages` and `projects…`.
            let mut classic = ids(go_tool_rows());
            classic.extend(ids(space_app_rows()).into_iter().filter(|id| {
                *id != MESSAGES_ROW.id()
                    && *id != Action::Shell(ShellCmd::BenchShow).id()
                    && *id != Action::Shell(ShellCmd::Projects).id()
            }));
            (lens, classic)
        }
        _ => return true,
    };
    let lens_only = |x: &str| lens.contains(&x) && !classic.contains(&x);
    let classic_only = |x: &str| classic.contains(&x) && !lens.contains(&x);
    !(lens_only(a) && classic_only(b) || classic_only(a) && lens_only(b))
}

/// Gives each row of `menu` its key in `context`: the first chord its
/// action declares there that no earlier row took (a user duplicate loses
/// its letter; L19). Rows keep the order they are drawn in.
pub fn assign_keys(menu: &mut Menu, keymap: &Keymap, context: Context) {
    let mut taken: Vec<KeyChord> = Vec::new();
    for row in &mut menu.rows {
        row.key = keymap
            .declared(context, &row.action)
            .iter()
            .find(|c| !taken.contains(c))
            .copied();
        if let Some(k) = row.key {
            taken.push(k);
        }
    }
}

/// The character a row's key types, when it is a bare letter or digit.
pub fn key_char(chord: &KeyChord) -> Option<char> {
    if chord.mods != crate::keymap::Mods::NONE {
        return None;
    }
    match chord.key {
        Key::Char(c) if c.is_alphanumeric() => Some(c),
        _ => None,
    }
}

/// Where `key` sits inside `name` (a char index), case-insensitively (L19):
/// in the first word that holds it, earlier words first, so the name's
/// head carries the cue (`Ritual, new item` → the `i` of `Ritual`); inside
/// that word its first letter when it equals the key, else the key's first
/// occurrence. `None` when it is not a letter of the name (drawn as a key
/// cell before it instead).
pub fn letter_at(name: &str, key: char) -> Option<usize> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let k = lower(key);
    let chars: Vec<char> = name.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // The next word: a run of letters and digits.
        let Some(start) =
            (i..chars.len()).find(|&j| chars.get(j).is_some_and(|c| c.is_alphanumeric()))
        else {
            break;
        };
        let end = (start..chars.len())
            .find(|&j| !chars.get(j).is_some_and(|c| c.is_alphanumeric()))
            .unwrap_or(chars.len());
        if let Some(at) = (start..end).find(|&j| chars.get(j).is_some_and(|c| lower(*c) == k)) {
            return Some(at);
        }
        i = end;
    }
    // A key that is a symbol inside the name (not a word character).
    chars.iter().position(|c| lower(*c) == k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_round_trip() {
        let all = ShellCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert_eq!(ShellCmd::Bench(0).meta().0, "bench.open.1");
        assert_eq!(ShellCmd::Bench(8).meta().1, "Go to bench item 9");
        assert_eq!(ShellCmd::Bench(9).meta().0, "bench.open");
    }

    #[test]
    fn the_letter_is_in_the_first_word_that_holds_it() {
        assert_eq!(letter_at("Traffic", 't'), Some(0));
        assert_eq!(letter_at("Transmuter", 'u'), Some(6));
        assert_eq!(letter_at("Settings", 'e'), Some(1));
        assert_eq!(letter_at("Extensions", 'x'), Some(1));
        // The first word wins over a later word's first letter.
        assert_eq!(letter_at("Ritual, new item", 'i'), Some(1));
        assert_eq!(letter_at("Recast, new item", 'r'), Some(0));
        assert_eq!(letter_at("Recast, new item", 'n'), Some(8));
        assert_eq!(letter_at("Intercept", 't'), Some(2));
        assert_eq!(letter_at("Mark rows", 'R'), Some(2));
        assert_eq!(letter_at("Open example project", 'p'), Some(1));
        assert_eq!(letter_at("Act on 3 marked", '3'), Some(7));
        assert_eq!(letter_at("Go to · this", '·'), Some(6));
        assert_eq!(letter_at("Held", 'z'), None);
        assert_eq!(letter_at("", 'a'), None);
    }

    fn row(name: &str, col: u8) -> Row {
        Row::new(Action::Help, name, col)
    }

    #[test]
    fn steps_wrap_and_skip_disabled_rows() {
        let m = Menu {
            rows: vec![
                row("a", 0),
                row("b", 0).disabled_if(Some("no".into())),
                row("c", 0),
                row("d", 1),
            ],
            ..Menu::default()
        };
        assert_eq!(m.first(), Some(0));
        assert_eq!(m.step(Some(0), true), Some(2));
        assert_eq!(m.step(Some(3), true), Some(0));
        assert_eq!(m.step(Some(0), false), Some(3));
        assert_eq!(m.step_in_column(Some(2), true), Some(0));
        assert_eq!(m.step_in_column(Some(3), true), Some(3));
        assert_eq!(m.column_step(Some(0), true), Some(3));
        assert_eq!(m.column_step(Some(3), false), Some(0));
        assert_eq!(m.edge(true), Some(3));
        assert_eq!(m.clamp(Some(99)), Some(0));
        assert_eq!(Menu::default().step(None, true), None);
        assert_eq!(Menu::default().column_step(None, true), None);
    }
}
