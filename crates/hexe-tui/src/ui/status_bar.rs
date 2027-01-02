//! The status bar (one row), per the shell spec section 4:
//!
//! ```text
//!  Proxy › HTTP history │ 127.0.0.1:8080 · Intercept off    / filter · ^R Recast · ^P palette
//! ```
//!
//! Left: the tool and the focused pane's title (or the open overlay's).
//! Middle: proxy listener (from [`WIDE`] columns up; a stopped proxy at any
//! width), intercept state with the pending-item count, (wide) the history
//! row count, all live from the engine (W1), and the Oracle indicator
//! when one is configured (K4: `OAST ✓` wide, a problem at any width; K5:
//! plus the count of hits not looked at yet, `OAST ✓ 3`, kept longer than
//! the listener; a click goes to Oracle, or shows its status there).
//! Right, right-aligned: the current toast, or quick-action hints for the
//! focused pane built from the live keymap. Hints use compact labels and
//! hide chords the terminal cannot deliver; the lowest-priority ones are
//! dropped first when space runs short, `^P palette` is pinned rightmost
//! (and left out while the palette itself is open, R15). `M-M menu`, like
//! `^Q quit`, only takes the room that is left.
//! Where the tab bar has no room for the project name, `│ ◆ name` follows
//! the middle segment (`projects.md` §7): it gives way after the listener
//! and before any tool hint, and never to `M-M menu` or `^Q quit`. It is
//! left out while the project picker is open.
//! At least two blank cells separate the middle segment from the first
//! hint. Before any tool hint is dropped the row gives way (rule 5): first
//! `› Pane`, then `N logged`, then the listener; only then do tool
//! hints drop, lowest priority first. `N pending` is a click target for Go
//! to Proxy intercept.
//!
//! While a toast shows, the left segment shrinks to the tool name; the
//! listener and history count stay while the whole toast still fits and
//! give way otherwise, and `N pending` is never hidden (QA-14).
//! While a modal overlay is open, hints are drawn muted and are not
//! clickable: the overlay's backdrop covers the bar.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width};
use crate::action::{Action, InsertionCmd, InterceptCmd};
use crate::app::{AppState, Overlay, ProxyRun};
use crate::engine::OastHealth;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::label::Labeler;
use crate::keymap::{Context, KeyChord};
use crate::toast::ToastLevel;
use crate::tools::Hint;

/// Below this width the listener address is left out.
const WIDE: u16 = 100;
/// Separator between hints and segments.
const SEP: &str = " · ";
/// Separator between the tool and the pane title.
const PATH_SEP: &str = "› ";

/// Hints while the palette or a menu is open (the dialog prints its own
/// keys). The palette drops the pinned `^P palette`, which would only
/// repeat `Esc close` (R15).
const PALETTE_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "run"),
    Hint::new(Action::Cancel, "close"),
];
/// Hints while "Your terminal" is open (Q9, `onboarding.md` §6.3).
const TERMINAL_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "use"),
    Hint::new(Action::Cancel, "keep auto"),
];
/// Hints while `terminal.choose` reopened "Your terminal": `Esc` changes
/// nothing there (it keeps auto only at the first start).
const TERMINAL_REOPEN_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "use"),
    Hint::new(Action::Cancel, "close"),
];
/// Hints while "Your colours" is open at the first start (`onboarding.md`
/// §7).
const COLOURS_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "use"),
    Hint::new(Action::Cancel, "skip"),
];
/// Hints while "Your setup" (FIRSTRUN) is open at the first start: `Esc`
/// keeps the safe defaults.
const SETUP_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "use these"),
    Hint::new(Action::Cancel, "keep defaults"),
];
/// Hints while `setup.open` reopened "Your setup".
const SETUP_REOPEN_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "use these"),
    Hint::new(Action::Cancel, "close"),
];
/// Hints while the Messages panel is open.
const MESSAGES_HINTS: &[Hint] = &[
    Hint::new(Action::Copy, "copy"),
    Hint::new(Action::Cancel, "close"),
];
/// Hints while `theme.choose` reopened "Your colours".
const COLOURS_REOPEN_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "use"),
    Hint::new(Action::Cancel, "cancel"),
];
/// Hints while a project picker is open (`projects.md` §10 #9).
const PICKER_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "pick"),
    Hint::new(Action::Cancel, "close"),
];
/// Hints while the help overlay is open: `^P` leaves it for the palette.
const HELP_HINTS: &[Hint] = &[Hint::new(Action::Cancel, "close")];
/// Hints while the `go to id…` prompt is open (U6).
const GO_TO_ID_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "go", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];
/// Hints while the variable-name prompt is open (P0.2).
const VAR_NAME_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "set", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];
/// Hints while the pipe-to-shell prompt is open (P0.4).
const PIPE_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "run", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];
/// Hints of the save prompt (E7).
const SAVE_FILE_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "save", "enter"),
    Hint::typed(Action::FocusNext, "complete", "tab"),
    Hint::new(Action::Cancel, "cancel"),
];
/// Hints while a piped command runs (P0.4): only the way to stop it.
const PIPE_BUSY_HINTS: &[Hint] = &[Hint::new(Action::Cancel, "cancel")];
/// Lowest-priority hint, shown only when there is room.
static QUIT_HINT: Hint = Hint::new(Action::Quit, "quit");
/// Pinned rightmost hint, never dropped.
static PALETTE_HINT: Hint = Hint::new(Action::CommandPalette, "palette");
/// `cast.quick`, offered after the tool's own hints while the focused pane
/// is a request editor with bytes selected (QC1): generic, so every
/// request surface gets it without listing it.
static QUICK_CAST_HINT: Hint = Hint::new(Action::QuickCast, "quick cast");

/// True when the focused pane is a request editor with a non-empty
/// selection (a cheap read: no message is copied).
fn offers_quick_cast(state: &AppState) -> bool {
    state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .is_some_and(|fe| {
            let msg = fe.editor.message();
            msg.kind() == hexe_core::http::MessageKind::Request
                && !msg.is_empty()
                && fe.editor.selection().is_some_and(|s| !s.is_empty())
        })
}
/// Lens shell (U6, L12): `Space menu`, pinned rightmost after `^P palette`;
/// its key is the first deliverable unshadowed chord of the focused chain
/// (`Space` in lists, `M-;` in editors and where a local `space` wins).
static SPACE_HINT: Hint = Hint::new(
    Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu),
    "menu",
);
/// Lens shell (L20, keybindings §3.10.5): `^G go to`.
static GO_HINT: Hint = Hint::new(
    Action::Shell(crate::shell::quick_menu::ShellCmd::GoMenu),
    "go to",
);
/// Lens shell (L21, keybindings §3.10.5): `F8 mode`.
static MODE_HINT: Hint = Hint::new(
    Action::Shell(crate::shell::quick_menu::ShellCmd::ModeMenu),
    "mode",
);
/// UX-01-02: `M-V views` (the view menu), on a lens with more than one
/// view whose pane has no view key of its own in its hints.
static VIEW_HINT: Hint = Hint::new(Action::ViewMenu, "views");
/// `Sh-F9 halt`, pinned whenever the Apprentice runs (apprentice.md §9).
const HALT_HINT: Hint = Hint::new(
    Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt),
    "halt",
);
/// The Apprentice's remote-consent dialog (AP6 review): how to answer it,
/// with the live keys; Cancel (its default) stays at every width.
const CONSENT_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "choose"),
    Hint::new(Action::FocusNext, "switch"),
    Hint::new(Action::Cancel, "cancel"),
];

/// The tags dialog (EG5b): how a typed tag is added, move on, close.
/// The scan params form (SC5, `scanner-params.md` §2.4).
/// The "port in use" dialog (playtest C1). `use` is short so that both
/// answers fit at 80 columns (`Enter use · Esc keep stopped`; the button
/// says the rest).
const PORT_PROMPT_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "use", "enter"),
    Hint::new(Action::FocusNext, "next"),
    Hint::new(Action::Cancel, "keep stopped"),
];

const FIELD_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "accept", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];

const SCAN_PARAMS_HINTS: &[Hint] = &[
    Hint::new(Action::FocusNext, "next field"),
    Hint::typed(Action::Confirm, "run", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];

/// A tag's new name (TAGS).
const TAG_RENAME_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "rename", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];

/// The question before a tag goes everywhere.
const TAG_DELETE_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "choose", "enter"),
    Hint::new(Action::Cancel, "cancel"),
];

const ENTITY_TAGS_HINTS: &[Hint] = &[
    // The field reads Enter itself (QA-134 pattern): its live key, else Enter.
    Hint::typed(Action::Confirm, "add & close", "enter"),
    Hint::new(Action::FocusNext, "next"),
    Hint::new(Action::Cancel, "close"),
];

/// The tags dialog's list (QA-EG5b-6: `Enter` removes the selected tag
/// there, it adds nothing).
const ENTITY_TAGS_LIST_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "remove", "enter"),
    Hint::new(Action::FocusNext, "next"),
    Hint::new(Action::Cancel, "close"),
];

/// The tags dialog's `[ Done ]`.
const ENTITY_TAGS_DONE_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "done", "enter"),
    Hint::new(Action::FocusNext, "next"),
    Hint::new(Action::Cancel, "close"),
];

/// The note dialog (EG5b): `Enter` is a new line there, so the hint says
/// how to reach `[ Save ]`; `Esc` cancels.
const ENTITY_NOTE_HINTS: &[Hint] = &[
    Hint::new(Action::FocusNext, "to Save"),
    Hint::new(Action::Cancel, "cancel"),
];

/// The note dialog's `[ Save ]`.
const ENTITY_NOTE_SAVE_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "save", "enter"),
    Hint::new(Action::FocusNext, "next"),
    Hint::new(Action::Cancel, "cancel"),
];

/// The note dialog's `[ Cancel ]`.
const ENTITY_NOTE_CANCEL_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "cancel", "enter"),
    Hint::new(Action::FocusNext, "next"),
    Hint::new(Action::Cancel, "cancel"),
];

/// `Remove the note?`, `Discard your changes?` (QA-EG5b-6: its own buttons, not the note's).
const ENTITY_NOTE_CLEAR_HINTS: &[Hint] = &[
    Hint::typed(Action::Confirm, "choose", "enter"),
    Hint::new(Action::FocusNext, "switch"),
    Hint::new(Action::Cancel, "back"),
];

/// The hints of a tag or note dialog for what has the keyboard
/// (QA-EG5b-6: they followed the dialog, not the focused control).
fn entity_edit_hints(d: &crate::entity_edit::EditDialog) -> &'static [Hint] {
    use crate::entity_edit::{EditKind, Focus};
    match (d.kind, d.focus) {
        (EditKind::Name, _) if d.confirm_clear => TAG_DELETE_HINTS,
        (EditKind::Name, Focus::Cancel) => ENTITY_NOTE_CANCEL_HINTS,
        (EditKind::Name, _) => TAG_RENAME_HINTS,
        (EditKind::Note, _) if d.asks() => ENTITY_NOTE_CLEAR_HINTS,
        (EditKind::Tags, Focus::List) => ENTITY_TAGS_LIST_HINTS,
        (EditKind::Tags, Focus::Primary | Focus::Cancel) => ENTITY_TAGS_DONE_HINTS,
        (EditKind::Tags, Focus::Field) => ENTITY_TAGS_HINTS,
        (EditKind::Note, Focus::Primary) => ENTITY_NOTE_SAVE_HINTS,
        (EditKind::Note, Focus::Cancel) => ENTITY_NOTE_CANCEL_HINTS,
        (EditKind::Note, _) => ENTITY_NOTE_HINTS,
    }
}

/// One hint that can be shown now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownHint {
    /// Compact key label (`^R`, `M-.`).
    pub key: String,
    /// Short verb.
    pub verb: &'static str,
    /// What a click runs.
    pub action: Action,
    /// Never dropped for lack of room; drawn rightmost.
    pub pinned: bool,
    /// Kept while room allows like a pinned hint, drawn at its own place
    /// ([`crate::tools::Hint::keep`]).
    pub kept: bool,
    /// The focused pane's primary action under the lens (its first
    /// deliverable hint, shell.md L12): before it drops, the pinned tail
    /// shortens to its bare keys ([`fit_hints`]).
    pub primary: bool,
    /// Give-way rank among the unpinned hints, lowest kept longest; equal
    /// ranks go in list order. Lens: the pane's two highest hints 0, `go
    /// to · mode` 1, the rest 2 (shell.md L12; a [`crate::tools::Hint::lead`]
    /// hint 0 too).
    pub rank: u8,
    /// The pinned `^P palette` gives way before this hint does
    /// ([`crate::tools::Hint::over_palette`]).
    pub over_palette: bool,
}

impl ShownHint {
    fn width(&self) -> u16 {
        if self.verb.is_empty() {
            return width(&self.key);
        }
        width(&self.key)
            .saturating_add(1)
            .saturating_add(width(self.verb))
    }
}

/// Title shown after the tool: the open overlay's, else the focused pane's.
pub fn pane_title(state: &AppState) -> String {
    match &state.overlay {
        Some(Overlay::Palette(_)) => "Command palette".to_owned(),
        Some(Overlay::Dialog(d)) => d.title.clone(),
        Some(Overlay::Menu(_)) => "Menu".to_owned(),
        Some(Overlay::Projects(p)) => p.mode.title().to_owned(),
        Some(Overlay::Help(_)) => "Keyboard shortcuts".to_owned(),
        Some(Overlay::Walkthrough(_)) => "First-run walkthrough".to_owned(),
        Some(Overlay::Terminal(t)) if t.first_start => "Terminal │ first start".to_owned(),
        Some(Overlay::Terminal(_)) => "Terminal".to_owned(),
        Some(Overlay::Colours(c)) if c.first_start => "Colours │ first start".to_owned(),
        Some(Overlay::Colours(_)) => "Colours".to_owned(),
        Some(Overlay::Setup(c)) if c.first_start => "Setup │ first start".to_owned(),
        Some(Overlay::Setup(_)) => "Setup".to_owned(),
        Some(Overlay::Apprentice(w)) if w.tier3.is_some() => "Apprentice › Tier 3 run".to_owned(),
        Some(Overlay::Apprentice(_)) => "Apprentice".to_owned(),
        Some(Overlay::CastForm(f)) => match f.mode {
            crate::tools::quick_cast_form::FormMode::FromFile => "New Cast from file".to_owned(),
            crate::tools::quick_cast_form::FormMode::Build => "New Cast".to_owned(),
        },
        Some(Overlay::Quick(q)) => q.kind.title().to_owned(),
        Some(Overlay::GoToId(p)) => p.kind.title().to_owned(),
        Some(Overlay::Tutorial(_)) => "Tutorial".to_owned(),
        Some(Overlay::ScanParams(_)) => "Scan options".to_owned(),
        Some(Overlay::PortInUse(_)) => "Port in use".to_owned(),
        Some(Overlay::EntityEdit(d)) => match d.kind {
            crate::entity_edit::EditKind::Tags => "Tags".to_owned(),
            crate::entity_edit::EditKind::Note => "Note".to_owned(),
            crate::entity_edit::EditKind::Name => "Tag".to_owned(),
        },
        Some(Overlay::Findings(_)) => "Findings".to_owned(),
        Some(Overlay::Messages(_)) => "Messages".to_owned(),
        Some(Overlay::Consent(d)) => crate::ui::consent::title(d),
        Some(Overlay::Field(ed)) => ed.label.clone(),
        None => state
            .active_tool()
            .map_or("", |t| t.focused_title())
            .to_owned(),
    }
}

/// Every hint that can be shown now, in priority order (pinned last).
pub fn hints(state: &AppState) -> Vec<ShownHint> {
    let chain = state.chain();
    let labels = state.labeler();
    // A quick menu (Q1): `letter go · Enter go · Esc close` (mock 1), the
    // mode menu `letter enter · Esc close` (mock 2); keys from the keymap.
    if let Some(Overlay::Quick(q)) = &state.overlay {
        use crate::shell::quick_menu::QuickKind;
        let go = q.kind == QuickKind::Go;
        let mut v = vec![ShownHint {
            key: "letter".to_owned(),
            verb: match q.kind {
                QuickKind::Go => "go",
                QuickKind::Mode => "enter",
                // Space (L11): `letter run · Esc close`.
                QuickKind::Space => "run",
            },
            action: Action::Confirm,
            pinned: false,
            kept: false,
            primary: false,
            rank: 0,
            over_palette: false,
        }];
        let wanted: &[Hint] = if go {
            &[
                Hint::new(Action::Confirm, "go"),
                Hint::new(Action::Cancel, "close"),
            ]
        } else {
            &[Hint::new(Action::Cancel, "close")]
        };
        // PC3: on a plugin command row, whose it is and its hint lead
        // the line (`◇ <plugin> · <hint>`).
        if let Some(text) = state.space_command_status(q) {
            v.insert(
                0,
                ShownHint {
                    key: text,
                    verb: "",
                    action: Action::Confirm,
                    pinned: false,
                    kept: false,
                    primary: false,
                    rank: 0,
                    over_palette: false,
                },
            );
        }
        v.extend(wanted.iter().filter_map(|h| {
            hint_key(&labels, &chain, h).map(|key| ShownHint {
                key,
                verb: h.verb,
                action: h.action.clone(),
                pinned: h.action == Action::Cancel,
                kept: false,
                primary: false,
                rank: 0,
                over_palette: false,
            })
        }));
        return v;
    }
    // The Apprentice: the window's own keys while it is shown; `Sh-F9 halt`
    // pinned whenever the server runs (AP2, apprentice.md §8 and §9).
    let apprentice: Vec<(Hint, bool)> = match &state.overlay {
        // AT9: the Tier-3 run panel names its own keys, not the window's.
        Some(Overlay::Apprentice(win)) => match &win.tier3 {
            Some(panel) => crate::apprentice::tier3::hints(
                &state.tier3_snapshot,
                panel,
                state.apprentice_snapshot.running,
            ),
            None => crate::apprentice::hints(&state.apprentice_snapshot, &state.apprentice, win),
        },
        None if state.apprentice_snapshot.running => vec![(HALT_HINT, true)],
        _ => Vec::new(),
    };
    let mut primary: Option<&Hint> = None;
    // Lens: the pane's second hint, ranked with the primary action.
    let mut lead: Option<&Hint> = None;
    let list: Vec<(&Hint, bool)> = match &state.overlay {
        // Lens (L12): `M-; menu` after the window's keys, unpinned and
        // ranked last, so it is the first to give way and never pushes out
        // `send`, `halt` or `hide` (the window's `space` is not bound: the
        // hint names the alternate).
        Some(Overlay::Apprentice(_)) => apprentice
            .iter()
            .map(|(h, p)| (h, *p))
            .chain([(&SPACE_HINT, false)])
            .collect(),
        // (Quick menus returned above.)
        Some(Overlay::Quick(_)) => Vec::new(),
        // A tutorial card draws its own status line (Q6).
        Some(Overlay::Tutorial(_)) => Vec::new(),
        Some(Overlay::Messages(_)) => MESSAGES_HINTS
            .iter()
            .map(|h| (h, h.action == Action::Cancel))
            .collect(),
        // The findings menu names its keys on its own bottom edge.
        Some(Overlay::Findings(_)) => Vec::new(),
        // EG5b: the way out kept at every width.
        Some(Overlay::EntityEdit(d)) => entity_edit_hints(d)
            .iter()
            .map(|h| (h, h.action == Action::Cancel))
            .collect(),
        // SC5 §2.4: the params form; the way out kept at every width.
        Some(Overlay::ScanParams(_)) => SCAN_PARAMS_HINTS
            .iter()
            .map(|h| (h, h.action == Action::Cancel))
            .collect(),
        // The enlarged text field: both ways out at every width.
        Some(Overlay::Field(_)) => FIELD_HINTS.iter().map(|h| (h, true)).collect(),
        // C1: the port dialog; both answers kept at every width (UX
        // review: at 80x24 only the way out was left).
        Some(Overlay::PortInUse(_)) => PORT_PROMPT_HINTS
            .iter()
            .map(|h| (h, h.action != Action::FocusNext))
            .collect(),
        // `go to id…` (U6): the way out kept at every width.
        Some(Overlay::GoToId(p)) => (match p.kind {
            crate::shell::quick_menu::PromptKind::Pipe if p.busy => PIPE_BUSY_HINTS,
            crate::shell::quick_menu::PromptKind::Pipe => PIPE_HINTS,
            crate::shell::quick_menu::PromptKind::VarName => VAR_NAME_HINTS,
            crate::shell::quick_menu::PromptKind::SaveFile => SAVE_FILE_HINTS,
            crate::shell::quick_menu::PromptKind::GoToId => GO_TO_ID_HINTS,
        })
        .iter()
        .map(|h| (h, h.action == Action::Cancel))
        .collect(),
        // The Apprentice's consent dialog names how to answer it.
        Some(Overlay::Dialog(d))
            if d.purpose == crate::dialog::Purpose::Apprentice
                && state.apprentice.ask == Some(crate::apprentice::Ask::Consent) =>
        {
            CONSENT_HINTS
                .iter()
                .map(|h| (h, h.action == Action::Cancel))
                .collect()
        }
        // The walkthrough says its keys in its own border; the Quick Cast
        // forms say theirs in their own keys line.
        // The plugin consent dialog (PC6) has its key line under its buttons.
        Some(
            Overlay::Dialog(_)
            | Overlay::Walkthrough(_)
            | Overlay::CastForm(_)
            | Overlay::Consent(_),
        ) => Vec::new(),
        // A tool modal that names itself (mock 4): its own keys, the way out
        // kept at every width.
        None if tool_window(state).is_some() => tool_window(state)
            .map_or(&[][..], |(_, h)| h)
            .iter()
            .map(|h| (h, h.action == Action::Cancel))
            .collect(),
        None if state
            .active_tool()
            .and_then(|t| t.modal())
            .is_some_and(|m| m.modal_open()) =>
        {
            Vec::new()
        }
        Some(Overlay::Palette(_)) => PALETTE_HINTS.iter().map(|h| (h, false)).collect(),
        // `^P` only closes the picker: no pinned palette hint either.
        Some(Overlay::Projects(_)) => PICKER_HINTS.iter().map(|h| (h, false)).collect(),
        Some(Overlay::Terminal(t)) => if t.first_start {
            TERMINAL_HINTS
        } else {
            TERMINAL_REOPEN_HINTS
        }
        .iter()
        // The way out stays at every width (60×16 drops the middle first).
        .map(|h| (h, h.action == Action::Cancel))
        .collect(),
        Some(Overlay::Colours(c)) => if c.first_start {
            COLOURS_HINTS
        } else {
            COLOURS_REOPEN_HINTS
        }
        .iter()
        .map(|h| (h, h.action == Action::Cancel))
        .collect(),
        Some(Overlay::Setup(c)) => if c.first_start {
            SETUP_HINTS
        } else {
            SETUP_REOPEN_HINTS
        }
        .iter()
        .map(|h| (h, h.action == Action::Cancel))
        .collect(),
        Some(Overlay::Menu(_)) => PALETTE_HINTS
            .iter()
            .map(|h| (h, false))
            .chain([(&PALETTE_HINT, true)])
            .collect(),
        Some(Overlay::Help(_)) => HELP_HINTS
            .iter()
            .map(|h| (h, false))
            .chain([(&PALETTE_HINT, true)])
            .collect(),
        None => {
            // L12 / keybindings §3.10.5, decided at the U6 merge. Drawn
            // (additions mock 3): the pane's primary action (its first
            // deliverable hint), `^G go to`, the pane's other hints,
            // `F8 mode`, `^Q quit`, and the pinned tail `^P palette · Space
            // menu` (`Space menu` rightmost). Given way (first to go
            // first): `^Q quit` and the pane's hints from the lowest up to
            // its third, then `F8 mode`, `^G go to`, the pane's second hint;
            // then the tail goes bare before the primary action drops
            // ([`fit_hints`]). The Space menu's Act group is the context
            // menu's verbs, so no second `menu` hint.
            let mut tool: Vec<&Hint> = state
                .active_tool()
                .map_or(&[][..], |t| t.hints())
                .iter()
                .filter(|h| hint_key(&labels, &chain, h).is_some())
                // UX-03-03 #3: a hint is a promise.
                .filter(|h| {
                    state
                        .active_tool()
                        .is_none_or(|t| t.hint_enabled(&h.action))
                })
                .collect();
            // QA-2757: a user-bound quick-cast key is offered right
            // after the pane's leading pair.
            if state.insertion.is_none()
                && offers_quick_cast(state)
                && hint_key(&labels, &chain, &QUICK_CAST_HINT).is_some()
            {
                tool.insert(tool.len().min(2), &QUICK_CAST_HINT);
            }
            primary = tool.first().copied();
            lead = tool.get(1).copied();
            let (top, rest) = tool.split_at(tool.len().min(1));
            // Not when the pane already names its own view key (`M-Right
            // view`): two `view` hints would read as one key twice.
            let own_view = tool.iter().any(|h| h.verb == "view");
            let views = (has_views(state) && !own_view).then_some((&VIEW_HINT, false));
            // ST0 fix round (U7): `F8 mode` is drawn after the pane's
            // own hints and the view menu, before `^Q quit`.
            top.iter()
                .map(|h| (*h, false))
                .chain([(&GO_HINT, false)])
                .chain(rest.iter().map(|h| (*h, false)))
                // After the pane's own keys, so it never pushes one out.
                .chain(views)
                .chain([(&MODE_HINT, false), (&QUIT_HINT, false)])
                .chain(apprentice.iter().map(|(h, p)| (h, *p)))
                .chain([(&PALETTE_HINT, true), (&SPACE_HINT, true)])
                .collect()
        }
    };
    // QA-2750: while a request is held, its way on (`^Space forward · ^D drop`)
    // holds its room ahead of `F8 mode` and the pane's other hints.
    let held = state.proxy.pending > 0;
    let holds = |h: &Hint| held && matches!(h.action, Action::Forward | Action::Drop);
    list.into_iter()
        .filter_map(|(hint, pinned)| {
            hint_key(&labels, &chain, hint).map(|key| ShownHint {
                key,
                verb: lens_verb(hint.verb),
                action: hint.action.clone(),
                pinned,
                // A kept hint (`v close peek`) holds its room like a pin.
                // QA-2757: so does a quick-cast key the user bound.
                kept: (hint.keep || holds(hint) || (std::ptr::eq(hint, &QUICK_CAST_HINT)))
                    && !pinned,
                primary: primary.is_some_and(|p| std::ptr::eq(p, hint)),
                // QA-2757: a quick-cast key the user bound holds its room.
                rank: if primary.is_none()
                    || hint.lead
                    || holds(hint)
                    || std::ptr::eq(hint, &QUICK_CAST_HINT)
                    || [primary, lead]
                        .iter()
                        .flatten()
                        .any(|p| std::ptr::eq(*p, hint))
                {
                    0
                } else if std::ptr::eq(hint, &GO_HINT) {
                    1
                } else if std::ptr::eq(hint, &MODE_HINT) || std::ptr::eq(hint, &QUIT_HINT) {
                    // QA-2757: the pane's own hints take the free room
                    // before `F8 mode` (and `^Q quit`) do.
                    3
                } else {
                    2
                },
                over_palette: hint.over_palette,
            })
        })
        .collect()
}

/// UX-01-02: true when the shown lens has more than one view (its view
/// menu has somewhere to go), so the status line names the view menu.
fn has_views(state: &AppState) -> bool {
    // Read from the static lens table (cheap: the status line is drawn
    // every frame), not from the tool's context line.
    state
        .active_builtin()
        .is_some_and(crate::shell::lens::tool_has_views)
}

/// A hint verb under the lens shell: tool-name verbs are lowercase as in
/// the mocks (`^R recast`, shell.md L12).
fn lens_verb(verb: &'static str) -> &'static str {
    match verb {
        "Recast" => "recast",
        "Ritual" => "ritual",
        "Transmuter" => "transmuter",
        "Services" => "services",
        other => other,
    }
}

/// The compact key label shown for `hint`: its preferred/first deliverable
/// binding, with a non-Alt alternate appended (`M-N/F6`, R5 MUST#1) when
/// `hint.also` is bound here, deliverable and different. `None` when the
/// action has no deliverable binding in `chain` (and is not a typed key).
fn hint_key(labels: &Labeler, chain: &[Context], hint: &Hint) -> Option<String> {
    let prefer = hint.prefer.and_then(|c| c.parse::<KeyChord>().ok());
    let key = labels
        .compact_preferring(&hint.action, chain, prefer)
        .or_else(|| {
            // A key the open field reads itself (QA-134).
            prefer
                .filter(|_| hint.typed)
                .map(|c| crate::keymap::label::compact(&c, labels.labels))
        })?;
    let key = match hint.also.and_then(|c| c.parse::<KeyChord>().ok()) {
        Some(alt)
            if labels.chords(&hint.action, chain).contains(&alt) && labels.deliverable(&alt) =>
        {
            let alt = crate::keymap::label::compact(&alt, labels.labels);
            if alt == key {
                key
            } else {
                format!("{key}/{alt}")
            }
        }
        _ => key,
    };
    Some(key)
}

/// The hints that fit in `free` cells, in display order: unpinned ones in
/// priority order while they fit (stopping at the first that does not),
/// then the pinned ones. A kept hint (`v close peek`) takes its room right
/// after the pinned ones but stays at its place in the order.
///
/// Lens (shell.md L12): a hint is never drawn as a bare key. When that
/// leaves out the pane's primary action, a kept hint (`Esc back`) or a
/// pinned one, the row is the pinned and kept hints plus the primary action
/// only, and those drop whole in this order until the rest fit: `^P
/// palette`, then `Space menu`, then the kept hints (rightmost first); the
/// primary action drops last. (Before this, the caller has dropped the
/// editor segment and shortened the left segment: [`editor_segment`],
/// [`choose_layout`].)
pub fn fit_hints(all: Vec<ShownHint>, free: u16) -> Vec<ShownHint> {
    let space = Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu);
    let lens = all
        .iter()
        .any(|h| h.primary || (h.pinned && h.action == space));
    if !lens {
        return fit_ranked(all, free);
    }
    let held = |h: &ShownHint| h.primary || h.kept || h.pinned;
    let wanted = all.iter().filter(|h| held(h)).count();
    let best = fit_ranked(all.clone(), free);
    if best.iter().filter(|h| held(h)).count() == wanted {
        return best;
    }
    let mut short: Vec<ShownHint> = all.into_iter().filter(|h| held(h)).collect();
    loop {
        let fit = fit_ranked(short.clone(), free);
        if fit.len() == short.len() {
            return fit;
        }
        let next = short
            .iter()
            .position(|h| h.pinned && h.action == Action::CommandPalette)
            .or_else(|| short.iter().position(|h| h.pinned && h.action == space))
            .or_else(|| short.iter().rposition(|h| h.kept && !h.primary));
        match next {
            Some(i) => {
                short.remove(i);
            }
            None => return fit,
        }
    }
}

/// [`fit_hints`] without the lens's primary-action rule. A hint that
/// outranks the palette ([`ShownHint::over_palette`]) and does not fit
/// takes the pinned `^P palette`'s room first.
fn fit_ranked(all: Vec<ShownHint>, free: u16) -> Vec<ShownHint> {
    let fit = fit_pinned_first(all.clone(), free);
    let lost = all.iter().any(|h| h.over_palette && !fit.contains(h));
    let palette = |h: &ShownHint| h.pinned && h.action == Action::CommandPalette;
    if lost && fit.iter().any(palette) {
        return fit_pinned_first(all.into_iter().filter(|h| !palette(h)).collect(), free);
    }
    fit
}

/// [`fit_ranked`]'s pass: pinned hints first, then kept ones, then the rest
/// by rank while they fit.
fn fit_pinned_first(all: Vec<ShownHint>, free: u16) -> Vec<ShownHint> {
    let sep = width(SEP);
    let (pinned, rest): (Vec<ShownHint>, Vec<ShownHint>) = all.into_iter().partition(|h| h.pinned);
    let mut total: u16 = 0;
    let mut counted = 0usize;
    let mut take = |h: &ShownHint, total: &mut u16| -> bool {
        let w = h.width().saturating_add(if counted == 0 { 0 } else { sep });
        if total.saturating_add(w) > free {
            return false;
        }
        *total = total.saturating_add(w);
        counted += 1;
        true
    };
    let mut pinned_fit = Vec::new();
    for h in pinned {
        if take(&h, &mut total) {
            pinned_fit.push(h);
        }
    }
    let kept_fit: Vec<bool> = rest.iter().map(|h| h.kept && take(h, &mut total)).collect();
    // The others take their room by rank (stable: list order within a
    // rank), and are drawn in list order.
    let mut order: Vec<usize> = (0..rest.len()).collect();
    order.sort_by_key(|i| rest.get(*i).map_or(u8::MAX, |h| h.rank));
    let mut chosen = kept_fit.clone();
    let mut stopped = false;
    for i in order {
        let Some(h) = rest.get(i) else { continue };
        if stopped || h.kept {
            continue;
        }
        if take(h, &mut total) {
            if let Some(c) = chosen.get_mut(i) {
                *c = true;
            }
        } else {
            stopped = true;
        }
    }
    let mut shown: Vec<ShownHint> = rest
        .into_iter()
        .zip(chosen)
        .filter_map(|(h, c)| c.then_some(h))
        .collect();
    shown.extend(pinned_fit);
    shown
}

/// Which optional parts of the middle segment are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Form {
    /// The listener address (and a stopped proxy's reason, and the wide
    /// Oracle indicator).
    listener: bool,
    /// `N logged`.
    history: bool,
    /// The Oracle indicator (K4), when one shows.
    oast: bool,
}

impl Form {
    const fn new(listener: bool, history: bool, oast: bool) -> Self {
        Self {
            listener,
            history,
            oast,
        }
    }

    /// True if the form needs at least [`WIDE`] columns.
    const fn wide(self) -> bool {
        self.listener || self.history
    }
}

/// The middle segment: `│ <listener> · Intercept on · 3 pending · 12 in
/// history `. `form` says whether the listener, the logged count and the
/// Oracle indicator (K4) are drawn. A stopped proxy is always shown,
/// in the danger colour, with its reason alongside the listener. Also
/// returns the cell offset and width of `N pending` within the segment (a
/// click target).
fn middle(state: &AppState, form: Form) -> (Vec<Span<'static>>, Option<(u16, u16)>) {
    let wide = form.listener;
    let theme = &state.theme;
    let p = &state.proxy;
    let muted = Style::default().fg(theme.text_muted);
    let mut spans = vec![Span::styled("│ ", muted)];
    // This session's errors and warnings, until they are read: first, and
    // at every width.
    if let Some((text, style)) = messages_segment(state, form) {
        spans.push(Span::styled(text, style));
        spans.push(Span::styled(SEP, muted));
    }
    match &p.run {
        ProxyRun::Stopped(why) => {
            let text = if wide {
                format!("Proxy stopped ({why})")
            } else {
                "Proxy stopped".to_owned()
            };
            spans.push(Span::styled(
                text,
                Style::default()
                    .fg(theme.danger)
                    .add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(SEP, muted));
        }
        ProxyRun::Running if wide => {
            spans.push(Span::styled(
                p.listener.clone(),
                Style::default().fg(theme.text),
            ));
            spans.push(Span::styled(SEP, muted));
        }
        // Not confirmed yet: the configured address, muted.
        _ if wide => spans.push(Span::styled(format!("{}{SEP}", p.listener), muted)),
        _ => {}
    }
    let on = Style::default().fg(theme.warn).add_modifier(Modifier::BOLD);
    if p.intercept {
        spans.push(Span::styled("Intercept on", on));
    } else {
        spans.push(Span::styled("Intercept off", muted));
    }
    // Armed WebSocket interception, at every width: it also means in-scope
    // handshakes lose their compression offer (`websockets.md` §6.7).
    let ws = match (p.ws_to_server, p.ws_to_client) {
        (true, true) => Some("WS →←"),
        (true, false) => Some("WS →"),
        (false, true) => Some("WS ←"),
        (false, false) => None,
    };
    if let Some(ws) = ws {
        spans.push(Span::styled(SEP, muted));
        spans.push(Span::styled(ws, if p.intercept { on } else { muted }));
    }
    // The tree watch (`[ui] tree_watch`): a local session can read the
    // screen, so it says so at every width while the socket is open.
    // Agent control has cells of its own at the row's end ([`control_chip`]).
    if state.watch.active() && !state.watch.controlled() {
        spans.push(Span::styled(SEP, muted));
        let text = if wide { "Tree watch on" } else { "Watched" };
        spans.push(Span::styled(text, Style::default().fg(theme.warn)));
    }
    let mut pending = None;
    if p.pending > 0 {
        spans.push(Span::styled(SEP, muted));
        let at = spans
            .iter()
            .map(|s| width(&s.content))
            .fold(0u16, u16::saturating_add);
        let text = format!("{} pending", p.pending);
        pending = Some((at, width(&text)));
        spans.push(Span::styled(text, on));
    }
    if let Some(n) = p.history.filter(|_| form.history) {
        // QA-177: this is the whole store (every tool's rows, e.g. ffuf
        // replays), not just Proxy › HTTP history, so it says `logged`
        // (the count of the Logger it matches), never `in history`.
        spans.push(Span::styled(format!("{SEP}{n} logged"), muted));
    }
    // SCOPE-MAN: manual scope enforcement off, muted, with the optional
    // indicators (it goes first when the row is short).
    if form.oast && !state.manual_enforcement {
        spans.push(Span::styled(SEP, muted));
        spans.push(Span::styled(crate::scope_gate::NOT_ENFORCED, muted));
    }
    // PC3: a plugin command that has run for 250 ms (muted), then 2 s
    // (warn: `waiting…`). Before the Oracle indicator, which
    // stays last (its click target is measured from the end).
    if let Some((text, waiting)) = state.plugin_command_segment().filter(|_| form.oast) {
        let style = if waiting {
            Style::default().fg(theme.warn)
        } else {
            muted
        };
        spans.push(Span::styled(SEP, muted));
        spans.push(Span::styled(text, style));
    }
    if let Some(oast) = oast_indicator(state, wide).filter(|_| form.oast) {
        spans.push(Span::styled(SEP, muted));
        spans.extend(oast);
    }
    spans.push(Span::raw(" "));
    (spans, pending)
}

/// `✗ 3 messages` (`✗ 3` when the row is short): how many errors and
/// warnings were not read yet, in the gravest one's colour. A toast that
/// shows now says its own, so the count waits for it.
fn messages_segment(state: &AppState, form: Form) -> Option<(String, Style)> {
    let (n, level) = state
        .messages
        .unread()
        .filter(|_| state.toast.is_none() && state.overlay.is_none())?;
    let color = if level == ToastLevel::Error {
        state.theme.danger
    } else {
        state.theme.warn
    };
    let glyph = level.glyph();
    let text = match (form.oast, n) {
        (true, 1) => format!("{glyph}1 message"),
        (true, n) => format!("{glyph}{n} messages"),
        (false, n) => format!("{glyph}{n}"),
    };
    let style = Style::default().fg(color).add_modifier(Modifier::BOLD);
    Some((text, style))
}

/// Where SCOPE-MAN's `scope not enforced` sits in a middle segment's
/// `spans` (cell offset and width), if it is drawn.
fn not_enforced_at(spans: &[Span]) -> Option<(u16, u16)> {
    let at = spans
        .iter()
        .position(|s| s.content == crate::scope_gate::NOT_ENFORCED)?;
    let before = span_w(spans.get(..at).unwrap_or_default());
    Some((before, width(crate::scope_gate::NOT_ENFORCED)))
}

/// Blank cells kept between the middle segment and the first hint, on top
/// of the segment's trailing space (shell spec section 4, rule 4).
const HINT_GAP: u16 = 1;

/// A tool hint: the pane's own hints. Not `M-M menu` nor `^Q quit`, which
/// only take the room left once the left and middle segments are settled
/// (so the listener never blinks with the selection, `theme.md` §10), nor
/// the pinned ones.
fn is_tool_hint(h: &ShownHint) -> bool {
    !h.pinned && h.action != Action::Quit && h.action != Action::ContextMenu
}

/// How many tool hints of `all` fit in `free` cells (hints drop from the
/// lowest priority up, so these are the leading ones).
fn tool_hints_shown(all: &[ShownHint], free: u16) -> usize {
    fit_hints(all.to_vec(), free)
        .iter()
        .filter(|h| is_tool_hint(h))
        .count()
}

/// A middle segment, where its `N pending` sits in it, and the width of
/// the Oracle indicator in it (drawn last, before the trailing space).
type Middle = (Vec<Span<'static>>, Option<(u16, u16)>, Option<u16>);

/// A candidate row's score in [`choose_layout`]: pinned hints shown, tool
/// hints shown, pinned hints in their full form, project item shown.
type RowScore = (usize, usize, usize, bool);

/// The Oracle indicator (K4), if one shows: hidden when Oracle
/// is off; `OAST ✓` / `OAST …` only when wide; a problem at any width
/// (`OAST ✗`, with the reason when wide). Unseen hits add their count
/// (`OAST ✓ 3`, narrow `OAST 3`; `warn` bold, `99+` cap) at any width.
fn oast_indicator(state: &AppState, wide: bool) -> Option<Vec<Span<'static>>> {
    let tls = tls_chip(state, wide);
    let oast = oracle_chip(state, wide);
    match (tls, oast) {
        (None, None) => None,
        (Some(t), None) => Some(t),
        (None, Some(o)) => Some(o),
        (Some(mut t), Some(o)) => {
            t.push(Span::raw(" "));
            t.extend(o);
            Some(t)
        }
    }
}

/// QA-2356: clients refused HEXE's certificate this session, counted
/// (`TLS ✗ 3`; wide: `TLS: client refused our cert · 3`); the toast said
/// where the CA is. Hidden while none did.
fn tls_chip(state: &AppState, wide: bool) -> Option<Vec<Span<'static>>> {
    let n = state.proxy.tls_refused.count;
    (n > 0).then(|| {
        let text = if wide {
            format!("TLS: client refused our cert · {n}")
        } else {
            format!("TLS ✗ {n}")
        };
        vec![Span::styled(text, Style::default().fg(state.theme.warn))]
    })
}

/// The Oracle part of the indicator (see [`oast_indicator`]).
fn oracle_chip(state: &AppState, wide: bool) -> Option<Vec<Span<'static>>> {
    let theme = &state.theme;
    let unseen = state.oast_unseen;
    let (text, color) = match &state.oast {
        OastHealth::Off => return None,
        OastHealth::Starting if wide => ("OAST …", theme.text_muted),
        OastHealth::Ok if wide => ("OAST ✓", theme.ok),
        OastHealth::Starting | OastHealth::Ok if unseen > 0 => ("OAST", theme.text_muted),
        OastHealth::Starting | OastHealth::Ok => return None,
        OastHealth::Unreachable { .. } if wide => ("OAST ✗ unreachable", theme.warn),
        OastHealth::Unreachable { .. } => ("OAST ✗", theme.warn),
        OastHealth::Stopped { .. } if wide => ("OAST ✗ stopped", theme.danger),
        OastHealth::Stopped { .. } => ("OAST ✗", theme.danger),
    };
    let mut spans = vec![Span::styled(text, Style::default().fg(color))];
    if unseen > 0 {
        spans.push(Span::styled(
            format!(" {}", crate::tools::oracle::text::count(unseen)),
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        ));
    }
    Some(spans)
}

/// The last-resort middle segment: `│ 3 pending `, or nothing with an
/// empty queue.
fn pending_only(state: &AppState) -> Option<Middle> {
    let theme = &state.theme;
    let n = state.proxy.pending;
    (n > 0).then(|| {
        let text = format!("{n} pending");
        let w = width(&text);
        (
            vec![
                Span::styled("│ ", Style::default().fg(theme.text_muted)),
                Span::styled(
                    text,
                    Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
            ],
            Some((2, w)),
            None,
        )
    })
}

/// Cells of `spans`.
fn span_w(spans: &[Span]) -> u16 {
    spans
        .iter()
        .map(|s| width(&s.content))
        .fold(0u16, u16::saturating_add)
}

/// A middle form as drawn: spans, `N pending`, Oracle indicator.
fn build(state: &AppState, form: Form) -> Middle {
    let oast_w = oast_indicator(state, form.listener)
        .filter(|_| form.oast)
        .map(|o| span_w(&o));
    let (spans, pending) = middle(state, form);
    (spans, pending, oast_w)
}

/// True if `form` asks for the Oracle indicator and none shows (it
/// would duplicate the form without it).
fn indicator_missing(state: &AppState, form: Form) -> bool {
    form.oast
        && oast_indicator(state, form.listener).is_none()
        && state.manual_enforcement
        // PC3: a running plugin command rides the same form.
        && state.plugin_command_segment().is_none()
}

/// `order` without the forms that duplicate another (asking for an
/// indicator that does not show).
fn usable(state: &AppState, order: &[Form]) -> Vec<Form> {
    order
        .iter()
        .copied()
        // The lens status line never shows the listener or the history
        // count (shell.md L12: the rail shows the listener from 150).
        .filter(|f| !f.wide())
        .filter(|f| !indicator_missing(state, *f))
        .collect()
}

/// True if the indicator form outlasts the listener and the history count:
/// unseen Oracle hits (K5), or `scope not enforced` (SCOPE-MAN), which
/// says sends are not checked and must not give way to hints.
fn outlasts(state: &AppState) -> bool {
    state.oast_unseen > 0
        || !state.manual_enforcement
        // PC3: a plugin command running past 250 ms says so.
        || state.plugin_command_segment().is_some()
}

/// True when a running plugin command is all that makes the indicator
/// form outlast the listener: it still gives way before the key hints
/// (`plugin-views.md` §12.4), where unseen hits and `scope not enforced`
/// do not.
fn only_command_outlasts(state: &AppState) -> bool {
    state.oast_unseen == 0 && state.manual_enforcement && state.plugin_command_segment().is_some()
}

/// Middle forms while a toast shows, widest first: the listener and the
/// count go together, and the Oracle indicator (K4) is the first
/// thing to go at each width; with unseen hits it outlasts the listener
/// and the history count (K5).
fn toast_forms(state: &AppState) -> Vec<Form> {
    let order: &[Form] = if outlasts(state) {
        &[
            Form::new(true, true, true),
            Form::new(false, false, true),
            Form::new(false, false, false),
        ]
    } else {
        &[
            Form::new(true, true, true),
            Form::new(true, true, false),
            Form::new(false, false, true),
            Form::new(false, false, false),
        ]
    };
    usable(state, order)
}

/// Middle forms while hints show, widest first, in the give-way order of
/// shell spec section 4, rule 5: (after the pane) the history count, then
/// the listener. The Oracle indicator goes first, unless it carries
/// unseen hits, when it outlasts both (K5).
fn hint_forms(state: &AppState) -> Vec<Form> {
    let order: &[Form] = if outlasts(state) {
        &[
            Form::new(true, true, true),
            Form::new(true, false, true),
            Form::new(false, false, true),
            Form::new(false, false, false),
        ]
    } else {
        &[
            Form::new(true, true, true),
            Form::new(true, true, false),
            Form::new(true, false, false),
            Form::new(false, false, true),
            Form::new(false, false, false),
        ]
    };
    usable(state, order)
}

/// The middle segment after `used` cells while a toast shows: the widest
/// form that leaves the toast (`toast_w` cells) its room (QA-14): the
/// listener and the count stay while the whole toast still fits,
/// otherwise they give way (shell spec section 5). `N pending` is never
/// hidden.
///
/// `anchored`: the anchors are a fixed cluster to the right (UX-02-03), so
/// the toast cannot take the hints' room. There the narrowest form
/// (`│ Proxy stopped · Intercept off`) left a toast 25 cells at 100
/// columns, the error that explains the stopped proxy included
/// (`✗ Proxy not started: por…`; pty `pty_config_broken`): when no form
/// leaves the whole toast its room but the row without the middle segment
/// does, the middle gives way for the toast's few seconds (`N pending`
/// stays).
fn choose_middle(
    state: &AppState,
    room: u16,
    used: u16,
    toast_w: u16,
    anchored: bool,
) -> Option<Middle> {
    let mut forms: Vec<Middle> = toast_forms(state)
        .into_iter()
        .map(|f| build(state, f))
        .collect();
    let fits =
        |m: &Middle, extra: u16| used.saturating_add(span_w(&m.0)).saturating_add(extra) <= room;
    if anchored && !forms.iter().any(|m| fits(m, toast_w)) {
        let bare = pending_only(state);
        let bare_w = bare.as_ref().map_or(0, |m| span_w(&m.0));
        if used.saturating_add(bare_w).saturating_add(toast_w) <= room {
            return bare;
        }
    }
    let fitting = forms.iter().position(|m| fits(m, toast_w)).or_else(|| {
        // No form leaves the whole toast its room: the narrowest one (the
        // toast is cut), if it still leaves the toast TOAST_FLOOR cells
        // (UX-03-01: beside the fixed anchors a toast is cut, never to a
        // stub).
        let last = forms.len().checked_sub(1)?;
        forms
            .get(last)
            .filter(|m| fits(m, toast_w.min(TOAST_FLOOR)))
            .map(|_| last)
    });
    match fitting {
        Some(i) => Some(forms.swap_remove(i)),
        None => pending_only(state).filter(|m| fits(m, 0)),
    }
}

/// Cells free for hints after `used` cells (one trailing cell, plus the
/// gap of rule 4).
fn hint_room(room: u16, used: u16) -> u16 {
    room.saturating_sub(used).saturating_sub(1 + HINT_GAP)
}

/// The left and middle segments while hints show (shell spec section 4,
/// rule 5): before any tool hint is dropped, the row gives way in this
/// order: `› Pane`, then `N logged`, then the listener (the
/// Oracle indicator per [`hint_forms`]). It gives way only as far as
/// that shows more tool hints: when even the barest row cannot hold them
/// all, the richest row that shows as many as the barest one wins, and
/// the rest drop, lowest priority first. `tool_w` and `pane_w` are the
/// left segment's cells without and with the pane. Returns whether the
/// pane shows, and the middle segment.
///
/// With `project` (the tab bar does not show the name) the project item
/// ([`project_item`]) ranks after the tool hints but before the pane, the
/// history count and the listener: among the rows showing the most tool
/// hints, the richest one that leaves the item its room wins. So the
/// name never costs a hint, and it does not vanish as the window grows
/// into the wide form (QA-68).
fn choose_layout(
    state: &AppState,
    room: u16,
    tool_w: u16,
    pane_w: u16,
    all: &[ShownHint],
    project: bool,
) -> (bool, Option<Middle>) {
    let total = all.iter().filter(|h| is_tool_hint(h)).count();
    let forms = hint_forms(state);
    let candidates = forms
        .first()
        .map(|f| (true, *f))
        .into_iter()
        .chain(forms.iter().map(|f| (false, *f)));
    // Fitting rows, richest first, with the tool hints each leaves room
    // for and whether the project item fits too.
    // U6: under the lens the pinned tail (`^P palette · Space menu`) counts
    // first, so `› Pane` gives way before a pinned hint would.
    // Each row's score: pinned hints shown, tool hints shown, pinned hints
    // in their full form (L12: a bare `^P` is a cost), project item.
    let mut rows: Vec<(bool, Middle, RowScore)> = Vec::new();
    for (pane, form) in candidates {
        let m = build(state, form);
        let used = if pane { pane_w } else { tool_w }.saturating_add(span_w(&m.0));
        if used > room {
            continue;
        }
        let free = hint_room(room, used);
        let shown = tool_hints_shown(all, free);
        let (pinned, full) = {
            let fit = fit_hints(all.to_vec(), free);
            let pinned = fit.iter().filter(|h| h.pinned);
            (
                pinned.clone().count(),
                pinned.filter(|h| !h.verb.is_empty()).count(),
            )
        };
        let named = project && project_item(state, all, room, used).is_some();
        rows.push((pane, m, (pinned, shown, full, named)));
        // The narrow forms only carry what never gives way to hints (the
        // intercept state, `N pending`, an Oracle problem or unseen
        // hits): the first that fits is the barest row.
        let all_pinned = full == all.iter().filter(|h| h.pinned).count();
        // PC3 §12.4: a running plugin command outlasts the listener but
        // gives way before the key hints, so the form without it is
        // weighed too.
        let gives_way = form.oast && only_command_outlasts(state);
        if (shown >= total && named == project && all_pinned)
            || (!pane && !form.wide() && !gives_way)
        {
            break;
        }
    }
    let best = rows.iter().map(|r| r.2).max();
    // L12 (U6 review): once a pinned hint has to drop whole, everything
    // that gives way before it is gone too: no `› Pane`.
    let pinned_all = all.iter().filter(|h| h.pinned).count();
    let short = best.is_some_and(|b| b.0 < pinned_all);
    let at = rows
        .iter()
        .position(|r| Some(r.2) == best && !(short && r.0))
        .or_else(|| rows.iter().position(|r| Some(r.2) == best));
    match at.and_then(|i| rows.into_iter().nth(i)) {
        Some((pane, m, _)) => (pane, Some(m)),
        None => (
            false,
            pending_only(state).filter(|m| tool_w.saturating_add(span_w(&m.0)) <= room),
        ),
    }
}

/// Longest project name in the status bar, in cells (`projects.md` §7).
const PROJECT_MAX: u16 = 16;

/// `│ ◆ acme ` if it fits after `used` cells without dropping a tool hint
/// or the pinned `^P palette`. `M-M menu` and `^Q quit` only take what is
/// left, so they never push the name out: a selection that enables the
/// row menu does not change the row (V0 review #17).
fn project_item(state: &AppState, all: &[ShownHint], room: u16, used: u16) -> Option<String> {
    if state.project.name.is_empty() {
        return None;
    }
    let item = format!(
        "│ ◆ {} ",
        super::project_name(&state.project.name, PROJECT_MAX)
    );
    let ranked: Vec<ShownHint> = all
        .iter()
        .filter(|h| h.pinned || is_tool_hint(h))
        .cloned()
        .collect();
    // The same hints, in the same forms (L12: a bare `^P` would be a cost).
    let kept = |free: u16| fit_hints(ranked.clone(), free);
    let free = hint_room(room, used);
    let with = free.checked_sub(width(&item))?;
    (kept(with) == kept(free)).then_some(item)
}

/// The active tool's self-naming modal ([`crate::tools::Modal::modal_window`])
/// while no overlay is up.
fn tool_window(state: &AppState) -> Option<(&'static str, &'static [Hint])> {
    match &state.overlay {
        None => state
            .active_tool()
            .and_then(|t| t.modal())
            .and_then(|m| m.modal_window()),
        Some(_) => None,
    }
}

/// The keys a dialog or a tool's modal puts in the status bar (L8,
/// QA-404): they take the bar ahead of a toast and of the middle segment.
pub fn modal_keys(state: &AppState, room: u16) -> Option<String> {
    match &state.overlay {
        Some(Overlay::Dialog(d)) => d.status.clone(),
        Some(_) => None,
        None if tool_window(state).is_some() => None,
        None => state
            .active_tool()
            .and_then(|t| t.modal())
            .and_then(|m| m.modal_keys(room >= WIDE))
            .map(str::to_owned),
    }
}

/// One insertion-mode status hint: its live key label, verb, the action a
/// click runs, and whether it gives way first when the row is tight.
struct InsertionHint {
    key: String,
    verb: &'static str,
    action: Action,
    droppable: bool,
}

/// Draws the persistent insertion-mode row (M6): an `INSERTION` chip, the
/// hot point's `n/N · taxonomy`, and the live-keyed hints on the right
/// (`Tab next · ⏎ checks · s repeat · m mark · Esc leave`). It replaces the
/// normal status bar while the mode is on and no overlay is up, so the mode
/// is never signalled by a 3 s toast alone (UX must-1). Returns `true` when
/// it drew (the caller then stops).
fn render_insertion_bar(
    state: &AppState,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) -> bool {
    let Some(view) = &state.insertion else {
        return false;
    };
    // An open dropdown owns the bar (its own run/close hints show instead).
    if state.overlay.is_some() {
        return false;
    }
    let theme = &state.theme;
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    frame.render_widget(Block::default().style(bar), area);
    let labels = state.labeler();
    let chain = state.chain();

    // Hints in display order; `repeat` and `mark` give way first when tight.
    let mut wants: Vec<(Action, &'static str, bool)> = vec![
        (Action::Insertion(InsertionCmd::Next), "next", false),
        (Action::Insertion(InsertionCmd::Open), "checks", false),
        (Action::Insertion(InsertionCmd::QuickScan), "repeat", true),
        (Action::Insertion(InsertionCmd::Mark), "mark", true),
        // Esc leaves (global Cancel, routed to leave-mode first).
        (Action::Cancel, "leave", false),
    ];
    // SC4 §8: the strip's jump, when there is a strip. With no key (the
    // default) it reads as its palette route, and a click still runs it
    // (UX should-fix 3).
    if !view.chips().is_empty() {
        wants.insert(
            2,
            (
                Action::Insertion(InsertionCmd::Structural),
                "structural",
                true,
            ),
        );
    }
    // SC7 §8: the Inside strip's jump, when there is one.
    if !view.layered().is_empty() {
        let at = wants.len().saturating_sub(1);
        wants.insert(
            at,
            (Action::Insertion(InsertionCmd::Inside), "inside", true),
        );
    }
    // QA-TX9-T1: a toast (a fire-time refusal, `watch the Scanner tab`)
    // shows in the mode's own bar, which keeps only `leave` beside it.
    // Info toasts (the mode's own opening line) leave the hints alone.
    let toast = state.toast.as_ref().filter(|t| t.level != ToastLevel::Info);
    let mut hints: Vec<InsertionHint> = Vec::new();
    for (action, verb, droppable) in wants {
        if toast.is_some() && action != Action::Cancel {
            continue;
        }
        let key = labels
            .compact_preferring(&action, &chain, None)
            .or_else(|| {
                matches!(
                    action,
                    Action::Insertion(InsertionCmd::Structural | InsertionCmd::Inside)
                )
                .then(|| "palette ›".to_owned())
            });
        if let Some(key) = key {
            hints.push(InsertionHint {
                key,
                verb,
                action,
                droppable,
            });
        }
    }
    let hint_w = |h: &InsertionHint| {
        width(&h.key)
            .saturating_add(1)
            .saturating_add(width(h.verb))
    };
    let total_w = |hs: &[InsertionHint]| {
        hs.iter().enumerate().fold(0u16, |acc, (n, h)| {
            acc.saturating_add(hint_w(h))
                .saturating_add(if n > 0 { width(SEP) } else { 0 })
        })
    };
    // The chip, then the hot point's position and taxonomy.
    let chip = " INSERTION ";
    let chip_style = Style::default()
        .bg(theme.accent)
        .fg(theme.accent_fg)
        .add_modifier(Modifier::BOLD);
    let n = view.total();
    // SC7 §3: a layered point names its decoded path here, in full (the
    // pane's legend may have collapsed it): with its label when the row
    // has room beside the hints that never drop, else without.
    let fixed: u16 = hints
        .iter()
        .filter(|h| !h.droppable)
        .enumerate()
        .fold(0u16, |acc, (k, h)| {
            acc.saturating_add(hint_w(h))
                .saturating_add(if k > 0 { width(SEP) } else { 0 })
        });
    let summary =
        view.hot_point().map_or_else(
            String::new,
            |p| match crate::tools::insertion::inside::path(p) {
                Some(path) => {
                    let text = path.text(theme.depth() == crate::theme::Depth::None);
                    let long = format!(" {} {text}", p.context.taxonomy());
                    let room = area
                        .width
                        .saturating_sub(width(chip))
                        .saturating_sub(2)
                        .saturating_sub(fixed);
                    if width(&long) <= room {
                        long
                    } else {
                        format!(" {text}")
                    }
                }
                None => format!(" {}/{} {}", view.hot() + 1, n, p.context.taxonomy()),
            },
        );

    // Drop the lowest-priority droppable hints until the row fits, the hot
    // point's whole label included (UX should-fix 3: `path.segment`, never
    // `path.…`, while a droppable hint is left to give way).
    let room = area.width;
    let chip_w = width(chip);
    let summary_w = if toast.is_some() { 0 } else { width(&summary) };
    while total_w(&hints)
        .saturating_add(chip_w)
        .saturating_add(2)
        .saturating_add(summary_w)
        > room
    {
        match hints.iter().rposition(|h| h.droppable) {
            Some(i) => {
                hints.remove(i);
            }
            None => break,
        }
    }

    // Left: chip + summary (summary ellipsized to what the hints leave).
    frame.render_widget(
        Paragraph::new(Span::styled(chip, chip_style)).style(bar),
        Rect::new(area.x, area.y, chip_w.min(room), 1),
    );
    let used = chip_w;
    let hints_total = total_w(&hints);
    let summary_room = room
        .saturating_sub(used)
        .saturating_sub(hints_total)
        .saturating_sub(2);
    if let (Some(toast), true) = (toast, summary_room > 0) {
        let color = match toast.level {
            ToastLevel::Info => theme.text,
            ToastLevel::Success => theme.ok,
            ToastLevel::Warn => theme.warn,
            ToastLevel::Error => theme.danger,
        };
        let text = ellipsize(
            &format!(" {}{}", toast.level.glyph(), toast.text),
            summary_room,
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                text,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ))
            .style(bar),
            Rect::new(area.x.saturating_add(used), area.y, summary_room, 1),
        );
    } else if summary_room > 0 && !summary.is_empty() {
        let text = ellipsize(&summary, summary_room);
        frame.render_widget(
            Paragraph::new(Span::styled(text, theme.muted())).style(bar),
            Rect::new(area.x.saturating_add(used), area.y, summary_room, 1),
        );
    }

    // Right: hints, right-aligned, each a click target.
    let right_edge = area.x.saturating_add(area.width).saturating_sub(1);
    let mut x = right_edge.saturating_sub(hints_total);
    for (nth, hint) in hints.into_iter().enumerate() {
        if nth > 0 {
            frame.render_widget(
                Paragraph::new(Span::styled(SEP, Style::default().fg(theme.border))),
                Rect::new(x, area.y, width(SEP), 1),
            );
            x = x.saturating_add(width(SEP));
        }
        let w = hint_w(&hint);
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(hint.key, theme.key_label()),
                Span::styled(format!(" {}", hint.verb), Style::default().fg(theme.text)),
            ]))
            .style(bar),
            rect,
        );
        hits.push(rect, HitTarget::Button(Box::new(hint.action)));
        x = x.saturating_add(w);
    }
    true
}

/// The rectangle around every region of one split gutter (under the lens
/// shell a stacked splitter is several runs of rule fill on one row);
/// `None` when there is none.
fn gutter_span(regions: impl Iterator<Item = Rect>) -> Option<Rect> {
    regions.reduce(|a, b| a.union(b))
}

/// The status line while Mark rows or Resize panes is on and no overlay is
/// up (Q1, shell.md L21–L23): the mode names itself on the left in bold
/// accent (a click opens `Act on N marked` with rows marked, else the mode
/// menu), the intercept state follows, and
/// the mode's own keys sit on the right, from the live keymap (`Space mark ·
/// a all · c clear · ⏎ act · Esc leave`; `←→ move · Tab next split · o turn
/// · 0 reset · Esc done`). Returns `true` when it drew.
fn render_mode_bar(state: &AppState, area: Rect, frame: &mut Frame, hits: &mut HitMap) -> bool {
    use crate::shell::quick_menu::{ShellCmd, ShellMode};
    let Some(mode) = state.mode else {
        return false;
    };
    if state.overlay.is_some() {
        return false;
    }
    let theme = &state.theme;
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    frame.render_widget(Block::default().style(bar), area);
    let labels = state.labeler();
    let chain = state.chain();
    let key = |a: &Action| labels.compact_preferring(a, &chain, None);
    let label = match mode {
        ShellMode::MarkRows => {
            let n = state
                .active_tool()
                .map_or(0, |t| crate::tools::marks_of(t).marked_count());
            format!(" Mark rows · {n} marked ")
        }
        ShellMode::Resize {
            boundary, at_limit, ..
        } => {
            let mut text = " Resize panes".to_owned();
            let all = state.boundaries();
            if all.len() > 1 {
                let at = all.iter().position(|b| *b == boundary).map_or(1, |i| i + 1);
                text.push_str(&format!(" · split {at} of {}", all.len()));
            }
            // QA-1881: read the gutter and the pane area this frame drew
            // (the tool renders before the status line), not the last
            // frame's copies on the state, which lag one key behind.
            let area = hits
                .notes_for(state.active)
                .find_map(|(slot, note)| match (slot, note) {
                    (crate::tools::PANES_AREA_NOTE, crate::hit::LayoutNote::Area(r)) => Some(r),
                    _ => None,
                })
                .or_else(|| state.screen_resize_area());
            // QA-2590: under the lens shell a stacked splitter is the lower
            // pane's header rule, trimmed to its runs of rule fill
            // (`HitMap::trim_rule_gutters`), and `─ Title ───` starts with
            // a one-cell run. The gutter is every region of the boundary
            // taken together, never the first run alone (one cell read as
            // a side-by-side splitter at column 0: `0/100 %`).
            let drawn = hits.regions().iter().filter_map(|(r, t)| match t.gutter() {
                Some((tool, b)) if tool == state.active && b == boundary => Some(*r),
                _ => None,
            });
            let gutter = gutter_span(drawn).or_else(|| {
                gutter_span(
                    state
                        .gutters
                        .iter()
                        .filter(|(b, _)| *b == boundary)
                        .map(|(_, g)| *g),
                )
            });
            if let (Some(area), Some(g)) = (area, gutter) {
                // A rule with one cell of fill left has no shape to read:
                // the tool says which way its boundary runs (what a drag
                // on it is measured along).
                let rows = if g.width == g.height {
                    state
                        .active_tool()
                        .is_some_and(|t| t.resizable().split_boundary_horizontal(boundary, area))
                } else {
                    g.width > g.height
                };
                let (span, at) = if rows {
                    (area.height, g.y.saturating_sub(area.y))
                } else {
                    (area.width, g.x.saturating_sub(area.x))
                };
                if span > 0 {
                    let first = u32::from(at) * 100 / u32::from(span);
                    text.push_str(&format!(" · {first}/{} %", 100u32.saturating_sub(first)));
                }
            }
            // L23 (U5 review): a move the clamp stopped says so.
            if at_limit {
                text.push_str(" · at minimum");
            }
            text.push(' ');
            text
        }
    };
    let mut hints: Vec<(String, &'static str, Action)> = Vec::new();
    // How many hints on the right never give way (the way out, and under
    // the lens in Mark rows the Space menu).
    let mut kept_tail = 1usize;
    match mode {
        ShellMode::MarkRows => {
            for (a, verb) in [
                (Action::Shell(ShellCmd::MarkToggle), "mark"),
                (Action::Shell(ShellCmd::MarkAct), "act"),
                (Action::Shell(ShellCmd::MarkAll), "all"),
                (Action::Shell(ShellCmd::MarkClear), "clear"),
                (Action::Cancel, "leave"),
            ] {
                if let Some(k) = key(&a) {
                    hints.push((k, verb, a));
                }
            }
            // Lens (L12, L22): the Space menu acts on the marked set; `space`
            // marks here, so the hint names the alternate (`M-; menu`). Kept
            // with the way out, before it.
            if let Some(k) = hint_key(&labels, &chain, &SPACE_HINT) {
                let at = hints.len().saturating_sub(1);
                hints.insert(at, (k, SPACE_HINT.verb, SPACE_HINT.action.clone()));
                kept_tail = 2;
            }
        }
        ShellMode::Resize { boundary, .. } => {
            // QA-2590 as above: the boundary's runs taken together (a
            // stacked rule's first run is one cell, E3's pair and peek
            // rules too); a square span asks the tool.
            let span = gutter_span(
                state
                    .gutters
                    .iter()
                    .filter(|(b, _)| *b == boundary)
                    .map(|(_, g)| *g),
            );
            let rows = match span {
                Some(g) if g.width != g.height => g.width > g.height,
                Some(_) => state.active_tool().is_some_and(|t| {
                    let area = state.screen_resize_area().unwrap_or_default();
                    t.resizable().split_boundary_horizontal(boundary, area)
                }),
                None => false,
            };
            // The active split's axis: a stacked split moves up / down.
            let step = |n: i8| {
                let (dx, dy) = if rows { (0, n) } else { (n, 0) };
                Action::Shell(ShellCmd::ResizeMove { dx, dy, far: false })
            };
            let (a, b) = (step(-1), step(1));
            // `←→ move` / `↑↓ move` (shell.md L23): arrows as glyphs.
            let arrow = |k: String| match k.as_str() {
                "Left" => "←".to_owned(),
                "Right" => "→".to_owned(),
                "Up" => "↑".to_owned(),
                "Down" => "↓".to_owned(),
                _ => k,
            };
            if let (Some(ka), Some(kb)) = (key(&a), key(&b)) {
                hints.push((format!("{}{}", arrow(ka), arrow(kb)), "move", b));
            }
            for (a, verb) in [
                (Action::Shell(ShellCmd::ResizeNext), "next split"),
                (Action::Shell(ShellCmd::ResizeTurn), "turn"),
                (Action::Shell(ShellCmd::ResizeReset), "reset"),
                (Action::Cancel, "done"),
            ] {
                if a == Action::Shell(ShellCmd::ResizeNext) && state.boundaries().len() < 2 {
                    continue;
                }
                // A column's edge has nothing to turn.
                if a == Action::Shell(ShellCmd::ResizeTurn)
                    && boundary >= crate::tools::COLUMN_BOUNDARY
                {
                    continue;
                }
                if let Some(k) = key(&a) {
                    hints.push((k, verb, a));
                }
            }
        }
    }
    let hint_w =
        |h: &(String, &str, Action)| width(&h.0).saturating_add(1).saturating_add(width(h.1));
    let sep = width(SEP);
    let total = |hs: &[(String, &'static str, Action)]| {
        hs.iter()
            .enumerate()
            .map(|(n, h)| hint_w(h).saturating_add(if n > 0 { sep } else { 0 }))
            .fold(0u16, u16::saturating_add)
    };
    let (mid, _) = middle(state, Form::new(false, false, false));
    let mid_w = span_w(&mid);
    let mut label = label;
    let fits = |label: &str, hints: &[(String, &'static str, Action)]| {
        width(label) + mid_w + total(hints) + 2 <= area.width
    };
    if mode == ShellMode::MarkRows {
        // L12, L22 (U6 review): the mode's verb is its primary action and
        // the way out stays; the mode's other keys give way from the right,
        // then the label shortens (`Mark rows · 0`), then `M-; menu` goes.
        let fixed = |a: &Action| {
            matches!(a, Action::Shell(ShellCmd::MarkToggle) | Action::Cancel)
                || *a == SPACE_HINT.action
        };
        while !fits(&label, &hints) {
            match hints.iter().rposition(|h| !fixed(&h.2)) {
                Some(i) => {
                    hints.remove(i);
                }
                None => break,
            }
        }
        if !fits(&label, &hints) {
            let n = state
                .active_tool()
                .map_or(0, |t| crate::tools::marks_of(t).marked_count());
            label = format!(" Mark rows · {n} ");
        }
        if !fits(&label, &hints) {
            hints.retain(|h| h.2 != SPACE_HINT.action);
        }
    } else {
        // Hints give way from the right of the list (the kept tail last).
        while hints.len() > kept_tail && !fits(&label, &hints) {
            let last = hints.len().saturating_sub(kept_tail + 1);
            hints.remove(last);
        }
    }
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let label = ellipsize(&label, area.width);
    let lw = width(&label);
    let mut spans = vec![Span::styled(label, accent)];
    let room = area.width.saturating_sub(lw).saturating_sub(total(&hints));
    if mid_w < room {
        spans.extend(mid);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bar), area);
    // QA-1882 (shell.md L22): `Mark rows · N marked` opens `Act on N
    // marked`; with nothing marked (and in Resize panes) the mode menu.
    let marked = state
        .active_tool()
        .map_or(0, |t| crate::tools::marks_of(t).marked_count());
    let label_action = match mode {
        ShellMode::MarkRows if marked > 0 => ShellCmd::MarkAct,
        _ => ShellCmd::ModeMenu,
    };
    hits.push(
        Rect::new(area.x, area.y, lw, 1),
        HitTarget::Button(Box::new(Action::Shell(label_action))),
    );
    let right_edge = area.x.saturating_add(area.width).saturating_sub(1);
    let mut x = right_edge.saturating_sub(total(&hints));
    for (n, (k, verb, action)) in hints.into_iter().enumerate() {
        if n > 0 {
            frame.render_widget(
                Paragraph::new(Span::styled(SEP, Style::default().fg(theme.border))),
                Rect::new(x, area.y, sep, 1),
            );
            x = x.saturating_add(sep);
        }
        let w = width(&k).saturating_add(1).saturating_add(width(verb));
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(k, theme.key_label()),
                Span::styled(format!(" {verb}"), Style::default().fg(theme.text)),
            ]))
            .style(bar),
            rect,
        );
        hits.push(rect, HitTarget::Button(Box::new(action)));
        x = x.saturating_add(w);
    }
    true
}

/// The Apprentice chip while the window is hidden (AP2, apprentice.md §3.4;
/// it replaces the classic `APPRENTICE` chip, QA-1291): ` Apprentice ● T1 ·
/// 2 new `. `●` in the tier colour while the server runs, `○` in
/// `text_muted` once it stopped this session (no chip if it never ran);
/// `N new` counts the handoffs that need the user, `warn` bold above 0. It
/// gives way to ` Apprentice ● T1 · 2 `, then ` ● T1 · 2 `, then drops, before
/// anything else of the row (`room` = the cells left): a drawn chip always
/// names the tier (§9; Tier 2 reverse + bold in 16 colours and `none`). Not
/// drawn while the window is shown (the window says it).
fn apprentice_chip(state: &AppState, room: u16) -> Option<(Vec<Span<'static>>, u16)> {
    // The chip gives way before the intercept state, `N pending`, the hints
    // and `^P palette` (which need about this much of the row).
    const KEEP: u16 = 56;
    // While a Quick Cast ask waits, the chip is how the operator sees it
    // (QC4 review U6): it keeps only the intercept state's room.
    const KEEP_ASKING: u16 = 40;
    let snap = &state.apprentice_snapshot;
    if matches!(state.overlay, Some(Overlay::Apprentice(_)))
        || state.apprentice.beneath.is_some()
        // AP3: the lens says it (its status-left names the tier).
        || state.apprentice_lens_shown()
        || !(snap.running || state.apprentice.ran)
        // AT9: never `Apprentice ○ off` while an autonomous run is active
        // with the server off (the run chip beside it states the run).
        || (!snap.running && (state.tier3_snapshot.running || state.tier3_snapshot.starting))
    {
        return None;
    }
    let theme = &state.theme;
    let bar = Style::default().bg(theme.surface);
    let tier2 = snap.tier.allows_send();
    let (dot, dot_style) = if snap.running {
        let c = if tier2 { theme.warn } else { theme.info };
        ("●", bar.fg(c))
    } else {
        ("○", bar.fg(theme.text_muted))
    };
    let tier = match (snap.running, tier2) {
        (false, _) => "off",
        (true, true) => "T2",
        (true, false) => "T1",
    };
    // The tier is the trust cue (§9): `info` / `warn` bold, and Tier 2 in
    // reverse + bold where colour cannot carry it (16 colours, `none`).
    let tier_style = match (snap.running, tier2) {
        (false, _) => bar.fg(theme.text_muted),
        (true, true) if theme.reverse_states() => bar
            .fg(theme.warn)
            .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        (true, true) => bar.fg(theme.warn).add_modifier(Modifier::BOLD),
        (true, false) => bar.fg(theme.info).add_modifier(Modifier::BOLD),
    };
    let n = snap.needs_me;
    let count_style = if n > 0 {
        bar.fg(theme.warn).add_modifier(Modifier::BOLD)
    } else {
        bar.fg(theme.text_muted)
    };
    let text = bar.fg(theme.text);
    // AP6: a remote model endpoint says so (`remote` in `warn`, never
    // dropped), and an answer running while the window is hidden reads
    // `answering` instead of the count (§4.6, §3.3).
    let remote = snap.driver.remote && snap.running;
    let answering = crate::apprentice::answering(snap);
    // QC4: a Quick Cast ask waits for its Cast (whichever thread is shown).
    let casting = state.cast_asking() && snap.running;
    // AP6 §15.6: a quiet observer marker while a turn runs or it is paused
    // (nothing while it only waits).
    let observer = {
        use crate::engine::apprentice::ObserverPhase as P;
        match snap.observer.phase {
            P::Observing if !answering => Some(("observing", bar.fg(theme.text_muted))),
            P::Paused => Some(("observer paused", bar.fg(theme.text_muted))),
            P::NeedsConsent => Some(("observer · OK?", bar.fg(theme.warn))),
            // QA-2171: a setting holds it back (memory off, remote not
            // allowed): the lens badge says which.
            P::Off(off) if off.unexpected() && snap.running => {
                Some(("observer off", bar.fg(theme.warn)))
            }
            _ => None,
        }
    };
    // Every form keeps the tier: only the name and the word `new` give way.
    let form = |name: bool, new: bool| {
        let mut v = Vec::new();
        v.push(Span::styled(if name { " Apprentice " } else { " " }, text));
        v.push(Span::styled(dot, dot_style));
        v.push(Span::styled(" ", text));
        v.push(Span::styled(tier, tier_style));
        if remote {
            v.push(Span::styled(" · ", text));
            v.push(Span::styled(
                "remote",
                bar.fg(theme.warn).add_modifier(Modifier::BOLD),
            ));
        }
        v.push(Span::styled(" · ", text));
        if casting {
            v.push(Span::styled("asking for a Cast", bar.fg(theme.text)));
        } else if answering {
            v.push(Span::styled("answering", bar.fg(theme.text)));
        } else {
            let count = if new {
                format!("{n} new")
            } else {
                n.to_string()
            };
            v.push(Span::styled(count, count_style));
        }
        if let (true, Some((word, style))) = (name, observer) {
            v.push(Span::styled(" · ", text));
            v.push(Span::styled(word, style));
        }
        v.push(Span::styled(" ", text));
        v
    };
    let w = |spans: &[Span]| spans.iter().map(|s| width(&s.content)).sum::<u16>();
    // A send or check that arrived while the window was hidden waits for
    // the user (QA-1689, §3.4): the chip is loud and never gives way.
    if let Some(waiting) = waiting_words(snap) {
        let loud = if theme.reverse_states() {
            bar.fg(theme.warn)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            bar.fg(theme.warn).add_modifier(Modifier::BOLD)
        };
        let form = |name: bool| {
            let text = format!(
                "{}{dot} {tier} · {waiting} ",
                if name { " Apprentice " } else { " " }
            );
            vec![Span::styled(text, loud)]
        };
        let long = form(true);
        let short = form(false);
        let pick = if w(&long).saturating_add(KEEP) <= room {
            long
        } else {
            short
        };
        let pw = w(&pick);
        return Some((pick, pw));
    }
    let keep = if casting { KEEP_ASKING } else { KEEP };
    [form(true, true), form(true, false), form(false, false)]
        .into_iter()
        .map(|s| {
            let sw = w(&s);
            (s, sw)
        })
        .find(|(_, sw)| sw.saturating_add(keep) <= room)
}

/// The autonomous-run chip (AT9): a Tier-3 run is starting or active and its
/// panel is not on screen, so the status line states it wherever the user
/// is: ` Run ● running `, ` Run ● paused `, and, loud and never giving way,
/// ` Run ● 2 waiting for you ` while requests wait for an answer (nothing
/// opens or approves by itself; a click opens the run panel). Gives way to
/// ` ● run ` before the intercept state and the hints, but never while
/// something waits.
fn run_chip(state: &AppState, room: u16) -> Option<(Vec<Span<'static>>, u16)> {
    const KEEP: u16 = 56;
    let run = &state.tier3_snapshot;
    // The panel says it itself, and so does the lens (its status left
    // names the run and what waits).
    if !(run.running || run.starting) || state.tier3_panel_shown() || state.apprentice_lens_shown()
    {
        return None;
    }
    let theme = &state.theme;
    let bar = Style::default().bg(theme.surface);
    let w = |spans: &[Span]| spans.iter().map(|s| width(&s.content)).sum::<u16>();
    let waiting = run.approvals.len();
    if waiting > 0 {
        let loud = if theme.reverse_states() {
            bar.fg(theme.warn)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            bar.fg(theme.warn).add_modifier(Modifier::BOLD)
        };
        let long = vec![Span::styled(
            format!(" Run ● {waiting} waiting for you "),
            loud,
        )];
        let short = vec![Span::styled(format!(" ● {waiting} waiting "), loud)];
        let pick = if w(&long).saturating_add(KEEP) <= room {
            long
        } else {
            short
        };
        let pw = w(&pick);
        return Some((pick, pw));
    }
    let (word, style) = if run.starting && !run.running {
        ("starting", bar.fg(theme.info))
    } else if run.paused {
        ("paused", bar.fg(theme.warn).add_modifier(Modifier::BOLD))
    } else {
        ("running", bar.fg(theme.warn).add_modifier(Modifier::BOLD))
    };
    let text = bar.fg(theme.text);
    let remote = run
        .upload_disclosure
        .as_ref()
        .or(run.planned_disclosure.as_ref())
        .is_some_and(|d| d.leaves_box());
    let form = |name: bool| {
        let mut v = vec![
            Span::styled(if name { " Run " } else { " " }, text),
            Span::styled("●", bar.fg(theme.warn)),
            Span::styled(" ", text),
            Span::styled(if name { word } else { "run" }, style),
        ];
        if remote {
            v.push(Span::styled(" · ", text));
            v.push(Span::styled(
                "remote",
                bar.fg(theme.warn).add_modifier(Modifier::BOLD),
            ));
        }
        v.push(Span::styled(" ", text));
        v
    };
    [form(true), form(false)]
        .into_iter()
        .map(|s| {
            let sw = w(&s);
            (s, sw)
        })
        .find(|(_, sw)| sw.saturating_add(KEEP) <= room)
}

/// The Scry anchor chip, while anchor A is set: ` A set · <key> compare `
/// with the live key of `scry.compare`, plus ` · <key> clear` (the live
/// key of `scry.anchor`) while the anchored item is the one shown; its
/// width; and what a click does (clear there, else compare).
fn anchor_chip(state: &AppState) -> Option<(Vec<Span<'static>>, u16, Action)> {
    use crate::scry::ScryOverlayCmd;
    state.scry_anchor.as_ref()?;
    let theme = &state.theme;
    let chain = state.tool_chain();
    let labels = state.labeler();
    let key = |cmd| labels.primary_compact(&Action::ScryOverlay(cmd), &chain);
    let on_a = state.shows_scry_anchor();
    let badge = Style::default()
        .bg(theme.accent)
        .fg(theme.accent_fg)
        .add_modifier(Modifier::BOLD);
    let mut spans = vec![Span::styled(" A ".to_owned(), badge)];
    let mut rest = "set".to_owned();
    if let Some(k) = key(ScryOverlayCmd::Compare) {
        rest.push_str(&format!(" · {k} compare"));
    }
    if on_a {
        if let Some(k) = key(ScryOverlayCmd::Anchor) {
            rest.push_str(&format!(" · {k} clear"));
        }
    }
    rest.push(' ');
    spans.push(Span::styled(rest, Style::default().fg(theme.text)));
    let w = spans.iter().map(|s| width(&s.content)).sum();
    let click = Action::ScryOverlay(if on_a {
        ScryOverlayCmd::ClearAnchor
    } else {
        ScryOverlayCmd::Compare
    });
    Some((spans, w, click))
}

/// `1 send waiting` / `2 checks waiting` / `3 requests waiting` (sends and
/// checks mixed) for the pending requests in `snap`, if any.
fn waiting_words(snap: &crate::engine::apprentice::ApprenticeSnapshot) -> Option<String> {
    use hexe_core::apprentice::handoff::{HandoffKind, HandoffState};
    let pending: Vec<HandoffKind> = snap
        .handoffs
        .iter()
        .filter(|h| h.state == HandoffState::Pending)
        .map(|h| h.kind())
        .collect();
    let n = pending.len();
    if n == 0 {
        return None;
    }
    let what = if pending.iter().all(|k| *k == HandoffKind::Send) {
        "send"
    } else if pending.iter().all(|k| *k == HandoffKind::Check) {
        "check"
    } else {
        "request"
    };
    let s = if n == 1 { "" } else { "s" };
    Some(format!("{n} {what}{s} waiting"))
}

/// Most cells the lens editor segment's caveat is kept at before tool hints
/// give way (L9; the `! ` warning prefix counted).
const MIN_CAVEAT_CELLS: u16 = 40;
/// The same for a form the host asked to hold
/// ([`crate::hit::EditorSegment::hold`], QA-2908), from
/// [`HOLD_FROM_COLS`] columns up.
const HELD_CAVEAT_CELLS: u16 = 48;
/// The status line width from which a held caveat form is tried (the lens
/// shell's two-column level). A held form shows where the pinned hints
/// leave it room: the shortest one from 120 columns (QA-2908), a longer
/// one where there is more; else the bare form stays.
const HOLD_FROM_COLS: u16 = 80;

/// How far past a held form's own width the status line looks for the
/// width the editor's fitter draws it whole at (the fitter keeps a part of
/// the right-hand status beside it).
const HELD_SLACK_CELLS: u16 = 16;

/// The lens shell's editor segment (shell.md L9, L12): the focused editor's
/// status as its pane recorded it this frame, fitted by the editor's own
/// narrowing order. It gets what is left once `Tool › Pane`, the barest
/// middle segment, every tool hint, `M-M menu` and the pinned hints are
/// counted, but
/// never less than the bare caret plus the caveat's shortest form
/// (`3:14   ! Length 3≠17`, at most [`MIN_CAVEAT_CELLS`]): first its
/// detection gives way, then the rest of
/// it down to that, and only then `› Pane` and the tool hints (in
/// [`choose_layout`]); the pinned hints always keep their room. `None`
/// with no focused editor, or when not even the caret fits.
fn editor_segment(
    state: &AppState,
    hits: &HitMap,
    room: u16,
    widths: (u16, u16),
    all: &[ShownHint],
) -> Option<Line<'static>> {
    let (tool_w, pane_w) = widths;
    let seg = hits.editor_status()?;
    let bare = span_w(&build(state, Form::new(false, false, false)).0);
    let hints_w = |keep: &dyn Fn(&ShownHint) -> bool| -> u16 {
        all.iter()
            .filter(|h| keep(h))
            .enumerate()
            .map(|(n, h)| h.width().saturating_add(if n > 0 { width(SEP) } else { 0 }))
            .fold(0u16, u16::saturating_add)
    };
    // L12 (U6 review): no hint is ever drawn as a bare key, so the segment
    // fits beside the hints that never give way to it in full (the pinned
    // tail, a kept hint, the primary action), or it is not drawn.
    let pinned_w = hints_w(&|h| h.pinned || h.kept || h.primary);
    let tools_w = hints_w(&|h| h.pinned || is_tool_hint(h));
    // U5 review (L9): the segment gives way down to its shortest form before
    // any hint drops, `M-M menu` included (when that makes room for it);
    // only `^Q quit` takes leftovers.
    let menu_w = hints_w(&|h| h.pinned || is_tool_hint(h) || h.action == Action::ContextMenu);
    // The segment's spaces on either side, the hint gap and the trailing cell.
    let gaps = 1 + HINT_GAP + 1 + 1;
    let hard = room
        .saturating_sub(tool_w)
        .saturating_sub(bare)
        .saturating_sub(pinned_w)
        .saturating_sub(gaps);
    let soft = room
        .saturating_sub(pane_w)
        .saturating_sub(bare)
        .saturating_sub(tools_w)
        .saturating_sub(gaps);
    // QA-2908: from 100 columns a host's held form (the length cue that
    // names its switch) follows the forms that name it too, before the
    // bare ones; it is then the least the segment is given.
    let held = seg.hold.as_ref().filter(|_| room >= HOLD_FROM_COLS);
    let forms: Vec<String> = match held {
        Some((lead, texts)) => {
            let lead = (*lead).min(seg.caveats.len());
            let (first, rest) = seg.caveats.split_at(lead);
            first.iter().chain(texts).chain(rest).cloned().collect()
        }
        None => seg.caveats.clone(),
    };
    let mut whole = seg.status.clone();
    if let Some(c) = forms.first() {
        whole.hint = Some(c.clone());
    }
    let caret = seg.status.caret();
    let caret_w = width(&caret);
    // The mode (vim mode, `editor-vim.md` §7) is as much part of it: which
    // keys these are.
    let with_mode = seg.status.mode_and_caret(&state.theme);
    let least = u16::try_from(with_mode.width()).unwrap_or(u16::MAX);
    // What a caveat form needs beside the caret (capped so an editor's
    // long hint cannot take the line).
    let need = |c: &String, cap: u16| {
        least
            .saturating_add(3)
            .saturating_add(width(c).saturating_add(2).min(cap))
    };
    // The least the segment is given: the longest held form the pinned
    // hints and the primary action leave room for (the tool hints give way
    // to it); none fits: nothing is held and the bare form stays. The
    // fitter itself says what a form needs (it keeps more than the caret
    // beside it).
    let fits = |t: &String, w: u16| {
        let mut status = seg.status.clone();
        status.hint = Some(t.clone());
        status
            .line(w, &state.theme)
            .spans
            .iter()
            .any(|s| s.content == t.as_str())
    };
    let fit_w = |t: &String| {
        let lo = need(t, HELD_CAVEAT_CELLS);
        (lo..=lo.saturating_add(HELD_SLACK_CELLS)).find(|w| fits(t, *w))
    };
    let picked = held.and_then(|(_, texts)| {
        texts
            .iter()
            .find_map(|t| fit_w(t).filter(|w| *w <= hard).map(|w| (t, w)))
    });
    let held = picked.map(|(t, _)| t);
    // L9: at its narrowest the segment is the caret plus the caveat's
    // shortest form (whole, so `! Length 3≠17` keeps its numbers); the
    // tool hints give way before that.
    let cap = if held.is_some() {
        HELD_CAVEAT_CELLS
    } else {
        MIN_CAVEAT_CELLS
    };
    let shortest = held.or(forms.last()).or(seg.status.hint.as_ref());
    let min = match (picked, shortest) {
        (Some((_, w)), _) => w,
        (None, Some(c)) => need(c, cap),
        (None, None) => least,
    };
    // `M-M menu` is made room for only when it then fits beside the
    // segment's shortest form (else the cells would go unused).
    let with_menu = room
        .saturating_sub(pane_w)
        .saturating_sub(bare)
        .saturating_sub(menu_w)
        .saturating_sub(gaps);
    let soft = if with_menu >= min { with_menu } else { soft };
    // Advice (QA-2431: what to do about a variable left as typed) has no
    // other place: it takes the tool hints' room, never the pinned hints'.
    let give = if seg.advice { hard } else { soft.max(min) };
    let w = whole.natural_width().min(give).min(hard);
    if w < least.min(caret_w) {
        return None;
    }
    // Vim's mode before the position: it says what the next key does.
    let chip = seg.status.vim_chip(&state.theme).filter(|_| w < least);
    if let Some(chip) = chip.filter(|c| c.width() <= usize::from(w)) {
        return Some(chip);
    }
    let line = crate::tools::border::fit_status(&seg.status, &forms, w, &state.theme);
    if u16::try_from(line.width()).unwrap_or(u16::MAX) > w && whole.hint.is_none() {
        // The fitter keeps the byte counts without a caveat; the status line
        // goes down to the bare caret (L12).
        if least <= w {
            return Some(with_mode);
        }
        return Some(Line::styled(
            caret,
            Style::default().fg(state.theme.text_muted),
        ));
    }
    Some(clip_line(line, w))
}

/// The lens shell's Render-view selection segment (QA-2743): `25 ch sel`
/// in `text_muted` while a Render view holds a selection, in the editor
/// segment's place (the Render view has no editor status of its own).
fn render_selection_segment(state: &AppState, hits: &HitMap) -> Option<Line<'static>> {
    let n = hits.render_selection()?;
    Some(Line::styled(
        format!("{n} ch sel"),
        Style::default().fg(state.theme.text_muted),
    ))
}

/// `line` cut to `w` cells (the editor's fitter keeps the position even when
/// it alone overflows).
fn clip_line(line: Line<'static>, w: u16) -> Line<'static> {
    let mut left = w;
    let mut spans = Vec::with_capacity(line.spans.len());
    for sp in line.spans {
        if left == 0 {
            break;
        }
        let sw = width(&sp.content);
        if sw <= left {
            left -= sw;
            spans.push(sp);
        } else {
            spans.push(Span::styled(ellipsize(&sp.content, left), sp.style));
            break;
        }
    }
    Line::from(spans)
}

/// The lens shell's left segment (shell.md L12, no rail): for a tool with a
/// lens the context line's chip already names the lens, so the left is the
/// position (`11/20`), else the focused pane's name; `None` for a tool with
/// no lens (it keeps `Tool › Pane`), or while an overlay names itself.
pub fn lens_left(
    state: &AppState,
    line: &crate::shell::context_line::ContextLine,
) -> Option<String> {
    if state.overlay.is_some() {
        return None;
    }
    // A tool with no lens may still say where you are in full (Q3:
    // `Recast › login flow · 3 of 3` while the shown item is in a group).
    let Some(lens) = line.lens else {
        return line.position.clone();
    };
    if let Some(p) = &line.position {
        return Some(p.clone());
    }
    // A tool with no position shows its state name, never the same word as
    // the intercept state beside it (L12: Held's pane is `Intercept`, which
    // read `Intercept │ Intercept off`; Oracle's `Off`).
    let pane = pane_title(state);
    let first = pane.split_whitespace().next().unwrap_or_default();
    let clash = ["intercept", "off", "on"]
        .iter()
        .any(|w| first.eq_ignore_ascii_case(w));
    Some(if clash || pane.is_empty() {
        lens.title().to_owned()
    } else {
        pane
    })
}

/// True when the project item is wanted in a status bar `room` cells wide
/// (`projects.md` section 7): not under a toast or the project picker, not
/// beside the places on the rail (which name it; a view's page there does
/// not).
fn wants_project(state: &AppState, room: u16) -> bool {
    state.toast.is_none()
        && !matches!(state.overlay, Some(Overlay::Projects(_)))
        && (!state.rail_shown_at(room) || state.side_page().is_some())
}

/// The status line's name for an active plugin tab in a bar `room` cells
/// wide: the plugin marker (in the theme's glyphs), then `<plugin>:
/// <Title>` (the title cut to 20 cells). `None` for a built-in.
///
/// `plugin-views.md` section 2: `<plugin>: ` gives way before `› <Pane>`,
/// and the marker never does. So the name is the full one only where the
/// row keeps the pane beside it; anywhere else it is `◇ <Title>`, and the
/// ordinary rules then decide whether the pane still fits.
fn plugin_tool_name(state: &AppState, room: u16) -> Option<String> {
    let tool = state.active_tool().filter(|t| t.plugin_spec().is_some())?;
    let mark = crate::tools::plugin_tab::marker(&state.theme);
    let full = format!("{mark} {}", tool.title());
    let Some(entry) = state.tools.get(state.active) else {
        return Some(full);
    };
    let short = format!(
        "{mark} {}",
        ellipsize(
            &entry.desc.title,
            crate::tools::plugin_tab::STATUS_TITLE_CELLS
        )
    );
    let pane = format!("{PATH_SEP}{} ", pane_title(state));
    let tool_w = width(&format!(" {full} ")).min(room);
    let pane_w = tool_w.saturating_add(width(&pane)).min(room);
    let keeps_pane = state.toast.is_none()
        && choose_layout(
            state,
            room,
            tool_w,
            pane_w,
            &hints(state),
            wants_project(state, room),
        )
        .0;
    Some(if keeps_pane { full } else { short })
}

/// What the last row says while an agent has full control of this run
/// (`--fully-controlled`) on a screen `width` cells wide; `None` otherwise.
fn control_chip(state: &AppState, width: u16) -> Option<&'static str> {
    (state.watch.active() && state.watch.controlled()).then_some(if width >= WIDE {
        " Agent control on "
    } else {
        " Controlled "
    })
}

/// The screen's last row without the cells of [`draw_control`]: whatever
/// draws a status line of its own (the bar, a tutorial step, a card) draws it
/// here. The whole row while no agent has control.
pub(crate) fn row(state: &AppState, screen: Rect) -> Rect {
    let taken = control_chip(state, screen.width).map_or(0, width);
    Rect::new(
        screen.x,
        screen.bottom().saturating_sub(1),
        screen.width.saturating_sub(taken),
        screen.height.min(1),
    )
}

/// Says that an agent has control, at the end of the screen's last row. Drawn
/// after everything else, so no state of the row, overlay or notice hides it
/// (AGENT-1). Draws nothing while no agent has control.
pub(super) fn draw_control(state: &AppState, screen: Rect, buf: &mut Buffer) {
    let Some(text) = control_chip(state, screen.width) else {
        return;
    };
    let left = row(state, screen);
    let style = Style::reset()
        .fg(state.theme.warn)
        .bg(state.theme.surface)
        .add_modifier(Modifier::BOLD);
    let room = usize::from(screen.right().saturating_sub(left.right()));
    if left.height > 0 {
        buf.set_stringn(left.right(), left.y, text, room, style);
    }
}

/// The lens shell's left segment as the frame found it ([`render`]).
#[derive(Debug, Clone, Default)]
pub struct Left {
    /// Replaces `Tool › Pane` ([`lens_left`]).
    pub text: Option<String>,
    /// With a rail: the lens drawn before the position (`Traffic › 11/20`).
    pub lens: Option<&'static str>,
    /// The tool's lens: the left segment's bare form when the hints that
    /// never give way need its room (L12; else the tool's name).
    pub name: Option<&'static str>,
}

/// Draws the status bar into the one-row `area`. Under the lens shell,
/// `left.text` replaces `Tool › Pane` ([`lens_left`]).
pub fn render(state: &AppState, area: Rect, frame: &mut Frame, hits: &mut HitMap, left: Left) {
    if render_insertion_bar(state, area, frame, hits) {
        return;
    }
    if render_mode_bar(state, area, frame, hits) {
        return;
    }
    // UX-02-03 (ux-loop iter 2): under the lens shell the anchors `^G go to
    // · ^P palette · Space menu` are a fixed cluster at the right edge in
    // every non-modal state (a toast, `A set`, `‹ back`, the Apprentice
    // window, an opened exchange): the same cells whatever the left text,
    // so a habitual click never lands on another hint (it halted the
    // Apprentice). Everything else is drawn in the room to their left.
    // UX-03-01: a toast never moves an anchor; it is ellipsized to the
    // room the full cluster leaves, its link clause kept (`toast_text`).
    if let Some(cluster) = fixed_cluster(state, area.width)
        .and_then(|c| toast_cluster(state, area.width, &left, c))
        .and_then(|c| held_cluster(state, area.width, &left, c))
    {
        // QA-2757 (ST0 ruling): from 64 to 99 columns `^G go to` gives way
        // first: where the row drops one of the pane's own hints beside the
        // full cluster and its room shows more of them, the row is drawn
        // without it (`^G` stays in the Go to menu, the palette and help).
        let narrow = (CLUSTER_FULL_ROOM..GO_GIVES_WAY_BELOW).contains(&area.width);
        let go_at = cluster
            .iter()
            .position(|h| h.action == GO_HINT.action)
            .filter(|_| narrow && cluster.len() > 1);
        // QA-2761: an empty cluster (a held request's keys took its room
        // below 64 cells): the body has the row, anchors still left out.
        if cluster.is_empty() {
            render_body(state, area, frame, hits, left, Some(area.width));
            return;
        }
        let Some(at) = go_at else {
            render_cluster(state, area, frame, hits, left, cluster);
            return;
        };
        let before = hits.clone();
        let (dropped, shown) =
            render_cluster(state, area, frame, hits, left.clone(), cluster.clone());
        if !dropped {
            return;
        }
        *hits = before.clone();
        frame.render_widget(ratatui::widgets::Clear, area);
        let mut without = cluster.clone();
        without.remove(at);
        let (_, more) = render_cluster(state, area, frame, hits, left.clone(), without);
        if more > shown {
            return;
        }
        // No pane hint gained: the full cluster stays.
        *hits = before;
        frame.render_widget(ratatui::widgets::Clear, area);
        render_cluster(state, area, frame, hits, left, cluster);
        return;
    }
    render_body(state, area, frame, hits, left, None);
}

/// [`render`] with the fixed anchor `cluster` at the right edge: whether
/// the body dropped one of the pane's own hints, and how many it shows.
fn render_cluster(
    state: &AppState,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    left: Left,
    cluster: Vec<ShownHint>,
) -> (bool, usize) {
    {
        let theme = &state.theme;
        let bar = Style::default().bg(theme.surface).fg(theme.text);
        let total = row_width(&cluster);
        let gap = width(SEP);
        let right_edge = area.x.saturating_add(area.width).saturating_sub(1);
        let start = right_edge.saturating_sub(total.saturating_add(gap));
        if start > area.x {
            frame.render_widget(
                Block::default().style(bar),
                Rect::new(start, area.y, area.x + area.width - start, 1),
            );
            let (w, targets) = draw_hint_row(
                cluster,
                (right_edge, area.y),
                frame,
                (
                    theme.key_label(),
                    Style::default().fg(theme.text),
                    bar,
                    Style::default().fg(theme.border),
                ),
            );
            for (rect, action) in targets {
                hits.push(rect, HitTarget::Button(Box::new(action)));
            }
            let sep_x = right_edge.saturating_sub(w.saturating_add(gap));
            frame.render_widget(
                Paragraph::new(Span::styled(SEP, Style::default().fg(theme.border))).style(bar),
                Rect::new(sep_x, area.y, gap, 1),
            );
            // The separator's leading blank is the body's right margin.
            let body = Rect {
                width: sep_x.saturating_sub(area.x).saturating_add(1),
                ..area
            };
            return render_body(state, body, frame, hits, left, Some(area.width));
        }
    }
    render_body(state, area, frame, hits, left, None)
}

/// The fixed anchor cluster's hints (UX-02-03), or `None` where the line
/// has none (a modal, a mode bar).
fn fixed_cluster(state: &AppState, room: u16) -> Option<Vec<ShownHint>> {
    if is_modal(state) || modal_keys(state, room).is_some() {
        return None;
    }
    // A quick menu (Go to, Mode, Space) or the Go to id prompt is a menu of
    // its own keys (letters, text): its line names them, with no cluster.
    if matches!(state.overlay, Some(Overlay::Quick(_) | Overlay::GoToId(_))) {
        return None;
    }
    // Under 64 columns the Apprentice window's own keys (its way out,
    // `Esc hide = deny`) need the whole row.
    if room < CLUSTER_FULL_ROOM && matches!(state.overlay, Some(Overlay::Apprentice(_))) {
        return None;
    }
    // Under 160 columns a send waiting for the user's decision keeps its
    // keys (`y approve · n deny · Esc hide = deny`) on the row: the decision
    // outranks the anchors (fail-closed confirm queue).
    if room < 160 {
        if let Some(Overlay::Apprentice(win)) = &state.overlay {
            let deciding = win.tier3.is_none()
                && crate::apprentice::hints(&state.apprentice_snapshot, &state.apprentice, win)
                    .iter()
                    .any(|(h, _)| {
                        h.action
                            == Action::Apprentice(crate::apprentice::ApprenticeCmd::ApproveSend)
                    });
            if deciding {
                return None;
            }
        }
    }
    // A tool's own modal (Import scope rules, Rerun scan) traps the keys
    // the anchors name: its own keys only, as before.
    if tool_window(state).is_some()
        || state
            .active_tool()
            .and_then(|t| t.modal())
            .is_some_and(|m| m.modal_open())
    {
        return None;
    }
    let chain = state.chain();
    let labels = state.labeler();
    let mut out: Vec<ShownHint> = [&GO_HINT, &PALETTE_HINT, &SPACE_HINT]
        .into_iter()
        .filter_map(|h| {
            hint_key(&labels, &chain, h).map(|key| ShownHint {
                key,
                verb: lens_verb(h.verb),
                action: h.action.clone(),
                pinned: true,
                kept: false,
                primary: false,
                rank: 0,
                over_palette: false,
            })
        })
        .collect();
    // Where Space is text the hint names its alternate (`M-; menu`); it is
    // padded to the width of `Space menu` so the other anchors keep their
    // cells (the slot never shrinks).
    const MENU_PAD: [&str; 5] = ["menu", "menu ", "menu  ", "menu   ", "menu    "];
    for h in &mut out {
        if is_anchor_space(&h.action) {
            let pad = usize::from(width("Space").saturating_sub(width(&h.key)));
            if let Some(v) = MENU_PAD.get(pad) {
                h.verb = v;
            }
        }
    }
    // Below 64 cells the Space menu gives way first, `^G go to` never.
    // Below that the pane's primary action needs the room: `^P palette`
    // goes too (as it gave way before the primary action, L12).
    if room < CLUSTER_FULL_ROOM {
        out.retain(|h| !is_anchor_space(&h.action) && h.action != Action::CommandPalette);
    }
    while out.len() > 1 && row_width(&out).saturating_mul(2) > room {
        out.pop();
    }
    (!out.is_empty()).then_some(out)
}

/// QA-2737 (UX-01-06 beats UX-03-01): a toast of at most [`TOAST_MIN`]
/// cells shows whole. Where the fixed cluster leaves it too little room,
/// the cluster drops `Space menu`, then gives up its fixed place (the
/// anchors then take what the toast leaves, [`render_body`]). `None`: no
/// fixed cluster this frame.
fn toast_cluster(
    state: &AppState,
    room: u16,
    left: &Left,
    mut cluster: Vec<ShownHint>,
) -> Option<Vec<ShownHint>> {
    let Some(toast) = &state.toast else {
        return Some(cluster);
    };
    // The toast's own cells (UX-01-06 measures these), then its padding.
    let text_w = width(toast.level.glyph()).saturating_add(width(&toast.text));
    if text_w > TOAST_MIN {
        return Some(cluster);
    }
    let toast_w = text_w.saturating_add(if toast.link.is_some() { 3 } else { 1 });
    let name = left
        .name
        .or_else(|| state.active_tool().map(|t| t.title()))
        .unwrap_or("");
    // The left segment beside the toast (` HTTP history `, ` Traffic `),
    // and the body's trailing cell.
    let left_w = width(name).max(left.text.as_deref().map_or(0, width));
    // QA-2752: a running plugin command (PC3 §12.4) is state, not a hint:
    // the middle segment that carries it keeps its room beside the toast.
    let run_w = if state.plugin_command_segment().is_some() {
        span_w(&build(state, Form::new(false, false, true)).0)
    } else {
        0
    };
    let need = left_w
        .saturating_add(2)
        .saturating_add(run_w)
        .saturating_add(toast_w)
        .saturating_add(1);
    loop {
        let body = room.saturating_sub(row_width(&cluster).saturating_add(width(SEP)));
        if body >= need {
            return Some(cluster);
        }
        let space = cluster.iter().position(|h| is_anchor_space(&h.action))?;
        cluster.remove(space);
    }
}

/// QA-2750: while a request is held its way on (`^Space forward · ^D drop`)
/// is pinned: where the fixed cluster leaves the left segment, the held
/// count and those two hints too little room, the cluster drops `Space
/// menu`, then `^P palette` (both are in the Go to and palette menus);
/// below 64 cells `^G go to` too (QA-2761).
fn held_cluster(
    state: &AppState,
    room: u16,
    left: &Left,
    mut cluster: Vec<ShownHint>,
) -> Option<Vec<ShownHint>> {
    if state.toast.is_some() || state.proxy.pending == 0 {
        return Some(cluster);
    }
    let mut held: Vec<ShownHint> = hints(state)
        .into_iter()
        .filter(|h| h.kept && matches!(h.action, Action::Forward | Action::Drop))
        .collect();
    held_short_forms(&mut held, room);
    if held.is_empty() {
        return Some(cluster);
    }
    let name = left
        .name
        .or_else(|| state.active_tool().map(|t| t.title()))
        .unwrap_or("");
    // The narrowest middle the body would draw (`Intercept on · 1 pending`),
    // with its `│` separator.
    let middle_w = toast_forms(state)
        .into_iter()
        .map(|f| span_w(&build(state, f).0))
        .min()
        .unwrap_or(0)
        .saturating_add(3);
    let need = width(name)
        .saturating_add(2)
        .saturating_add(middle_w)
        .saturating_add(row_width(&held))
        .saturating_add(1 + HINT_GAP);
    loop {
        let body = room.saturating_sub(row_width(&cluster).saturating_add(width(SEP)));
        if body >= need {
            return Some(cluster);
        }
        // QA-2761: below 64 cells `^Space fwd · ^D drop` outrank `^G go to`
        // (in the Go to menu, the palette and help): the cluster is empty.
        if cluster.len() <= 1 {
            if room < CLUSTER_FULL_ROOM && room.saturating_sub(1) >= need {
                cluster.clear();
            }
            return Some(cluster);
        }
        let next = cluster
            .iter()
            .position(|h| is_anchor_space(&h.action))
            .or_else(|| {
                cluster
                    .iter()
                    .position(|h| h.action == Action::CommandPalette)
            });
        match next {
            Some(i) => {
                cluster.remove(i);
            }
            None => return Some(cluster),
        }
    }
}

/// QA-2761 (U8): below [`CLUSTER_FULL_ROOM`] columns a held request's
/// way on reads `^Space fwd · ^D drop` so both keys fit beside `^G go to`.
fn held_short_forms(hints: &mut [ShownHint], room: u16) {
    if room >= CLUSTER_FULL_ROOM {
        return;
    }
    for h in hints.iter_mut() {
        if h.kept && h.action == Action::Forward {
            h.verb = "fwd";
        }
    }
}

/// Cells the progress indicator takes at most (UX-02-03 #3).
const PROGRESS_MAX: u16 = 40;

/// Width below which the cluster drops `Space menu` (UX-02-03).
const CLUSTER_FULL_ROOM: u16 = 64;

/// Width below which `^G go to` gives way to the pane's own hints
/// (QA-2757 ruling, ST0).
const GO_GIVES_WAY_BELOW: u16 = 100;

/// True for one of the focused pane's own hints (not an anchor, `F8 mode`,
/// the view menu, `^Q quit` or `halt`).
fn is_pane_hint(h: &ShownHint) -> bool {
    is_tool_hint(h)
        && !is_anchor(&h.action)
        && h.action != MODE_HINT.action
        && h.action != VIEW_HINT.action
        && h.action != HALT_HINT.action
}

/// L12's second give-way step: the lens's name before the position
/// (`Findings › 3/5`) goes where one of the pane's first three hints would
/// drop beside it and its cells show more of them. `editor_w`: the editor
/// segment's cells beside a left segment that wide.
fn lens_name_yields(
    state: &AppState,
    room: u16,
    (lens, at): (&str, &str),
    all: &[ShownHint],
    editor_w: impl Fn(u16) -> u16,
) -> bool {
    let middle = span_w(&build(state, Form::new(false, false, false)).0);
    let shown = |left: u16| {
        let used = left.saturating_add(middle).saturating_add(editor_w(left));
        let fit = fit_hints(all.to_vec(), hint_room(room, used));
        fit.iter().filter(|h| is_pane_hint(h)).count().min(3)
    };
    let bare = width(at).saturating_add(2);
    let named = bare
        .saturating_add(width(lens))
        .saturating_add(width(PATH_SEP) + 1);
    shown(bare) > shown(named)
}

fn is_anchor_space(a: &Action) -> bool {
    *a == Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu)
}

/// True for the actions of the fixed anchor cluster.
fn is_anchor(a: &Action) -> bool {
    use crate::shell::quick_menu::ShellCmd;
    *a == Action::Shell(ShellCmd::GoMenu) || *a == Action::CommandPalette || is_anchor_space(a)
}

/// Cells a hint row takes, separators included.
fn row_width(hints: &[ShownHint]) -> u16 {
    hints
        .iter()
        .enumerate()
        .map(|(n, h)| h.width().saturating_add(if n > 0 { width(SEP) } else { 0 }))
        .fold(0u16, u16::saturating_add)
}

/// Under a modal the bar is informational only (muted, not clickable); the
/// Apprentice window, the quick menus and Messages leave it live.
fn is_modal(state: &AppState) -> bool {
    state.scry.is_some()
        || state.overlay.is_some()
            && !matches!(
                state.overlay,
                Some(
                    Overlay::Apprentice(_)
                        | Overlay::Quick(_)
                        | Overlay::GoToId(_)
                        | Overlay::Messages(_)
                )
            )
}

/// The status line left of the fixed cluster (`cluster`: the full width,
/// when the cluster is drawn), or the whole line.
fn render_body(
    state: &AppState,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    left: Left,
    cluster: Option<u16>,
) -> (bool, usize) {
    let Left {
        text: lens_left,
        lens: left_lens,
        name: lens_name,
    } = left;
    let theme = &state.theme;
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    frame.render_widget(Block::default().style(bar), area);
    let room = area.width;
    // QA-2100: under the lens shell a tool with a lens is named by its lens
    // (`Traffic › Command palette`), never by the tool beneath (`Proxy`).
    // A plugin tab's name is a runtime string led by the plugin marker
    // (`◇ <plugin>: <Title>`, hexe's own glyph), so the name borrows.
    let plugin_name = plugin_tool_name(state, room);
    fn tool_name<'a>(
        state: &'a AppState,
        lens_name: Option<&'static str>,
        plugin: Option<&'a str>,
    ) -> &'a str {
        let tool = plugin.unwrap_or_else(|| state.active_tool().map_or("", |t| t.title()));
        lens_name.unwrap_or(tool)
    }
    let tool_name = |state| tool_name(state, lens_name, plugin_name.as_deref());
    if let Some(keys) = modal_keys(state, room) {
        // Informational only (under a modal): `Tool › keys`.
        let tool = tool_name(state);
        let head = format!(" {tool} ");
        let rest = ellipsize(
            &format!("{PATH_SEP}{keys} "),
            room.saturating_sub(width(&head)),
        );
        let line = Line::from(vec![
            Span::styled(
                head,
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(rest, Style::default().fg(theme.text_muted)),
        ]);
        frame.render_widget(Paragraph::new(line).style(bar), area);
        return (false, 0);
    }
    // QA-TX9-T6: the highlighted menu row's reason, whole, where a toast
    // goes (a toast still wins).
    let reason = match (&state.overlay, &state.toast) {
        (Some(Overlay::Menu(m)), None) => m.selected_reason().map(|text| crate::toast::Toast {
            text,
            level: ToastLevel::Info,
            expires: state.now(),
            link: None,
        }),
        _ => None,
    };
    let toast = state.toast.as_ref().or(reason.as_ref());
    // Under a modal the bar is informational only: muted, not clickable.
    // The Apprentice window leaves the status line live: its hints are its
    // keys and click targets (AP2, §10).
    let modal = is_modal(state);

    let all_hints = if toast.is_none() {
        let mut all = hints(state);
        held_short_forms(&mut all, cluster.unwrap_or(room));
        if cluster.is_some() {
            // The anchors are in the fixed cluster; `F8 mode` takes the
            // room the pane's own hints leave (QA-2757).
            all.retain(|h| !is_anchor(&h.action));
            for h in &mut all {
                // The pinned tail is the cluster now: another pinned hint
                // (`Sh-F9 halt`) is kept, never above the primary action.
                if h.pinned {
                    h.pinned = false;
                    h.kept = true;
                }
                // A send waiting for a decision keeps both its keys.
                if matches!(
                    h.action,
                    Action::Apprentice(
                        crate::apprentice::ApprenticeCmd::ApproveSend
                            | crate::apprentice::ApprenticeCmd::DenySend
                    )
                ) {
                    h.kept = true;
                }
            }
        }
        all
    } else {
        Vec::new()
    };
    // Left: `Tool › Pane`, or just the tool while a toast needs the room
    // or before the first tool hint would be dropped (rule 5).
    let tool = tool_name(state);
    // The Apprentice window names itself, then the intercept state (AP2,
    // apprentice.md §13 item 2: `Apprentice │ Intercept off`, mock B).
    // A quick menu is named after the lens it opened over, like every
    // other overlay (QA-2100's rule: `Traffic › Mode`, `Traffic › Space`).
    // "Your terminal" (Q9, onboarding.md §6.3) names itself, not the tool
    // beneath it: `Terminal │ first start` at the first start (the suffix
    // is kept at every width), `Terminal` when `terminal.choose` reopened it.
    // "Your colours" names itself the same way (`Colours │ first start`).
    let terminal = match &state.overlay {
        Some(Overlay::Terminal(t)) => Some(("Terminal", t.first_start)),
        Some(Overlay::Colours(c)) => Some(("Colours", c.first_start)),
        Some(Overlay::Setup(c)) => Some(("Setup", c.first_start)),
        _ => None,
    };
    // Lens shell (shell.md L9): the focused editor's status is a segment
    // after the middle one; it takes its room before any tool hint drops.
    let editor_beside = |tool_w: u16, pane_w: u16| {
        if toast.is_some() || modal {
            return None;
        }
        editor_segment(state, hits, room, (tool_w, pane_w), &all_hints)
            .or_else(|| render_selection_segment(state, hits))
    };
    // A space on each side, like the middle segment's own padding, so the
    // hints keep their gap.
    let editor_cells = |l: &Option<Line>| l.as_ref().map_or(0, |l| span_w(&l.spans) + 2);
    // L12: with a rail, `Traffic › 11/20` (the lens in bold accent), while
    // the pane's first hints leave the name its cells.
    let lens_prefix = left_lens.filter(|lens| {
        lens_left.as_ref().is_some_and(|at| {
            !lens_name_yields(state, room, (*lens, at.as_str()), &all_hints, |left| {
                editor_cells(&editor_beside(left, left))
            })
        })
    });
    // A quick menu names itself like the window does (`Go to │ …`, mock 1).
    // A tool's self-naming modal too (`Rerun scan │ …`, mock 4).
    let own = tool_window(state).map(|(title, _)| title);
    let window = matches!(state.overlay, Some(Overlay::Apprentice(_)))
        || terminal.is_some()
        || own.is_some();
    let lens_left = lens_left.filter(|_| !window);
    let tool = match (terminal, own) {
        (Some((name, _)), _) => name,
        (None, Some(title)) => title,
        (None, None) if window => "Apprentice",
        (None, None) => tool,
    };
    // L12 (U6 review): a long left segment that leaves the hints that never
    // give way (the primary action, a kept hint, the pinned tail) no room
    // for their verbs goes bare when that gives them room: the tool's name
    // alone (`Recast › login
    // flow · 3 of 3` → `Recast`; a lens's pane name, `Site map` → `Map`),
    // before `^P palette` drops.
    let bare_name = lens_name.unwrap_or(tool);
    let bare_left = toast.is_none()
        && lens_prefix.is_none()
        && lens_left.as_ref().is_some_and(|text| {
            let mid = span_w(&build(state, Form::new(false, false, false)).0);
            let held: Vec<ShownHint> = hints(state)
                .into_iter()
                .filter(|h| h.pinned || h.kept || h.primary)
                .filter(|h| cluster.is_none() || !is_anchor(&h.action))
                .collect();
            let shown = |left: &str| {
                let used = (width(left) + 2).saturating_add(mid);
                fit_hints(held.clone(), hint_room(room, used)).len()
            };
            // Only when the bare form shows more of them: a state the left
            // names (`T1 · remote`, `Apprentice off`) is not given up for
            // nothing.
            shown(text) < held.len() && shown(bare_name) > shown(text)
        });
    let lens_left = lens_left.filter(|_| !bare_left);
    let tool = if bare_left { bare_name } else { tool };
    let first_start = terminal.is_some_and(|(_, first)| first).then(|| {
        (
            "│ first start ".to_owned(),
            Style::default().fg(theme.text_muted),
        )
    });
    let tool_part = match &lens_left {
        // Lens (L12): where you are in the lens, `11/20`.
        Some(text) if lens_prefix.is_some() => (
            format!(" {PATH_SEP}{text} "),
            Style::default().fg(theme.text),
        ),
        Some(text) => (format!(" {text} "), Style::default().fg(theme.text)),
        None => (
            format!(" {tool} "),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
    };
    let pane = pane_title(state);
    // QA-2103: a pane named like its tool (`Extensions › Extensions`) is
    // not named twice under the lens shell.
    let pane_dup = pane == tool;
    let pane_part = (
        format!("{PATH_SEP}{pane} "),
        Style::default().fg(theme.text_muted),
    );
    let toast_w = toast.map_or(0, |t| {
        width(t.level.glyph())
            .saturating_add(width(&t.text))
            .saturating_add(if t.link.is_some() { 3 } else { 1 })
    });
    let lens_part = lens_prefix.map(|l| {
        (
            format!(" {l}"),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
    });
    let tool_w = width(&tool_part.0)
        .saturating_add(lens_part.as_ref().map_or(0, |p| width(&p.0)))
        .saturating_add(first_start.as_ref().map_or(0, |(t, _)| width(t)))
        .min(room);
    let pane_w = if lens_left.is_some() || window || bare_left || pane_dup {
        tool_w
    } else {
        tool_w.saturating_add(width(&pane_part.0)).min(room)
    };
    let editor = editor_beside(tool_w, pane_w);
    let editor_w = editor_cells(&editor);
    let full_room = room;
    let room = room.saturating_sub(editor_w);
    // The project name (`projects.md` §7) goes in the status bar where the
    // tab bar has no room for it; not while the project picker is open,
    // whose border names it already (V0 review #18).
    // With the places on the rail the project is on its first row (U5, L10).
    let want_project = toast.is_none() && wants_project(state, area.width);
    let (with_pane, middle) = if toast.is_some() {
        // The chips drawn after the tool name take their room before the
        // middle segment chooses its form (QC4 review U6: the toast then
        // fits whole beside `asking for a Cast`).
        let run_w = run_chip(state, room.saturating_sub(tool_w)).map_or(0, |(_, w)| w);
        let chips = run_w
            .saturating_add(
                apprentice_chip(state, room.saturating_sub(tool_w.saturating_add(run_w)))
                    .map_or(0, |(_, w)| w),
            )
            .saturating_add(anchor_chip(state).map_or(0, |(_, w, _)| w));
        (
            false,
            choose_middle(
                state,
                room,
                tool_w.saturating_add(chips),
                toast_w,
                cluster.is_some(),
            ),
        )
    } else {
        choose_layout(state, room, tool_w, pane_w, &all_hints, want_project)
    };

    // A quick menu under the lens is `Traffic › Go to`; where only one name
    // fits it is the menu's (`Go to │ …`), never the lens alone.
    let tool_part = match &state.overlay {
        Some(Overlay::Quick(q)) if !with_pane => (format!(" {} ", q.kind.title()), tool_part.1),
        Some(Overlay::GoToId(p)) if !with_pane => (format!(" {} ", p.kind.title()), tool_part.1),
        _ => tool_part,
    };
    let mut spans: Vec<Span> = Vec::new();
    let mut used: u16 = 0;
    let mut left: Vec<(String, Style)> = lens_part.into_iter().collect();
    left.push(tool_part);
    left.extend(first_start);
    if with_pane && lens_left.is_none() && !window && !bare_left && !pane_dup {
        left.push(pane_part);
    }
    for (text, style) in left {
        let t = ellipsize(&text, room.saturating_sub(used));
        used = used.saturating_add(width(&t));
        spans.push(Span::styled(t, style));
    }

    // UX-02-03 #3: work in progress (`Recording the example session…`) is a
    // muted indicator here until it ends, never a toast over the hints.
    // UX-03-01 #3: the start-up note (`Temporary · …`) shows the same way
    // for a few seconds, out of the toast's slot: right-aligned hints keep
    // their cells when it goes.
    // A toast outranks the start-up note (it is news; the note is not).
    let note = state.progress.as_deref().or(state
        .start_note
        .as_ref()
        .filter(|_| state.toast.is_none())
        .map(|(t, _)| t.as_str()));
    if let Some(p) = note.filter(|_| !modal) {
        let t = ellipsize(
            &format!("{p} "),
            room.saturating_sub(used).min(PROGRESS_MAX),
        );
        used = used.saturating_add(width(&t));
        spans.push(Span::styled(t, theme.muted()));
    }

    // The autonomous-run chip (AT9): a run and what waits in it, wherever
    // the user is. A click opens the run panel (it never opens by itself).
    if let Some((chip_spans, chip_w)) = run_chip(state, room.saturating_sub(used)) {
        if !modal {
            let x = area.x.saturating_add(used);
            // With requests waiting the click lands on them (the Approvals
            // view); it shows them, it never answers one.
            use crate::apprentice::{ApprenticeCmd, Tier3Tab};
            let cmd = if state.tier3_snapshot.approvals.is_empty() {
                ApprenticeCmd::Tier3Show
            } else {
                ApprenticeCmd::Tier3Tab(Tier3Tab::Approvals)
            };
            hits.push(
                Rect::new(x, area.y, chip_w, 1),
                HitTarget::Button(Box::new(Action::Apprentice(cmd))),
            );
        }
        used = used.saturating_add(chip_w);
        spans.extend(chip_spans);
    }

    // The Apprentice chip (AP2, §3.4): the state and how many handoffs need
    // the user while the window is hidden. A click opens the window.
    if let Some((chip_spans, chip_w)) = apprentice_chip(state, room.saturating_sub(used)) {
        if !modal {
            let x = area.x.saturating_add(used);
            hits.push(
                Rect::new(x, area.y, chip_w, 1),
                HitTarget::Button(Box::new(Action::Apprentice(
                    crate::apprentice::ApprenticeCmd::Toggle,
                ))),
            );
        }
        used = used.saturating_add(chip_w);
        spans.extend(chip_spans);
    }

    // Scry's anchor A: while one is set, `A set · ^F12 compare` (a click
    // compares with the shown response; on A itself it clears A).
    if let Some((chip_spans, chip_w, click)) = anchor_chip(state) {
        if !modal {
            let x = area.x.saturating_add(used);
            hits.push(
                Rect::new(x, area.y, chip_w, 1),
                HitTarget::Button(Box::new(click)),
            );
        }
        used = used.saturating_add(chip_w);
        spans.extend(chip_spans);
    }

    // Middle: proxy state (see `choose_middle`); `N pending` goes to the
    // queue, the Oracle indicator shows its status.
    if let Some((m, pending_at, oast_w)) = middle {
        let middle_w = span_w(&m);
        if let Some((at, w)) = pending_at.filter(|_| !modal) {
            let x = area.x.saturating_add(used).saturating_add(at);
            hits.push(
                Rect::new(x, area.y, w, 1),
                HitTarget::Button(Box::new(Action::Intercept(InterceptCmd::ShowIntercept))),
            );
        }
        // The messages segment is the first one, after `│ `.
        let unread = [true, false]
            .into_iter()
            .filter_map(|oast| messages_segment(state, Form::new(false, false, oast)))
            .find(|(text, _)| m.get(1).is_some_and(|s| s.content == text.as_str()));
        if let Some((text, _)) = unread.filter(|_| !modal) {
            let x = area.x.saturating_add(used).saturating_add(2);
            hits.push(
                Rect::new(x, area.y, width(&text), 1),
                HitTarget::Button(Box::new(Action::Messages(
                    crate::messages::MessagesCmd::Show,
                ))),
            );
        }
        if let Some((at, w)) = not_enforced_at(&m).filter(|_| !modal) {
            let x = area.x.saturating_add(used).saturating_add(at);
            hits.push(
                Rect::new(x, area.y, w, 1),
                HitTarget::Button(Box::new(Action::Settings(
                    crate::action::SettingsCmd::GoSection(crate::config::schema::SectionId::Scope),
                ))),
            );
        }
        if let Some(w) = oast_w.filter(|_| !modal) {
            let before = middle_w.saturating_sub(w).saturating_sub(1);
            let x = area.x.saturating_add(used).saturating_add(before);
            // Goes to Oracle; inside it, shows the status.
            let action = if state.active == crate::tools::ToolId::Oast.tab() {
                Action::OastShowStatus
            } else {
                Action::Oast(crate::action::OastCmd::Show)
            };
            hits.push(
                Rect::new(x, area.y, w, 1),
                HitTarget::Button(Box::new(action)),
            );
        }
        used = used.saturating_add(middle_w);
        spans.extend(m);
    }
    // The project name (`projects.md` §7), where the tab bar has no room
    // for it: only in what the tool hints and `^P palette` leave, ahead of
    // `M-M menu` and `^Q quit`, so it never costs a tool hint.
    if let Some(line) = editor {
        spans.push(Span::raw(" "));
        used = used.saturating_add(editor_w);
        spans.extend(line.spans);
        spans.push(Span::raw(" "));
    }
    if want_project {
        if let Some(item) = project_item(state, &all_hints, room, used.saturating_sub(editor_w)) {
            let w = width(&item);
            if !modal {
                // `│ ` is not part of the target.
                let x = area.x.saturating_add(used).saturating_add(2);
                hits.push(
                    Rect::new(x, area.y, w.saturating_sub(3), 1),
                    HitTarget::Button(Box::new(Action::ProjectOpen)),
                );
            }
            used = used.saturating_add(w);
            spans.push(Span::styled(item, Style::default().fg(theme.text_muted)));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bar), area);
    let room = full_room;

    // Right: toast, or hints, right-aligned in what is left.
    let free = room.saturating_sub(used).saturating_sub(1);
    let right_edge = area.x.saturating_add(area.width).saturating_sub(1);
    if let Some(toast) = toast {
        let color = match toast.level {
            ToastLevel::Info => theme.text,
            ToastLevel::Success => theme.ok,
            ToastLevel::Warn => theme.warn,
            ToastLevel::Error => theme.danger,
        };
        // UX-01-06: under the lens the anchor hints (`^G go to · ^P palette
        // · Space menu`) stay beside a toast in the room the toast leaves:
        // the toast keeps its whole text up to TOAST_MIN cells (built-in
        // toasts fit in 48); the other hints give way to it.
        let toast_w = width(toast.level.glyph())
            .saturating_add(width(&toast.text))
            .min(TOAST_MIN);
        let anchors = if !modal && cluster.is_none() {
            fit_hints(
                anchor_hints(state),
                free.saturating_sub(toast_w).saturating_sub(width(SEP)),
            )
        } else {
            Vec::new()
        };
        let (anchors_w, targets) = draw_hint_row(
            anchors,
            (right_edge, area.y),
            frame,
            (
                theme.key_label(),
                Style::default().fg(theme.text),
                bar,
                Style::default().fg(theme.border),
            ),
        );
        for (rect, action) in targets {
            hits.push(rect, HitTarget::Button(Box::new(action)));
        }
        let gap = if anchors_w > 0 { width(SEP) } else { 0 };
        let right_edge = right_edge.saturating_sub(anchors_w.saturating_add(gap));
        let free = free.saturating_sub(anchors_w.saturating_add(gap));
        if gap > 0 {
            frame.render_widget(
                Paragraph::new(Span::styled(SEP, Style::default().fg(theme.border))).style(bar),
                Rect::new(right_edge, area.y, gap, 1),
            );
        }
        // theme.md §5: the level glyph is the non-colour signal.
        let linked = toast.link.is_some() && !modal;
        let text = toast_text(toast.level.glyph(), &toast.text, linked, free);
        let w = width(&text);
        let rect = Rect::new(right_edge.saturating_sub(w), area.y, w, 1);
        let mut style = Style::default().fg(color).add_modifier(Modifier::BOLD);
        // UX-02-03 #4: a toast that names where to go is a link there.
        if let Some(link) = toast.link.clone().filter(|_| !modal) {
            style = style.add_modifier(Modifier::UNDERLINED);
            hits.push(rect, HitTarget::Button(Box::new(link)));
        }
        frame.render_widget(Paragraph::new(Span::styled(text, style)).style(bar), rect);
        // Where the toast is, for its eye-candy effects.
        hits.note(
            crate::ui::SCREEN_NOTE,
            crate::eyecandy::TOAST_SLOT,
            crate::hit::LayoutNote::Area(rect),
        );
        return (false, 0);
    }
    let (key_style, verb_style) = if modal {
        (theme.muted(), theme.muted())
    } else {
        (theme.key_label(), Style::default().fg(theme.text))
    };
    let shown = fit_hints(all_hints.clone(), hint_room(room, used));
    let dropped = all_hints
        .iter()
        .any(|h| is_pane_hint(h) && !shown.contains(h));
    let pane_shown = shown.iter().filter(|h| is_pane_hint(h)).count();
    let border = Style::default().fg(theme.border);
    let (_, targets) = draw_hint_row(
        shown,
        (right_edge, area.y),
        frame,
        (key_style, verb_style, bar, border),
    );
    if !modal {
        for (rect, action) in targets {
            // UX-02-03 #5: `halt` is text here; the window's `[ Halt ]`
            // button is the click (a misclick here halted the Apprentice).
            if action == HALT_HINT.action {
                continue;
            }
            let aimed = state.active_tool().and_then(|t| t.aimed(&action));
            let action = aimed.unwrap_or(action);
            hits.push(rect, HitTarget::Button(Box::new(action)));
        }
    } else if matches!(
        state.overlay,
        Some(
            Overlay::EntityEdit(_)
                | Overlay::ScanParams(_)
                | Overlay::PortInUse(_)
                | Overlay::Field(_)
        )
    ) {
        // UX-03-03 #3: a dialog's way out is clickable where it is named
        // (`Esc close`), over the dialog's backdrop.
        for (rect, action) in targets {
            if action == Action::Cancel {
                hits.push_on_top(rect, HitTarget::Button(Box::new(action)));
            }
        }
    }
    (dropped, pane_shown)
}

/// UX-03-01: the toast as drawn in `free` cells: glyph, text and, for a
/// link, ` ↗` (every clickable toast looks clickable). Cut with `…`; a
/// link keeps its last clause (`· Alt+Shift+F goes there`) whole and cuts
/// the text before it.
pub(crate) fn toast_text(glyph: &str, text: &str, link: bool, free: u16) -> String {
    let mark = if link { " ↗" } else { "" };
    let full = format!("{glyph}{text}{mark}");
    if width(&full) <= free {
        return full;
    }
    if link {
        if let Some((head, clause)) = text.rsplit_once(" · ") {
            let tail = format!(" · {clause}{mark}");
            let room = free.saturating_sub(width(&tail));
            // At least a few cells of the text itself, or a plain cut.
            if room >= 6 {
                return format!("{}{tail}", ellipsize(&format!("{glyph}{head}"), room));
            }
        }
    }
    ellipsize(&full, free)
}

/// UX-03-01: the fewest cells a cut toast keeps beside the fixed anchors
/// (the middle segment gives way first).
const TOAST_FLOOR: u16 = 20;

/// Cells a toast keeps before the anchor hints get any (UX-01-06): its
/// whole text up to this, the width every built-in toast fits in.
const TOAST_MIN: u16 = 48;

/// UX-01-06: the anchor hints a toast never replaces under the lens shell,
/// `^G go to · ^P palette · Space menu` (pinned, so they drop from the
/// right when even they do not fit).
fn anchor_hints(state: &AppState) -> Vec<ShownHint> {
    let anchors = [
        Action::Shell(crate::shell::quick_menu::ShellCmd::GoMenu),
        Action::CommandPalette,
        Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu),
    ];
    hints(state)
        .into_iter()
        .filter(|h| anchors.contains(&h.action))
        .map(|h| ShownHint { pinned: true, ..h })
        .collect()
}

/// Draws a hint row right-aligned to `(right_edge, y)` in `(key, verb,
/// bar, separator)` styles; returns the cells used and each hint's rect
/// with its action (the caller records the click targets).
fn draw_hint_row(
    shown: Vec<ShownHint>,
    (right_edge, y): (u16, u16),
    frame: &mut Frame,
    (key_style, verb_style, bar, sep_style): (Style, Style, Style, Style),
) -> (u16, Vec<(Rect, Action)>) {
    let total = shown
        .iter()
        .enumerate()
        .map(|(n, h)| h.width().saturating_add(if n > 0 { width(SEP) } else { 0 }))
        .fold(0u16, u16::saturating_add);
    let mut out = Vec::new();
    let mut x = right_edge.saturating_sub(total);
    for (n, hint) in shown.into_iter().enumerate() {
        if n > 0 {
            let sep_rect = Rect::new(x, y, width(SEP), 1);
            frame.render_widget(Paragraph::new(Span::styled(SEP, sep_style)), sep_rect);
            x = x.saturating_add(width(SEP));
        }
        let w = hint.width();
        let rect = Rect::new(x, y, w, 1);
        let mut parts = vec![Span::styled(hint.key, key_style)];
        // A bare pinned hint (L12) is its key alone.
        if !hint.verb.is_empty() {
            parts.push(Span::styled(format!(" {}", hint.verb), verb_style));
        }
        frame.render_widget(Paragraph::new(Line::from(parts)).style(bar), rect);
        out.push((rect, hint.action));
        x = x.saturating_add(w);
    }
    (total, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(key: &str, verb: &'static str, pinned: bool) -> ShownHint {
        ShownHint {
            key: key.to_owned(),
            verb,
            action: Action::Help,
            pinned,
            kept: false,
            primary: false,
            rank: 0,
            over_palette: false,
        }
    }

    fn keys(v: &[ShownHint]) -> Vec<&str> {
        v.iter().map(|h| h.key.as_str()).collect()
    }

    /// R5 MUST#1: the render-cycle hint shows the non-Alt alternate after
    /// its key (`M-N/F6`), and only when it is bound here.
    #[test]
    fn a_hint_shows_its_non_alt_alternate() {
        use crate::keymap::Keymap;
        use crate::render_view::HINT_CYCLE;
        let km = Keymap::defaults().unwrap();
        let labels = Labeler::new(&km, false, crate::config::KeyLabels::Physical);
        let chain = [Context::Proxy, Context::Global];
        assert_eq!(
            hint_key(&labels, &chain, &HINT_CYCLE).as_deref(),
            Some("M-N/F6")
        );
        // A hint whose `also` is not bound shows only the primary key.
        let only = Hint::with_keys(
            Action::Render(crate::render_view::RenderCmd::Cycle),
            "renderer",
            "alt+n",
            "f24",
        );
        assert_eq!(hint_key(&labels, &chain, &only).as_deref(), Some("M-N"));
    }

    /// M6 UX must-1: while insertion mode is on, the status bar shows a
    /// persistent `INSERTION` chip and live-keyed hints (not a 3 s toast).
    #[test]
    fn insertion_mode_shows_a_persistent_chip_and_hints() {
        use crate::keymap::Keymap;
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut state = AppState::new(Keymap::defaults().unwrap());
        let msg = hexe_core::http::HttpMessage::request(
            b"GET /a?x=1 HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec(),
        );
        state.insertion =
            Some(crate::tools::insertion::InsertionView::discover(state.active, 0, &msg).unwrap());

        let mut term = Terminal::new(TestBackend::new(90, 1)).unwrap();
        let mut hits = HitMap::new();
        term.draw(|f| super::render(&state, f.area(), f, &mut hits, super::Left::default()))
            .unwrap();
        let buf = term.backend().buffer();
        let mut row = String::new();
        for x in 0..buf.area.width {
            row.push_str(buf[(x, 0)].symbol());
        }
        assert!(row.contains("INSERTION"), "{row:?}");
        assert!(row.contains("next"), "{row:?}");
        assert!(row.contains("checks"), "{row:?}");
        assert!(row.contains("leave"), "{row:?}");
        // The hints are click targets (mouse parity).
        assert!(
            hits.hit(buf.area.width - 2, 0).is_some(),
            "a hint near the right edge is clickable"
        );
    }

    /// AP2 (QA-1291): while the window is hidden the status line shows the
    /// Apprentice chip once the server ran (state, tier, handoffs that need
    /// the user), built purely from state, and a click opens the window. It is
    /// absent before the server ever ran and while the window is shown.
    #[test]
    fn apprentice_chip_shows_while_running_and_is_clickable() {
        use crate::keymap::Keymap;
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let render_row = |state: &AppState| -> (String, HitMap) {
            let mut term = Terminal::new(TestBackend::new(200, 1)).unwrap();
            let mut hits = HitMap::new();
            term.draw(|f| super::render(state, f.area(), f, &mut hits, super::Left::default()))
                .unwrap();
            let buf = term.backend().buffer();
            let mut row = String::new();
            for x in 0..buf.area.width {
                row.push_str(buf[(x, 0)].symbol());
            }
            (row, hits)
        };
        let col_of = |row: &str, s: &str| -> u16 {
            let at = row.find(s).unwrap();
            row[..at].chars().count() as u16
        };

        let mut state = AppState::new(Keymap::defaults().unwrap());
        // Never ran: no chip.
        let (row, _) = render_row(&state);
        assert!(!row.contains("Apprentice ●"), "{row:?}");

        // Running with two handoffs that need the user: the chip shows, and a
        // click opens the window.
        state.apprentice_snapshot.running = true;
        state.apprentice_snapshot.clients = 1;
        state.apprentice_snapshot.needs_me = 2;
        state.apprentice.ran = true;
        let (row, hits) = render_row(&state);
        assert!(row.contains("Apprentice ● T1 · 2 new"), "{row:?}");
        match hits.hit(col_of(&row, "Apprentice ●"), 0) {
            Some(HitTarget::Button(a)) => assert_eq!(
                **a,
                Action::Apprentice(crate::apprentice::ApprenticeCmd::Toggle)
            ),
            other => panic!("the chip is not a window-toggle click target: {other:?}"),
        }
        // `Sh-F9 halt` is pinned while it runs.
        assert!(row.contains("halt"), "{row:?}");

        // Tier 2 live is named distinctly.
        state.apprentice_snapshot.tier = hexe_core::apprentice::Tier::Send;
        let (row, _) = render_row(&state);
        assert!(row.contains("Apprentice ● T2"), "{row:?}");

        // QA-1642: as the row narrows the chip gives way, but a drawn chip
        // always names the tier; the short forms are reached.
        let mut forms = std::collections::BTreeSet::new();
        for w in 60..=200u16 {
            let mut term = Terminal::new(TestBackend::new(w, 1)).unwrap();
            let mut hits = HitMap::new();
            term.draw(|f| super::render(&state, f.area(), f, &mut hits, super::Left::default()))
                .unwrap();
            let buf = term.backend().buffer();
            let row: String = (0..w).map(|x| buf[(x, 0)].symbol()).collect();
            if row.contains('●') {
                assert!(row.contains("● T2 · 2"), "{w}: {row:?}");
                forms.insert(if row.contains("Apprentice ● T2 · 2 new") {
                    "full"
                } else if row.contains("Apprentice ● T2 · 2 ") {
                    "short"
                } else {
                    "dot"
                });
            }
        }
        assert_eq!(forms.len(), 3, "every form is reached: {forms:?}");

        // Stopped after running: `○ off`.
        state.apprentice_snapshot.running = false;
        let (row, _) = render_row(&state);
        assert!(row.contains("Apprentice ○ off · 2 new"), "{row:?}");
        assert!(!row.contains("halt"), "{row:?}");

        // Shown window: no chip (the window says it).
        state.overlay = Some(crate::app::Overlay::Apprentice(Default::default()));
        let (row, _) = render_row(&state);
        assert!(!row.contains("Apprentice ○"), "{row:?}");
    }

    #[test]
    fn fitting_drops_lowest_priority_first_and_keeps_the_pin_rightmost() {
        let all = vec![
            hint("/", "filter", false),  // 8
            hint("^R", "Recast", false), // 11
            hint("^Q", "quit", false),   // 7
            hint("^P", "palette", true), // 10
        ];
        assert_eq!(keys(&fit_hints(all.clone(), 200)), ["/", "^R", "^Q", "^P"]);
        // 10 + 3 + 8 + 3 + 11 = 35: quit is dropped.
        assert_eq!(keys(&fit_hints(all.clone(), 35)), ["/", "^R", "^P"]);
        // Priority is strict: a later, shorter hint does not jump the queue.
        assert_eq!(keys(&fit_hints(all.clone(), 30)), ["/", "^P"]);
        assert_eq!(keys(&fit_hints(all.clone(), 10)), ["^P"]);
        assert!(fit_hints(all, 3).is_empty());
    }

    /// QC3 review U1: a hint that outranks the palette takes the pinned
    /// `^P palette`'s room when both do not fit; other hints never do.
    #[test]
    fn an_over_palette_hint_takes_the_palettes_room_first() {
        let over = |key: &str, verb| ShownHint {
            over_palette: true,
            ..hint(key, verb, false)
        };
        let palette = ShownHint {
            action: Action::CommandPalette,
            ..hint("^P", "palette", true)
        };
        let all = vec![
            over("o", "outlier"),     // 9
            over("b", "vs baseline"), // 13
            hint("s", "sort", false), // 6
            palette.clone(),          // 10
        ];
        let w = width(SEP);
        // Everything fits.
        let full = 9 + 13 + 6 + 10 + 3 * w;
        assert_eq!(keys(&fit_hints(all.clone(), full)), ["o", "b", "s", "^P"]);
        // One cell short: `s sort` goes, as before.
        assert_eq!(keys(&fit_hints(all.clone(), full - 1)), ["o", "b", "^P"]);
        // Not even `b` fits beside the palette: the palette gives way.
        let tight = 9 + 13 + 6 + 2 * w;
        assert_eq!(keys(&fit_hints(all.clone(), tight)), ["o", "b", "s"]);
        // An ordinary hint never pushes the palette out.
        let plain = vec![hint("s", "sort", false), palette];
        assert_eq!(keys(&fit_hints(plain, 12)), ["^P"]);
    }

    /// U4 review: a kept hint (`v close peek`) is dropped after the other
    /// tool hints, only before the pinned ones, and keeps its place.
    #[test]
    fn a_kept_hint_outlasts_the_tool_hints_and_keeps_its_place() {
        let kept = ShownHint {
            kept: true,
            ..hint("v", "close peek", false)
        };
        let all = vec![
            hint("Enter", "open", false),
            kept,
            hint("^R", "recast", false),
            hint("^P", "palette", true),
        ];
        assert_eq!(
            keys(&fit_hints(all.clone(), 200)),
            ["Enter", "v", "^R", "^P"]
        );
        // `^P palette` (10) + `v close peek` (12) + a separator: Enter goes.
        let w = width(SEP);
        assert_eq!(keys(&fit_hints(all.clone(), 22 + w)), ["v", "^P"]);
        assert_eq!(keys(&fit_hints(all.clone(), 10)), ["^P"]);
    }

    /// L12 (U6 review): the primary action outlasts `go to`; a hint is
    /// never drawn as a bare key: before the primary action drops, `^P
    /// palette` drops whole, then `Space menu`, then a kept hint.
    #[test]
    fn the_tail_drops_whole_and_the_primary_action_drops_last() {
        let space = Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu);
        let all = vec![
            ShownHint {
                primary: true,
                ..hint("^Space", "cast", false) // 11
            },
            hint("^G", "go to", false), // 8
            ShownHint {
                kept: true,
                ..hint("Esc", "back", false) // 8
            },
            ShownHint {
                action: Action::CommandPalette,
                ..hint("^P", "palette", true) // 10
            },
            ShownHint {
                action: space,
                ..hint("Space", "menu", true) // 10
            },
        ];
        let row = |free: u16| -> Vec<String> {
            fit_hints(all.clone(), free)
                .iter()
                .map(|h| {
                    assert!(!h.verb.is_empty(), "a bare key: {h:?}");
                    format!("{} {}", h.key, h.verb)
                })
                .collect()
        };
        // 11 + 3 + 8 + 3 + 8 + 3 + 10 + 3 + 10 = 59.
        assert_eq!(
            row(59),
            [
                "^Space cast",
                "^G go to",
                "Esc back",
                "^P palette",
                "Space menu"
            ]
        );
        // `go to` goes first.
        assert_eq!(
            row(58),
            ["^Space cast", "Esc back", "^P palette", "Space menu"]
        );
        // 11 + 3 + 8 + 3 + 10 + 3 + 10 = 48; one less: the palette goes.
        assert_eq!(row(47), ["^Space cast", "Esc back", "Space menu"]);
        // 11 + 3 + 8 + 3 + 10 = 35; one less: the menu goes.
        assert_eq!(row(34), ["^Space cast", "Esc back"]);
        // 11 + 3 + 8 = 22; one less: the kept hint goes.
        assert_eq!(row(21), ["^Space cast"]);
        assert!(row(10).is_empty());
    }
}
