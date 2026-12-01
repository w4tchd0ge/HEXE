//! The Apprentice window's actions ([`Action::Apprentice`]).
//!
//! [`Action::Apprentice`]: crate::action::Action::Apprentice

use crate::action::Category;

/// A button on a handoff card (`docs/ux/apprentice.md` §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardButton {
    /// Recipe: open the Import confirm.
    Import,
    /// Recipe: copy the whole share string.
    Copy,
    /// Recipe: load the steps as a Transmuter chain.
    Transmuter,
    /// Note: accept it.
    Accept,
    /// Note: discard it (kept, struck through).
    Discard,
    /// Note or a finished handoff: delete it.
    Delete,
    /// Send/Check: deny it (the default).
    Deny,
    /// Send: approve it (acts on release).
    Approve,
    /// Check: run it (acts on release).
    Run,
    /// Refusal: put it away.
    Dismiss,
    /// Memory proposal: open the whole proposed text read-only in the lens
    /// memory view (UX 7, QA-1956).
    View,
    /// Send/Check: show the whole request read-only above the window (it
    /// is the agent's own intercept window: viewing denies nothing,
    /// QA-2350).
    ViewRequest,
    /// Send/Check: show or mask the credential header values (QA-2350).
    Reveal,
    /// Check that ran: show its scan task in the Scanner (QA-2402).
    OpenTask,
    /// Cast (QC4): open it prefilled in Quick Cast's configurator (nothing
    /// runs until the form's own Run).
    OpenCast,
}

impl CardButton {
    /// The button's label (`[ Import ]` without the brackets).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Import => "Import",
            Self::Copy => "Copy",
            Self::Transmuter => "Open in Transmuter",
            Self::Accept => "Accept",
            Self::Discard => "Discard",
            Self::Delete => "Delete",
            Self::Deny => "Deny",
            Self::Approve => "Approve",
            Self::Run => "Run",
            Self::Dismiss => "Dismiss",
            Self::View => "View whole",
            Self::ViewRequest => "View request",
            Self::Reveal => "Show values",
            Self::OpenTask => "Open task",
            Self::OpenCast => "Open as Quick Cast",
        }
    }

    /// The verb `Enter` runs while this button is filled (status hint).
    pub const fn verb(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Copy => "copy",
            Self::Transmuter => "transmuter",
            Self::Accept => "accept",
            Self::Discard => "discard",
            Self::Delete => "delete",
            Self::Deny => "deny",
            Self::Approve => "approve",
            Self::Run => "run",
            Self::Dismiss => "dismiss",
            Self::View => "view",
            Self::ViewRequest => "view the request",
            Self::Reveal => "show values",
            Self::OpenTask => "open the scan task",
            Self::OpenCast => "open as Quick Cast",
        }
    }

    /// True for the buttons that act on **release** by mouse (press arms,
    /// sliding off cancels; §10).
    pub const fn on_release(self) -> bool {
        matches!(
            self,
            Self::Discard | Self::Delete | Self::Deny | Self::Approve | Self::Run
        )
    }

    /// True for the buttons drawn in the destructive style.
    pub const fn destructive(self) -> bool {
        matches!(self, Self::Discard | Self::Delete)
    }
}

/// A view of the Apprentice lens (AP3, `docs/ux/apprentice.md` §7), in
/// switcher order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LensTab {
    /// Every handoff, what needs the user on top (the default).
    #[default]
    Inbox,
    /// The transcript.
    Thread,
    /// Today's tool-call log.
    Activity,
    /// The scope the Apprentice is held to and what was dropped.
    Cage,
    /// Project memory: the files, one file read-only, its versions (AP6).
    Memory,
}

/// A sub-view of the Tier-3 autonomous-run panel (AT9), in switcher order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tier3Tab {
    /// The run's state, goals and terminal outcome (the default).
    #[default]
    Run,
    /// The planner's intents (the plan + per-item status).
    Plan,
    /// The live activity feed (the run's append-only log).
    Activity,
    /// The findings/facts the workers wrote, with their evidence references.
    Findings,
    /// The coverage summary (what the run has touched).
    Coverage,
    /// The sends/checks/tool-runs parked for the operator (the approval
    /// side-channel). Fail-closed: leaving denies what waits.
    Approvals,
}

impl Tier3Tab {
    /// Every sub-view, in switcher order.
    pub const ALL: [Tier3Tab; 6] = [
        Tier3Tab::Run,
        Tier3Tab::Plan,
        Tier3Tab::Activity,
        Tier3Tab::Findings,
        Tier3Tab::Coverage,
        Tier3Tab::Approvals,
    ];

    /// A short label for the switcher / header.
    pub const fn label(self) -> &'static str {
        match self {
            Tier3Tab::Run => "Run",
            Tier3Tab::Plan => "Plan",
            Tier3Tab::Activity => "Activity",
            // The rows are the facts the workers wrote; the few that became
            // findings are marked on their row (the counters say how many).
            Tier3Tab::Findings => "Facts",
            Tier3Tab::Coverage => "Coverage",
            Tier3Tab::Approvals => "Approvals",
        }
    }

    /// Its index in [`Tier3Tab::ALL`].
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    /// The sub-view `step` places on (wrapping).
    pub fn step(self, forward: bool) -> Tier3Tab {
        let n = Self::ALL.len();
        let i = if forward {
            (self.index() + 1) % n
        } else {
            (self.index() + n - 1) % n
        };
        Self::ALL[i]
    }
}

/// What the Tier-3 panel's compose line writes to the run (AT9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComposeKind {
    /// A mid-run operator message folded into the next planner situation
    /// (`InterruptAndMessage`); never a send path.
    Message,
    /// A new goal injected into the run (`InjectGoal`); the planner re-plans.
    Goal,
}

impl LensTab {
    /// Every view, in switcher order.
    pub const ALL: [LensTab; 5] = [
        LensTab::Inbox,
        LensTab::Thread,
        LensTab::Activity,
        LensTab::Cage,
        LensTab::Memory,
    ];

    /// Its index in [`LensTab::ALL`].
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    /// The view `step` places on (wrapping).
    pub fn step(self, forward: bool) -> LensTab {
        let n = Self::ALL.len();
        let i = if forward {
            (self.index() + 1) % n
        } else {
            (self.index() + n - 1) % n
        };
        Self::ALL[i]
    }
}

/// Everything the user can do with the Apprentice. Global toggles open,
/// start and halt it from anywhere; the rest act on the window's focused
/// card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprenticeCmd {
    /// Open the window, or hide it (hiding denies every pending send).
    Toggle,
    /// Start the local MCP server at Tier 1 (read-only, opt-in, local-only).
    Start,
    /// Start the local MCP server at Tier 2 (scope-caged send — a deliberate,
    /// separate opt-in that exposes `send_request` / `run_check`).
    StartTier2,
    /// Halt the MCP server (global panic key; denies every pending send).
    Halt,
    /// Accept the focused note.
    Accept,
    /// Discard the focused note; dismiss a recipe or a refusal.
    Discard,
    /// Delete the focused finished handoff (never a pending send).
    Delete,
    /// Approve the focused pending send or check.
    ApproveSend,
    /// Deny the focused pending send or check.
    DenySend,
    /// Open the Apprentice lens on the focused card (the window never
    /// denies by zooming: the lens shows the pending card too).
    Zoom,
    /// Open the Import confirm for the focused recipe.
    Import,
    /// Copy the focused recipe's share string.
    Copy,
    /// Open the focused recipe in Transmuter.
    OpenTransmuter,
    /// Fill the next enabled button of the focused card.
    ButtonNext,
    /// Fill the previous enabled button of the focused card.
    ButtonPrev,
    /// Delete every finished handoff (asks first).
    ClearFinished,
    /// Focus the card of this handoff (mouse: its header).
    FocusCard(u64),
    /// Press this button of this handoff's card (mouse).
    Press(u64, CardButton),
    /// Send the prompt to the built-in model (AP6; `[apprentice_prompt]`).
    Send,
    /// A line break in the prompt.
    Newline,
    /// The previous prompt of this session.
    HistoryPrev,
    /// The next prompt of this session (back to what was typed).
    HistoryNext,
    /// Stop the running answer (its parked send is denied).
    Stop,
    /// The `about` line's menu: what the question is about.
    AboutMenu,
    /// Attach the selection and the request it is in.
    AttachSelection,
    /// Attach the request only (no selection bytes).
    AttachRequest,
    /// Attach nothing.
    AttachNothing,
    /// Go to the Apprentice lens (AP3).
    Show,
    /// The lens's next view (inbox, thread, activity, cage).
    ViewNext,
    /// The lens's previous view.
    ViewPrev,
    /// Show this view of the lens (the context line's views; from the
    /// window it opens the lens there).
    View(LensTab),
    /// Open the selected handoff's detail (the lens inbox; `Enter`).
    Open,
    /// Peek the selected handoff's detail under the inbox (under 100 cells).
    Peek,
    /// Select this handoff's inbox row (mouse).
    Select(u64),
    /// Open this handoff in the inbox detail (mouse: a double click, a
    /// thread row).
    OpenHandoff(u64),
    /// Show the next thread (main, then tasks; AP6 §16.7).
    ThreadNext,
    /// Show the previous thread.
    ThreadPrev,
    /// Show the thread at this index of the switcher (mouse).
    ShowThreadAt(u8),
    /// Start a task with the prompt's text (AP6 §16.2: the operator).
    NewTask,
    /// Close the shown task (it stays readable until deleted).
    CloseTask,
    /// Delete the shown task thread and its file (asks first).
    DeleteThread,
    /// `Start a new main thread` (asks first; memory is kept).
    NewMainThread,
    /// Revert the open memory file to the selected kept version (asks).
    MemoryRevert,
    /// Delete the selected memory file (asks; its last version is kept).
    MemoryDelete,
    /// Wipe every memory file and version (asks).
    MemoryWipe,
    /// Select the memory file at this row (mouse).
    MemoryFileAt(u8),
    /// Select the kept version at this row (mouse).
    MemoryVersionAt(u8),
    /// Show this `review` proposal whole, read-only, in the memory view
    /// (the Memory card's `[ View whole ]`, a proposal row).
    MemoryProposal(u64),
    /// Pause or resume the live-traffic observer for this session (AP6
    /// §15.6); with a remote endpoint it asks for the observation consent.
    ObserveToggle,

    // --- Tier 3 (AT9): the autonomous-run window / lens views ---------------
    /// Open the Tier-3 autonomous-run panel (the window shows it in place).
    Tier3Show,
    /// Show this sub-view of the Tier-3 panel (letter / click).
    Tier3Tab(Tier3Tab),
    /// The Tier-3 panel's next sub-view.
    Tier3TabNext,
    /// The Tier-3 panel's previous sub-view.
    Tier3TabPrev,
    /// Select the next row of the current Tier-3 list.
    Tier3SelNext,
    /// Select the previous row of the current Tier-3 list.
    Tier3SelPrev,
    /// Select the Tier-3 list row at this index (mouse).
    Tier3SelectAt(usize),
    /// Start an autonomous Tier-3 run (seeded from the compose goal, or the
    /// Settings default); the AT10 remote gate runs first.
    Tier3Start,
    /// Pause the active run (in-flight workers finish; no new work).
    Tier3Pause,
    /// Resume a paused run.
    Tier3Resume,
    /// Stop the active run (fail-closed: parked approvals are denied).
    Tier3Stop,
    /// Approve the selected parked send/check/tool-run.
    Tier3Approve,
    /// Deny the selected parked send/check/tool-run.
    Tier3Deny,
    /// Approve the parked request at this id (mouse).
    Tier3ApproveAt(u64),
    /// Deny the parked request at this id (mouse).
    Tier3DenyAt(u64),
    /// Approve every parked request (`ApprovalBatch`).
    Tier3ApproveAll,
    /// Deny every parked request (`ApprovalBatch`).
    Tier3DenyAll,
    /// Add a per-run "allow always" rule matching every send (still caged):
    /// the operator's "stop asking me this run" escape hatch.
    Tier3AllowAlways,
    /// Cancel the selected work item (a pending intent is skipped; an
    /// in-flight worker is cancelled, its send fails closed).
    Tier3CancelItem,
    /// Cancel the work item at this intent id (mouse).
    Tier3CancelItemAt(u64),
    /// Open the compose line for a mid-run message or an injected goal.
    Tier3Compose(ComposeKind),
    /// Submit the open compose line to the run.
    Tier3Submit,
    /// Close the compose line without submitting.
    Tier3ComposeCancel,
    /// Drop the goals queued for the next Start (before a run).
    Tier3ClearGoals,
    /// Open (or close) the full detail of the selected parked request: the
    /// method, URL, headers and body, or a check's / tool run's name, target
    /// and argv. Reading never approves.
    Tier3Detail,
    /// Drop the run's "allow always" rules: requests ask again.
    Tier3ClearRules,
}

impl ApprenticeCmd {
    /// The bindable actions, for the palette and help (mouse-only variants are
    /// excluded).
    pub fn all() -> Vec<ApprenticeCmd> {
        vec![
            ApprenticeCmd::Toggle,
            ApprenticeCmd::Start,
            ApprenticeCmd::StartTier2,
            ApprenticeCmd::Halt,
            ApprenticeCmd::Import,
            ApprenticeCmd::Copy,
            ApprenticeCmd::OpenTransmuter,
            ApprenticeCmd::Accept,
            ApprenticeCmd::Discard,
            ApprenticeCmd::Delete,
            ApprenticeCmd::ApproveSend,
            ApprenticeCmd::DenySend,
            ApprenticeCmd::ButtonNext,
            ApprenticeCmd::ButtonPrev,
            ApprenticeCmd::Zoom,
            ApprenticeCmd::ClearFinished,
            ApprenticeCmd::Send,
            ApprenticeCmd::Newline,
            ApprenticeCmd::HistoryPrev,
            ApprenticeCmd::HistoryNext,
            ApprenticeCmd::Stop,
            ApprenticeCmd::AboutMenu,
            ApprenticeCmd::AttachSelection,
            ApprenticeCmd::AttachRequest,
            ApprenticeCmd::AttachNothing,
            ApprenticeCmd::Show,
            ApprenticeCmd::ViewNext,
            ApprenticeCmd::ViewPrev,
            ApprenticeCmd::View(LensTab::Inbox),
            ApprenticeCmd::View(LensTab::Thread),
            ApprenticeCmd::View(LensTab::Activity),
            ApprenticeCmd::View(LensTab::Cage),
            ApprenticeCmd::View(LensTab::Memory),
            ApprenticeCmd::Open,
            ApprenticeCmd::Peek,
            ApprenticeCmd::ThreadNext,
            ApprenticeCmd::ThreadPrev,
            ApprenticeCmd::NewTask,
            ApprenticeCmd::CloseTask,
            ApprenticeCmd::DeleteThread,
            ApprenticeCmd::NewMainThread,
            ApprenticeCmd::MemoryRevert,
            ApprenticeCmd::MemoryDelete,
            ApprenticeCmd::MemoryWipe,
            ApprenticeCmd::ObserveToggle,
            ApprenticeCmd::Tier3Show,
            ApprenticeCmd::Tier3Tab(Tier3Tab::Run),
            ApprenticeCmd::Tier3Tab(Tier3Tab::Plan),
            ApprenticeCmd::Tier3Tab(Tier3Tab::Activity),
            ApprenticeCmd::Tier3Tab(Tier3Tab::Findings),
            ApprenticeCmd::Tier3Tab(Tier3Tab::Coverage),
            ApprenticeCmd::Tier3Tab(Tier3Tab::Approvals),
            ApprenticeCmd::Tier3TabNext,
            ApprenticeCmd::Tier3TabPrev,
            ApprenticeCmd::Tier3SelNext,
            ApprenticeCmd::Tier3SelPrev,
            ApprenticeCmd::Tier3Start,
            ApprenticeCmd::Tier3Pause,
            ApprenticeCmd::Tier3Resume,
            ApprenticeCmd::Tier3Stop,
            ApprenticeCmd::Tier3Approve,
            ApprenticeCmd::Tier3Deny,
            ApprenticeCmd::Tier3ApproveAll,
            ApprenticeCmd::Tier3DenyAll,
            ApprenticeCmd::Tier3AllowAlways,
            ApprenticeCmd::Tier3CancelItem,
            ApprenticeCmd::Tier3Compose(ComposeKind::Message),
            ApprenticeCmd::Tier3Compose(ComposeKind::Goal),
            ApprenticeCmd::Tier3Submit,
            ApprenticeCmd::Tier3ComposeCancel,
            ApprenticeCmd::Tier3ClearGoals,
            ApprenticeCmd::Tier3Detail,
            ApprenticeCmd::Tier3ClearRules,
        ]
    }

    /// `(id, title)` for the keymap, palette and help.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            ApprenticeCmd::Toggle => ("apprentice.toggle", "Apprentice window"),
            ApprenticeCmd::Start => (
                "apprentice.start",
                "Start the Apprentice (Tier 1, read-only)",
            ),
            ApprenticeCmd::StartTier2 => (
                "apprentice.start_tier2",
                "Start the Apprentice (Tier 2, scope-caged send)",
            ),
            ApprenticeCmd::Halt => ("apprentice.halt", "Halt the Apprentice server"),
            ApprenticeCmd::Accept => ("apprentice.note_accept", "Accept agent note"),
            ApprenticeCmd::Discard => (
                "apprentice.note_discard",
                "Discard agent note or dismiss handoff",
            ),
            ApprenticeCmd::Delete => ("apprentice.note_delete", "Delete handoff"),
            ApprenticeCmd::ApproveSend => ("apprentice.send_approve", "Approve pending agent send"),
            ApprenticeCmd::DenySend => ("apprentice.send_deny", "Deny pending agent send"),
            ApprenticeCmd::Zoom => ("apprentice.zoom", "Open the Apprentice lens"),
            ApprenticeCmd::Import => ("apprentice.recipe_import", "Import the Apprentice's recipe"),
            ApprenticeCmd::Copy => ("apprentice.recipe_copy", "Copy the recipe's share string"),
            ApprenticeCmd::OpenTransmuter => (
                "apprentice.recipe_transmuter",
                "Open the recipe in Transmuter",
            ),
            ApprenticeCmd::ButtonNext => ("apprentice.button_next", "Next card button"),
            ApprenticeCmd::ButtonPrev => ("apprentice.button_prev", "Previous card button"),
            ApprenticeCmd::ClearFinished => {
                ("apprentice.clear_finished", "Delete finished handoffs")
            }
            ApprenticeCmd::Send => ("apprentice.send", "Send the prompt to the Apprentice"),
            ApprenticeCmd::Newline => ("apprentice.newline", "New line in the prompt"),
            ApprenticeCmd::HistoryPrev => ("apprentice.history_prev", "Previous prompt"),
            ApprenticeCmd::HistoryNext => ("apprentice.history_next", "Next prompt"),
            ApprenticeCmd::Stop => ("apprentice.stop", "Stop the Apprentice's answer"),
            ApprenticeCmd::AboutMenu => ("apprentice.about_menu", "What the question is about"),
            ApprenticeCmd::AttachSelection => {
                ("apprentice.attach_selection", "Attach the selection")
            }
            ApprenticeCmd::AttachRequest => {
                ("apprentice.attach_request", "Attach the request only")
            }
            ApprenticeCmd::AttachNothing => ("apprentice.attach_nothing", "Attach nothing"),
            ApprenticeCmd::Show => ("apprentice.show", "Go to Apprentice"),
            ApprenticeCmd::ViewNext => ("apprentice.view_next", "Next Apprentice view"),
            ApprenticeCmd::ViewPrev => ("apprentice.view_prev", "Previous Apprentice view"),
            ApprenticeCmd::View(LensTab::Inbox) => ("apprentice.view.inbox", "Apprentice inbox"),
            ApprenticeCmd::View(LensTab::Thread) => ("apprentice.view.thread", "Apprentice thread"),
            ApprenticeCmd::View(LensTab::Activity) => {
                ("apprentice.view.activity", "Apprentice activity")
            }
            ApprenticeCmd::View(LensTab::Cage) => ("apprentice.view.cage", "Apprentice cage"),
            ApprenticeCmd::View(LensTab::Memory) => ("apprentice.view.memory", "Apprentice memory"),
            ApprenticeCmd::ThreadNext => ("apprentice.thread_next", "Next Apprentice thread"),
            ApprenticeCmd::ThreadPrev => ("apprentice.thread_prev", "Previous Apprentice thread"),
            ApprenticeCmd::ShowThreadAt(_) => ("mouse.apprentice_thread", "Show Apprentice thread"),
            ApprenticeCmd::NewTask => (
                "apprentice.new_task",
                "Start an Apprentice task with the prompt",
            ),
            ApprenticeCmd::CloseTask => ("apprentice.task_close", "Close the Apprentice task"),
            ApprenticeCmd::DeleteThread => {
                ("apprentice.thread_delete", "Delete the Apprentice task")
            }
            ApprenticeCmd::NewMainThread => {
                ("apprentice.new_main_thread", "Start a new main thread")
            }
            ApprenticeCmd::MemoryRevert => (
                "apprentice.memory_revert",
                "Revert the memory file to this version",
            ),
            ApprenticeCmd::MemoryDelete => ("apprentice.memory_delete", "Delete the memory file"),
            ApprenticeCmd::MemoryWipe => ("apprentice.memory_wipe", "Wipe Apprentice memory"),
            ApprenticeCmd::ObserveToggle => (
                "apprentice.observe_toggle",
                "Pause or resume the Apprentice observer",
            ),
            ApprenticeCmd::MemoryFileAt(_) => {
                ("mouse.apprentice_memory_file", "Select memory file")
            }
            ApprenticeCmd::MemoryVersionAt(_) => {
                ("mouse.apprentice_memory_version", "Select memory version")
            }
            ApprenticeCmd::MemoryProposal(_) => (
                "mouse.apprentice_memory_proposal",
                "Show the memory proposal",
            ),
            // Tier 3 (AT9). Every title says `Tier 3 run`, so the palette
            // finds the family by `tier` or `run`. Chords are provisional
            // (`docs/ux/keybindings.md` §3.11): the default layout is the
            // operator's call.
            ApprenticeCmd::Tier3Show => ("apprentice.tier3_show", "Tier 3 run panel"),
            ApprenticeCmd::Tier3Tab(Tier3Tab::Run) => {
                ("apprentice.tier3.run", "Tier 3 run: state and goals")
            }
            ApprenticeCmd::Tier3Tab(Tier3Tab::Plan) => {
                ("apprentice.tier3.plan", "Tier 3 run: plan")
            }
            ApprenticeCmd::Tier3Tab(Tier3Tab::Activity) => {
                ("apprentice.tier3.activity", "Tier 3 run: activity")
            }
            ApprenticeCmd::Tier3Tab(Tier3Tab::Findings) => {
                ("apprentice.tier3.findings", "Tier 3 run: findings")
            }
            ApprenticeCmd::Tier3Tab(Tier3Tab::Coverage) => {
                ("apprentice.tier3.coverage", "Tier 3 run: coverage")
            }
            ApprenticeCmd::Tier3Tab(Tier3Tab::Approvals) => {
                ("apprentice.tier3.approvals", "Tier 3 run: approvals")
            }
            ApprenticeCmd::Tier3TabNext => ("apprentice.tier3_tab_next", "Tier 3 run: next view"),
            ApprenticeCmd::Tier3TabPrev => {
                ("apprentice.tier3_tab_prev", "Tier 3 run: previous view")
            }
            ApprenticeCmd::Tier3SelNext => ("apprentice.tier3_sel_next", "Tier 3 run: next row"),
            ApprenticeCmd::Tier3SelPrev => {
                ("apprentice.tier3_sel_prev", "Tier 3 run: previous row")
            }
            ApprenticeCmd::Tier3Start => ("apprentice.tier3_start", "Tier 3 run: start"),
            ApprenticeCmd::Tier3Pause => ("apprentice.tier3_pause", "Tier 3 run: pause"),
            ApprenticeCmd::Tier3Resume => ("apprentice.tier3_resume", "Tier 3 run: resume"),
            ApprenticeCmd::Tier3Stop => ("apprentice.tier3_stop", "Tier 3 run: stop"),
            ApprenticeCmd::Tier3Approve => (
                "apprentice.tier3_approve",
                "Tier 3 run: approve the parked request",
            ),
            ApprenticeCmd::Tier3Deny => (
                "apprentice.tier3_deny",
                "Tier 3 run: deny the parked request",
            ),
            ApprenticeCmd::Tier3ApproveAll => (
                "apprentice.tier3_approve_all",
                "Tier 3 run: approve every parked request",
            ),
            ApprenticeCmd::Tier3DenyAll => (
                "apprentice.tier3_deny_all",
                "Tier 3 run: deny every parked request",
            ),
            ApprenticeCmd::Tier3AllowAlways => (
                "apprentice.tier3_allow_always",
                "Tier 3 run: allow always (stop asking this run)",
            ),
            ApprenticeCmd::Tier3CancelItem => (
                "apprentice.tier3_cancel_item",
                "Tier 3 run: cancel the work item",
            ),
            ApprenticeCmd::Tier3Compose(ComposeKind::Message) => {
                ("apprentice.tier3_message", "Tier 3 run: message the run")
            }
            ApprenticeCmd::Tier3Compose(ComposeKind::Goal) => {
                ("apprentice.tier3_inject_goal", "Tier 3 run: add a goal")
            }
            ApprenticeCmd::Tier3Submit => (
                "apprentice.tier3_submit",
                "Tier 3 run: submit the typed line",
            ),
            ApprenticeCmd::Tier3ComposeCancel => (
                "apprentice.tier3_compose_cancel",
                "Tier 3 run: close the typed line",
            ),
            ApprenticeCmd::Tier3ClearGoals => (
                "apprentice.tier3_clear_goals",
                "Tier 3 run: clear the queued goals",
            ),
            ApprenticeCmd::Tier3Detail => (
                "apprentice.tier3_detail",
                "Tier 3 run: read the parked request in full",
            ),
            ApprenticeCmd::Tier3ClearRules => (
                "apprentice.tier3_clear_rules",
                "Tier 3 run: clear allow always (ask again)",
            ),
            ApprenticeCmd::Tier3SelectAt(_) => ("mouse.apprentice_tier3_row", "Select run row"),
            ApprenticeCmd::Tier3ApproveAt(_) => {
                ("mouse.apprentice_tier3_approve", "Approve parked request")
            }
            ApprenticeCmd::Tier3DenyAt(_) => ("mouse.apprentice_tier3_deny", "Deny parked request"),
            ApprenticeCmd::Tier3CancelItemAt(_) => {
                ("mouse.apprentice_tier3_cancel", "Cancel work item")
            }
            ApprenticeCmd::Open => ("apprentice.open", "Open the handoff"),
            ApprenticeCmd::Peek => ("apprentice.peek", "Peek the handoff"),
            ApprenticeCmd::Select(_) => ("mouse.apprentice_row", "Select handoff row"),
            ApprenticeCmd::OpenHandoff(_) => ("mouse.apprentice_open", "Open handoff"),
            ApprenticeCmd::FocusCard(_) => ("mouse.apprentice_card", "Focus handoff card"),
            ApprenticeCmd::Press(..) => ("mouse.apprentice_button", "Press handoff card button"),
        }
    }

    /// True for the AT9 Tier-3 run commands (routed to the Tier-3 panel).
    pub fn is_tier3(self) -> bool {
        matches!(
            self,
            ApprenticeCmd::Tier3Show
                | ApprenticeCmd::Tier3Tab(_)
                | ApprenticeCmd::Tier3TabNext
                | ApprenticeCmd::Tier3TabPrev
                | ApprenticeCmd::Tier3SelNext
                | ApprenticeCmd::Tier3SelPrev
                | ApprenticeCmd::Tier3SelectAt(_)
                | ApprenticeCmd::Tier3Start
                | ApprenticeCmd::Tier3Pause
                | ApprenticeCmd::Tier3Resume
                | ApprenticeCmd::Tier3Stop
                | ApprenticeCmd::Tier3Approve
                | ApprenticeCmd::Tier3Deny
                | ApprenticeCmd::Tier3ApproveAt(_)
                | ApprenticeCmd::Tier3DenyAt(_)
                | ApprenticeCmd::Tier3ApproveAll
                | ApprenticeCmd::Tier3DenyAll
                | ApprenticeCmd::Tier3AllowAlways
                | ApprenticeCmd::Tier3CancelItem
                | ApprenticeCmd::Tier3CancelItemAt(_)
                | ApprenticeCmd::Tier3Compose(_)
                | ApprenticeCmd::Tier3Submit
                | ApprenticeCmd::Tier3ComposeCancel
                | ApprenticeCmd::Tier3ClearGoals
                | ApprenticeCmd::Tier3Detail
                | ApprenticeCmd::Tier3ClearRules
        )
    }

    /// The palette/help category.
    pub fn category(self) -> Category {
        match self {
            ApprenticeCmd::FocusCard(_)
            | ApprenticeCmd::Press(..)
            | ApprenticeCmd::Select(_)
            | ApprenticeCmd::OpenHandoff(_)
            | ApprenticeCmd::ShowThreadAt(_)
            | ApprenticeCmd::MemoryFileAt(_)
            | ApprenticeCmd::MemoryVersionAt(_)
            | ApprenticeCmd::MemoryProposal(_)
            | ApprenticeCmd::Tier3SelectAt(_)
            | ApprenticeCmd::Tier3ApproveAt(_)
            | ApprenticeCmd::Tier3DenyAt(_)
            | ApprenticeCmd::Tier3CancelItemAt(_) => Category::Mouse,
            _ => Category::Apprentice,
        }
    }
}
