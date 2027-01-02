//! Keybinding help overlay (`?`, `F1`): state and content.
//!
//! The content is generated from the live keymap (defaults plus the user's
//! `keymap.toml`) for the focus chain of the pane the overlay opened over
//! (interaction spec sections 4–5):
//!
//! 1. **Here**: one group per context of the chain, innermost first
//!    (`History table`, `List`, …), plus the built-in groups that apply
//!    (the editor's caret keys, Proxy history's mouse paths, the Target
//!    legend). Over a view drawn from the semantic tree (Recast), one
//!    group per node of the focus path instead, deepest first (`Recast ·
//!    Request`): the node's own actions, then its context's bindings
//!    (`semantic-tree.md` §7, ST3).
//! 2. **Global**, split by category (`Global · Navigation`, …).
//! 3. **Notes**: mouse gestures and terminal caveats (the kitty protocol,
//!    macOS Option-as-Meta, no-colour mode).
//! 4. **Elsewhere**: every other context's bindings, so the overlay doubles
//!    as the whole keymap's documentation.
//!
//! Each row is an action title and its chords as full labels, deliverable
//! ones first; chords that need the kitty protocol when it was not
//! negotiated are marked `(kitty)` and dimmed. A chord the chain takes for
//! something else is listed under the row in the spec's phrasing,
//! `Alt+. (in Recast: Next Recast tab)`, and one a text field keeps as
//! typing as `? (types text in Editor)`.
//!
//! The overlay is a filterable, scrolling list: typing filters (every word
//! must appear in the group, title, keys or note), arrows, PgUp/PgDn,
//! Home/End and the wheel scroll, `Esc`, `?` or `F1` close, and a click
//! outside closes. It reads keys through the `[palette]` context, the
//! other filterable overlay.

use std::collections::{HashMap, HashSet};

use crate::action::{Action, Category, ScrollDir};
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::label::Labeler;
use crate::keymap::{levels, Context, KeyChord, Mods};
use crate::line_input::LineInput;

/// Longest filter kept (paste can be huge).
const MAX_QUERY_CHARS: usize = 120;

/// Where a group sits in the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    /// Contexts of the focused pane's chain (and built-ins for them).
    Here,
    /// `[global]`, by category.
    Global,
    /// Mouse and terminal notes.
    Notes,
    /// Contexts not in the chain.
    Elsewhere,
}

/// One chord (or gesture) as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyText {
    /// Full label (`Ctrl+Shift+R`, `Right click`).
    pub label: String,
    /// False for a chord that needs the kitty protocol when it was not
    /// negotiated: drawn dimmed with `(kitty)`.
    pub deliverable: bool,
    /// The mark after an undeliverable key: `kitty`, or the multiplexer
    /// that takes it (`zellij`, Q9).
    pub marker: &'static str,
}

impl KeyText {
    fn plain(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            deliverable: true,
            marker: "kitty",
        }
    }

    /// A muted word in the key column where a key would be (`no key`,
    /// PC3 §12.6): not a chord, drawn `text_muted` with no marker.
    fn word(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            deliverable: false,
            marker: "",
        }
    }

    /// True for a [`KeyText::word`].
    pub fn is_word(&self) -> bool {
        !self.deliverable && self.marker.is_empty()
    }
}

/// One row: an action or built-in key with its keys, or a note (no keys).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Action title or note text.
    pub title: String,
    /// Keys, in display order.
    pub keys: Vec<KeyText>,
    /// Chords declared for the action that do something else here:
    /// `Alt+. Ctrl+. (in Recast: Next Recast tab)`.
    pub aside: Option<String>,
    /// Muted words after the title on the same line (` · suggests F5`,
    /// PC3 §12.6).
    pub note: Option<String>,
}

impl Row {
    fn note(text: impl Into<String>) -> Self {
        Self {
            title: text.into(),
            keys: Vec::new(),
            aside: None,
            note: None,
        }
    }

    fn keys(title: &str, keys: &[&str]) -> Self {
        Self {
            title: title.to_owned(),
            keys: keys.iter().map(|k| KeyText::plain(k)).collect(),
            aside: None,
            note: None,
        }
    }

    /// Lowercased text the filter searches.
    fn haystack(&self) -> String {
        let mut s = self.title.clone();
        for k in &self.keys {
            s.push(' ');
            s.push_str(&k.label);
        }
        for a in self.aside.iter().chain(self.note.iter()) {
            s.push(' ');
            s.push_str(a);
        }
        s.to_lowercase()
    }
}

/// A titled group of rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Heading (`List`, `Global · Navigation`, `Mouse`).
    pub title: String,
    /// Where it sits.
    pub section: Section,
    /// Its rows.
    pub rows: Vec<Row>,
}

/// One display line of the overlay body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// Starts the Elsewhere section.
    Divider(&'static str),
    /// A group heading.
    Heading(String),
    /// An action, built-in key or note.
    Row(Row),
    /// The aside under the previous row.
    Aside(String),
    /// Space between groups.
    Blank,
}

/// Why colours are off, for the no-colour note (`theme.md` §9 #3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoColor {
    /// `NO_COLOR` is set (and `[ui] color` is `auto`).
    Env,
    /// `[ui] color = "none"`.
    Setting,
}

/// Terminal facts the notes depend on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Env {
    /// On macOS, or `TERM_PROGRAM` is `Apple_Terminal` or `iTerm.app`
    /// ([`crate::app::macos_terminal`]).
    pub macos: bool,
    /// Colours are off, and why.
    pub no_color: Option<NoColor>,
}

/// The terminal facts help's Terminal group names (Q9, `onboarding.md`
/// §6.4), built by the app ([`crate::app::AppState::terminal_note`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalNote {
    /// `Terminal: kitty (detected · KITTY_WINDOW_ID) · what it sets`.
    pub line: Option<String>,
    /// The multiplexer's note (`zellij takes some Ctrl keys · …`).
    pub multiplexer: Option<&'static str>,
    /// The multiplexer's id, the mark on the keys it takes (`zellij`).
    pub marked: Option<&'static str>,
    /// The choice expects the kitty keyboard protocol, the probe said no.
    pub disagreement: Option<String>,
}

/// What the content is generated from.
#[derive(Debug, Clone)]
pub struct Source<'a> {
    /// The live keymap and terminal capabilities.
    pub labels: Labeler<'a>,
    /// Focus chain of the pane under the overlay, innermost first.
    pub chain: Vec<Context>,
    /// Terminal facts for the notes.
    pub env: Env,
    /// The open project, for the header (`None`: history in memory).
    pub project: Option<ProjectLine>,
    /// The terminal profile's notes (Q9).
    pub terminal: TerminalNote,

    /// The plugin tab under the overlay, if the active tab is one (TV4):
    /// its section leads the overlay.
    pub plugin: Option<PluginHelp>,
    /// The plugin commands (PC3): the section `Plugin commands`, the last
    /// above the `Elsewhere` rule (they are global keys); `None` when
    /// there is nothing to list.
    pub commands: Option<PluginHelp>,
    /// The action ids each quick menu draws now, by its keymap context
    /// (QA-2767): a menu letter of a row the menu does not draw does
    /// nothing, so it is not listed. `None`: list every declared key.
    pub quick_drawn: Option<Vec<(Context, HashSet<&'static str>)>>,
    /// The focus path's node groups, deepest first (ST3, §7): when not
    /// empty, the Here section is grouped by node, not by context.
    pub nodes: Vec<crate::dispatch::NodeGroup>,
}

/// The help section of the plugin tab on screen (`plugin-views.md`
/// section 5.5): hexe's words around the plugin's cleaned labels.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginHelp {
    /// `◇ <plugin> · <Title>`.
    pub heading: String,
    /// One row per action of the view, per key that was asked for and is
    /// not bound, and the way to the actions menu.
    pub rows: Vec<PluginHelpRow>,
}

/// One row of [`PluginHelp`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginHelpRow {
    /// The action's label, or what the row says.
    pub title: String,
    /// Its live keys, as labels (empty: none).
    pub keys: Vec<String>,
    /// A muted word after the keys (`suggested`, `no key · …`).
    pub aside: Option<String>,
    /// Muted words after the title on the same line (`suggests F5`).
    pub note: Option<String>,
    /// No key: the key column reads a muted `no key` (PC3 §12.6).
    pub no_key: bool,
}

/// The open project as the header names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLine {
    /// Its name (raw; the renderer cleans it).
    pub name: String,
    /// Its directory for display (`~/…`), if known.
    pub dir: Option<String>,
}

/// True for actions the help never lists (pointer and input plumbing).
fn hidden(action: &Action) -> bool {
    matches!(
        action.category(),
        Category::Input | Category::Mouse | Category::Terminal
    )
}

/// Position of each bindable action in palette order, by id.
fn palette_order() -> HashMap<&'static str, usize> {
    Action::all()
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id(), i))
        .collect()
}

/// Keys of `chords` in display order, kitty ones marked.
fn key_texts(labels: &Labeler, chords: &[KeyChord]) -> Vec<KeyText> {
    labels
        .order(chords)
        .iter()
        .map(|c| KeyText {
            label: labels.full(c),
            deliverable: labels.deliverable(c),
            marker: labels.marker(c),
        })
        .collect()
}

/// The row for `action` declared with `chords` at `level` of `chain`:
/// live chords as keys, the others in the aside. `shown` holds the
/// `(action, chord)` pairs already listed at an inner level. `None` when
/// nothing is left to say.
fn here_row(
    src: &Source,
    level: Context,
    action: &Action,
    chords: &[KeyChord],
    shown: &mut HashSet<(&'static str, KeyChord)>,
) -> Option<Row> {
    let km = src.labels.keymap;
    let chain = &src.chain;
    let mut live = Vec::new();
    // Aside parts, in first-seen order: (what it does here, chords).
    let mut asides: Vec<(String, Vec<KeyChord>)> = Vec::new();
    for chord in chords {
        if !shown.insert((action.id(), *chord)) {
            continue;
        }
        let why = match km.lookup(chain, chord) {
            Some(a) if a == action => {
                live.push(*chord);
                continue;
            }
            // QA-3006: a twin with the same title (`Go to Recast`, R13)
            // won the chord; it is live under the twin's own row, so an
            // aside here would only name this row again.
            Some(other) if other.title() == action.title() => continue,
            Some(other) => {
                // The innermost level binding it is the one that won.
                let at = levels(chain)
                    .take_while(|c| *c != level)
                    .find(|c| km.bound(*c, chord) == Some(other))
                    .unwrap_or(level);
                format!("in {}: {}", at.title(), other.title())
            }
            None => {
                let at = levels(chain)
                    .find(|c| c.is_text_entry())
                    .unwrap_or(Context::TextInput);
                format!("types text in {}", at.title())
            }
        };
        match asides.iter_mut().find(|(w, _)| *w == why) {
            Some((_, v)) => v.push(*chord),
            None => asides.push((why, vec![*chord])),
        }
    }
    if live.is_empty() && asides.is_empty() {
        return None;
    }
    let aside = (!asides.is_empty()).then(|| {
        asides
            .iter()
            .map(|(why, chords)| {
                let keys: Vec<String> = src
                    .labels
                    .order(chords)
                    .iter()
                    .map(|c| src.labels.full(c))
                    .collect();
                format!("{} ({why})", keys.join(" "))
            })
            .collect::<Vec<_>>()
            .join("; ")
    });
    Some(Row {
        title: row_title(level, action),
        keys: key_texts(&src.labels, &live),
        aside,
        note: None,
    })
}

/// The first level of `src`'s chain (then `global`) that declares the
/// action called `name`, with that action and its chords there.
fn declared_on_chain<'k>(
    src: &Source<'k>,
    name: &str,
) -> Option<(Context, &'k Action, &'k [KeyChord])> {
    levels(&src.chain).find_map(|level| {
        src.labels
            .keymap
            .declared_in(level)
            .into_iter()
            .find(|(a, _)| a.id() == name)
            .map(|(a, chords)| (level, a, chords))
    })
}

/// A role-owned node action (rule 12, [`crate::dispatch::ROLE_KEYS`]):
/// listed with the keys of the keymap action it rides (`Complete path`
/// on `Tab`), since it has no chord of its own.
fn role_key<'k>(src: &Source<'k>, name: &str) -> Option<(Context, &'k Action, &'k [KeyChord])> {
    static COMPLETE: Action = Action::FieldComplete;
    let rides = crate::dispatch::rides(name)?;
    let (level, _, chords) = declared_on_chain(src, rides)?;
    (name == COMPLETE.id()).then_some((level, &COMPLETE, chords))
}

/// The Here groups of a view drawn from the tree (§7): one per node of
/// the focus path in [`crate::dispatch::View::node_groups`]' order, titled
/// along the path (`Recast · Request`): the node's own actions with their
/// live keys, then the bindings its context declares. A node's own action
/// is listed under it only; a row listed in an earlier group is not
/// repeated.
fn node_groups(
    src: &Source,
    order: &HashMap<&'static str, usize>,
    shown: &mut HashSet<(&'static str, KeyChord)>,
) -> Vec<Group> {
    let mut out = Vec::new();
    // A node's own action is listed under that node (the first group that
    // offers it), never under a context that also declares it.
    let mut listed: HashSet<&'static str> = HashSet::new();
    let own: Vec<Vec<(Context, &Action, &[KeyChord])>> = src
        .nodes
        .iter()
        .map(|node| {
            node.actions
                .iter()
                .filter_map(|name| {
                    declared_on_chain(src, name.as_str()).or_else(|| role_key(src, name.as_str()))
                })
                .filter(|(_, action, _)| !hidden(action) && listed.insert(action.id()))
                .collect()
        })
        .collect();
    for (node, own) in src.nodes.iter().zip(own) {
        let mut rows = Vec::new();
        for (level, action, chords) in own {
            rows.extend(here_row(src, level, action, chords, shown));
        }
        if let Some(ctx) = node.context {
            for (action, chords) in declared_sorted(src, ctx, order) {
                if listed.insert(action.id()) {
                    rows.extend(here_row(src, ctx, action, chords, shown));
                }
            }
        }
        if !rows.is_empty() {
            out.push(Group {
                title: node.title.clone(),
                section: Section::Here,
                rows,
            });
        }
    }
    out
}

/// A row's title for `action` bound at `ctx`: the action title, narrowed
/// where one context binding reaches only part of that context. `[proxy]`
/// covers HTTP history too, but Fix Content-Length acts only on an
/// intercepted message (C5 UX review #5).
fn row_title(ctx: Context, action: &Action) -> String {
    match (ctx, action) {
        (Context::Proxy, Action::FixContentLength) => {
            "Fix Content-Length now (intercept)".to_owned()
        }
        _ => action.title().to_owned(),
    }
}

/// Actions declared at `ctx`, in palette order, help-visible only.
fn declared_sorted<'k>(
    src: &Source<'k>,
    ctx: Context,
    order: &HashMap<&'static str, usize>,
) -> Vec<(&'k Action, &'k [KeyChord])> {
    let mut v: Vec<(&Action, &[KeyChord])> = src
        .labels
        .keymap
        .declared_in(ctx)
        .into_iter()
        .filter(|(a, _)| !hidden(a))
        .filter(|(a, _)| {
            src.quick_drawn.as_ref().is_none_or(|drawn| {
                drawn
                    .iter()
                    .find(|(c, _)| *c == ctx)
                    .is_none_or(|(_, ids)| ids.contains(a.id()) || menu_mechanics(a))
            })
        })
        .collect();
    v.sort_by_key(|(a, _)| order.get(a.id()).copied().unwrap_or(usize::MAX));
    v
}

/// A quick menu's own keys (move, jump columns, open or close it): live
/// whatever rows the menu draws.
fn menu_mechanics(a: &Action) -> bool {
    use crate::shell::quick_menu::ShellCmd;
    a.is_navigation_primitive()
        || matches!(
            a,
            Action::Shell(ShellCmd::ColumnNext | ShellCmd::ColumnPrev | ShellCmd::SpaceMenu)
        )
}

/// Rank of a category among the global groups: application, navigation
/// and the cross-tool sends first, then the tools in tab order.
fn category_rank(c: Category) -> u8 {
    match c {
        Category::App => 0,
        Category::Navigation => 1,
        Category::Message => 2,
        Category::Proxy => 3,
        Category::Recast => 4,
        Category::Ritual => 5,
        Category::Target => 6,
        Category::Transmuter => 7,
        Category::Scry => 8,
        Category::Logger => 9,
        Category::Findings => 10,
        Category::Tools => 11,
        Category::Oracle => 12,
        Category::Canary => 13,
        Category::Scanner => 14,
        Category::Extensions => 15,
        Category::Apprentice => 16,
        Category::Settings => 17,
        Category::Editor => 18,
        Category::Input | Category::Mouse | Category::Terminal => 19,
    }
}

/// The editor's built-in caret keys (not rebindable), with the notes of
/// `editor.md` §9 #11.
fn editor_group(src: &Source, section: Section) -> Group {
    let mut rows = vec![
        Row::keys("Move by character or line", &["←", "→", "↑", "↓"]),
        Row::keys("Move by word", &["Ctrl+←", "Ctrl+→"]),
        Row::keys("Start or end of line", &["Home", "End"]),
        Row::keys("Start or end of message", &["Ctrl+Home", "Ctrl+End"]),
        Row::keys("Page up or down", &["PgUp", "PgDn"]),
        Row::keys("Scroll without moving the caret", &["Ctrl+↑", "Ctrl+↓"]),
        Row::keys("Select while moving", &["Shift+ a move key"]),
        Row::keys("Delete a word", &["Ctrl+Backspace", "Ctrl+Del"]),
    ];
    if !src.labels.enhanced {
        rows.push(Row::note(
            "Without kitty, Ctrl+Shift+Z arrives as Ctrl+Z (undo)",
        ));
    }
    rows.push(Row::note(
        "A tmux or screen prefix on Ctrl+A takes Select all",
    ));
    rows.push(Row::note(
        "macOS may take Ctrl+↑ and Ctrl+↓ for Mission Control",
    ));
    Group {
        title: "Editor (built-in)".to_owned(),
        section,
        rows,
    }
}

/// Vim mode's keys (`editor-vim.md` §5): built in like the caret keys, so
/// they are listed here and nowhere else.
fn vim_group(section: Section) -> Group {
    let rows = vec![
        Row::keys("Move by character or line", &["h", "j", "k", "l"]),
        Row::keys("Move by word", &["w", "b", "e", "W", "B", "E"]),
        Row::keys("Start, first text, end of line", &["0", "^", "$"]),
        Row::keys("Top, bottom, line N", &["gg", "G", "NG"]),
        Row::keys("Block before or after", &["{", "}"]),
        Row::keys(
            "To a character on the line, again",
            &["f", "t", "F", "T", ";", ","],
        ),
        Row::keys("Page, half page", &["Ctrl+F", "Ctrl+B", "Ctrl+D", "Ctrl+U"]),
        Row::keys("Insert", &["i", "a", "I", "A", "o", "O"]),
        Row::keys("Delete, change, copy + a move key", &["d", "c", "y"]),
        Row::keys(
            "… or a word, a quoted or bracketed text",
            &["iw", "a\"", "i("],
        ),
        Row::keys("… or whole lines", &["dd", "cc", "yy"]),
        Row::keys("Delete a character, to line end", &["x", "D"]),
        Row::keys("Replace a character, join lines", &["r", "J"]),
        Row::keys("Paste after or before", &["p", "P"]),
        Row::keys("Select by character or line", &["v", "V"]),
        Row::keys("URL-decode, URL-encode + a move key", &["gu", "gU"]),
        Row::keys("Undo, redo, repeat a change", &["u", "Ctrl+R", "."]),
        Row::keys("Find in the message, next, previous", &["/", "n", "N"]),
        Row::note("A number before a command repeats it: 3dd, d2w"),
    ];
    Group {
        title: "Editor (vim mode, built-in)".to_owned(),
        section,
        rows,
    }
}

/// The history table's mouse-only paths (`proxy-history.md` #18), plus
/// the Logger's border buttons while it is the tool (`logger.md` §10 #6)
/// and, over the Proxy history and the Logger (`newest_first`), which end
/// is the newest.
fn history_group(section: Section, logger: bool, newest_first: bool) -> Group {
    let mut rows = Vec::new();
    if newest_first {
        // Playtest B3: which end is which under the Proxy history's
        // default order (the `#▼` header says the same).
        rows.push(Row::note(
            "Newest first: Move to top is the newest request, Move to bottom the oldest",
        ));
    }
    rows.extend([
        Row::keys("Sort by a column, again to reverse", &["Click header"]),
        Row::keys("Turn a filter chip on or off", &["Click chip"]),
        Row::keys("Jump to the newest items", &["Click N new"]),
    ]);
    if logger {
        rows.push(Row::keys(
            "Pause or resume logging (top border)",
            &["Click pause", "Click resume"],
        ));
        rows.push(Row::keys("Clear the log (top border)", &["Click clear…"]));
    }
    Group {
        title: "History table (mouse)".to_owned(),
        section,
        rows,
    }
}

/// The Logger's filter terms (`logger.md` §10 #6): the placeholder is
/// the only other place they show.
fn logger_terms_group(section: Section) -> Group {
    Group {
        title: "Logger filter terms".to_owned(),
        section,
        rows: vec![
            Row::keys("Exact host", &["host:shop.test"]),
            Row::keys("Method", &["method:post"]),
            Row::keys(
                "Status, class or range",
                &["status:404", "status:4xx", "status:200-204"],
            ),
            Row::keys("Tool", &["source:recast", "tool:recast"]),
            Row::note("Other words search the URL, host and headers"),
        ],
    }
}

/// The site map legend (`target.md` §13 #19).
fn target_group(section: Section) -> Group {
    Group {
        title: "Site map legend".to_owned(),
        section,
        rows: vec![
            Row::keys("In scope", &["●"]),
            Row::keys("Partly in scope (something below is)", &["○"]),
            Row::keys("Collapsed or expanded", &["▶", "▼"]),
        ],
    }
}

/// The tag actions (TAGS) and the entity graph's tag and note actions (EG5b, `entity-graph.md` §9
/// last-card/help row): each with its live keys in the focused chain,
/// else the way to it without one (they have no default chord).
fn graph_edit_group(src: &Source, section: Section) -> Group {
    use crate::entity_edit::GraphEditCmd;
    use crate::tags::TagCmd;
    let km = src.labels.keymap;
    let tags = TagCmd::ALL.map(|cmd| {
        let click = match cmd {
            TagCmd::Edit => "click tag…",
            _ => "click edit tags…",
        };
        (Action::Tag(cmd), click)
    });
    let edits = GraphEditCmd::ALL.map(|cmd| {
        let click = match cmd {
            GraphEditCmd::NoteEdit => "click Note",
            GraphEditCmd::TagAdd | GraphEditCmd::TagRemove => "click Tags",
        };
        (Action::GraphEdit(cmd), click)
    });
    let rows = tags
        .into_iter()
        .chain(edits)
        .map(|(action, click)| {
            let live = km.bindings_for(&action, &src.chain);
            let elsewhere = km.elsewhere(&action, &src.chain);
            let aside = if live.is_empty() && elsewhere.is_empty() {
                Some(format!("no key · {click} · palette"))
            } else {
                let parts: Vec<String> = elsewhere
                    .iter()
                    .map(|(ctx, chords)| {
                        let keys: Vec<String> = src
                            .labels
                            .order(chords)
                            .iter()
                            .map(|c| src.labels.full(c))
                            .collect();
                        format!("{} (in {})", keys.join(" "), ctx.title())
                    })
                    .collect();
                (!parts.is_empty()).then(|| parts.join("; "))
            };
            Row {
                title: action.title().to_owned(),
                keys: key_texts(&src.labels, &live),
                aside,
                note: None,
            }
        })
        .collect();
    Group {
        title: "Tags and notes".to_owned(),
        section,
        rows,
    }
}

/// Title of the help row that opens the first-run walkthrough (J3); the
/// renderer makes that row a button.
pub const WALKTHROUGH_ROW: &str = "First-run walkthrough: trust the CA, set up the proxy";

/// Title of the help row that reopens "Your terminal" (Q9); the renderer
/// makes it a button.
pub const TERMINAL_ROW: &str = "Choose your terminal";

/// Title of the help row that reopens "Your colours"; the renderer makes it
/// a button.
pub const COLOURS_ROW: &str = "Choose your colours";

/// Title of the help row that reopens "Your setup" (FIRSTRUN); the
/// renderer makes it a button.
pub const SETUP_ROW: &str = "Your setup: look and scanner";

/// Getting started (J3): the walkthrough, a click away.
fn start_group() -> Group {
    Group {
        title: "Getting started".to_owned(),
        section: Section::Notes,
        rows: vec![
            Row::keys(WALKTHROUGH_ROW, &["Click", "palette"]),
            Row::keys(TERMINAL_ROW, &["Click", "palette"]),
            Row::keys(COLOURS_ROW, &["Click", "palette"]),
            Row::keys(SETUP_ROW, &["Click", "palette"]),
        ],
    }
}

/// Mouse gestures (interaction spec section 6).
fn mouse_group() -> Group {
    Group {
        title: "Mouse".to_owned(),
        section: Section::Notes,
        rows: vec![
            Row::keys("Focus a pane and act on what is there", &["Click"]),
            Row::keys(
                "Select a token or a line",
                &["Double-click", "Triple-click"],
            ),
            Row::keys("Select text", &["Drag"]),
            Row::keys("Open the context menu", &["Right click"]),
            Row::keys("Scroll the pane under the pointer", &["Wheel"]),
            Row::keys(
                "Scroll with a scroll bar",
                &["Drag the thumb", "Click the track"],
            ),
            Row::keys("Close an overlay", &["Click outside"]),
            Row::note("Hold Shift to use your terminal's own selection and middle-click paste"),
        ],
    }
}

/// Terminal notes: the kitty protocol, macOS, colours, shadowed keys.
fn terminal_group(src: &Source) -> Group {
    let mut rows = Vec::new();
    if src.labels.enhanced {
        rows.push(Row::note(
            "Kitty keyboard protocol on: every key listed works",
        ));
    } else {
        rows.push(Row::note(
            "Keys marked (kitty) need the kitty keyboard protocol; use the others",
        ));
    }
    rows.push(Row::note(
        "Keys after ↳ under a row do something else in this pane",
    ));
    let t = &src.terminal;
    if let Some(line) = &t.line {
        rows.push(Row::note(line.clone()));
    }
    if let Some(text) = &t.disagreement {
        rows.push(Row::note(text.clone()));
    }
    if let Some(note) = t.multiplexer {
        rows.push(Row::note(note));
        if let Some(id) = t.marked {
            rows.push(Row::note(format!(
                "Keys marked ({id}) are taken by {id}; use the others"
            )));
        }
    }
    if src.env.macos {
        rows.push(Row::note(
            "macOS: Alt+ keys need \"Use Option as Meta key\" in the terminal",
        ));
    }
    match src.env.no_color {
        Some(NoColor::Env) => rows.push(Row::note(
            "Colours are off because NO_COLOR is set ([ui] color overrides it)",
        )),
        Some(NoColor::Setting) => rows.push(Row::note(
            "Colours are off: [ui] color = \"none\" in config.toml",
        )),
        None => {}
    }
    let palette = src
        .labels
        .primary_full(&Action::CommandPalette, &src.chain)
        .map_or_else(
            || "Actions without a key are in the command palette".to_owned(),
            |k| format!("Actions without a key are in the command palette ({k})"),
        );
    rows.push(Row::note(palette));
    Group {
        title: "Terminal".to_owned(),
        section: Section::Notes,
        rows,
    }
}

/// The section "HEXE's browser" (BX3, `docs/ux/hexglass.md` §3.3), from the
/// live keymap: the four Chrome shortcuts, then the menu letters in the
/// popup's reading order. These keys work in the browser, never here.
fn browser_groups(src: &Source) -> Vec<Group> {
    use crate::glass::{GlassCmd, Row as GlassRow, Shortcut};
    let keys_of = |ctx: Context, cmd: GlassCmd| -> Vec<KeyText> {
        src.labels
            .keymap
            .declared(ctx, &cmd.into())
            .iter()
            .map(|c| KeyText::plain(&src.labels.full(c)))
            .collect()
    };
    let mut shortcuts = vec![Row::note(crate::glass::HELP_NOTE)];
    for s in Shortcut::ALL {
        let cmd = GlassCmd::Shortcut(s);
        let keys = keys_of(Context::Browser, cmd);
        shortcuts.push(Row {
            title: format!("{} (in HEXE's browser)", crate::glass::shortcut_title(s)),
            keys: if keys.is_empty() {
                vec![KeyText::word("no key")]
            } else {
                keys
            },
            aside: None,
            note: None,
        });
    }
    let letters = GlassRow::ALL
        .into_iter()
        .map(|r| {
            let keys = keys_of(Context::BrowserMenu, GlassCmd::Row(r));
            Row {
                title: r.name().to_owned(),
                keys: if keys.is_empty() {
                    vec![KeyText::word("no key")]
                } else {
                    keys
                },
                aside: None,
                note: None,
            }
        })
        .collect();
    vec![
        Group {
            title: "HEXE's browser".to_owned(),
            section: Section::Notes,
            rows: shortcuts,
        },
        Group {
            title: "HEXE's browser · menu letters".to_owned(),
            section: Section::Notes,
            rows: letters,
        },
    ]
}

/// Every group, in display order (see the module docs).
pub fn groups(src: &Source) -> Vec<Group> {
    let order = palette_order();
    let chain_levels: Vec<Context> = levels(&src.chain).collect();
    let has = |c: Context| chain_levels.contains(&c);
    let mut shown: HashSet<(&'static str, KeyChord)> = HashSet::new();
    let mut out = Vec::new();

    // A plugin tab's own section leads (TV4): the view's actions with
    // their live keys. Its keymap context declares no rows of its own
    // below: a plugin action has no palette title to list it under.
    if let Some(plugin) = &src.plugin {
        out.push(Group {
            title: plugin.heading.clone(),
            section: Section::Here,
            rows: plugin
                .rows
                .iter()
                .map(|r| Row {
                    title: r.title.clone(),
                    keys: r.keys.iter().map(|k| KeyText::plain(k)).collect(),
                    aside: r.aside.clone(),
                    note: r.note.clone(),
                })
                .collect(),
        });
    }

    // ST3 (§7): over a view drawn from the tree, its nodes' groups lead
    // and stand for their contexts.
    out.extend(node_groups(src, &order, &mut shown));
    let by_node: Vec<Context> = src.nodes.iter().filter_map(|n| n.context).collect();
    // Here (J1 UX review, shell spec §7.2): the tool's own contexts
    // innermost first, then their built-ins, then the generic widget
    // contexts, then the editor's caret keys. The `Here:` breadcrumb keeps
    // the chain order.
    let mut here_level = |level: Context, out: &mut Vec<Group>| {
        let rows: Vec<Row> = declared_sorted(src, level, &order)
            .into_iter()
            .filter_map(|(a, chords)| here_row(src, level, a, chords, &mut shown))
            .collect();
        if !rows.is_empty() {
            out.push(Group {
                title: level.title().to_owned(),
                section: Section::Here,
                rows,
            });
        }
    };
    let chain_only = || {
        chain_levels
            .iter()
            .copied()
            .filter(|c| *c != Context::Global && !by_node.contains(c))
    };
    for level in chain_only().filter(|c| !c.is_generic()) {
        here_level(level, &mut out);
    }
    if has(Context::History) {
        out.push(history_group(
            Section::Here,
            has(Context::Logger),
            // Playtest B3: the Logger (Traffic › all) is newest first too.
            has(Context::Proxy) || has(Context::Logger),
        ));
    }
    if has(Context::Logger) {
        out.push(logger_terms_group(Section::Here));
    }
    if has(Context::Sitemap) {
        out.push(target_group(Section::Here));
    }
    let tags_here = has(Context::Sitemap) || has(Context::History) || has(Context::Recast);
    if tags_here {
        out.push(graph_edit_group(src, Section::Here));
    }
    for level in chain_only().filter(|c| c.is_generic()) {
        here_level(level, &mut out);
    }
    if has(Context::EditorVim) {
        out.push(vim_group(Section::Here));
    }
    if has(Context::Editor) {
        out.push(editor_group(src, Section::Here));
    }

    // Global, by category.
    let mut global: Vec<(Category, Row)> = declared_sorted(src, Context::Global, &order)
        .into_iter()
        .filter_map(|(a, chords)| {
            here_row(src, Context::Global, a, chords, &mut shown).map(|r| (a.category(), r))
        })
        .collect();
    global.sort_by_key(|(c, _)| category_rank(*c));
    for (cat, row) in global {
        let title = format!("Global · {}", cat.title());
        match out.last_mut() {
            Some(g) if g.title == title => g.rows.push(row),
            _ => out.push(Group {
                title,
                section: Section::Global,
                rows: vec![row],
            }),
        }
    }

    out.push(start_group());
    out.push(mouse_group());
    out.push(terminal_group(src));
    out.extend(browser_groups(src));

    // PC3: the plugin commands, the last section above the `Elsewhere`
    // rule (they are `[global]` keys, live in every pane; UX review U4),
    // keys from the user's `[plugincmd-…]` tables (a command is never
    // bound by default). One line a row (U5): a muted `no key` in the key
    // column, the suggestion after the title.
    if let Some(commands) = &src.commands {
        out.push(Group {
            title: commands.heading.clone(),
            section: Section::Global,
            rows: commands
                .rows
                .iter()
                .map(|r| Row {
                    title: r.title.clone(),
                    keys: if r.no_key {
                        vec![KeyText::word("no key")]
                    } else {
                        r.keys.iter().map(|k| KeyText::plain(k)).collect()
                    },
                    aside: r.aside.clone(),
                    note: r.note.clone(),
                })
                .collect(),
        });
    }

    // Elsewhere: every other context, as declared.
    // Every context there is now: the built-in ones and the live plugin
    // views' (which declare nothing here; see above).
    // The remote contexts have their own section above (BX3).
    for ctx in src
        .labels
        .keymap
        .contexts()
        .filter(|c| !has(*c) && !c.is_remote())
    {
        let rows: Vec<Row> = declared_sorted(src, ctx, &order)
            .into_iter()
            .map(|(a, chords)| Row {
                title: row_title(ctx, a),
                keys: key_texts(&src.labels, chords),
                aside: None,
                note: None,
            })
            .collect();
        if !rows.is_empty() {
            out.push(Group {
                title: ctx.title().to_owned(),
                section: Section::Elsewhere,
                rows,
            });
        }
        if ctx == Context::Editor {
            out.push(editor_group(src, Section::Elsewhere));
        }
        if ctx == Context::EditorVim {
            out.push(vim_group(Section::Elsewhere));
        }
    }
    if !has(Context::History) {
        out.push(history_group(Section::Elsewhere, false, false));
    }
    if !has(Context::Sitemap) {
        out.push(target_group(Section::Elsewhere));
    }
    if !tags_here {
        out.push(graph_edit_group(src, Section::Elsewhere));
    }
    out
}

/// `groups` narrowed to `query`: every whitespace-separated word must
/// appear (case-insensitively) in the group title, the row title, its keys
/// or its aside. A group whose title matches keeps all its rows.
pub fn filter(groups: Vec<Group>, query: &str) -> Vec<Group> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return groups;
    }
    groups
        .into_iter()
        .filter_map(|mut g| {
            let title = g.title.to_lowercase();
            if words.iter().all(|w| title.contains(w.as_str())) {
                return Some(g);
            }
            g.rows.retain(|r| {
                let hay = format!("{title} {}", r.haystack());
                words.iter().all(|w| hay.contains(w.as_str()))
            });
            (!g.rows.is_empty()).then_some(g)
        })
        .collect()
}

/// Display lines for `groups`: a blank line between groups, the
/// Elsewhere divider before the first group of that section.
pub fn lines(groups: &[Group]) -> Vec<Line> {
    let mut out = Vec::new();
    let mut divided = false;
    for (i, g) in groups.iter().enumerate() {
        if i > 0 {
            out.push(Line::Blank);
        }
        if g.section == Section::Elsewhere && !divided {
            divided = true;
            out.push(Line::Divider("Elsewhere · not active in this pane"));
            out.push(Line::Blank);
        }
        out.push(Line::Heading(g.title.clone()));
        for r in &g.rows {
            out.push(Line::Row(r.clone()));
            if let Some(a) = &r.aside {
                out.push(Line::Aside(a.clone()));
            }
        }
    }
    out
}

/// The overlay's body for `src` and `query`.
pub fn content(src: &Source, query: &str) -> Vec<Line> {
    lines(&filter(groups(src), query))
}

/// Result of feeding the overlay an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Close.
    Close,
    /// Close and run this action (the palette, quit).
    Run(Action),
}

/// Help overlay state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Help {
    /// Filter text.
    pub query: LineInput,
    /// First body line shown.
    pub scroll: usize,
    /// Largest useful `scroll` for the last frame (body lines less the
    /// viewport); `usize::MAX` until a frame was drawn.
    pub max_scroll: usize,
    /// Body rows of the last frame (the page step).
    pub page: usize,
}

impl Default for Help {
    fn default() -> Self {
        Self {
            query: LineInput::capped(MAX_QUERY_CHARS),
            scroll: 0,
            max_scroll: usize::MAX,
            page: 10,
        }
    }
}

impl Help {
    /// A fresh overlay at the top with no filter.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the last frame's geometry: `lines` body lines in a body
    /// `rows` tall. Clamps the scroll offset to it.
    pub fn laid_out(&mut self, lines: usize, rows: usize) {
        self.page = rows.max(1);
        self.max_scroll = lines.saturating_sub(rows);
        self.scroll = self.scroll.min(self.max_scroll);
    }

    fn scroll_by(&mut self, delta: isize) {
        let cur = isize::try_from(self.scroll).unwrap_or(isize::MAX);
        let max = isize::try_from(self.max_scroll).unwrap_or(isize::MAX);
        self.scroll = usize::try_from(cur.saturating_add(delta).clamp(0, max)).unwrap_or(0);
    }

    fn page_delta(&self) -> isize {
        isize::try_from(self.page.saturating_sub(1).max(1)).unwrap_or(1)
    }

    fn push_text(&mut self, text: &str) {
        // Controls, bidi overrides and zero-width characters never match a
        // label and would garble the filter line (QA J1).
        let shown = |c: &char| !hexe_core::http::display::is_hidden_char(*c);
        let clean: String = text.chars().filter(shown).collect();
        self.query.insert(&clean);
        self.scroll = 0;
    }

    /// An editing key for the filter line (the shared one-line input, E8);
    /// a changed filter scrolls back to the top.
    fn edit_key(&mut self, chord: &KeyChord) {
        if let Some(c) = chord.text() {
            // Typed characters go through the filter's own cleaning.
            self.push_text(c.encode_utf8(&mut [0; 4]));
        } else if self.query.key(chord) == Some(true) {
            self.scroll = 0;
        }
    }

    /// Handles an action while the overlay is open; it traps everything.
    /// `scroll_lines` is the wheel step.
    pub fn handle(&mut self, action: &Action, scroll_lines: u16) -> Outcome {
        let wheel = isize::try_from(scroll_lines).unwrap_or(1).max(1);
        match action {
            Action::Cancel | Action::Help => return Outcome::Close,
            Action::CommandPalette
            | Action::Quit
            | Action::Walkthrough(crate::onboarding::WalkCmd::Open)
            | Action::Terminal(crate::onboarding::terminal::TermCmd::Choose)
            | Action::Colours(crate::onboarding::colours::ColCmd::Choose)
            | Action::Setup(crate::setup::SetupCmd::Open) => return Outcome::Run(action.clone()),
            Action::ScrollUp | Action::FocusPrev => self.scroll_by(-1),
            Action::ScrollDown | Action::FocusNext => self.scroll_by(1),
            Action::PageUp => self.scroll_by(-self.page_delta()),
            Action::PageDown => self.scroll_by(self.page_delta()),
            Action::ScrollTop => self.scroll = 0,
            Action::ScrollBottom => self.scroll = self.max_scroll,
            Action::Paste(text) => self.push_text(text),
            Action::SelectAll => self.query.select_all(),
            Action::Key(chord) => {
                let typing = !(chord.mods.ctrl || chord.mods.alt || chord.mods.super_);
                match chord.key {
                    // No title has a `?`, so it always closes (as it opens).
                    Key::Char('?') if typing => return Outcome::Close,
                    Key::Up if typing => self.scroll_by(-1),
                    Key::Down if typing => self.scroll_by(1),
                    // Home and End scroll the list (the filter line has
                    // Ctrl+A, Ctrl+E and the arrows).
                    Key::Home if chord.mods == Mods::NONE => self.scroll = 0,
                    Key::End if chord.mods == Mods::NONE => self.scroll = self.max_scroll,
                    _ => self.edit_key(chord),
                }
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if at.target == Some(HitTarget::Backdrop) {
                    return Outcome::Close;
                }
            }
            // A3: the body's scroll bar was dragged or paged.
            Action::ScrollTo { offset, .. } => self.scroll = (*offset).min(self.max_scroll),
            // The wheel scrolls the body only, never from the backdrop.
            Action::Scroll { at, dir } if at.target == Some(HitTarget::Overlay) => match dir {
                ScrollDir::Up => self.scroll_by(-wheel),
                ScrollDir::Down => self.scroll_by(wheel),
                ScrollDir::Left | ScrollDir::Right => {}
            },
            _ => {}
        }
        Outcome::Open
    }
}

#[cfg(test)]
mod tests;
