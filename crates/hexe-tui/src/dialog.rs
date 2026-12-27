//! Generic confirm/cancel modal dialog.
//!
//! A dialog traps every action while open. Keyboard: Enter activates the
//! selected button, Esc cancels, Tab / Shift+Tab / ←/→ move between the
//! buttons, and each dialog can name a letter for each button (`y` / `n`,
//! either case; not advertised) unless it turns
//! [`Dialog::accelerators`] off.
//!
//! A dialog that arrives on its own (not opened by the user's last key) can
//! set an input [`Dialog::grace`]: every action in that time after it is
//! shown is swallowed, so a keystroke meant for the editor underneath can
//! neither answer it nor reach the editor (`oracle.md` §12.2 R1). The
//! one exception is Cancel (Esc): the safe exit always works (QA-37). The
//! app stamps the moment with [`Dialog::shown_at`] and feeds actions through
//! [`Dialog::handle_at`]; a mouse press swallowed in the grace is dropped
//! by the app's click tracker, so its release fires nothing and the dialog
//! keeps no state about it.
//!
//! Body copy is either a list of consequences, one per line (cut with `…`
//! when too wide), or with [`Dialog::paragraphs`] set, paragraphs the
//! renderer word-wraps and left-aligns, growing the dialog instead.
//!
//! Body copy (shell spec section 8): the consequences of confirming, most
//! severe first, then one muted line naming the keys. Buttons are
//! verb-labelled, affirmative first, `Cancel` last; the affirmative one is
//! drawn in the danger colour only when something will be lost.
//! Mouse: its buttons are [`crate::hit::HitTarget::ReleaseButton`]s, so they
//! fire on release inside the button (UX spec section 6).
//!
//! Answers are routed by [`DialogId`], never by order: every dialog gets a
//! fresh id when built, the tool that asks records what confirming does
//! under that id ([`Questions`]), and the app hands the answer back with
//! the id of the dialog that was answered. A dialog the app could not show
//! is answered "cancelled" at once, so nothing waits for it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::tools::ToolId;

/// Most consequences listed before the rest are summed up as `and N more`.
const MAX_CONSEQUENCES: usize = 4;

/// What confirming a dialog does; the app interprets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Exit hexe.
    Quit,
    /// Restart hexe in another project (V0); the app holds the target.
    SwitchProject,
    /// Restart hexe in a fresh example project (Q7), the tutorial started
    /// there when `tutorial`.
    Example {
        /// Start the tutorial in it.
        tutorial: bool,
    },
    /// Discard the example project and go back (Q7).
    LeaveExample,
    /// Forget the tutorial's progress (Q8, Settings › Tutorial).
    TutorialReset,

    /// A config file did not load at start (playtest #6): confirming opens
    /// Settings › Problems, cancelling continues on the defaults.
    ConfigBroken,
    /// A notice with nothing to decide (a project database set aside,
    /// QA-2327): either button closes it.
    Notice,
    /// A tool's own confirmation; the app hands the answer back to that
    /// tool ([`crate::tools::Modal::on_dialog`]).
    Tool(ToolId),
    /// Overwrite a saved Cast with the same id (QC2); the app holds the
    /// parked form and the Cast.
    OverwriteCast,
    /// The Variables view (P0.2): confirming re-reads the variables files.
    Vars,
    /// A pipe-to-shell result (P0.4): confirming sends the output to
    /// Transmuter; the extra buttons copy it or put it in place of the
    /// selection; the app holds the output.
    Pipe,
    /// A `Transmute with recipe…` preview (TX-T9): the buttons replace the
    /// selection, copy the result, send the request to Recast or open the
    /// recipe in Transmuter; the app holds the result.
    TransmuteRecipe,
    /// A question of the Apprentice window (the Import confirm, Delete
    /// finished handoffs, AP2); the app holds what it asks
    /// ([`crate::apprentice::Ask`]).
    Apprentice,
    /// A quick scan to a target out of scope (SCOPE-MAN,
    /// [`crate::scope_gate`]): confirming runs it once; the extra button
    /// turns manual enforcement off and runs it; the app holds the scan.
    ScopeScan,
    /// A quick scan with an intrusive check (SC4 §5.3): `Run <check>
    /// (changes server state)?`, Cancel the default; confirming hands the
    /// scan to the scope gate. The app holds the scan.
    IntrusiveScan,
}

/// Identifies one dialog; its answer carries it back to the tool that
/// asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DialogId(u64);

impl DialogId {
    /// An id no other dialog of this process has.
    fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// The dialogs a tool asked for and has not had answered, each with what
/// confirming it does. Answers are matched by [`DialogId`], so a dialog
/// that opens late, out of turn or never cannot take another's answer.
#[derive(Debug, Clone)]
pub struct Questions<T> {
    open: Vec<(DialogId, T)>,
}

impl<T> Default for Questions<T> {
    fn default() -> Self {
        Self { open: Vec::new() }
    }
}

impl<T> Questions<T> {
    /// Records that `dialog` asks about `what`; call it with the dialog
    /// about to be requested.
    pub fn ask(&mut self, dialog: &Dialog, what: T) {
        self.open.push((dialog.id, what));
    }

    /// Takes what the dialog `id` asked about (`None`: not one of ours,
    /// or already answered or withdrawn).
    pub fn answer(&mut self, id: DialogId) -> Option<T> {
        let i = self.open.iter().position(|(d, _)| *d == id)?;
        Some(self.open.remove(i).1)
    }

    /// Whether any open question is about something matching `f`.
    pub fn any(&self, f: impl Fn(&T) -> bool) -> bool {
        self.open.iter().any(|(_, t)| f(t))
    }

    /// Withdraws the questions not matching `keep` (their dialogs, if
    /// answered later, do nothing).
    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        self.open.retain(|(_, t)| keep(t));
    }

    /// Withdraws every question.
    pub fn clear(&mut self) {
        self.open.clear();
    }

    /// True if no question is open.
    #[allow(dead_code)] // tests
    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}

/// One of the buttons: the two every dialog has, and its extras.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// The confirming (possibly destructive) button.
    Confirm,
    /// The cancelling button.
    Cancel,
    /// Extra button `n` ([`Dialog::extras`]), between the two.
    Extra(u8),
}

impl Button {
    /// The action its mouse target fires on release (for an extra, see
    /// [`Dialog::button_action`]: its letter).
    pub fn action(self) -> Action {
        match self {
            Button::Confirm => Action::Confirm,
            Button::Cancel | Button::Extra(_) => Action::Cancel,
        }
    }
}

/// A button besides Confirm and Cancel (L3/L5: `Choose file…`, `Edit
/// command…`). It never confirms: it closes the dialog and the tool that
/// asked takes the next step ([`Outcome::Extra`],
/// [`crate::tools::Modal::on_dialog_extra`]). Its letter answers it
/// even where letter accelerators are off, since it runs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogExtra {
    /// The button's label (`Edit command…`).
    pub label: String,
    /// The letter that presses it (`e`), lower case.
    pub key: char,
    /// A toggle row instead of a button (L11: `[ ] Use session from
    /// history`): drawn as a box above the checkbox, not in the button
    /// row or the Tab order; its letter or a click answers it like a
    /// button, and the tool shows the dialog again with the box flipped.
    pub toggle: Option<bool>,
}

/// The action an extra button's letter arrives as.
pub fn extra_key(key: char) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(key)))
}

/// An optional checkbox above a dialog's key line ("Don't ask again …").
/// Space toggles it; so does a click on it (its release fires the same
/// Space). The tool reads it with the answer
/// ([`crate::tools::Modal::on_dialog_checked`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogCheck {
    /// The label after the box.
    pub label: String,
    /// Whether it is ticked (never by default).
    pub checked: bool,
    /// Shown greyed with this reason after the label and never ticked
    /// (L11 UX review 4: `(not offered with a session)`), so the dialog
    /// keeps its shape when an option takes the offer away.
    pub disabled: Option<String>,
}

/// The action that toggles a dialog's checkbox: a bare Space.
pub fn check_toggle() -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(' ')))
}

/// How a [`Dialog::review`] dialog fits the terminal
/// ([`crate::ui::overlay::review_view`]); it routes
/// [`Dialog::handle_reviewed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewView {
    /// Shown in full; handled as a normal dialog.
    Full,
    /// Too tall to show at once: the body scrolls. `max` is the furthest
    /// scroll offset (0: nothing to scroll) and `page` the rows one
    /// PageUp/PageDown moves.
    Scroll {
        /// Furthest first-row offset.
        max: u16,
        /// Rows a page key moves.
        page: u16,
    },
    /// Too small even to scroll a usable viewport: only Esc/Cancel answers
    /// it (QA-154, fails closed).
    TooSmall,
}

/// How far a scroll action moves a review dialog's body, in rows (negative
/// up); `page` is one PageUp/PageDown and `wheel` the configured wheel step.
/// `None` for any action that does not scroll. Arrows and PageUp/PageDown
/// are unbound in a dialog's `global` chain, so they arrive as raw keys.
fn scroll_delta(action: &Action, page: u16, wheel: u16) -> Option<i32> {
    use crate::action::ScrollDir;
    let page = i32::from(page.max(1));
    let wheel = i32::from(wheel.max(1));
    match action {
        Action::ScrollUp => Some(-1),
        Action::ScrollDown => Some(1),
        Action::PageUp => Some(-page),
        Action::PageDown => Some(page),
        Action::ScrollTop => Some(i32::MIN / 2),
        Action::ScrollBottom => Some(i32::MAX / 2),
        Action::Scroll { dir, .. } => match dir {
            ScrollDir::Up => Some(-wheel),
            ScrollDir::Down => Some(wheel),
            ScrollDir::Left | ScrollDir::Right => None,
        },
        Action::Key(chord) if !(chord.mods.ctrl || chord.mods.alt || chord.mods.super_) => {
            match chord.key {
                Key::Up => Some(-1),
                Key::Down => Some(1),
                Key::PageUp => Some(-page),
                Key::PageDown => Some(page),
                Key::Home => Some(i32::MIN / 2),
                Key::End => Some(i32::MAX / 2),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Result of feeding the dialog an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Still open.
    Open,
    /// Confirmed: carry out the purpose and close.
    Confirmed(Purpose),
    /// Cancelled: close.
    Cancelled,
    /// Extra button `n` pressed: close, and the tool takes the next step.
    Extra(u8),
}

/// A modal confirm/cancel dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    /// This dialog's id (fresh per constructor call; clones share it).
    pub id: DialogId,
    /// What confirming does.
    pub purpose: Purpose,
    /// Title in the border.
    pub title: String,
    /// Consequences of confirming, one per line, most severe first.
    pub message: Vec<String>,
    /// The key line under the body (`Enter or Ctrl+Q quits · Esc stays`).
    pub keys: String,
    /// Confirm button label.
    pub confirm: String,
    /// Cancel button label.
    pub cancel: String,
    /// Letter that confirms (`y`).
    pub confirm_key: char,
    /// Letter that cancels (`n`).
    pub cancel_key: char,
    /// True if confirming loses something (drawn in the danger colour).
    pub destructive: bool,
    /// Button Enter activates.
    pub selected: Button,
    /// The action that opened the dialog; while open, it confirms (the
    /// deliberate fast path: `Del Del`). Set by [`Dialog::destructive`].
    pub trigger: Option<Box<Action>>,
    /// The live chords of [`Self::trigger`], bound as Confirm while open
    /// (the app fills them in with [`Dialog::arm`]).
    pub trigger_chords: Vec<KeyChord>,
    /// Verb and "keeps" copy of a destructive key line (`deletes`,
    /// `keeps it`), composed by [`Dialog::arm`].
    key_copy: Option<(String, String)>,
    /// Whether [`Self::confirm_key`] / [`Self::cancel_key`] answer it.
    pub accelerators: bool,
    /// Input ignored for this long after the dialog is first shown
    /// (zero: none).
    pub grace: Duration,
    /// When the grace ends, once [`Self::shown_at`] stamped it.
    grace_until: Option<Instant>,
    /// [`Self::message`] is paragraphs to word-wrap, not one line each.
    pub paragraphs: bool,
    /// Without [`Self::paragraphs`]: a [`Self::message`] line too wide for
    /// the dialog wraps instead of being cut ([`Self::wrapping`]).
    pub wrap: bool,
    /// Indices into [`Self::message`] drawn **exactly** (with
    /// `paragraphs`): through the escape model (`\xNN`, `\u{…}`) and
    /// wrapped by cells, never by words, so no character (not even a run
    /// of spaces) changes. For commands and other free text the user must
    /// see as it is (`docs/ux/jobs.md` §8 #6).
    pub exact: Vec<usize>,
    /// The index into [`Self::message`] drawn in the `warn` token (with
    /// `paragraphs`): a `! ` warning paragraph (S6's argv warning).
    pub warn: Option<u16>,
    /// A checkbox, if the dialog offers one.
    pub check: Option<Box<DialogCheck>>,
    /// A command line drawn as a code block after [`Self::message`]
    /// ([`CommandBlock`]). Only with [`Self::paragraphs`].
    pub code: Option<Box<CommandBlock>>,
    /// [`Self::message`] names live values (`{config.dir}`) the app fills
    /// in before showing it. Only for the tool's own copy, never text
    /// that could hold braces from elsewhere.
    pub fill: bool,
    /// The dialog asks the user to review something (a command, a scope
    /// verdict) before it runs. When it does not fit the terminal the body
    /// scrolls ([`Self::scroll`]) within the available rows, with the key
    /// line and the buttons always on screen (QA-500/QA-531); only when the
    /// terminal is too small even to scroll (below a usable viewport) does
    /// it refuse with `Terminal too small to review this command` and let
    /// Esc answer it (QA-154; [`crate::ui::overlay::review_view`]).
    pub review: bool,
    /// First body row shown when a [`Self::review`] dialog scrolls (0 at
    /// the top); clamped to the content by [`Self::handle_reviewed`].
    pub scroll: u16,
    /// With [`Self::review`]: a yes counts only once every body row was on
    /// screen. Until then it scrolls on to the next unread rows instead.
    pub read_all: bool,
    /// How far down from the top the body was shown without a gap: `(all
    /// rows, rows shown)`, for the layout with that many rows.
    shown_rows: (u16, u16),
    /// Buttons drawn between Confirm and Cancel ([`DialogExtra`]).
    pub extras: Vec<DialogExtra>,
    /// What the status bar says while it is open, instead of the title
    /// (its keys: `⏎ add · Esc skip`, L8 UX review 2).
    pub status: Option<String>,
    /// Sized to its content (up to 100 columns) instead of the fixed
    /// width (QA-403).
    pub fit_content: bool,
    /// Drawn with its top at a fixed row (a sixteenth of the screen down,
    /// moved up only when it would not fit) instead of centred, so a
    /// dialog shown again with a row more or less keeps its top where it
    /// was (L11 UX review 4: toggling the session).
    pub anchor_top: bool,
}

/// A dialog's code block: `$ ` prefix, continuation rows hanging 2 cells,
/// every character kept, hidden characters escaped (UX target.md §15.11
/// request 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandBlock {
    /// The text, exactly.
    pub text: String,
    /// What its first row starts with: `$ ` for a command line, empty for
    /// a config line.
    pub prompt: &'static str,
    /// Paragraphs after it.
    pub after: Vec<String>,
    /// How many of the first [`Self::after`] lines are dropped when the
    /// terminal is too small for them (a definition's `note`): they never
    /// make a review dialog unconfirmable.
    pub optional: usize,
    /// A run of HEXE's own flags drawn as one token in [`Self::text`]
    /// (`docs/ux/browser.md`, "Hexglass flags as one group").
    pub group: Option<CommandGroup>,
}

/// A group of flags inside a [`CommandBlock`]: `[<label> · N flags ▸]`
/// collapsed, `▾ <label>` then the flags expanded. Presentation only: the
/// command that runs is the whole one either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandGroup {
    /// What the flags are (`Hexglass 0.1`).
    pub label: String,
    /// The flags, exactly as they run (shell-quoted).
    pub flags: Vec<String>,
    /// Where they sit in the block's text (a byte offset before a space,
    /// or the end).
    pub at: usize,
    /// Shown as the flags themselves.
    pub expanded: bool,
}

impl CommandGroup {
    /// The token in the command line: `[Hexglass 0.1 · 3 flags ▸]`, or
    /// `▾ Hexglass 0.1` before the flags.
    pub fn token(&self) -> String {
        if self.expanded {
            format!("▾ {}", self.label)
        } else {
            format!("[{} · {} flags ▸]", self.label, self.flags.len())
        }
    }
}

/// The letter that shows or hides a dialog's group of flags (its own
/// accelerator, like an extra button's; [`Action::DialogExpandGroup`] too).
pub const GROUP_KEY: char = 'x';

impl Dialog {
    /// The quit confirmation (shell spec section 8, always shown).
    ///
    /// `held` lists what quitting throws away, most severe first
    /// (`3 intercepted requests will be dropped`); B3/B4/F4/H1/G4 fill it.
    /// Up to four are listed, then `and N more`. With nothing held the body
    /// is the single `idle` line (`The proxy on <listener> will stop`) and
    /// the button is not drawn as dangerous. `keys` is the key line under
    /// the body.
    pub fn quit(held: &[String], idle: &str, keys: String) -> Self {
        let message = if held.is_empty() {
            vec![idle.to_owned()]
        } else {
            let mut lines: Vec<String> = held.iter().take(MAX_CONSEQUENCES).cloned().collect();
            let more = held.len().saturating_sub(MAX_CONSEQUENCES);
            // Four lines, or three plus the summary: never more than four.
            if more > 0 {
                lines.truncate(MAX_CONSEQUENCES - 1);
                lines.push(format!("and {} more", more + 1));
            }
            lines
        };
        Self {
            id: DialogId::fresh(),
            purpose: Purpose::Quit,
            title: "Quit hexe?".to_owned(),
            message,
            keys,
            confirm: "Quit".to_owned(),
            cancel: "Cancel".to_owned(),
            confirm_key: 'y',
            cancel_key: 'n',
            destructive: !held.is_empty(),
            selected: Button::Confirm,
            trigger: None,
            trigger_chords: Vec::new(),
            key_copy: None,
            accelerators: true,
            grace: Duration::ZERO,
            grace_until: None,
            paragraphs: false,
            wrap: false,
            exact: Vec::new(),
            warn: None,
            check: None,
            code: None,
            fill: false,
            review: false,
            scroll: 0,
            read_all: false,
            shown_rows: (0, 0),
            extras: Vec::new(),
            status: None,
            fit_content: false,
            anchor_top: false,
        }
    }

    /// A destructive tool confirmation (shell spec section 8): `Cancel` is
    /// the default button, because these dialogs open over text-entry
    /// panes where Enter is the likeliest next key. The fast path is the
    /// `trigger` action again (its chords once [`Dialog::arm`]ed) or `y`.
    /// The key line reads `<trigger> or Y <verb> · Esc <keeps>`
    /// (`Del or Y deletes · Esc keeps it`), or `Y <verb> · Esc <keeps>`
    /// while no chord is bound.
    pub fn destructive(
        tool: ToolId,
        title: impl Into<String>,
        message: Vec<String>,
        (verb, keeps): (&str, &str),
        confirm: impl Into<String>,
        trigger: Action,
    ) -> Self {
        let mut d = Self::confirm(tool, title, message, String::new(), confirm, true);
        d.selected = Button::Cancel;
        d.trigger = Some(Box::new(trigger));
        d.key_copy = Some((verb.to_owned(), keeps.to_owned()));
        d.arm(Vec::new(), None);
        d
    }

    /// Binds the trigger's live `chords` as Confirm and names `label` (the
    /// first one, full form) in the key line. The app calls this when it
    /// opens the dialog, with the chords of the chain that asked.
    pub fn arm(&mut self, chords: Vec<KeyChord>, label: Option<String>) {
        self.trigger_chords = chords;
        debug_assert!(
            self.extras_clash().is_none(),
            "extra button letter {:?} clashes with y/n or the trigger",
            self.extras_clash()
        );
        if let Some((verb, keeps)) = &self.key_copy {
            self.keys = match (self.selected, label) {
                (Button::Cancel | Button::Extra(_), Some(l)) => {
                    format!("{l} or Y {verb} · Esc {keeps}")
                }
                (Button::Cancel | Button::Extra(_), None) => format!("Y {verb} · Esc {keeps}"),
                // A bare letter reads like the `Y` accelerator: `A`.
                (Button::Confirm, Some(l)) => {
                    let l = if l.chars().count() == 1 {
                        l.to_uppercase()
                    } else {
                        l
                    };
                    format!("Enter or {l} {verb} · Esc {keeps}")
                }
                (Button::Confirm, None) => format!("Enter or Y {verb} · Esc {keeps}"),
            };
        }
    }

    /// A non-destructive tool confirmation for a reversible step that
    /// changes what a whole feature means (`interaction.md` §3 rule 8, the
    /// first scope include): the affirmative button is the default, drawn
    /// in the accent style. Enter, the `trigger` action again (its chords
    /// once [`Dialog::arm`]ed) or `y` confirm. The key line reads
    /// `Enter or <trigger> <verb> · Esc <keeps>` (`Enter or A adds it ·
    /// Esc cancels`), or `Enter or Y …` while no chord is bound.
    pub fn affirm(
        tool: ToolId,
        title: impl Into<String>,
        message: Vec<String>,
        (verb, keeps): (&str, &str),
        confirm: impl Into<String>,
        trigger: Action,
    ) -> Self {
        let mut d = Self::confirm(tool, title, message, String::new(), confirm, false);
        d.trigger = Some(Box::new(trigger));
        d.key_copy = Some((verb.to_owned(), keeps.to_owned()));
        d.arm(Vec::new(), None);
        d
    }

    /// A tool's confirmation: `message` lines (consequences), the key line,
    /// and a verb-labelled confirm button (`Delete`). `destructive` draws
    /// the confirm button in the danger colour.
    pub fn confirm(
        tool: ToolId,
        title: impl Into<String>,
        message: Vec<String>,
        keys: String,
        confirm: impl Into<String>,
        destructive: bool,
    ) -> Self {
        Self {
            id: DialogId::fresh(),
            purpose: Purpose::Tool(tool),
            title: title.into(),
            message: message.into_iter().take(MAX_CONSEQUENCES).collect(),
            keys,
            confirm: confirm.into(),
            cancel: "Cancel".to_owned(),
            confirm_key: 'y',
            cancel_key: 'n',
            destructive,
            selected: Button::Confirm,
            trigger: None,
            trigger_chords: Vec::new(),
            key_copy: None,
            accelerators: true,
            grace: Duration::ZERO,
            grace_until: None,
            paragraphs: false,
            wrap: false,
            exact: Vec::new(),
            warn: None,
            check: None,
            code: None,
            fill: false,
            review: false,
            scroll: 0,
            read_all: false,
            shown_rows: (0, 0),
            extras: Vec::new(),
            status: None,
            fit_content: false,
            anchor_top: false,
        }
    }

    /// An extra button's letter that is `y`, `n` or the letter of a
    /// trigger chord (L3/L5 review should-fix 8: it would answer the
    /// dialog by surprise). `None` when there is none.
    pub fn extras_clash(&self) -> Option<char> {
        self.extras.iter().map(|e| e.key).find(|k| {
            matches!(k, 'y' | 'n')
                || self
                    .trigger_chords
                    .iter()
                    .any(|c| matches!(c.key, Key::Char(t) if t.eq_ignore_ascii_case(k)))
        })
    }

    /// Presses Confirm with `key` instead of `y` (`r` for Import again).
    pub fn with_confirm_key(mut self, key: char) -> Self {
        self.confirm_key = key.to_ascii_lowercase();
        self
    }

    /// What the status bar says while the dialog is open (its keys, e.g.
    /// `⏎ add · Esc skip`) instead of the dialog's title.
    pub fn with_status(mut self, status: impl Into<String>) -> Self {
        self.status = Some(status.into());
        self
    }

    /// Sizes the dialog to its content, up to 100 columns (QA-403).
    pub fn sized_to_content(mut self) -> Self {
        self.fit_content = true;
        self
    }

    /// Wraps a message line too wide for the dialog instead of cutting it:
    /// for a line that names where traffic goes.
    pub fn wrapping(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// Names the cancel button `label` (`Skip`) instead of `Cancel`.
    pub fn with_cancel(mut self, label: impl Into<String>) -> Self {
        self.cancel = label.into();
        self
    }

    /// Adds an extra button `label` pressed by `key` (see [`DialogExtra`]).
    pub fn with_extra(mut self, label: impl Into<String>, key: char) -> Self {
        debug_assert!(
            !matches!(key.to_ascii_lowercase(), 'y' | 'n'),
            "an extra button's letter is never y or n"
        );
        self.extras.push(DialogExtra {
            label: label.into(),
            key: key.to_ascii_lowercase(),
            toggle: None,
        });
        self
    }

    /// Adds a toggle row `label` (ticked: `on`) pressed by `key` (see
    /// [`DialogExtra::toggle`]).
    pub fn with_toggle(mut self, label: impl Into<String>, key: char, on: bool) -> Self {
        self = self.with_extra(label, key);
        if let Some(e) = self.extras.last_mut() {
            e.toggle = Some(on);
        }
        self
    }

    /// The toggle rows (`[x] label · S`) with their extra index, in order.
    #[cfg_attr(not(test), allow(dead_code))] // tests read the rows
    pub fn toggles(&self) -> Vec<(u8, String)> {
        self.extras
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let on = e.toggle?;
                let n = u8::try_from(i).ok()?;
                let mark = if on { "[x]" } else { "[ ]" };
                Some((
                    n,
                    format!("{mark} {} · {}", e.label, e.key.to_ascii_uppercase()),
                ))
            })
            .collect()
    }

    /// The buttons in drawing order: Confirm, the extras, Cancel.
    pub fn buttons(&self) -> Vec<(Button, &str)> {
        let mut out = vec![(Button::Confirm, self.confirm.as_str())];
        for (i, e) in self.extras.iter().enumerate() {
            if e.toggle.is_some() {
                continue;
            }
            if let Ok(n) = u8::try_from(i) {
                out.push((Button::Extra(n), e.label.as_str()));
            }
        }
        out.push((Button::Cancel, self.cancel.as_str()));
        out
    }

    /// The action a release on `button` fires (an extra's letter).
    pub fn button_action(&self, button: Button) -> Action {
        match button {
            Button::Extra(n) => self
                .extras
                .get(usize::from(n))
                .map_or(Action::Cancel, |e| extra_key(e.key)),
            b => b.action(),
        }
    }

    /// The next (or previous) button for Tab and the arrows.
    fn step(&self, forward: bool) -> Button {
        let order: Vec<Button> = self.buttons().into_iter().map(|(b, _)| b).collect();
        let at = order.iter().position(|b| *b == self.selected).unwrap_or(0);
        let n = order.len().max(1);
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        order.get(next).copied().unwrap_or(Button::Cancel)
    }

    /// Adds an unticked checkbox labelled `label`.
    pub fn with_check(mut self, label: impl Into<String>) -> Self {
        self.check = Some(Box::new(DialogCheck {
            label: label.into(),
            checked: false,
            disabled: None,
        }));
        self
    }

    /// Adds a greyed checkbox labelled `label` that says `(why)` after it
    /// and cannot be ticked (see [`DialogCheck::disabled`]).
    pub fn with_check_disabled(mut self, label: impl Into<String>, why: impl Into<String>) -> Self {
        self.check = Some(Box::new(DialogCheck {
            label: label.into(),
            checked: false,
            disabled: Some(why.into()),
        }));
        self
    }

    /// Adds a command block ([`Self::code`], `$ ` prompt) and the
    /// paragraphs after it.
    pub fn with_command(mut self, command: impl Into<String>, after: Vec<String>) -> Self {
        self.code = Some(Box::new(CommandBlock {
            text: command.into(),
            prompt: "$ ",
            after,
            optional: 0,
            group: None,
        }));
        self.paragraphs = true;
        self
    }

    /// A command block whose `grouped` flags draw as one expandable token
    /// (`docs/ux/browser.md`, "Hexglass flags as one group"); the key line
    /// gains ` · x flags`.
    pub fn with_grouped_command(mut self, grouped: &hexe_core::browser::args::GroupedArgv) -> Self {
        self = self.with_command(grouped.text.clone(), Vec::new());
        if let (Some(code), Some(g)) = (self.code.as_mut(), grouped.group.as_ref()) {
            code.group = Some(CommandGroup {
                label: g.label.clone(),
                flags: g.flags.clone(),
                at: g.at.min(grouped.text.len()),
                expanded: false,
            });
            self.keys = format!("{} · {GROUP_KEY} flags", self.keys);
        }
        self
    }

    /// Whether the command block's group is shown expanded (`None`: no group).
    pub fn group_expanded(&self) -> Option<bool> {
        self.code
            .as_deref()
            .and_then(|c| c.group.as_ref())
            .map(|g| g.expanded)
    }

    /// Shows or hides the group's flags; true if there is a group.
    fn toggle_group(&mut self) -> bool {
        match self.code.as_deref_mut().and_then(|c| c.group.as_mut()) {
            Some(g) => {
                g.expanded = !g.expanded;
                true
            }
            None => false,
        }
    }

    /// The code block's text, if any.
    #[cfg_attr(not(test), allow(dead_code))] // tests read the block
    pub fn command(&self) -> Option<&str> {
        self.code.as_deref().map(|c| c.text.as_str())
    }

    /// Whether the checkbox is there and ticked.
    pub fn checked(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|c| c.checked && c.disabled.is_none())
    }

    /// Records that the dialog is shown at `now`; the first call starts
    /// the [`Self::grace`] (later calls, e.g. after a redraw, do not move it).
    pub fn shown_at(&mut self, now: Instant) {
        if self.grace_until.is_none() {
            self.grace_until = Some(now + self.grace);
        }
    }

    /// True while the input grace runs at `now`.
    pub fn in_grace(&self, now: Instant) -> bool {
        self.grace_until.is_some_and(|until| now < until)
    }

    /// [`Self::handle`] for an action arriving at `now`: inside the grace
    /// every action but Cancel is swallowed (not queued), and nothing is
    /// remembered about it. Cancel always cancels (QA-37). The caller
    /// drops a mouse press swallowed here, so its release never arrives.
    pub fn handle_at(&mut self, action: &Action, now: Instant) -> Outcome {
        if self.in_grace(now) && *action != Action::Cancel {
            return Outcome::Open;
        }
        self.handle(action)
    }

    /// [`Self::handle_at`] for a [`Self::review`] dialog, routed by how it
    /// fits the terminal ([`crate::ui::overlay::review_view`]):
    ///
    /// - [`ReviewView::Full`]: handled as normal.
    /// - [`ReviewView::Scroll`]: the command/body is shown in a scrollable
    ///   viewport, so up/down/page/wheel scroll it (`scroll_lines` is the
    ///   wheel step) and every other key — Enter to run, `S` to toggle the
    ///   session (QA-500), Esc to cancel — works as usual. The user reviews
    ///   the whole command by scrolling, so confirming is allowed.
    /// - [`ReviewView::TooSmall`]: below a usable viewport the dialog only
    ///   cancels (Esc, or the Cancel button); nothing confirms it, not even
    ///   inside the grace (QA-154, fails closed).
    pub fn handle_reviewed(
        &mut self,
        action: &Action,
        now: Instant,
        view: ReviewView,
        scroll_lines: u16,
    ) -> Outcome {
        if self.review {
            match view {
                ReviewView::TooSmall => {
                    return if *action == Action::Cancel {
                        Outcome::Cancelled
                    } else {
                        Outcome::Open
                    };
                }
                ReviewView::Scroll { max, page } => {
                    self.scroll = self.scroll.min(max);
                    self.note_shown(max, page);
                    // A3: the body's scroll bar was dragged or paged.
                    if let Action::ScrollTo { offset, .. } = action {
                        self.scroll = u16::try_from(*offset).unwrap_or(u16::MAX).min(max);
                        self.note_shown(max, page);
                        return Outcome::Open;
                    }
                    if let Some(delta) = scroll_delta(action, page, scroll_lines) {
                        let at = i32::from(self.scroll).saturating_add(delta);
                        self.scroll = u16::try_from(at.clamp(0, i32::from(max))).unwrap_or(0);
                        self.note_shown(max, page);
                        return Outcome::Open;
                    }
                    let outcome = self.handle_at(action, now);
                    if matches!(outcome, Outcome::Confirmed(_)) && self.unread(max, page) {
                        // On to the first row not shown yet, below the last
                        // one that was.
                        self.scroll = self.shown_rows.1.saturating_sub(1).min(max);
                        self.note_shown(max, page);
                        return Outcome::Open;
                    }
                    return outcome;
                }
                ReviewView::Full => {}
            }
        }
        self.handle_at(action, now)
    }

    /// Counts the rows on screen now as shown, when no unread row lies above
    /// them. A layout with another number of rows starts over.
    fn note_shown(&mut self, max: u16, page: u16) {
        let viewport = page.saturating_add(1);
        let all = max.saturating_add(viewport);
        let shown = if self.shown_rows.0 == all {
            self.shown_rows.1
        } else {
            0
        };
        let shown = if self.scroll <= shown {
            shown.max(self.scroll.saturating_add(viewport))
        } else {
            shown
        };
        self.shown_rows = (all, shown);
    }

    /// Whether a [`Self::read_all`] dialog scrolled as in
    /// [`ReviewView::Scroll`] still has rows that were never on screen.
    pub fn unread(&self, max: u16, page: u16) -> bool {
        let all = max.saturating_add(page).saturating_add(1);
        self.read_all && max > 0 && (self.shown_rows.0 != all || self.shown_rows.1 < all)
    }

    /// Handles an action while open; everything else is swallowed.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        if self.trigger.as_deref() == Some(action) {
            return self.activate(Button::Confirm);
        }
        if let Action::Key(chord) = action {
            if self.trigger_chords.contains(chord) {
                return self.activate(Button::Confirm);
            }
        }
        if let Some(check) = self.check.as_mut() {
            if *action == check_toggle() {
                if check.disabled.is_none() {
                    check.checked = !check.checked;
                }
                return Outcome::Open;
            }
        }
        // The group of flags: its own action, its letter, or a click on the
        // token (whose release fires the action).
        let group_key = matches!(action, Action::Key(c)
            if c.mods == Mods::NONE && c.key == Key::Char(GROUP_KEY));
        if (*action == Action::DialogExpandGroup || group_key) && self.toggle_group() {
            return Outcome::Open;
        }
        match action {
            Action::Confirm => self.activate(self.selected),
            Action::Cancel => Outcome::Cancelled,
            // Ctrl+Q twice quits.
            Action::Quit if self.purpose == Purpose::Quit => Outcome::Confirmed(self.purpose),
            Action::FocusNext | Action::FocusPrev => {
                self.selected = self.step(*action == Action::FocusNext);
                Outcome::Open
            }
            Action::Key(chord) => {
                let plain = !(chord.mods.ctrl || chord.mods.alt || chord.mods.super_);
                if let Key::Char(c) = chord.key {
                    let hit = self
                        .extras
                        .iter()
                        .position(|e| plain && c.eq_ignore_ascii_case(&e.key));
                    if let Some(n) = hit.and_then(|i| u8::try_from(i).ok()) {
                        return Outcome::Extra(n);
                    }
                }
                match chord.key {
                    Key::Left | Key::Right if chord.mods == Mods::NONE => {
                        self.selected = self.step(chord.key == Key::Right);
                        Outcome::Open
                    }
                    Key::Char(c)
                        if plain
                            && self.accelerators
                            && c.eq_ignore_ascii_case(&self.confirm_key) =>
                    {
                        self.activate(Button::Confirm)
                    }
                    Key::Char(c)
                        if plain
                            && self.accelerators
                            && c.eq_ignore_ascii_case(&self.cancel_key) =>
                    {
                        self.activate(Button::Cancel)
                    }
                    _ => Outcome::Open,
                }
            }
            // Press on a button selects it (the release fires it).
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if let Some(HitTarget::ReleaseButton(a)) = &at.target {
                    match **a {
                        Action::Confirm => self.selected = Button::Confirm,
                        Action::Cancel => self.selected = Button::Cancel,
                        ref other => {
                            let extra = self.buttons().into_iter().map(|(b, _)| b).find(|b| {
                                matches!(b, Button::Extra(_)) && self.button_action(*b) == *other
                            });
                            if let Some(b) = extra {
                                self.selected = b;
                            }
                        }
                    }
                }
                Outcome::Open
            }
            _ => Outcome::Open,
        }
    }

    fn activate(&self, button: Button) -> Outcome {
        match button {
            Button::Confirm => Outcome::Confirmed(self.purpose),
            Button::Cancel => Outcome::Cancelled,
            Button::Extra(n) => Outcome::Extra(n),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::MouseAt;
    use crate::tools::proxy::actions::HistoryAction;

    /// Shell spec section 8 (B7 fix round): a destructive dialog defaults
    /// to Cancel; its trigger (action or armed chord) and `y` confirm.
    #[test]
    fn destructive_dialogs_default_to_cancel_and_the_trigger_confirms() {
        let delete = Action::History(HistoryAction::Delete);
        let mut d = Dialog::destructive(
            ToolId::Proxy,
            "Delete history item?",
            vec!["#3 GET /".into()],
            ("deletes", "keeps it"),
            "Delete",
            delete.clone(),
        );
        assert!(d.destructive);
        assert_eq!(d.selected, Button::Cancel);
        assert_eq!(d.keys, "Y deletes · Esc keeps it");
        assert_eq!(
            d.handle(&Action::Confirm),
            Outcome::Cancelled,
            "Enter keeps"
        );
        assert_eq!(
            d.handle(&delete),
            Outcome::Confirmed(Purpose::Tool(ToolId::Proxy))
        );
        let del = KeyChord::new(Mods::NONE, Key::Delete);
        assert_eq!(d.handle(&key(Key::Delete)), Outcome::Open, "not armed");
        d.arm(vec![del], Some("Del".into()));
        assert_eq!(d.keys, "Del or Y deletes · Esc keeps it");
        assert_eq!(
            d.handle(&key(Key::Delete)),
            Outcome::Confirmed(Purpose::Tool(ToolId::Proxy))
        );
        assert_eq!(
            d.handle(&key(Key::Char('y'))),
            Outcome::Confirmed(Purpose::Tool(ToolId::Proxy))
        );
        d.handle(&Action::FocusNext);
        assert_eq!(
            d.handle(&Action::Confirm),
            Outcome::Confirmed(Purpose::Tool(ToolId::Proxy))
        );
        // Arming a non-destructive dialog leaves its own key line alone.
        let mut q = quit();
        q.arm(Vec::new(), Some("Ctrl+Q".into()));
        assert_eq!(q.keys, "Enter or Ctrl+Q quits · Esc stays");
    }

    fn key(c: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, c))
    }

    fn quit() -> Dialog {
        Dialog::quit(
            &[],
            "The proxy on 127.0.0.1:8080 will stop",
            "Enter or Ctrl+Q quits · Esc stays".into(),
        )
    }

    #[test]
    fn quit_copy_lists_consequences_and_is_dangerous_only_when_something_is_held() {
        let d = quit();
        assert_eq!(d.message, ["The proxy on 127.0.0.1:8080 will stop"]);
        assert!(!d.destructive);
        assert_eq!(d.keys, "Enter or Ctrl+Q quits · Esc stays");
        assert_eq!((d.confirm.as_str(), d.cancel.as_str()), ("Quit", "Cancel"));
        assert_eq!(d.selected, Button::Confirm);

        let held = |n: usize| -> Vec<String> { (1..=n).map(|i| format!("thing {i}")).collect() };
        let d = Dialog::quit(&held(1), "x", String::new());
        assert_eq!(d.message, ["thing 1"]);
        assert!(d.destructive);
        let d = Dialog::quit(&held(4), "x", String::new());
        assert_eq!(d.message.len(), 4);
        assert_eq!(d.message[3], "thing 4");
        let d = Dialog::quit(&held(9), "x", String::new());
        assert_eq!(d.message, ["thing 1", "thing 2", "thing 3", "and 6 more"]);
    }

    #[test]
    fn enter_activates_the_selected_button() {
        let mut d = quit();
        assert_eq!(
            d.handle(&Action::Confirm),
            Outcome::Confirmed(Purpose::Quit)
        );
        d.handle(&Action::FocusNext);
        assert_eq!(d.selected, Button::Cancel);
        assert_eq!(d.handle(&Action::Confirm), Outcome::Cancelled);
        d.handle(&Action::FocusPrev);
        assert_eq!(d.selected, Button::Confirm);
        d.handle(&key(Key::Right));
        assert_eq!(d.selected, Button::Cancel);
        d.handle(&key(Key::Left));
        assert_eq!(d.selected, Button::Confirm);
    }

    #[test]
    fn letters_esc_and_second_quit() {
        let mut d = quit();
        d.selected = Button::Cancel;
        assert_eq!(
            d.handle(&key(Key::Char('y'))),
            Outcome::Confirmed(Purpose::Quit)
        );
        assert_eq!(d.handle(&key(Key::Char('n'))), Outcome::Cancelled);
        // Either case, with or without shift.
        let shifted = |c| {
            Action::Key(KeyChord::new(
                Mods {
                    shift: true,
                    ..Mods::NONE
                },
                Key::Char(c),
            ))
        };
        assert_eq!(d.handle(&shifted('Y')), Outcome::Confirmed(Purpose::Quit));
        assert_eq!(
            d.handle(&key(Key::Char('Y'))),
            Outcome::Confirmed(Purpose::Quit)
        );
        assert_eq!(d.handle(&shifted('N')), Outcome::Cancelled);
        assert_eq!(d.handle(&key(Key::Char('N'))), Outcome::Cancelled);
        assert_eq!(d.handle(&Action::Cancel), Outcome::Cancelled);
        assert_eq!(d.handle(&Action::Quit), Outcome::Confirmed(Purpose::Quit));
        // Modified letters and unrelated actions do nothing.
        let alt_y = Action::Key(KeyChord::new(
            Mods {
                alt: true,
                ..Mods::NONE
            },
            Key::Char('y'),
        ));
        assert_eq!(d.handle(&alt_y), Outcome::Open);
        assert_eq!(d.handle(&key(Key::Char('q'))), Outcome::Open);
        assert_eq!(d.handle(&Action::SendToRecast), Outcome::Open);
        assert_eq!(d.handle(&Action::TabNext), Outcome::Open);
    }

    /// `oracle.md` §12.2 R1: with accelerators off, letters do
    /// nothing; inside the grace everything but Cancel is swallowed, and a
    /// press then leaves no state behind (QA-37).
    #[test]
    fn grace_and_no_accelerators() {
        let mut d = quit();
        d.accelerators = false;
        d.grace = Duration::from_secs(1);
        let t0 = Instant::now();
        d.shown_at(t0);
        d.shown_at(t0 + Duration::from_millis(900)); // a redraw: not moved
        let early = t0 + Duration::from_millis(999);
        let late = t0 + Duration::from_secs(1);
        assert!(d.in_grace(early) && !d.in_grace(late));
        assert_eq!(d.handle_at(&Action::Confirm, early), Outcome::Open);
        assert_eq!(d.handle_at(&Action::Quit, early), Outcome::Open);
        assert_eq!(d.handle_at(&Action::FocusNext, early), Outcome::Open);
        assert_eq!(d.selected, Button::Confirm, "swallowed, not applied");
        for c in ['y', 'Y', 'n', 'N'] {
            assert_eq!(d.handle_at(&key(Key::Char(c)), late), Outcome::Open);
        }
        // A press in the grace on a button selects nothing and latches
        // nothing: Esc after the grace cancels at once (QA-37).
        let press = |a: Action| {
            Action::Click(MouseAt {
                column: 0,
                row: 0,
                target: Some(HitTarget::ReleaseButton(Box::new(a))),
                mods: Mods::NONE,
            })
        };
        let mut s = d.clone();
        s.selected = Button::Cancel;
        assert_eq!(s.handle_at(&press(Action::Confirm), early), Outcome::Open);
        assert_eq!(
            s.selected,
            Button::Cancel,
            "a press in the grace selects nothing"
        );
        let unchanged = s.clone();
        assert_eq!(s.handle_at(&press(Action::Cancel), early), Outcome::Open);
        assert_eq!(s, unchanged, "no state kept");
        assert_eq!(s.handle_at(&Action::Cancel, late), Outcome::Cancelled);
        // Cancel (Esc) cancels inside the grace too.
        assert_eq!(d.clone().handle_at(&Action::Cancel, t0), Outcome::Cancelled);
        assert_eq!(
            d.clone().handle_at(&Action::Cancel, early),
            Outcome::Cancelled
        );
        // After the grace it answers as usual.
        assert_eq!(
            d.handle_at(&Action::Confirm, late),
            Outcome::Confirmed(Purpose::Quit)
        );
        // No grace: nothing is swallowed even before shown_at.
        let mut q = quit();
        assert_eq!(
            q.handle_at(&Action::Confirm, t0),
            Outcome::Confirmed(Purpose::Quit)
        );
    }

    /// F4 review: answers are matched by dialog id, in any order, once.
    #[test]
    fn questions_are_answered_by_id_not_order() {
        let a = quit();
        let b = quit();
        assert_ne!(a.id, b.id, "every dialog gets its own id");
        assert_eq!(a.clone().id, a.id);
        let mut q = Questions::default();
        q.ask(&a, "a");
        q.ask(&b, "b");
        assert!(q.any(|w| *w == "a"));
        assert_eq!(q.answer(b.id), Some("b"), "out of order");
        assert_eq!(q.answer(b.id), None, "once");
        q.retain(|w| *w != "a");
        assert_eq!(q.answer(a.id), None, "withdrawn");
        assert!(q.is_empty());
        q.ask(&a, "again");
        q.clear();
        assert!(q.is_empty());
    }

    #[test]
    fn pressing_a_button_selects_it() {
        let mut d = quit();
        let press = |a: Action| {
            Action::Click(MouseAt {
                column: 0,
                row: 0,
                target: Some(HitTarget::ReleaseButton(Box::new(a))),
                mods: Mods::NONE,
            })
        };
        assert_eq!(d.handle(&press(Action::Cancel)), Outcome::Open);
        assert_eq!(d.selected, Button::Cancel);
        assert_eq!(d.handle(&press(Action::Confirm)), Outcome::Open);
        assert_eq!(d.selected, Button::Confirm);
    }

    /// Review should-fix 8: an extra's letter clashing with the trigger's
    /// chord is caught.
    #[test]
    fn extra_letters_never_clash_with_y_n_or_the_trigger() {
        let d = Dialog::confirm(ToolId::Target, "t", Vec::new(), String::new(), "Run", false)
            .with_extra("Edit command…", 'e')
            .with_extra("Wordlist…", 'w');
        assert_eq!(d.extras_clash(), None);
        let mut d = d;
        d.trigger_chords = vec![KeyChord::new(Mods::NONE, Key::Char('e'))];
        assert_eq!(d.extras_clash(), Some('e'));
    }

    /// L3/L5: an extra button sits between Confirm and Cancel; Tab and the
    /// arrows walk all three, its letter presses it even without letter
    /// accelerators, a press on it selects it and Enter on it answers
    /// `Extra`, never `Confirmed`.
    #[test]
    fn extra_buttons_are_reachable_by_keys_and_mouse_and_never_confirm() {
        let mut d = Dialog::confirm(
            ToolId::Target,
            "Run ffuf?",
            vec!["x".into()],
            String::new(),
            "Run",
            true,
        )
        .with_extra("Edit command…", 'e');
        d.accelerators = false;
        assert_eq!(
            d.buttons().iter().map(|(_, l)| *l).collect::<Vec<_>>(),
            ["Run", "Edit command…", "Cancel"]
        );
        assert_eq!(d.handle(&Action::FocusNext), Outcome::Open);
        assert_eq!(d.selected, Button::Extra(0));
        assert_eq!(d.handle(&Action::Confirm), Outcome::Extra(0));
        assert_eq!(d.handle(&Action::FocusNext), Outcome::Open);
        assert_eq!(d.selected, Button::Cancel);
        assert_eq!(d.handle(&Action::FocusNext), Outcome::Open);
        assert_eq!(d.selected, Button::Confirm);
        assert_eq!(d.handle(&Action::FocusPrev), Outcome::Open);
        assert_eq!(d.selected, Button::Cancel);
        assert_eq!(d.handle(&key(Key::Left)), Outcome::Open);
        assert_eq!(d.selected, Button::Extra(0));
        // The letter, even with accelerators off; `y` still does nothing.
        assert_eq!(d.handle(&key(Key::Char('y'))), Outcome::Open);
        assert_eq!(d.handle(&key(Key::Char('E'))), Outcome::Extra(0));
        // A press on it selects it (the release fires its letter).
        d.selected = Button::Cancel;
        let release = d.button_action(Button::Extra(0));
        assert_eq!(release, extra_key('e'));
        let press = Action::Click(MouseAt {
            column: 0,
            row: 0,
            target: Some(HitTarget::ReleaseButton(Box::new(release.clone()))),
            mods: Mods::NONE,
        });
        assert_eq!(d.handle(&press), Outcome::Open);
        assert_eq!(d.selected, Button::Extra(0));
        assert_eq!(d.handle(&release), Outcome::Extra(0));
    }

    /// QA-500/QA-531: a review dialog too tall to show at once scrolls its
    /// body (arrows, page keys and the wheel, clamped to the content) while
    /// Enter still confirms and the session toggle `S` still works; below a
    /// usable viewport it fails closed (only Esc/Cancel).
    /// A `read_all` dialog takes no yes before every row was on screen: a
    /// jump to the end leaves a gap that does not count, Enter reads on,
    /// and another layout starts over. A no always counts.
    #[test]
    fn a_read_all_dialog_takes_no_yes_before_every_row_was_shown() {
        let mut d = Dialog::confirm(
            ToolId::Oast,
            "Turn on?",
            vec!["hosts".into()],
            "Enter turns it on".into(),
            "Turn on",
            false,
        );
        d.review = true;
        d.read_all = true;
        let now = Instant::now();
        // 20 rows, 5 on screen.
        let view = ReviewView::Scroll { max: 15, page: 4 };
        let yes = Outcome::Confirmed(Purpose::Tool(ToolId::Oast));
        assert!(d.unread(15, 4));
        d.handle_reviewed(&key(Key::End), now, view, 3);
        assert_eq!(d.scroll, 15);
        assert!(d.unread(15, 4), "the rows between were skipped");
        for at in [4, 8, 12, 15] {
            assert_eq!(
                d.handle_reviewed(&Action::Confirm, now, view, 3),
                Outcome::Open
            );
            assert_eq!(d.scroll, at, "reads on where it stopped");
        }
        assert!(!d.unread(15, 4));
        // A narrower window has more rows: read again.
        let narrow = ReviewView::Scroll { max: 30, page: 4 };
        assert_eq!(
            d.handle_reviewed(&Action::Confirm, now, narrow, 3),
            Outcome::Open
        );
        assert_eq!(
            d.clone().handle_reviewed(&Action::Cancel, now, narrow, 3),
            Outcome::Cancelled
        );
        d.handle_reviewed(&key(Key::Home), now, view, 3);
        while d.unread(15, 4) {
            d.handle_reviewed(&key(Key::PageDown), now, view, 3);
        }
        assert_eq!(d.handle_reviewed(&Action::Confirm, now, view, 3), yes);
    }

    #[test]
    fn a_review_dialog_scrolls_and_stays_answerable() {
        use crate::action::ScrollDir;
        let mut d = Dialog::confirm(
            ToolId::Target,
            "Run ffuf?",
            vec!["In scope: localhost".into()],
            "Enter runs · S sends session · Esc cancels".into(),
            "Run",
            false,
        )
        .with_command("/usr/bin/ffuf -u http://localhost/FUZZ", Vec::new())
        .with_toggle("Use session from history", 's', false);
        d.review = true;
        let now = Instant::now();
        let scroll = ReviewView::Scroll { max: 5, page: 3 };
        // Arrows and page keys move within [0, max]; the wheel too.
        assert_eq!(
            d.handle_reviewed(&key(Key::Down), now, scroll, 3),
            Outcome::Open
        );
        assert_eq!(d.scroll, 1);
        assert_eq!(
            d.handle_reviewed(&key(Key::PageDown), now, scroll, 3),
            Outcome::Open
        );
        assert_eq!(d.scroll, 4);
        let wheel_down = Action::Scroll {
            at: MouseAt {
                column: 0,
                row: 0,
                target: None,
                mods: Mods::NONE,
            },
            dir: ScrollDir::Down,
        };
        assert_eq!(
            d.handle_reviewed(&wheel_down, now, scroll, 3),
            Outcome::Open
        );
        assert_eq!(d.scroll, 5, "clamped to max");
        assert_eq!(
            d.handle_reviewed(&key(Key::Up), now, scroll, 3),
            Outcome::Open
        );
        assert_eq!(d.scroll, 4);
        // The session toggle still works while scrolled (QA-500).
        assert_eq!(
            d.handle_reviewed(&key(Key::Char('s')), now, scroll, 3),
            Outcome::Extra(0)
        );
        // Enter confirms: the user reviewed it by scrolling.
        assert_eq!(
            d.handle_reviewed(&Action::Confirm, now, scroll, 3),
            Outcome::Confirmed(Purpose::Tool(ToolId::Target))
        );
        // Too small to scroll: nothing confirms, Esc cancels (fails closed).
        assert_eq!(
            d.handle_reviewed(&Action::Confirm, now, ReviewView::TooSmall, 3),
            Outcome::Open
        );
        assert_eq!(
            d.handle_reviewed(&key(Key::Char('s')), now, ReviewView::TooSmall, 3),
            Outcome::Open
        );
        assert_eq!(
            d.handle_reviewed(&Action::Cancel, now, ReviewView::TooSmall, 3),
            Outcome::Cancelled
        );
        // Full: handled as a normal dialog (Enter confirms).
        assert_eq!(
            d.handle_reviewed(&Action::Confirm, now, ReviewView::Full, 3),
            Outcome::Confirmed(Purpose::Tool(ToolId::Target))
        );
    }
}
