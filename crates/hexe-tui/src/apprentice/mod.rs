//! The Apprentice window and sheet (AP2, `docs/ux/apprentice.md` §3–§6):
//! a framed overlay in the bottom-right corner from 100 cells, a sheet above
//! the status line under that. It shows the title edge (tier chip and
//! `local`), the `about` line, the latest exchange (tool lines, then the
//! handoff cards HEXE built from typed tool results) and the prompt line
//! (disabled or off until AP6).
//!
//! Rendering is a pure function of the stored
//! [`ApprenticeSnapshot`](crate::engine::apprentice::ApprenticeSnapshot) and
//! the UI-local [`Extras`] (rule 4) and records hit regions; every control is
//! an [`Action`](crate::action::Action) (rule 3), so keyboard and mouse
//! drive the same paths. The window never touches the engine stores
//! directly — the engine owns them (rule 1). Cards are built from the typed
//! handoffs only ([`cards`]); every string that came from the MCP client is
//! escaped like traffic and bounded before layout (§12).

mod actions;
pub mod cards;
pub mod prompt;
mod render;
pub mod request_view;
pub mod tier3;

#[cfg(test)]
mod prompt_tests;
#[cfg(test)]
mod qa_tests;
#[cfg(test)]
mod sc5_card_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tier3_app_tests;

use crate::tools::tab::TabId;
use std::collections::HashMap;

use hexe_core::transmuter::Transform;

pub use actions::{ApprenticeCmd, CardButton, ComposeKind, LensTab, Tier3Tab};
pub use prompt::PromptInput;
pub use render::{
    about_anchor, ellipsize_middle, fit_url, focused, fold_strip, place_label, prompt_first_row,
    prompt_geometry, remote_label, render, says_label, scroll_max, strip_label, CARDS_SLOT,
};
pub(crate) use render::{card_rows, tool_word, CardRow};
pub use tier3::Tier3Panel;

/// The prompt line can be typed into (AP6, §6 / §10): the server runs and
/// the built-in model is ready, answering, or asks for the remote consent.
pub fn prompt_enabled(snapshot: &crate::engine::apprentice::ApprenticeSnapshot) -> bool {
    use crate::engine::apprentice::DriverState as D;
    snapshot.running
        && matches!(
            snapshot.driver.state,
            D::Ready | D::Answering { .. } | D::Queued { .. } | D::NeedsConsent
        )
}

/// An answer of the shown thread is running (or waits for the model slot).
pub fn answering(snapshot: &crate::engine::apprentice::ApprenticeSnapshot) -> bool {
    matches!(
        snapshot.driver.state,
        crate::engine::apprentice::DriverState::Answering { .. }
            | crate::engine::apprentice::DriverState::Queued { .. }
    )
}

/// The prompt line holds the focus (enabled and focused).
pub fn prompt_focused(
    snapshot: &crate::engine::apprentice::ApprenticeSnapshot,
    win: &Window,
) -> bool {
    win.on_prompt && prompt_enabled(snapshot)
}

/// The window's own view state, held in the overlay while it is shown and
/// parked in [`Extras::parked`] while it is hidden, so reopening restores
/// the same focus (the exchange itself comes from the snapshot).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Window {
    /// The focused card, by handoff id (`None`: the default card).
    pub focus: Option<u64>,
    /// The filled button of the focused card, by index (`None`: its default).
    pub button: Option<usize>,
    /// Rows the exchange area is scrolled down by.
    pub scroll: u16,
    /// The focus moved to another card by itself (the focused card was
    /// resolved or left the window while it was shown, or beneath a stacked
    /// overlay): the next card key or `Enter` only says so
    /// ([`check_first`]), so a key meant for the card that left can never
    /// act on the one that took its place (QA-1823, the lens's QA-1820
    /// rule). Cleared by the user moving the focus or the filled button, a
    /// click on the card, and by that first key.
    pub moved: bool,
    /// A pending request took the focused place by itself (the card
    /// before it resolved, was denied or was replaced, or the window was
    /// empty): until then an approve key or a click on Approve / Run is
    /// ignored and says why ([`APPROVE_GRACE`]), so a `y` meant for the
    /// card that left, or typed before the new one was read, never
    /// approves it. Deny works at once. `None`: no grace runs.
    pub approve_after: Option<std::time::Instant>,
    /// The prompt line has focus (AP6; else the focused card has it).
    /// Exactly one of the two shows its cue: the caret or `▸`.
    pub on_prompt: bool,
    /// The prompt's text: kept while the window is hidden and while an
    /// answer runs (`Enter` then does nothing).
    pub prompt: PromptInput,
    /// The user scrolled the exchange up: it stops following its bottom
    /// until they scroll back down to it.
    pub held: bool,
    /// Walking this session's prompts (`up` / `down`): the index into
    /// [`Extras::history`] shown, and what was typed before the walk.
    pub history_at: Option<(usize, String)>,
    /// The card the last drawn frame showed with the focus cue (`▸`), or
    /// `None` when it showed the prompt's caret or no card (QA-2015). A
    /// card key (`y`, `n`, `i`, `c`, `o`, `a`, `d`, `x`, `Enter`) acts only
    /// on this card: never while the prompt has the focus, and never on a
    /// card that took the focus since the last frame (a key typed before it
    /// was drawn). Set by the app after each frame ([`seen_card`]).
    pub seen: Option<u64>,
    /// AT9 — when set, this window shows the **Tier-3 autonomous-run panel**
    /// (runs/plan/activity/findings/coverage/approvals) in place of the AP6
    /// exchange + cards; the frame + placement are reused, the body is the
    /// Tier-3 views. `None` is the ordinary AP6 window.
    pub tier3: Option<Tier3Panel>,
}

/// The card `win` shows with the focus cue now, as the frame draws it:
/// `None` while the prompt has the focus (QA-2015).
pub fn seen_card(
    snapshot: &crate::engine::apprentice::ApprenticeSnapshot,
    cards: &[cards::Card],
    win: &Window,
) -> Option<u64> {
    if prompt_focused(snapshot, win) {
        return None;
    }
    focused(cards, win.focus)
}

impl Window {
    /// Pins the focus to a card id that is shown now, so a handoff arriving
    /// later can never take the focus (and the `y` / filled button) away from
    /// the card the user is reading. `opening`: the window is being shown
    /// now (the parked view comes back, but a pending card always starts on
    /// its default button, Deny, so `Enter` on a freshly shown window never
    /// approves).
    pub fn pin(&mut self, cards: &[cards::Card], opening: bool, now: std::time::Instant) {
        if opening {
            self.moved = false;
        }
        let old = self.focus;
        if let Some(c) = old.and_then(|id| cards.iter().find(|c| c.id == id)) {
            if opening && c.pending {
                self.button = None;
            }
            return;
        }
        let new = focused(cards, None);
        if old.is_some() && new != old {
            // Another card took the place of the focused one: its default
            // button, and no card key acts until the user looks again.
            self.button = None;
            self.moved = !opening && retargeted(old, new);
        }
        // A request that arrives in front of the user is not approvable
        // at once. Opening the window is the user's own look at it.
        let request = new
            .and_then(|id| cards.iter().find(|c| c.id == id))
            .is_some_and(|c| c.pending);
        self.approve_after = (request && !opening && new != old).then(|| now + APPROVE_GRACE);
        self.focus = new;
    }

    /// True while `id`'s approve key is held back at `now`.
    pub fn approve_held(&self, id: u64, now: std::time::Instant) -> bool {
        self.focus == Some(id) && self.approve_after.is_some_and(|until| now < until)
    }
}

/// How long an approve key is ignored after a pending request took the
/// focused place by itself: the input grace of the out-of-scope dialogs
/// (one constant, `tools::ritual::SCOPE_GRACE`).
pub const APPROVE_GRACE: std::time::Duration = crate::tools::ritual::SCOPE_GRACE;

/// The status-line message for an approve key inside the grace. Short
/// enough to show whole at 80 columns (QA-CQ3-T4: `n denies now` is the
/// part that must not be cut).
pub fn approve_held_message() -> String {
    format!(
        "New request · approve after {} s · n denies now",
        APPROVE_GRACE.as_secs()
    )
}

/// True when the card under focus (`old`) was replaced by `new` without
/// the user choosing it: one rule for the window and the lens (QA-1820,
/// QA-1823). Nothing in its place (`new` is `None`) is no retarget.
pub fn retargeted(old: Option<u64>, new: Option<u64>) -> bool {
    old.is_some() && new.is_some() && new != old
}

/// The retarget guard shared by the window and the lens (QA-1820,
/// QA-1823): after the card under focus changed by itself (`moved`), the
/// first key, `Enter` or palette / context-menu row that would press
/// `which` only warns, and returns the warning; the flag is cleared either
/// way, so the next press acts on the card now shown. `Deny` is the one
/// exception: it fails closed, so a `n` meant for the card that left
/// denies (QA-1640). `request`: the card is a pending send or check;
/// `verb`: `focused` (window) or `selected` (lens).
///
/// `approve_warns`: an approve key (`Approve`, `Run`) is held back here
/// too (the lens). The window passes `false`: its approve keys are held
/// by the time-based [`Window::approve_held`] instead, and after that
/// grace one `y` approves (CQ-10).
pub fn check_first(
    moved: &mut bool,
    which: CardButton,
    request: bool,
    approve_warns: bool,
    verb: &str,
) -> Option<String> {
    if !std::mem::take(moved) || which == CardButton::Deny {
        return None;
    }
    if matches!(which, CardButton::Approve | CardButton::Run) && !approve_warns {
        return None;
    }
    let what = if request { "request" } else { "handoff" };
    Some(format!("Another {what} is {verb} now · check it first"))
}

/// `Start the Apprentice at Tier 2?` (user decision 2026-12-06): `[ Start
/// at Tier 2 ]` · `[ Cancel ]`, Cancel the default and Esc.
pub(crate) fn tier2_confirm() -> crate::dialog::Dialog {
    let mut d = crate::dialog::Dialog::confirm(
        crate::tools::ToolId::Transmuter,
        TIER2_TITLE,
        vec![TIER2_BODY.to_owned()],
        "Y starts it · Enter or Esc cancels".to_owned(),
        TIER2_START,
        false,
    )
    .sized_to_content();
    d.selected = crate::dialog::Button::Cancel;
    d
}

/// The Tier 2 confirm's title.
pub(crate) const TIER2_TITLE: &str = "Start the Apprentice at Tier 2?";
/// Its body.
pub(crate) const TIER2_BODY: &str = "It can send requests to in-scope hosts.";
/// Its confirming button.
pub(crate) const TIER2_START: &str = "Start at Tier 2";

/// What a Transmuter chain for a recipe is, computed when the snapshot is
/// read (never while rendering): the transforms, or why there is none.
pub type ChainPlan = Result<Vec<Transform>, String>;

/// A question the window asked in a dialog (Import confirm, Delete finished).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// Import Recipe handoff `handoff` as `file_name`.
    Import {
        /// The Recipe handoff.
        handoff: u64,
        /// The library file name the confirm named.
        file_name: String,
    },
    /// Delete every finished handoff.
    ClearFinished,
    /// Send prompts to a remote model endpoint this session (AP6, §3.3).
    Consent,
    /// `Start a new main thread` (AP6 §4.5: the old one is archived).
    NewMainThread,
    /// Delete this task thread and its file (AP6 §16.5).
    DeleteThread(hexe_core::apprentice::driver::thread::ThreadId),
    /// Wipe every memory file and version (AP6 §14.5; the lens memory view
    /// asks its own revert / delete questions).
    MemoryWipe,
    /// Leave the lens for tool `to`, denying what waits (QA-2350).
    LeaveLens {
        /// The tab to show.
        to: TabId,
    },
    /// The whole request of a pending send or check, read-only (closing it
    /// changes nothing, QA-2350).
    ViewRequest,
    /// Let the observer upload traffic digests to a remote model this
    /// session (AP6 §15, `observe_remote = true`).
    ObserveConsent,
    /// Start the Apprentice at Tier 2 (user decision 2026-12-06: every
    /// Tier 2 start asks, Cancel the default); `open` shows the window
    /// after (a start from outside it).
    StartTier2 {
        /// Open the window once it started.
        open: bool,
    },
}

/// The last halt (the `halted` state, §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Halted {
    /// `HH:MM:SS` (UTC) of the halt.
    pub at: String,
    /// How many pending sends and checks the halt denied.
    pub denied: usize,
}

/// The Apprentice's UI-local state beside the engine snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Extras {
    /// The window's state while it is hidden.
    pub parked: Window,
    /// The Tier-3 run panel's state (AT9) while the ordinary window is the
    /// one shown or parked: its sub-view, row, queued goals and typed line
    /// come back the next time the panel opens.
    pub tier3_parked: Tier3Panel,
    /// The window's state while another overlay (palette, help, a dialog
    /// opened from it) stacks above it; restored when that one closes.
    pub beneath: Option<Window>,
    /// The Recipe handoff an import is running for (`[ Importing… ]`).
    pub importing: Option<u64>,
    /// The Recipe handoff an import plan is being made for.
    pub planning: Option<u64>,
    /// The Transmuter chain per Recipe handoff (see [`ChainPlan`]).
    pub chains: HashMap<u64, ChainPlan>,
    /// The server ran at some point this session (the chip's `○`).
    pub ran: bool,
    /// An external MCP client was connected at some point this session:
    /// tool results went to it, so the lens's trust line never again says
    /// the data never left this box (§7 honesty rule).
    pub client_seen: bool,
    /// A remote model endpoint got a prompt this session (escaped, short):
    /// the trust line keeps naming it after the server stops.
    pub remote_used: Option<String>,
    /// The last halt, until the server starts again.
    pub halted: Option<Halted>,
    /// Why the server could not start, until it does.
    pub unavailable: Option<String>,
    /// The question an open dialog asks.
    pub ask: Option<Ask>,
    /// This session's prompts, oldest first (at most [`HISTORY`]).
    pub history: Vec<String>,
    /// What the next question attaches (the `about` menu).
    pub attach: Attach,
    /// What was under the window when it opened (the live `about`).
    pub about: About,
    /// What each sent exchange attached, frozen at send time (by exchange
    /// id; at most [`FROZEN`] kept).
    pub frozen: HashMap<u64, About>,
    /// The last prompt that was not sent and why (`Not sent · you declined
    /// …`), until the next one is.
    pub not_sent: Option<String>,
    /// When the run panel's clock ticks next (AT9: once a second while the
    /// panel is on screen and a run is active; `None` otherwise).
    pub tier3_tick_due: Option<std::time::Instant>,
    /// How many run requests waited at the last snapshot (a first one that
    /// parks while the panel is hidden is announced once).
    pub tier3_waiting: usize,
    /// A run was active at the last snapshot (its end is announced once).
    pub tier3_was_running: bool,
    /// The spinner's frame while an answer runs, and when the next is due.
    pub spin: usize,
    /// When the spinner moves next (`None`: no answer runs).
    pub spin_due: Option<std::time::Instant>,
    /// The memory file the lens memory view opened last (AP6 §14.5; the
    /// engine's answer to `memory_open`, raw text: the view escapes it).
    pub memory_file: Option<Box<crate::engine::apprentice::MemoryFileView>>,
    /// Pending Send/Check handoffs whose credential header values the user
    /// chose to see (`[ Show values ]`, QA-2350); masked otherwise.
    pub revealed: std::collections::HashSet<u64>,
    /// The tool the user chose to go to while a request waits in the lens
    /// (`Leaving denies …`, QA-2350); set while that question is open.
    pub leave_to: Option<TabId>,
    /// QC4: the threads (`task-3`) whose Quick Cast "Ask Apprentice…"
    /// request the app still holds: a Cast card from one opens the
    /// configurator on that request and selection (at most
    /// [`CAST_SOURCES`]).
    pub cast_threads: Vec<String>,
    /// QC4: why a Cast card with no kept source cannot open on the focused
    /// request (`None`: it can), refreshed off the render path.
    pub cast_focus: Option<&'static str>,
}

/// Quick Cast asks whose request is kept for the Cast card (QC4).
pub const CAST_SOURCES: usize = 8;

/// Prompts of this session kept for `up` / `down`.
pub const HISTORY: usize = 50;
/// Exchanges whose frozen `about` is kept.
pub const FROZEN: usize = 200;
/// The most bytes of the selection attached (`convo::MAX_SELECTION`).
pub const MAX_SELECTION: usize = hexe_core::apprentice::driver::convo::MAX_SELECTION;

/// What the next question attaches (`docs/ux/apprentice.md` §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Attach {
    /// The request (or node) and the selection, when there is one.
    #[default]
    Selection,
    /// The request (or node) only.
    Request,
    /// Nothing.
    Nothing,
}

/// What the question refers to: references the model reads through the
/// bounded tools (never copies), and at most [`MAX_SELECTION`] bytes of the
/// user's selection. Built when the window opens, outside rendering.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct About {
    /// A history row: its id and `METHOD path` (escaped, short).
    pub request: Option<(i64, String)>,
    /// Another node: its reference (`host:shop.example`) and its label.
    pub node: Option<(String, String)>,
    /// The selection's bytes and its label (the parameter it is in, or its
    /// escaped text, at most 24 cells).
    pub selection: Option<(Vec<u8>, String)>,
    /// The node is the parameter or cookie the selection is in: while the
    /// selection is attached it names the node (`selection qty`).
    pub node_in_selection: bool,
}

impl About {
    /// The part of it `attach` sends.
    pub fn attached(&self, attach: Attach) -> About {
        match attach {
            Attach::Selection => self.clone(),
            Attach::Request => About {
                selection: None,
                node_in_selection: false,
                ..self.clone()
            },
            Attach::Nothing => About::default(),
        }
    }

    /// Nothing is attached.
    pub fn is_empty(&self) -> bool {
        self.request.is_none() && self.node.is_none() && self.selection.is_none()
    }

    /// The references the model gets (`request:23`, `host:shop.example`).
    pub fn refs(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some((id, _)) = &self.request {
            out.push(format!("request:{id}"));
        }
        if let Some((r, _)) = &self.node {
            out.push(r.clone());
        }
        out
    }

    /// The `about` line's text runs: `#23 POST /api/v1/cart · selection qty`.
    pub fn segs(&self) -> Vec<cards::Seg> {
        use cards::{Seg, Tone};
        let mut out = Vec::new();
        let sep = |out: &mut Vec<Seg>| {
            if !out.is_empty() {
                out.push(Seg::new(" · ", Tone::Muted));
            }
        };
        if let Some((id, line)) = &self.request {
            out.push(Seg::new(format!("#{id}"), Tone::Muted));
            if let Some((method, path)) = line.split_once(' ') {
                out.push(Seg::new(" ", Tone::Text));
                out.push(Seg::new(method, Tone::Method));
                out.push(Seg::new(format!(" {path}"), Tone::Text));
            } else if !line.is_empty() {
                out.push(Seg::new(format!(" {line}"), Tone::Text));
            }
        }
        if let Some((_, label)) = &self.node {
            if !(self.node_in_selection && self.selection.is_some()) {
                sep(&mut out);
                out.push(Seg::new(label.clone(), Tone::Text));
            }
        }
        if let Some((_, label)) = &self.selection {
            sep(&mut out);
            out.push(Seg::new(format!("selection {label}"), Tone::Text));
        }
        out
    }
}

/// The most transforms a chain can hold (Transmuter's panels minus the input).
pub const MAX_CHAIN: usize = crate::tools::transmuter::MAX_PANELS - 1;

/// The Transmuter chain for `steps` (disabled steps skipped): every step must
/// be an operation that is a Transmuter codec, built and validated through
/// the ops registry with its stored arguments.
pub fn chain_for(steps: &[hexe_core::apprentice::handoff::StepView]) -> ChainPlan {
    let mut out = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        if !step.enabled {
            continue;
        }
        let shown =
            crate::ui::escape::escaped_text(&hexe_core::apprentice::handoff::clamp(&step.op, 40));
        let args = step.args.iter().map(|a| (a.key.as_str(), a.value.as_str()));
        match hexe_core::ops::transmuter_transform_text(&step.op, args) {
            Some(t) => out.push(t),
            None => {
                return Err(format!(
                    "Open in Transmuter is off: step {} {shown} is not a Transmuter step",
                    i + 1
                ))
            }
        }
    }
    if out.is_empty() {
        return Err("Open in Transmuter is off: the recipe has no step to run".into());
    }
    if out.len() > MAX_CHAIN {
        return Err(format!(
            "Open in Transmuter is off: Transmuter holds {MAX_CHAIN} steps, the recipe has {}",
            out.len()
        ));
    }
    Ok(out)
}

/// The toast for an Approve / Run that found nothing waiting, from where
/// the handoff is now (`None`: nothing to say). A second Approve of a
/// request the first one sent says so (QA-1644).
pub fn not_waiting(state: hexe_core::apprentice::HandoffState) -> Option<&'static str> {
    use hexe_core::apprentice::HandoffState as S;
    match state {
        // Approved a moment ago (a double press): it is on its way.
        S::Approved => Some("Already approved · on its way"),
        S::Sent => Some("Already sent"),
        S::Ran => Some("Already ran"),
        S::Denied(_) => Some("Already denied · nothing was sent"),
        S::Expired => Some("No longer waiting · nothing was sent"),
        // Anything else was never a request: say nothing that could be wrong.
        _ => None,
    }
}

/// `HH:MM:SS` of `t` on the stats bar's clock: local time, or UTC when the
/// local offset is not known (the stats bar says so then).
pub fn clock(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let day = local_secs(secs).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

/// Unix seconds moved onto the stats bar's clock.
pub fn local_secs(unix: u64) -> i64 {
    let offset = crate::shell::stats_bar::local_offset().unwrap_or(0);
    i64::try_from(unix)
        .unwrap_or(0)
        .saturating_add(i64::from(offset))
}

/// The status-line hints while the window is shown (§8): the filled button's
/// verb on `Enter`, `z open`, the focused card's other keys, then `Sh-F9 halt`
/// (whenever the server runs) and `Esc hide` pinned, so neither gives way.
pub fn hints(
    snapshot: &crate::engine::apprentice::ApprenticeSnapshot,
    extras: &Extras,
    win: &Window,
) -> Vec<(crate::tools::Hint, bool)> {
    use crate::action::Action;
    use crate::tools::Hint;
    let (cards, _) = cards::shown(snapshot, extras);
    let focus = focused(&cards, win.focus);
    let card = focus.and_then(|id| cards.iter().find(|c| c.id == id));
    let mut out = Vec::new();
    let key =
        |cmd: ApprenticeCmd, verb: &'static str| (Hint::new(Action::Apprentice(cmd), verb), false);
    // The prompt has focus (AP6): `Enter send · M-z open · Tab card`, or
    // `Esc stop` while an answer runs; halt and hide stay pinned.
    if prompt_focused(snapshot, win) {
        if answering(snapshot) {
            out.push((Hint::new(Action::Cancel, "stop"), true));
            out.push(key(ApprenticeCmd::Zoom, "open"));
            out.push((
                Hint::new(Action::Apprentice(ApprenticeCmd::Halt), "halt"),
                true,
            ));
            return out;
        }
        // Pinned in this order of rank (`fit_hints` takes the pinned ones
        // first, in order): `send` outranks `hide`, so a narrow line reads
        // `Enter send · Sh-F9 halt` and drops `Esc hide` first (AP6 review).
        out.push((
            Hint::new(Action::Apprentice(ApprenticeCmd::Send), "send"),
            true,
        ));
        // UA2: `open` before `card`, so it outlasts it on a narrow line.
        out.push(key(ApprenticeCmd::Zoom, "open"));
        if card.is_some() {
            out.push((Hint::new(Action::FocusNext, "card"), false));
        }
        out.push((
            Hint::new(Action::Apprentice(ApprenticeCmd::Halt), "halt"),
            true,
        ));
        out.push((Hint::new(Action::Cancel, "hide"), true));
        return out;
    }
    match card {
        Some(c) => {
            // A pending card says y / n instead (Enter runs Deny, its default).
            if let Some(b) = c
                .filled(win.button)
                .and_then(|i| c.buttons.get(i))
                .filter(|_| !c.pending)
            {
                out.push((Hint::new(Action::Confirm, b.which.verb()), false));
            }
            if c.pending {
                let approve = if c.kind == hexe_core::apprentice::HandoffKind::Check {
                    "run"
                } else {
                    "approve"
                };
                out.push(key(ApprenticeCmd::ApproveSend, approve));
                out.push(key(ApprenticeCmd::DenySend, "deny"));
            }
            if c.button(CardButton::Copy).is_some() {
                out.push(key(ApprenticeCmd::Copy, "copy"));
            }
            if c.button(CardButton::Transmuter).is_some() {
                out.push(key(ApprenticeCmd::OpenTransmuter, "transmuter"));
            }
            if c.button(CardButton::Discard).is_some() {
                out.push(key(ApprenticeCmd::Discard, "discard"));
                out.push(key(ApprenticeCmd::Delete, "delete"));
            }
        }
        None if !snapshot.running => out.push((Hint::new(Action::Confirm, "start"), false)),
        None => {}
    }
    if prompt_enabled(snapshot) {
        out.push((Hint::new(Action::FocusNext, "prompt"), false));
    }
    // UA2: `z open` comes right after the first key (the card's own verb,
    // `y approve`), so at 80 columns the card's lesser keys give way before
    // it does; the hints fit in list order, stopping at the first that
    // does not.
    out.insert(out.len().min(1), key(ApprenticeCmd::Zoom, "open"));
    if snapshot.running {
        out.push((
            Hint::new(Action::Apprentice(ApprenticeCmd::Halt), "halt"),
            true,
        ));
    }
    let hide = if card.is_some_and(|c| c.pending) {
        "hide = deny"
    } else {
        "hide"
    };
    out.push((Hint::new(Action::Cancel, hide), true));
    out
}
