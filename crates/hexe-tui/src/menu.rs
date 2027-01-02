//! Context menus (E3): a popup of [`Action`]s for what is under the pointer
//! or the caret.
//!
//! # Model
//!
//! A [`Menu`] is a list of [`Entry`]s: items (an [`Action`] plus a label,
//! optionally disabled with a reason or checked), separators, and
//! submenus (one level is all hexe needs: Highlight, Convert selection).
//! Every item is an [`Action`] the command palette also lists (interaction
//! spec section 8): the menu is a shortcut, never the only path, and
//! running an item is exactly running that action with the menu closed.
//! Rows show the live full label of the item's binding in the chain the
//! menu opened from (rendered by `ui::menu`).
//!
//! Tools build their menus in [`ToolView::context_menu`]
//! (crate::tools::ToolView::context_menu) from what is focused; the app
//! opens them as a modal overlay ([`crate::app::Overlay::Menu`], context
//! `[menu]`) that traps every action until it closes.
//!
//! # Input
//!
//! - Keyboard: `↑`/`↓` (and `Tab`/`Shift+Tab`) move over enabled rows,
//!   wrapping; `Home`/`End`, `PgUp`/`PgDn` jump; `Enter` runs; `→` opens a
//!   submenu and `←` closes it; `Esc` closes a submenu, then the menu; the
//!   menu key again closes it. A letter jumps to the next enabled row whose
//!   label starts with it, and runs it when it is the only one, except a
//!   row that starts a tool ([`Item::starts_tool`]), which a letter only
//!   highlights.
//! - Mouse: a press highlights a row, the release on the same row runs it
//!   (dragging off cancels, as for destructive buttons). Hovering (E5)
//!   highlights an enabled row of the innermost level as in a desktop menu,
//!   so the lit row is the one `Enter` runs; it changes only when the
//!   pointer reaches another row (jitter inside one row never does), never
//!   opens or closes a submenu, and leaves disabled rows and the rows of a
//!   level under an open submenu alone. A press outside closes the menu; a
//!   right press outside reopens it there.
//! - A list longer than its page: a hover or a press never moves the page, so
//!   the release runs the row that was pressed (QA-MENU-1). A key or a wheel
//!   notch moves it only when the highlight leaves it, and only as far as the
//!   new row needs ([`Level::drawn`]); the `n more` cues and the scroll bar
//!   page it.
//! - A disabled row never runs: activating it shows its reason, or, for a
//!   row that explains itself ([`Item::explains`]), runs its action, which
//!   opens a dialog with the whole reason.

use ratatui::layout::Position;

use crate::action::{Action, Conversion, MouseAt, OastCmd, ScrollDir};
use crate::editor::Editor;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::Context;

/// Where a menu was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuTarget {
    /// The keyboard (`Alt+M`, `Shift+F10`, `Menu`): the focused pane, at
    /// its caret or selected row.
    Keyboard,
    /// A right press. The app has focused the pane under the pointer and
    /// the tool has moved its caret or row selection there
    /// ([`crate::tools::ToolView::point_at`]).
    Pointer(MouseAt),
}

/// A runnable row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// What it runs (also a palette row).
    pub action: Action,
    /// The bindable action whose live key the row shows, when
    /// [`Self::action`] is that action aimed at one thing (`Forward` for
    /// the held message the menu was opened on) and so has none itself.
    pub chord: Option<Box<Action>>,
    /// What the row says.
    pub label: String,
    /// Why it cannot run now (`nothing selected`), if it cannot.
    pub disabled: Option<&'static str>,
    /// A disabled row that explains itself: it can still be highlighted,
    /// and activating it runs [`Self::action`], which opens a dialog with
    /// the whole reason instead of running anything (S3 `Run ▸` rows).
    pub explains: bool,
    /// A mark in the right column of an enabled row, drawn in `danger`
    /// bold (`! intrusive`); a disabled row shows its reason there.
    pub tag: Option<&'static str>,
    /// The row starts a tool against a target: a typed letter only
    /// highlights it, never runs it (interaction.md §8 #10).
    pub starts_tool: bool,
    /// A toggle's state, drawn as `✓`.
    pub checked: Option<bool>,
    /// A muted word in the right column. On an enabled row (a hook that is
    /// `off`) a tag wins over it; on a disabled row it is drawn in place of
    /// [`Self::disabled`]'s short reason: the reason with its fix and live
    /// key (`off · Alt+Shift+A opens it`, Quick Cast's Ask row).
    pub note: Option<String>,
    /// The reason of a disabled row when it is only known at run time (a
    /// plugin view's action, TV4): shown instead of [`Self::disabled`].
    /// Already cleaned by whoever set it.
    pub why: Option<String>,
    /// What activating the row says while it is disabled, instead of the
    /// menu's own `<label>: <reason>`: a toast its owner worded (a plugin
    /// view's action says `◇ <plugin>: <label> · <reason>`, so the
    /// plugin's words never read as hexe's, QA-2551). Such a row can be
    /// highlighted, so the reason can be asked for by keyboard too. The
    /// menu stays open, as for every disabled row (interaction.md §8 #6).
    pub says: Option<String>,
    /// A cue word drawn in `accent` left of the right column of an enabled
    /// row (`suggested`, a check whose scan hints hold at the point,
    /// SC8.a). A word, so it reads in 16 colours and without colour; the
    /// label gives way to it.
    pub cue: Option<&'static str>,
    /// The row's icon (playtest K6), drawn in the menu's icon column when
    /// `[ui] menu_icons` is on. [`Self::new`] reads it from the action's
    /// verb ([`icons::for_action`]); [`Self::icon`] replaces it.
    pub icon: Option<icons::MenuIcon>,
}

impl Item {
    /// An item labelled with the action's title (without a parenthesised
    /// explanation).
    pub fn new(action: Action) -> Self {
        let title = action.title();
        let label = title.split(" (").next().unwrap_or(title).to_owned();
        Self {
            icon: icons::for_action(&action),
            action,
            chord: None,
            label,
            disabled: None,
            explains: false,
            tag: None,
            starts_tool: false,
            checked: None,
            note: None,
            why: None,
            says: None,
            cue: None,
        }
    }

    /// Sets or removes the row's icon ([`Self::icon`]).
    #[allow(dead_code)] // for menus whose verb the action id does not say
    pub fn icon(mut self, icon: Option<icons::MenuIcon>) -> Self {
        self.icon = icon;
        self
    }

    /// Sets the row's cue word ([`Self::cue`]).
    pub fn cue(mut self, cue: &'static str) -> Self {
        self.cue = Some(cue);
        self
    }

    /// Sets what activating the disabled row says ([`Self::says`]).
    pub fn says(mut self, toast: String) -> Self {
        self.says = Some(toast);
        self
    }

    /// Disables the item for a reason only known at run time
    /// ([`Self::why`]).
    pub fn disabled_because(mut self, reason: String) -> Self {
        self.disabled = Some("unavailable");
        self.why = Some(reason);
        self
    }

    /// Disables the item with the short `reason`, but keeps it reachable:
    /// activating it runs its action, which explains in full
    /// ([`Self::explains`]).
    pub fn disabled_explained(mut self, reason: &'static str) -> Self {
        self.disabled = Some(reason);
        self.explains = true;
        self
    }

    /// Sets the right-column mark ([`Self::tag`]).
    pub fn tag(mut self, tag: &'static str) -> Self {
        self.tag = Some(tag);
        self
    }

    /// Sets the muted right-column word ([`Self::note`]).
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Marks the row as one that starts a tool ([`Self::starts_tool`]).
    pub fn starts_tool(mut self) -> Self {
        self.starts_tool = true;
        self
    }

    /// Shows the live key of `action` ([`Self::chord`]).
    pub fn chord(mut self, action: Action) -> Self {
        self.chord = Some(Box::new(action));
        self
    }

    /// Replaces the label.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Disables the item with `reason` unless `ok`.
    pub fn enabled_if(mut self, ok: bool, reason: &'static str) -> Self {
        if !ok && self.disabled.is_none() {
            self.disabled = Some(reason);
        }
        self
    }

    /// Marks a toggle on or off.
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }
}

/// A row that opens a nested list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submenu {
    /// What the row says (`Highlight`).
    pub label: String,
    /// The nested rows.
    pub entries: Vec<Entry>,
    /// Why it cannot open now, if it cannot.
    pub disabled: Option<&'static str>,
    /// A muted word in the right column before `▸` (the insertion
    /// dropdown's armed recipe, TX-T9).
    pub note: Option<String>,
    /// The row's icon (K6): read from the label's verb (`Send to`, `Copy
    /// as`), as an item's is read from its action.
    pub icon: Option<icons::MenuIcon>,
}

impl Submenu {
    /// A submenu of `entries`.
    pub fn new(label: impl Into<String>, entries: Vec<Entry>) -> Self {
        let label = label.into();
        // The label as an id: `Send to` reads as `send_to`.
        let slug: String = label
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        Self {
            icon: icons::for_id(&slug),
            label,
            entries: clean(entries),
            disabled: None,
            note: None,
        }
    }

    /// Sets the right column's muted word ([`Self::note`]).
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Disables it with `reason` unless `ok`.
    pub fn enabled_if(mut self, ok: bool, reason: &'static str) -> Self {
        if !ok && self.disabled.is_none() {
            self.disabled = Some(reason);
        }
        self
    }
}

/// One row of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Runs an action.
    Item(Item),
    /// A divider between groups.
    Separator,
    /// A muted, non-selectable group label (QA-1266): names a section (the
    /// pivot popup's Send / Related / … groups, menu-layout §7.2). It divides
    /// like a separator and a click on it is a no-op (never a reason toast).
    Header(String),
    /// Opens a nested list.
    Submenu(Submenu),
}

impl From<Item> for Entry {
    fn from(i: Item) -> Self {
        Entry::Item(i)
    }
}

impl From<Submenu> for Entry {
    fn from(s: Submenu) -> Self {
        Entry::Submenu(s)
    }
}

/// Disables, submenus included, every row that would act on whatever is
/// shown now. True when one was enabled.
fn outdate(entries: &mut [Entry]) -> bool {
    let mut any = false;
    for e in entries {
        match e {
            Entry::Item(i) if i.chord.is_none() && i.disabled.is_none() => {
                i.disabled = Some(SUBJECT_LEFT);
                i.note = None;
                any = true;
            }
            Entry::Submenu(s) => any |= outdate(&mut s.entries),
            _ => {}
        }
    }
    any
}

/// Which row a drawn one was: its label, and what it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RowId {
    label: String,
    action: Option<Action>,
}

impl RowId {
    fn of(e: &Entry) -> Self {
        Self {
            label: e.label().to_owned(),
            action: match e {
                Entry::Item(i) => Some(i.action.clone()),
                _ => None,
            },
        }
    }

    /// The same row, also when the set it is about grew (`Forward all 3`,
    /// one more came).
    fn same(&self, other: &Self) -> bool {
        let grew = matches!((&self.action, &other.action), (Some(a), Some(b)) if a.same_button(b));
        self.label == other.label || grew
    }
}

impl Entry {
    /// [`RowId::same`] for two rows.
    fn same_row(&self, other: &Self) -> bool {
        RowId::of(self).same(&RowId::of(other))
    }

    /// What the row says (empty for a separator).
    pub fn label(&self) -> &str {
        match self {
            Entry::Item(i) => &i.label,
            Entry::Submenu(s) => &s.label,
            Entry::Header(h) => h,
            Entry::Separator => "",
        }
    }

    /// True for a row that can be selected and run.
    pub fn enabled(&self) -> bool {
        match self {
            Entry::Item(i) => i.disabled.is_none(),
            Entry::Submenu(s) => s.disabled.is_none(),
            Entry::Separator | Entry::Header(_) => false,
        }
    }

    /// True for a row the highlight can rest on: an enabled one, or a
    /// disabled one that explains itself ([`Item::explains`]) or has its
    /// own words for why ([`Item::says`]).
    pub fn selectable(&self) -> bool {
        self.enabled() || matches!(self, Entry::Item(i) if i.explains || i.says.is_some())
    }

    /// The reason to show for a disabled row.
    pub fn reason_text(&self) -> Option<String> {
        match self {
            Entry::Item(Item {
                disabled: Some(_),
                why: Some(why),
                ..
            }) => Some(why.clone()),
            _ => self.reason().map(str::to_owned),
        }
    }

    /// Why the row cannot run, for disabled rows.
    pub fn reason(&self) -> Option<&'static str> {
        match self {
            Entry::Item(i) => i.disabled,
            Entry::Submenu(s) => s.disabled,
            Entry::Separator | Entry::Header(_) => None,
        }
    }
}

/// Drops leading, trailing and doubled separators. A header already divides,
/// so a separator right before one is dropped too (and a header never trails).
fn clean(entries: Vec<Entry>) -> Vec<Entry> {
    // A blank header is a reserved, empty row (the pivot section's, UX-01-08),
    // content for this purpose: it neither divides nor is dropped.
    let is_div = |e: &Entry| match e {
        Entry::Separator => true,
        Entry::Header(h) => !h.is_empty(),
        _ => false,
    };
    let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
    for e in entries {
        if e == Entry::Separator {
            // Skip a separator with nothing but a divider before it, so it
            // never doubles up against a group header or another separator.
            if out.last().is_none_or(is_div) {
                continue;
            }
        } else if matches!(&e, Entry::Header(h) if !h.is_empty()) {
            // A header supersedes a trailing separator above it.
            while out.last() == Some(&Entry::Separator) {
                out.pop();
            }
        }
        out.push(e);
    }
    while out.last().is_some_and(is_div) {
        out.pop();
    }
    out
}

/// One open list: the root, or a submenu opened from the level above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Level {
    /// Its rows.
    pub entries: Vec<Entry>,
    /// The highlighted row, if any (always an enabled one).
    pub selected: Option<usize>,
    /// The row of the level above that opened it (0 for the root).
    pub parent_row: usize,
    /// The page of a list longer than it: its first row and how many, as
    /// the last frame showed it ([`Menu::note_pages`]) or as a cue or the
    /// scroll bar asked for it. The next frame starts from it and always
    /// shows the highlight, so no row moves until a key takes the highlight
    /// off the page: the pointer only ever reaches a row on it (QA-MENU-1).
    /// `None` before the first frame and while the whole list shows.
    pub drawn: Option<(usize, usize)>,
}

impl Level {
    fn new(entries: Vec<Entry>, parent_row: usize) -> Self {
        Self {
            entries,
            selected: None,
            parent_row,
            drawn: None,
        }
    }

    /// Shows rows from `top` (clamped so the last page is full) in a list
    /// of `visible` rows, whatever is highlighted, so disabled rows past
    /// the last enabled one can be read (findings.md section 14 fold 14).
    /// A highlight off the new page moves onto its enabled row (the last
    /// when paging down, the first when paging up), or goes away when the
    /// page has none, so Enter never runs a row that is not shown (`↑`
    /// then starts from the last enabled row).
    fn page(&mut self, top: usize, visible: usize) {
        let visible = visible.max(1);
        let top = top.min(self.entries.len().saturating_sub(visible));
        let page = top..top.saturating_add(visible);
        if !self.selected.is_some_and(|s| page.contains(&s)) {
            let down = self.selected.is_none_or(|s| s < top);
            let pick = {
                let mut shown = self.enabled_rows().filter(|r| page.contains(r));
                if down {
                    shown.last()
                } else {
                    shown.next()
                }
            };
            self.selected = pick;
        }
        self.drawn = Some((top, visible));
    }

    fn enabled_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.selectable())
            .map(|(i, _)| i)
    }

    /// Highlights the first enabled row, on the page that starts the list.
    fn first(&mut self) {
        let first = self.enabled_rows().next();
        self.selected = first;
        if let Some((top, _)) = &mut self.drawn {
            *top = 0;
        }
    }

    fn last(&mut self) {
        let last = self.enabled_rows().last();
        self.go_to(last);
    }

    /// A key or the wheel (never the pointer) puts the highlight on `row`.
    /// The page follows it, and moving up it also shows what stands right
    /// above the row and cannot be highlighted: its group's header, a
    /// separator, disabled rows.
    fn go_to(&mut self, row: Option<usize>) {
        self.selected = row;
        if let (Some(row), Some((top, _))) = (row, &mut self.drawn) {
            let mut above = self.entries.iter().take(row);
            let group = above.rposition(Entry::selectable).map_or(0, |r| r + 1);
            *top = (*top).min(group);
        }
    }

    /// Moves `delta` enabled rows (wrapping); from nothing, down selects the
    /// first and up the last.
    fn step(&mut self, delta: isize) {
        let rows: Vec<usize> = self.enabled_rows().collect();
        let n = rows.len();
        if n == 0 {
            self.go_to(None);
            return;
        }
        let at = self
            .selected
            .and_then(|s| rows.iter().position(|r| *r == s));
        let next = match at {
            None if delta >= 0 => 0,
            None => n - 1,
            Some(i) => {
                let n_i = isize::try_from(n).unwrap_or(isize::MAX);
                let i = isize::try_from(i).unwrap_or(0);
                usize::try_from((i + delta).rem_euclid(n_i)).unwrap_or(0)
            }
        };
        self.go_to(rows.get(next).copied());
    }
}

/// What feeding a menu an action did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Close without running anything.
    Close,
    /// Close and run this action.
    Run(Action),
    /// Stay open and show this toast (a disabled row's reason).
    Toast(String),
    /// Close, then open the menu for this right press instead.
    Reopen(MouseAt),
}

/// An open context menu. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    levels: Vec<Level>,
    /// The cell the menu opens below (the pointer, or the caret); `None`
    /// centres it.
    pub anchor: Option<Position>,
    /// The focus chain it opened from: its key labels come from there.
    pub chain: Vec<Context>,
    /// What it was opened for, so the app can rebuild it when the state
    /// it was built from changes while it is open ([`Menu::refresh`]).
    pub target: Option<MenuTarget>,
    /// The one thing the rows are about, where a tool's rows carry it (the
    /// held message's id): a rebuild about another thing is not taken, so
    /// the rows never change what they act on under the pointer. The rows
    /// that do not carry it ([`Item::chord`]) are disabled then.
    pub subject: Option<u64>,
    /// Run when it closes without running a row (Esc, a click outside):
    /// a menu opened from a dialog goes back to it.
    pub on_close: Option<Box<Action>>,
    /// Drawn in the root list's top border (L10's pick list: what it runs
    /// on); already escaped. Kept across [`Menu::refresh`].
    pub title: Option<String>,
    /// Drawn muted in the root list's bottom border (Quick Cast's `Enter
    /// starts at once · scope checked`); already escaped. Kept across
    /// [`Menu::refresh`].
    pub footer: Option<String>,
    /// Most rows the root list shows at once; more scroll (`▾ n more`).
    /// Quick Cast caps its body so its title and footer always show
    /// (QC2 review U3). Kept across [`Menu::refresh`].
    pub max_rows: Option<u16>,
    /// A muted chip after [`Self::title`] (the Hooks menu's `flags 3`);
    /// already escaped.
    pub title_note: Option<String>,
    /// A pointer-opened menu (a right press): the root row placed under
    /// [`Self::anchor`] instead of below it, so a click without moving the
    /// pointer lands on that row, not on the backdrop (QA-2170). Fixed at
    /// open time (the first enabled row then); a refresh that adds rows
    /// above it follows that row (QA-2262), so the row under the pointer
    /// stays the row the user saw there.
    pub under_pointer: Option<usize>,
    /// The rows the last frame drew: level, screen row and which one.
    drawn_rows: Vec<(usize, u16, RowId)>,
    /// Rows, with their level, drawn where the frame before showed another
    /// row (or none): a click on one that was never hovered runs nothing,
    /// once (QA-2262: a refresh landed between what the user saw and the
    /// click).
    unseen: Vec<(usize, RowId)>,
    /// A refresh changed the rows since the last frame (only then does a
    /// moved row count as unseen; a scroll or a submenu does not).
    refreshed: bool,
    /// When the last refresh changed the rows: an unseen row runs on the
    /// first click once it has been on screen for [`UNSEEN_FOR`] (UA2,
    /// GLOBAL-07: with hover off no motion ever clears it).
    changed_at: Option<std::time::Instant>,
    /// A submenu to open once a refresh enables it ([`Menu::open_submenu`]);
    /// dropped as soon as the user acts in the menu.
    want_submenu: Option<String>,
    /// The app's input clock ([`crate::app::AppState::now`]'s override), set
    /// by the app before a refresh or an input: [`UNSEEN_FOR`] is measured
    /// on it, so a test's fake clock decides, never the machine's load.
    pub clock: Option<std::time::Instant>,
}

/// How long a row that moved under a refresh stays unseen (UA2,
/// GLOBAL-07): long enough to catch a click aimed at the row that was
/// there, short enough that a deliberate click on what is shown runs.
pub const UNSEEN_FOR: std::time::Duration = std::time::Duration::from_millis(600);

/// The toast for a click on a menu row that appeared since the user could
/// see it (QA-2262).
pub const MENU_CHANGED_TOAST: &str = "The menu changed · click the row again";

impl Menu {
    /// A menu of `entries` (stray separators dropped), nothing selected.
    pub fn new(entries: Vec<Entry>) -> Self {
        Self {
            levels: vec![Level::new(clean(entries), 0)],
            anchor: None,
            chain: Vec::new(),
            target: None,
            subject: None,
            on_close: None,
            title: None,
            footer: None,
            max_rows: None,
            title_note: None,
            under_pointer: None,
            drawn_rows: Vec::new(),
            unseen: Vec::new(),
            refreshed: false,
            changed_at: None,
            want_submenu: None,
            clock: None,
        }
    }

    /// Takes `fresh`'s rows (a rebuild of this menu from newer state, e.g.
    /// a row's record that loaded after the menu opened) and keeps where
    /// the user is: the anchor, the chain, each level's highlighted row
    /// while it is the same enabled row, and open submenus while their
    /// parent row is still the same submenu. Returns whether anything
    /// changed.
    pub fn refresh(&mut self, fresh: Menu) -> bool {
        if self.subject != fresh.subject {
            // What it was about is gone. Its rows stay: closed, the next key
            // would go into whatever is shown now.
            let mut changed = false;
            if self.subject.is_some() {
                for l in &mut self.levels {
                    changed |= outdate(&mut l.entries);
                }
            }
            return changed;
        }
        let Some(root) = fresh.levels.into_iter().next() else {
            return false;
        };
        if self.entries() == root.entries.as_slice() {
            return false;
        }
        // QA-2262: the row under the pointer stays that row (by identity),
        // so rows added above it grow the list upward, never shift it.
        if let Some(u) = self.under_pointer {
            let was = self.entries().get(u).cloned();
            let first = root.entries.iter().position(Entry::selectable).unwrap_or(0);
            let now = was
                .and_then(|w| {
                    let rows = &root.entries;
                    let same = |e: &Entry| e.selectable() && e.same_row(&w);
                    rows.iter()
                        .position(|e| *e == w)
                        .or_else(|| rows.iter().position(same))
                })
                .unwrap_or(first);
            self.under_pointer = Some(now);
        }
        let old = std::mem::take(&mut self.levels);
        // UA2: a root submenu open before the refresh stays open where its
        // row moved (a pivot's Run list while the rows above it change).
        let open_sub = old.get(1).and_then(|sub| {
            match old.first().and_then(|l| l.entries.get(sub.parent_row)) {
                Some(Entry::Submenu(s)) => Some(s.label.clone()),
                _ => None,
            }
        });
        let mut entries = root.entries;
        for (depth, was) in old.iter().enumerate() {
            if depth > 0 {
                // A submenu stays open while its parent row is still the
                // same enabled submenu.
                let label = |levels: &[Level]| {
                    levels
                        .get(depth - 1)
                        .and_then(|l| l.entries.get(was.parent_row))
                        .map(|e| e.label().to_owned())
                };
                let same = label(&old) == label(&self.levels);
                match self
                    .levels
                    .last()
                    .and_then(|l| l.entries.get(was.parent_row))
                {
                    Some(Entry::Submenu(s)) if same && s.disabled.is_none() => {
                        entries = s.entries.clone();
                    }
                    _ => break,
                }
            }
            let mut level = Level::new(std::mem::take(&mut entries), was.parent_row);
            level.selected =
                was.selected
                    .filter(|&r| match (was.entries.get(r), level.entries.get(r)) {
                        (Some(a), Some(b)) => b.selectable() && a.same_row(b),
                        _ => false,
                    });
            level.drawn = was.drawn;
            if was.selected.is_some() && level.selected.is_none() {
                level.first();
            }
            self.levels.push(level);
        }
        self.refreshed = true;
        self.changed_at = Some(self.now());
        if self.levels.len() == 1 {
            if let Some(label) = self.want_submenu.take() {
                // Still asked for: open now, or keep waiting while disabled.
                self.open_submenu(&label);
            } else if let Some(label) = open_sub {
                // Was open: reopen where its row moved, but never arm a
                // later surprise open if it is disabled now.
                self.open_submenu(&label);
                self.want_submenu = None;
            }
        }
        true
    }

    /// The frame drew these rows (level, screen row, row index): a row
    /// drawn where the frame before showed another one of its list becomes
    /// unseen (QA-2262). A list's first frame marks nothing.
    pub fn note_drawn(&mut self, rows: &[(usize, u16, usize)]) {
        let now: Vec<(usize, u16, RowId)> = rows
            .iter()
            .filter_map(|&(level, y, row)| Some((level, y, self.row_id(level, row)?)))
            .collect();
        let refreshed = std::mem::take(&mut self.refreshed);
        if now == self.drawn_rows {
            return;
        }
        if refreshed {
            for (level, y, row) in &now {
                let was = || self.drawn_rows.iter().filter(|(l, ..)| l == level);
                let there = was().any(|(_, at, before)| at == y && before.same(row));
                let marked = |(l, u): &(usize, RowId)| l == level && u.same(row);
                if was().next().is_some() && !there && !self.unseen.iter().any(marked) {
                    self.unseen.push((*level, row.clone()));
                }
            }
            // A row no longer drawn is no longer a click target.
            self.unseen
                .retain(|(level, u)| now.iter().any(|(l, _, n)| l == level && n.same(u)));
        }
        self.drawn_rows = now;
    }

    /// The frame showed these pages of lists longer than them: `(level,
    /// first row, rows)`. A level that is not among them was drawn whole.
    pub fn note_pages(&mut self, pages: &[(usize, usize, usize)]) {
        for (n, level) in self.levels.iter_mut().enumerate() {
            level.drawn = pages
                .iter()
                .find(|(l, ..)| *l == n)
                .map(|&(_, top, rows)| (top, rows));
        }
    }

    /// Now on the app's input clock (the real clock without one).
    fn now(&self) -> std::time::Instant {
        self.clock.unwrap_or_else(std::time::Instant::now)
    }

    fn is_unseen(&self, level: usize, row: usize) -> bool {
        let now = self.now();
        let fresh = self
            .changed_at
            .is_some_and(|t| now.saturating_duration_since(t) < UNSEEN_FOR);
        fresh
            && self
                .row_id(level, row)
                .is_some_and(|row| self.unseen.iter().any(|(l, u)| *l == level && u.same(&row)))
    }

    /// Which one row `row` of level `level` is.
    fn row_id(&self, level: usize, row: usize) -> Option<RowId> {
        self.levels.get(level)?.entries.get(row).map(RowId::of)
    }

    /// Ages every change past [`UNSEEN_FOR`] (tests stand in for the wait).
    #[cfg(test)]
    pub(crate) fn expire_unseen(&mut self) {
        self.changed_at = None;
    }

    fn seen(&mut self, level: usize, row: usize) {
        if let Some(row) = self.row_id(level, row) {
            self.unseen.retain(|(l, u)| *l != level || !u.same(&row));
        }
    }

    /// Opens below `cell`.
    pub fn at(mut self, cell: Position) -> Self {
        self.anchor = Some(cell);
        self
    }

    /// Opens at a right press on `cell` (interaction.md §8 #8): the first
    /// enabled root row lies under the pointer (clamped to the screen), so
    /// a click there without moving runs it. Nothing is highlighted and the
    /// release of the right button that opened it runs nothing: a row runs
    /// on a press and a release on the same row.
    pub fn at_pointer(&mut self, cell: Position) {
        self.anchor = Some(cell);
        self.under_pointer = Some(
            self.levels
                .first()
                .and_then(|l| l.enabled_rows().next())
                .unwrap_or(0),
        );
    }

    /// True if there is nothing to show.
    pub fn is_empty(&self) -> bool {
        self.levels.first().is_none_or(|l| l.entries.is_empty())
    }

    /// The open lists, root first.
    pub fn levels(&self) -> &[Level] {
        &self.levels
    }

    /// The root's rows.
    pub fn entries(&self) -> &[Entry] {
        self.levels.first().map_or(&[], |l| l.entries.as_slice())
    }

    /// Inserts `entries` into the root right after its send group (the
    /// last of Send to Recast / Ritual / Transmuter / Scry), if the
    /// root offers Send to Recast: message and row menus gain the
    /// cross-tool Findings rows there (V3). False if nothing was inserted.
    pub fn insert_after_sends(&mut self, entries: Vec<Entry>) -> bool {
        let Some(root) = self.levels.first_mut() else {
            return false;
        };
        let is_send = |e: &Entry| {
            matches!(e, Entry::Item(i) if matches!(
                i.action,
                Action::SendToRecast
                    | Action::SendToRitual
                    | Action::SendToTransmuter
                    | Action::SendToScry
                    | Action::SendResponseToScry
            ))
        };
        let offers_recast = root
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Item(i) if i.action == Action::SendToRecast));
        let Some(last) = root.entries.iter().rposition(is_send) else {
            return false;
        };
        if !offers_recast {
            return false;
        }
        let at = last + 1;
        root.entries.splice(at..at, entries);
        // Selection indices after the insert point moved; a fresh menu has
        // none, but keep a selection valid if one was made.
        root.selected = None;
        true
    }

    /// Prepends `extra` rows to the root list (the entity-graph pivot popup,
    /// M9b: the pivots are the **first section** of the context menu,
    /// menu-layout §7.2). Stray separators are dropped afterwards. A no-op
    /// when `extra` is empty.
    pub fn prepend(&mut self, extra: Vec<Entry>) {
        if extra.is_empty() {
            return;
        }
        let Some(root) = self.levels.first_mut() else {
            return;
        };
        let mut rows = extra;
        rows.append(&mut root.entries);
        root.entries = clean(rows);
        root.selected = None;
    }

    /// Puts `entry` in place of the root row labelled `label`; false when
    /// there is no such row.
    pub fn replace_row(&mut self, label: &str, entry: Entry) -> bool {
        let Some(slot) = self
            .levels
            .first_mut()
            .and_then(|l| l.entries.iter_mut().find(|e| e.label() == label))
        else {
            return false;
        };
        *slot = entry;
        true
    }

    /// Appends `extra` rows to the root list (plugin-contributed items, I2),
    /// dropping stray separators afterwards. A no-op when `extra` has no
    /// enabled row to show.
    pub fn append(&mut self, extra: Vec<Entry>) {
        let Some(root) = self.levels.first_mut() else {
            return;
        };
        root.entries.extend(extra);
        root.entries = clean(std::mem::take(&mut root.entries));
        root.selected = None;
    }

    /// Appends `extra` rows to the end of the root's first submenu whose
    /// label starts with `prefix` (the insertion dropdown's `Checks for …`
    /// list, SC3). False, and nothing changes, when there is none.
    pub fn append_to_submenu(&mut self, prefix: &str, extra: Vec<Entry>) -> bool {
        let Some(root) = self.levels.first_mut() else {
            return false;
        };
        let found = root.entries.iter_mut().find_map(|e| match e {
            Entry::Submenu(s) if s.label.starts_with(prefix) => Some(s),
            _ => None,
        });
        let Some(sub) = found else {
            return false;
        };
        sub.entries.extend(extra);
        sub.entries = clean(std::mem::take(&mut sub.entries));
        true
    }

    /// Makes every disabled root row running `action` explain itself
    /// ([`Item::explains`]): activating it runs the action, which says the
    /// whole reason (QC1: a long Quick Cast reason is cut on the right).
    pub fn explain_action(&mut self, action: &Action) {
        for e in self.levels.iter_mut().flat_map(|l| l.entries.iter_mut()) {
            if let Entry::Item(i) = e {
                if i.action == *action && i.disabled.is_some() {
                    i.explains = true;
                }
            }
        }
    }

    /// Disables every row running `action` with `reason` (submenus
    /// included), unless already disabled: the app's say on a row a tool's
    /// menu offers (QC1: Quick Cast off where no request is focused).
    pub fn disable_action(&mut self, action: &Action, reason: &'static str) {
        if let Some(root) = self.levels.first_mut() {
            disable(&mut root.entries, action, reason);
        }
    }

    /// Highlights the first enabled row (a keyboard-opened menu).
    pub fn select_first(&mut self) {
        if let Some(l) = self.levels.first_mut() {
            l.first();
        }
    }

    /// Highlights the root row running `action` when it is an enabled one
    /// (a menu re-opened after one of its toggles keeps the user's row).
    /// The page holds while the row is on it, and opens on the row when it
    /// is not. False, and nothing changed, when there is none.
    pub fn select_action(&mut self, action: &Action) -> bool {
        let Some(root) = self.levels.first_mut() else {
            return false;
        };
        let row = root
            .entries
            .iter()
            .position(|e| matches!(e, Entry::Item(i) if i.action == *action) && e.selectable());
        if let Some(r) = row {
            root.selected = row;
            root.drawn = root
                .drawn
                .filter(|(top, n)| (*top..top.saturating_add(*n)).contains(&r));
        }
        row.is_some()
    }

    /// Why the highlighted row of the innermost open list cannot run, in
    /// full, when it is a disabled row that can be highlighted (one that
    /// [`Item::says`] or explains): the status line shows it, as the
    /// menu's right column cuts it (QA-TX9-T6).
    pub fn selected_reason(&self) -> Option<String> {
        let level = self.levels.last()?;
        match level.entries.get(level.selected?) {
            Some(Entry::Item(i)) if i.disabled.is_some() => i
                .why
                .clone()
                .or_else(|| i.disabled.map(str::to_owned))
                .map(|why| format!("{}: {why}", i.label)),
            _ => None,
        }
    }

    /// The action of the root row selected, if a root item is (a refresh
    /// that shifts rows puts the selection back on it).
    pub fn selected_action(&self) -> Option<Action> {
        if self.levels.len() != 1 {
            return None;
        }
        let root = self.levels.first()?;
        match root.entries.get(root.selected?) {
            Some(Entry::Item(i)) => Some(i.action.clone()),
            _ => None,
        }
    }

    /// Opens the root's submenu labelled `label` (UA2: a `→ run a tool on
    /// …` pivot lands in the service's Run list). One still disabled (its
    /// rows are being checked; its reason shows on the row) opens when a
    /// refresh enables it. False when it did not open now.
    pub fn open_submenu(&mut self, label: &str) -> bool {
        let Some(row) = self
            .entries()
            .iter()
            .position(|e| matches!(e, Entry::Submenu(s) if s.label == label))
        else {
            return false;
        };
        let _ = self.activate(0, row);
        let open = self.levels.len() > 1;
        self.want_submenu = (!open).then(|| label.to_owned());
        open
    }

    /// Highlights the first enabled row of the root only if nothing is
    /// selected there (M9b: a keyboard pivot menu left unselected while its
    /// pivots loaded lands on the first pivot once they fold in, without
    /// disturbing a selection the user already moved).
    pub fn select_first_if_unset(&mut self) {
        if self.levels.len() == 1 {
            if let Some(l) = self.levels.first_mut() {
                if l.selected.is_none() {
                    l.first();
                }
            }
        }
    }

    /// Every item's action, submenus included, in order.
    #[allow(dead_code)] // tests and extension menus (I1)
    pub fn actions(&self) -> Vec<Action> {
        fn walk(entries: &[Entry], out: &mut Vec<Action>) {
            for e in entries {
                match e {
                    Entry::Item(i) => out.push(i.action.clone()),
                    Entry::Submenu(s) => walk(&s.entries, out),
                    Entry::Separator | Entry::Header(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(self.entries(), &mut out);
        out
    }

    /// The item running `action`, searched through submenus.
    #[allow(dead_code)] // tests and extension menus (I1)
    pub fn item(&self, action: &Action) -> Option<&Item> {
        fn walk<'a>(entries: &'a [Entry], action: &Action) -> Option<&'a Item> {
            entries.iter().find_map(|e| match e {
                Entry::Item(i) if i.action == *action => Some(i),
                Entry::Submenu(s) => walk(&s.entries, action),
                _ => None,
            })
        }
        walk(self.entries(), action)
    }

    /// The pointer reached row `row` of level `level` (E5): it becomes the
    /// highlighted row if it is an enabled row of the innermost level.
    pub fn hover(&mut self, level: usize, row: usize) {
        self.want_submenu = None;
        self.seen(level, row);
        if level.saturating_add(1) != self.levels.len() {
            return;
        }
        if let Some(l) = self.levels.get_mut(level) {
            if l.entries.get(row).is_some_and(Entry::selectable) {
                l.selected = Some(row);
            }
        }
    }

    /// The innermost open level.
    fn top(&mut self) -> Option<&mut Level> {
        self.levels.last_mut()
    }

    /// Closes the levels above `level`.
    fn keep_levels(&mut self, level: usize) {
        self.levels.truncate(level.saturating_add(1).max(1));
    }

    /// Runs or opens row `row` of level `level`.
    fn activate(&mut self, level: usize, row: usize) -> Outcome {
        self.keep_levels(level);
        let Some(l) = self.levels.get_mut(level) else {
            return Outcome::Open;
        };
        let Some(entry) = l.entries.get(row).cloned() else {
            return Outcome::Open;
        };
        if let Entry::Item(i) = &entry {
            if i.disabled.is_some() && i.explains {
                // It explains itself (a dialog), it does not run.
                return Outcome::Run(i.action.clone());
            }
            // Its owner's own words for why; the menu stays open, as for
            // every disabled row.
            if let (Some(_), Some(text)) = (i.disabled, &i.says) {
                return Outcome::Toast(text.clone());
            }
        }
        if let Some(reason) = entry.reason_text() {
            return Outcome::Toast(format!("{}: {reason}", entry.label()));
        }
        match entry {
            Entry::Item(i) => Outcome::Run(i.action),
            Entry::Submenu(s) => {
                l.selected = Some(row);
                let mut sub = Level::new(s.entries, row);
                sub.first();
                self.levels.push(sub);
                Outcome::Open
            }
            // A separator or a group header is inert: a click is a no-op.
            Entry::Separator | Entry::Header(_) => Outcome::Open,
        }
    }

    /// Runs the highlighted row of the innermost level.
    fn activate_selected(&mut self) -> Outcome {
        let level = self.levels.len().saturating_sub(1);
        match self.levels.last().and_then(|l| l.selected) {
            Some(row) => self.activate(level, row),
            None => Outcome::Open,
        }
    }

    /// A typed letter: the next enabled row starting with it; run it if it
    /// is the only one, unless it starts a tool ([`Item::starts_tool`]),
    /// which a letter only ever highlights (interaction.md §8 #10).
    fn mnemonic(&mut self, c: char) -> Outcome {
        let level = self.levels.len().saturating_sub(1);
        let Some(l) = self.levels.last_mut() else {
            return Outcome::Open;
        };
        let want: Vec<char> = c.to_lowercase().collect();
        let starts = |e: &Entry| {
            e.label()
                .chars()
                .find(|ch| ch.is_alphanumeric())
                .is_some_and(|ch| ch.to_lowercase().eq(want.iter().copied()))
        };
        let rows: Vec<usize> = l
            .enabled_rows()
            .filter(|&i| l.entries.get(i).is_some_and(starts))
            .collect();
        match rows.as_slice() {
            [] => Outcome::Open,
            [only] => {
                let only = *only;
                let tool = matches!(
                    l.entries.get(only),
                    Some(Entry::Item(i)) if i.starts_tool || i.explains
                );
                if tool {
                    l.go_to(Some(only));
                    return Outcome::Open;
                }
                self.activate(level, only)
            }
            many => {
                let next = many
                    .iter()
                    .find(|&&r| l.selected.is_none_or(|s| r > s))
                    .or(many.first())
                    .copied();
                l.go_to(next);
                Outcome::Open
            }
        }
    }

    /// Handles an action while the menu is open; it traps everything.
    /// [`Menu::handle`] on the app's input clock (UA2, GLOBAL-07: the
    /// unseen window runs on it).
    pub fn handle_at(&mut self, action: &Action, clock: Option<std::time::Instant>) -> Outcome {
        self.clock = clock;
        self.handle(action)
    }

    pub fn handle(&mut self, action: &Action) -> Outcome {
        // The user acts here: a submenu asked for earlier never pops open
        // under their hands later (UA2 review).
        self.want_submenu = None;
        match action {
            Action::Cancel => {
                if self.levels.len() > 1 {
                    self.levels.pop();
                    return Outcome::Open;
                }
                Outcome::Close
            }
            Action::ContextMenu => Outcome::Close,
            // App-level escapes still work, with the menu closed first.
            Action::Quit | Action::CommandPalette => Outcome::Run(action.clone()),
            Action::ScrollUp | Action::FocusPrev => self.step(-1),
            Action::ScrollDown | Action::FocusNext => self.step(1),
            Action::ScrollTop | Action::PageUp => {
                if let Some(l) = self.top() {
                    l.first();
                }
                Outcome::Open
            }
            Action::ScrollBottom | Action::PageDown => {
                if let Some(l) = self.top() {
                    l.last();
                }
                Outcome::Open
            }
            Action::Confirm => self.activate_selected(),
            Action::Key(chord) => {
                let plain = !(chord.mods.ctrl || chord.mods.alt || chord.mods.super_);
                match chord.key {
                    Key::Up if plain => self.step(-1),
                    Key::Down if plain => self.step(1),
                    Key::Home if plain => self.handle(&Action::ScrollTop),
                    Key::End if plain => self.handle(&Action::ScrollBottom),
                    Key::Enter if plain => self.activate_selected(),
                    Key::Right if plain => {
                        let level = self.levels.len().saturating_sub(1);
                        match self.levels.last() {
                            Some(l) => {
                                match (l.selected, l.selected.and_then(|s| l.entries.get(s))) {
                                    (Some(row), Some(Entry::Submenu(_))) => {
                                        self.activate(level, row)
                                    }
                                    _ => Outcome::Open,
                                }
                            }
                            None => Outcome::Open,
                        }
                    }
                    Key::Left if plain && self.levels.len() > 1 => {
                        self.levels.pop();
                        Outcome::Open
                    }
                    Key::Char(c) if plain => self.mnemonic(c),
                    _ => Outcome::Open,
                }
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                match at.target {
                    Some(HitTarget::MenuRow { level, row }) => {
                        self.keep_levels(level);
                        if let Some(l) = self.levels.get_mut(level) {
                            if l.entries.get(row).is_some_and(Entry::selectable) {
                                l.selected = Some(row);
                            }
                        }
                        Outcome::Open
                    }
                    // The second half of a double click whose first click
                    // opened this menu (UX-02-01: a click on the selected
                    // row acts) does not close it again.
                    // UX-03-05 #2 (F-MB3-08): a click then a double click
                    // arrives as click, double, triple: the triple is that
                    // double click's second half and keeps the menu too.
                    Some(HitTarget::Backdrop)
                        if matches!(action, Action::DoubleClick(_) | Action::TripleClick(_)) =>
                    {
                        Outcome::Open
                    }
                    Some(HitTarget::Backdrop) => Outcome::Close,
                    _ => Outcome::Open,
                }
            }
            Action::ActivateMenuRow { level, row } if self.is_unseen(*level, *row) => {
                self.seen(*level, *row);
                Outcome::Toast(MENU_CHANGED_TOAST.to_owned())
            }
            Action::ActivateMenuRow { level, row } => self.activate(*level, *row),
            Action::MenuPage {
                level,
                top,
                visible,
            } => {
                self.keep_levels(*level);
                if let Some(l) = self.levels.get_mut(*level) {
                    l.page(*top, *visible);
                }
                Outcome::Open
            }
            // A3: a level's scroll bar pages it as its `▾ n more` cue does.
            Action::ScrollTo { part, offset, view } => {
                self.keep_levels(*part);
                if let Some(l) = self.levels.get_mut(*part) {
                    l.page(*offset, *view);
                }
                Outcome::Open
            }
            Action::ContextMenuAt(at) => match at.target {
                Some(HitTarget::MenuRow { .. } | HitTarget::Overlay) => Outcome::Open,
                _ => Outcome::Reopen(at.clone()),
            },
            Action::Scroll { at, dir } => {
                if let Some(HitTarget::MenuRow { level, .. }) = at.target {
                    self.keep_levels(level);
                } else if at.target.is_none() {
                    // UX-02-07: the wheel off a row (the frame, a `▾ N
                    // more` cue, a gap) scrolls the top level too.
                } else if !matches!(at.target, Some(HitTarget::Overlay)) {
                    return Outcome::Open;
                }
                match dir {
                    ScrollDir::Up => return self.step(-1),
                    ScrollDir::Down => return self.step(1),
                    ScrollDir::Left | ScrollDir::Right => {}
                }
                Outcome::Open
            }
            // SC7: an insertion command an enabled root row carries (the
            // dropdown's Ritual rows) runs as that row would, e.g. from
            // the palette or a binding while the menu is up.
            Action::Insertion(_)
                if self.entries().iter().any(
                    |e| matches!(e, Entry::Item(i) if i.action == *action && i.disabled.is_none()),
                ) =>
            {
                Outcome::Run(action.clone())
            }
            _ => Outcome::Open,
        }
    }

    fn step(&mut self, delta: isize) -> Outcome {
        if let Some(l) = self.top() {
            l.step(delta);
        }
        Outcome::Open
    }
}

/// Disables every item running `action` (submenus included) with
/// `reason`, unless it is already disabled.
pub fn disable(entries: &mut [Entry], action: &Action, reason: &'static str) {
    for e in entries {
        match e {
            Entry::Item(i) if i.action == *action && i.disabled.is_none() => {
                i.disabled = Some(reason);
            }
            Entry::Submenu(s) => disable(&mut s.entries, action, reason),
            _ => {}
        }
    }
}

/// Reason shown on the rows of a menu whose subject is gone
/// ([`Menu::subject`]) and that would act on what is shown instead.
pub const SUBJECT_LEFT: &str = "its message left";
/// Reason shown on items that edit a read-only message.
pub const READ_ONLY: &str = "read-only";
/// Reason shown on items that need a selection.
pub const NO_SELECTION: &str = "nothing selected";

/// Send to Recast / Ritual, enabled unless `blocked` says why not.
pub fn send_entries(blocked: Option<&'static str>) -> Vec<Entry> {
    let ok = blocked.is_none();
    let why = blocked.unwrap_or_default();
    vec![
        Item::new(Action::SendToRecast).enabled_if(ok, why).into(),
        Item::new(Action::SendToRitual).enabled_if(ok, why).into(),
    ]
}

/// Send to Scry (request) / (response) for a list row (H3), each
/// enabled unless its reason says why not.
pub fn scry_row_entries(
    request: Option<&'static str>,
    response: Option<&'static str>,
) -> Vec<Entry> {
    vec![
        Item::new(Action::SendToScry)
            .label("Send to Scry (request)")
            .enabled_if(request.is_none(), request.unwrap_or_default())
            .into(),
        Item::new(Action::SendResponseToScry)
            .label("Send to Scry (response)")
            .enabled_if(response.is_none(), response.unwrap_or_default())
            .into(),
    ]
}

/// `Replay as…` and `New identity from this…` (BK 1.1), enabled unless
/// `blocked` says why not.
pub fn replay_entries(blocked: Option<&'static str>) -> Vec<Entry> {
    use crate::action::ReplayCmd;
    let row = |cmd| {
        Item::new(Action::Replay(cmd))
            .enabled_if(blocked.is_none(), blocked.unwrap_or_default())
            .into()
    };
    vec![row(ReplayCmd::As), row(ReplayCmd::IdentityFrom)]
}

/// Copy URL / as curl / as HTTP request, enabled unless `blocked` says
/// why not.
pub fn copy_as_entries(blocked: Option<&'static str>) -> Vec<Entry> {
    let ok = blocked.is_none();
    let why = blocked.unwrap_or_default();
    vec![
        Item::new(Action::CopyUrl).enabled_if(ok, why).into(),
        Item::new(Action::CopyAsCurl).enabled_if(ok, why).into(),
        Item::new(Action::CopyAsHttp).enabled_if(ok, why).into(),
    ]
}

/// Puts [`replay_entries`] right after `Send to Ritual`, with the other
/// ways to another tool.
pub fn add_replay(entries: &mut Vec<Entry>) {
    let after = entries
        .iter()
        .position(|e| matches!(e, Entry::Item(i) if i.action == Action::SendToRitual));
    if let Some(i) = after {
        entries.splice(i + 1..i + 1, replay_entries(None));
    }
}

/// Puts `Save request to file…` right after `Copy as HTTP request`
/// (P-DE-9): the ways to take a request to another tool stand together,
/// in the same words, in Traffic, Recast and Held.
pub fn add_save_request(entries: &mut Vec<Entry>, blocked: Option<&'static str>) {
    let after = entries
        .iter()
        .position(|e| matches!(e, Entry::Item(i) if i.action == Action::CopyAsHttp));
    if let Some(i) = after {
        let save = Item::new(Action::Save(SAVE_REQUEST))
            .enabled_if(blocked.is_none(), blocked.unwrap_or_default());
        entries.insert(i + 1, save.into());
    }
}

/// `save.request`: the whole request as a raw HTTP file.
pub const SAVE_REQUEST: crate::action::SaveCmd = crate::action::SaveCmd {
    response: false,
    part: hexe_core::http::save::SavePart::Whole,
};

/// The editor menu's submenu of line edits.
pub const EDIT_LINE: &str = "Edit line";

/// The menu of any C3 message editor (UX editor review #12): send to a
/// tool, clipboard and selection, copy-as, view toggles. `message` says why
/// the message-level items (send, copy-as) cannot run, if they cannot.
/// Hosts put their own items (Cast request, Forward, …) first.
pub fn editor_entries(ed: &Editor, message: Option<&'static str>) -> Vec<Entry> {
    let opts = ed.options();
    let editable = !opts.read_only;
    let selected = ed.selection().is_some();
    let convert: Vec<Entry> = Conversion::ALL
        .into_iter()
        .map(|c| {
            let label = match c {
                Conversion::UrlDecode => "URL-decode",
                Conversion::UrlEncode => "URL-encode key characters",
                Conversion::Base64Decode => "Base64-decode",
                Conversion::Base64Encode => "Base64-encode",
            };
            Item::new(Action::Convert(c)).label(label).into()
        })
        .collect();
    let mut out = send_entries(message);
    // The selection verbs (P0.1: Transmuter, Quick Cast, …) take the
    // selection, else the whole message; Scry likewise.
    out.extend(crate::verbs::entries(&crate::verbs::Subject::of_editor(ed)));
    out.push(
        Item::new(Action::SendToScry)
            .enabled_if(!ed.message().is_empty(), "empty")
            .into(),
    );
    out.push(Entry::Separator);
    out.extend([
        Item::new(Action::Cut)
            .label("Cut")
            .enabled_if(editable, READ_ONLY)
            .enabled_if(selected, NO_SELECTION)
            .into(),
        Item::new(Action::Copy)
            .label("Copy")
            .enabled_if(selected, NO_SELECTION)
            .into(),
        Item::new(Action::PasteClipboard)
            .label("Paste")
            .enabled_if(editable, READ_ONLY)
            .into(),
        Item::new(Action::SelectAll).into(),
        Item::new(Action::ExpandSelection).into(),
        // K3: the caret's line, or every line the selection touches.
        Item::new(Action::DeleteLine)
            .enabled_if(editable, READ_ONLY)
            .into(),
    ]);
    if editable {
        // One row, so the longest menus still fit 24.
        let lines = [
            Action::DeleteToEol,
            Action::OpenLine { above: false },
            Action::OpenLine { above: true },
            Action::JoinLine,
        ];
        let rows = lines.map(|a| Item::new(a).into());
        out.push(Entry::Submenu(Submenu::new(EDIT_LINE, rows.into())));
    }
    out.extend([
        Submenu::new("Convert selection", convert)
            .enabled_if(editable, READ_ONLY)
            .enabled_if(selected, NO_SELECTION)
            .into(),
        // K6: a fresh payload at the caret, or over the selection. One
        // row, so the intercept menu still fits 24 rows.
        Submenu::new(
            "Insert Oracle payload",
            vec![
                Item::new(Action::Oast(OastCmd::InsertPayload))
                    .label("Payload")
                    .into(),
                Item::new(Action::Oast(OastCmd::InsertPayloadUrl))
                    .label("Payload as URL")
                    .into(),
            ],
        )
        .enabled_if(editable, READ_ONLY)
        .into(),
        Entry::Separator,
    ]);
    out.extend(copy_as_entries(message));
    out.extend([
        Entry::Separator,
        Item::new(Action::ToggleWrap)
            .label("Line wrap")
            .checked(opts.wrap)
            .into(),
        Item::new(Action::ToggleLineNumbers)
            .label("Line numbers")
            .checked(opts.line_numbers)
            .into(),
    ]);
    if ed.may_be_modal() {
        out.push(
            Item::new(Action::EditorModeToggle)
                .label("Vim mode")
                .checked(ed.modal())
                .into(),
        );
    }
    out
}

/// The plain action a pivot runs on the row its menu is for, when it is
/// one the tool menus offer as well (playtest #7, QA-2321): a pivot with an
/// equivalent is the same command under another name, so a menu that
/// already has the action lists it once, under the action's own title.
pub fn pivot_equivalent(p: &hexe_core::graph::PivotAction) -> Option<Action> {
    use hexe_core::graph::PivotAction as P;
    match p {
        // `RevealInsertion` opens the request in Recast too (QA-1242).
        P::SendToRecast(_) | P::RevealInsertion(_) => Some(Action::SendToRecast),
        P::SendToRitual(_) => Some(Action::SendToRitual),
        P::SendToScry(_) => Some(Action::SendToScry),
        _ => None,
    }
}

/// True for a tool's own "Show in Traffic" command (the row's exchange in
/// Traffic › all, UA2).
fn shows_in_traffic(a: &Action) -> bool {
    matches!(
        a,
        Action::Findings(crate::tools::findings::actions::FindingsCmd::ShowInTraffic)
            | Action::Scry(crate::tools::scry::actions::ScryCmd::ShowInTraffic)
            | Action::Canary(crate::tools::canary::actions::CanaryCmd::HitShowInTraffic)
    )
}

/// [`pivot_entries`] for a menu that already offers `offered`: a pivot
/// whose [`pivot_equivalent`] is offered, or was listed by an earlier
/// pivot, is left out (playtest #7: `→ Cast in Recast` above `Send to
/// Recast` was one command twice, under a name that implied it sends).
pub fn pivot_entries_for(
    pivots: Option<&[hexe_core::graph::Pivot]>,
    offered: &[Action],
) -> Vec<Entry> {
    let Some(pivots) = pivots else {
        return pivot_entries(None);
    };
    let mut seen: Vec<Action> = offered.to_vec();
    // UA2 (MENU-03): a tool's own Show in Traffic row already shows the
    // exchange a `→ … in Traffic` pivot would (Findings, Canary, Scry).
    let shows_traffic = offered.iter().any(shows_in_traffic);
    let kept: Vec<hexe_core::graph::Pivot> = pivots
        .iter()
        .filter(|p| {
            !(shows_traffic && matches!(p.action, hexe_core::graph::PivotAction::ShowInTraffic(_)))
        })
        .filter(|p| match pivot_equivalent(&p.action) {
            Some(a) if seen.contains(&a) => false,
            Some(a) => {
                seen.push(a);
                true
            }
            None => true,
        })
        .cloned()
        .collect();
    pivot_entries(Some(&kept))
}

/// Rows the pivot section holds from the first frame (UX-01-08): the
/// `loading…` row and blank rows until the pivots land, then the pivots,
/// so no row below moves under the pointer when they do.
pub const PIVOT_ROWS: usize = 7;

/// Fits a pivot section (from [`pivot_entries_for`]) to [`PIVOT_ROWS`]
/// rows plus its separator: blank rows pad a short one; a long one keeps
/// its first rows and puts the rest under `More pivots ▸`. An empty
/// loaded section is the one row `No pivots here` (UX-02-07). `alone`: the menu has no
/// other rows, so nothing can move and nothing is reserved.
pub fn reserve_pivots(section: Vec<Entry>, alone: bool) -> Vec<Entry> {
    if alone {
        return section;
    }
    let mut rows = section;
    while rows.last() == Some(&Entry::Separator) {
        rows.pop();
    }
    // UX-02-07 (ux-loop iter 2, menu-layout §7.2 note): a loaded section
    // with no pivots is one `No pivots here` row, not seven: the reserved
    // height is kept only while loading and when pivots exist.
    if rows.is_empty() {
        return vec![Entry::Header("No pivots here".to_owned()), Entry::Separator];
    }
    if rows.len() > PIVOT_ROWS {
        let rest = rows.split_off(PIVOT_ROWS - 1);
        rows.push(Submenu::new("More pivots", rest).into());
    }
    while rows.len() < PIVOT_ROWS {
        rows.push(Entry::Header(String::new()));
    }
    rows.push(Entry::Separator);
    rows
}

/// The pivot-popup section (M9b): the derived next actions for the node under
/// the cursor, grouped by [`PivotGroup`](hexe_core::graph::PivotGroup) with a
/// separator between groups, each row carrying its bounded count. Ends with a
/// trailing separator so it reads as the menu's first section. `None` pivots
/// (the engine query is still in flight) show one muted `Pivot · loading…`
/// row; an empty `Some(&[])` shows nothing.
pub fn pivot_entries(pivots: Option<&[hexe_core::graph::Pivot]>) -> Vec<Entry> {
    use hexe_core::graph::PivotGroup;
    let Some(pivots) = pivots else {
        return vec![
            Item::new(Action::PivotOpen)
                .label("Pivot · loading…")
                .enabled_if(false, "loading")
                .into(),
            Entry::Separator,
        ];
    };
    if pivots.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Entry> = Vec::new();
    for group in PivotGroup::ALL {
        // A disabled pivot (U9: the card's Next rows) never runs from the
        // popup: it is left out here, as the popup always did.
        let rows: Vec<&hexe_core::graph::Pivot> = pivots
            .iter()
            .filter(|p| p.group == group && p.enabled())
            .collect();
        if rows.is_empty() {
            continue;
        }
        // A muted, non-selectable group header labels the section (QA-1266).
        out.push(Entry::Header(group.label().to_owned()));
        for p in rows {
            let label = match p.count {
                Some(c) => format!("{} ({})", p.label, c.label()),
                None => p.label.clone(),
            };
            let mut item = Item::new(Action::Pivot(Box::new(p.action.clone()))).label(label);
            // M9c: an Orchestrate row launches a tool (scope-confirmed); mark
            // it so the menu shows it leaves for the Run ▸ runner.
            if matches!(p.action, hexe_core::graph::PivotAction::Orchestrate(_)) {
                item = item.starts_tool();
            }
            // U9 (G9): an intrusive action keeps its mark.
            if p.intrusive() {
                item = item.tag(crate::tools::target::run::INTRUSIVE_TAG);
            }
            out.push(item.into());
        }
    }
    if !out.is_empty() {
        out.push(Entry::Separator);
    }
    out
}

pub mod icons;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
pub(crate) mod tests;
