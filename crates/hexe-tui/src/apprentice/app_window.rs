//! The Apprentice window's app-side handling (AP2, `docs/ux/apprentice.md`
//! §3.3, §4, §8, §10): opening and hiding it (hiding denies every pending
//! send), the card buttons, the Import confirm, Copy, Open in Transmuter,
//! and the engine's Apprentice notices.
//!
//! Everything slow runs off the UI thread: the import plan and the write
//! are engine futures whose answers come back as
//! [`ApprenticeNotice`]s; the clipboard copy goes through the app's
//! clipboard path. Nothing here sends a request: approving hands the
//! decision to the engine's confirm queue, which re-cages before sending.

use hexe_core::apprentice::handoff::{DeleteError, DenyReason, HandoffKind, ImportPlan, Payload};
use hexe_core::apprentice::Tier;

use super::{AppState, Overlay};
use crate::action::{Action, ScrollDir};
use crate::apprentice::cards::{self, Card};
use crate::apprentice::{
    self, ApprenticeCmd as Cmd, Ask, CardButton, ComposeKind, Halted, LensTab, Window,
};
use crate::dialog::{self, Dialog};
use crate::engine::apprentice::ApprenticeNotice;
use crate::hit::HitTarget;
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;
use crate::tools::{AppRequest, ToolId};

/// Rows a page key scrolls the exchange by.
const PAGE: u16 = 5;

/// The run panel's clock interval.
const TIER3_TICK: std::time::Duration = std::time::Duration::from_secs(1);

/// The spinner's frame interval (the glyph vocabulary's).
const SPIN: std::time::Duration = crate::render_view::SPIN;

/// Most cells of the file stem the Import confirm's button shows.
const IMPORT_STEM_CELLS: u16 = 24;

impl AppState {
    /// Re-reads the engine's Apprentice snapshot (no engine: nothing).
    pub(super) fn refresh_apprentice(&mut self) {
        if let Some(engine) = &self.engine {
            let snapshot = engine.apprentice().snapshot();
            // AT9: the Tier-3 run snapshot rides the same refresh (one engine
            // read per coalesced notice; the views are a pure read of it).
            self.tier3_snapshot = engine.apprentice().tier3_snapshot();
            // Honesty (§7): a run against a remote endpoint uploads, so the
            // lens's trust line names that endpoint from now on.
            if let Some(d) = self
                .tier3_snapshot
                .upload_disclosure
                .as_ref()
                .filter(|d| d.leaves_box())
            {
                self.apprentice.remote_used = Some(cards::safe(d.endpoint_label(), 256));
            }
            self.apprentice_tier3_noticed();
            self.set_apprentice_snapshot(snapshot);
        }
    }

    /// True while the Tier-3 run panel is on screen (shown, or waiting
    /// beneath an overlay opened from it).
    pub(crate) fn tier3_panel_shown(&self) -> bool {
        matches!(&self.overlay, Some(Overlay::Apprentice(w)) if w.tier3.is_some())
            || self
                .apprentice
                .beneath
                .as_ref()
                .is_some_and(|w| w.tier3.is_some())
    }

    /// The live key that opens the run panel (`None`: palette or mouse).
    fn tier3_show_key(&self) -> Option<String> {
        self.labeler()
            .primary_full(&Action::Apprentice(Cmd::Tier3Show), &[])
    }

    /// What changed between two run snapshots that the operator must hear
    /// of when the panel is not on screen: a first request that waits (it
    /// is never auto-approved and the panel never opens by itself), and the
    /// run's end. Also keeps the panel's one-second clock armed.
    pub(crate) fn apprentice_tier3_noticed(&mut self) {
        let waiting = self.tier3_snapshot.approvals.len();
        let running = self.tier3_snapshot.running;
        let (before, was_running) = (
            self.apprentice.tier3_waiting,
            self.apprentice.tier3_was_running,
        );
        self.apprentice.tier3_waiting = waiting;
        self.apprentice.tier3_was_running = running;
        let shown = self.tier3_panel_shown();
        if before == 0 && waiting > 0 && !shown {
            let how = match self.tier3_show_key() {
                Some(k) => format!("{k} opens the run panel"),
                None => "click the run chip to answer".to_owned(),
            };
            let what = if waiting == 1 {
                "A run request waits for you".to_owned()
            } else {
                format!("{waiting} run requests wait for you")
            };
            self.toast(format!("{what} · {how}"), ToastLevel::Warn);
        } else if was_running && !running && !shown {
            if let Some(r) = &self.tier3_snapshot.last_report {
                self.toast(
                    format!("Autonomous run ended · {}", r.outcome.message()),
                    ToastLevel::Info,
                );
            }
        }
        self.apprentice_tier3_observe();
        // The clock: one tick a second while the panel shows a live run.
        if running && shown {
            if self.apprentice.tier3_tick_due.is_none() {
                self.apprentice.tier3_tick_due = Some(self.now() + TIER3_TICK);
            }
        } else {
            self.apprentice.tier3_tick_due = None;
        }
    }

    /// Brings the shown run panel in line with the snapshot just read: the
    /// settle table of the waiting rows (an approve only applies to a row
    /// that has been shown where it is for
    /// [`APPROVE_SETTLE`](crate::apprentice::tier3::APPROVE_SETTLE)), and an
    /// open detail whose request left the queue, which closes and says why.
    fn apprentice_tier3_observe(&mut self) {
        let now = self.now();
        let snap = &self.tier3_snapshot;
        let mut closed = None;
        if let Some(Overlay::Apprentice(win)) = &mut self.overlay {
            if let Some(panel) = &mut win.tier3 {
                closed = panel.observe(snap, now);
            }
        }
        if let Some(panel) = self
            .apprentice
            .beneath
            .as_mut()
            .and_then(|w| w.tier3.as_mut())
        {
            closed = closed.or(panel.observe(snap, now));
        }
        if let Some(note) = closed {
            self.toast(detail_closed_toast(note), ToastLevel::Warn);
            self.dirty = true;
        }
    }

    /// The screen changed size: the run panel's rows moved on screen, so no
    /// approve applies until they have been shown in place again.
    pub(crate) fn apprentice_tier3_unsettle(&mut self) {
        if let Some(Overlay::Apprentice(win)) = &mut self.overlay {
            if let Some(panel) = &mut win.tier3 {
                panel.unsettle();
            }
        }
        if let Some(panel) = self
            .apprentice
            .beneath
            .as_mut()
            .and_then(|w| w.tier3.as_mut())
        {
            panel.unsettle();
        }
        self.apprentice_tier3_observe();
    }

    /// Moves the run panel's clock on by a second (the app's timer; the
    /// engine's snapshot re-syncs it on every notice). A paused run counts
    /// its pause, never work.
    pub(super) fn apprentice_tier3_tick(&mut self, now: std::time::Instant) {
        let Some(due) = self.apprentice.tier3_tick_due else {
            return;
        };
        if due > now {
            return;
        }
        let shown = self.tier3_panel_shown();
        let snap = &mut self.tier3_snapshot;
        if !(snap.running && shown) {
            self.apprentice.tier3_tick_due = None;
            return;
        }
        if snap.paused {
            snap.paused_secs = Some(snap.paused_secs.unwrap_or(0).saturating_add(1));
        } else {
            snap.elapsed_secs = Some(snap.elapsed_secs.unwrap_or(0).saturating_add(1));
        }
        self.apprentice.tier3_tick_due = Some(now + TIER3_TICK);
        self.dirty = true;
    }

    /// The run as the lens states it (`None`: no run is starting or active).
    pub(super) fn tier3_run_brief(&self) -> Option<crate::tools::apprentice::RunBrief> {
        let snap = &self.tier3_snapshot;
        if !(snap.running || snap.starting) {
            return None;
        }
        let remote = snap
            .upload_disclosure
            .as_ref()
            .or(snap.planned_disclosure.as_ref())
            .filter(|d| d.leaves_box())
            .map(|d| cards::safe(d.endpoint_label(), 256));
        Some(crate::tools::apprentice::RunBrief {
            starting: snap.starting && !snap.running,
            paused: snap.paused,
            waiting: snap.approvals.len(),
            asks: crate::apprentice::tier3::asks_words(snap),
            remote,
            key: self.tier3_show_key(),
        })
    }

    /// Stores `snapshot` and derives what the window needs from it outside
    /// the render path: the Transmuter chain of every recipe (built through
    /// the ops registry, so never while drawing) and whether the server ran.
    pub(crate) fn set_apprentice_snapshot(
        &mut self,
        snapshot: crate::engine::apprentice::ApprenticeSnapshot,
    ) {
        // Where the data went this session, for the lens's trust line (§7):
        // a client that connected (even one gone between two snapshots: its
        // `connected` row), a remote model that got a prompt (it answers,
        // or the thread grew while it was the endpoint).
        let client =
            snapshot.clients > 0 || snapshot.activity.iter().any(|a| a.kind == "connected");
        let remote = snapshot.driver.remote
            && snapshot.running
            && (apprentice::answering(&snapshot)
                || snapshot.thread.len() > self.apprentice_snapshot.thread.len());
        let endpoint = snapshot
            .driver
            .endpoint_label
            .as_deref()
            .filter(|_| remote)
            .map(|e| cards::safe(e, 256));
        let extras = &mut self.apprentice;
        extras.ran |= snapshot.running;
        extras.client_seen |= client;
        if endpoint.is_some() {
            extras.remote_used = endpoint;
        }
        if snapshot.running {
            extras.halted = None;
            extras.unavailable = None;
        }
        extras
            .chains
            .retain(|id, _| snapshot.handoffs.iter().any(|h| h.id == *id));
        for h in snapshot.handoffs.iter() {
            if let Payload::Recipe(r) = &h.payload {
                extras
                    .chains
                    .entry(h.id)
                    .or_insert_with(|| apprentice::chain_for(&r.steps));
            }
        }
        let (refused, dropped) = (
            self.apprentice_snapshot.handoffs_refused,
            self.apprentice_snapshot.handoffs_dropped,
        );
        self.apprentice_snapshot = snapshot;
        self.dirty = true;
        // QC4: whether a Cast card can open on the focused request.
        self.cast_card_focus();
        self.apprentice_pin(false);
        // AP3: the lens shows the same snapshot.
        self.apprentice_sync_lens();
        // The spinner turns while an answer runs (a timer of the app, so
        // rendering stays a pure read).
        if apprentice::answering(&self.apprentice_snapshot) {
            if self.apprentice.spin_due.is_none() {
                self.apprentice.spin_due = Some(self.now() + SPIN);
            }
        } else {
            self.apprentice.spin_due = None;
        }
        // The hard cap is never silent (AP1 QA-1606): a refused handoff
        // means the agent's work was not kept.
        let snap = &self.apprentice_snapshot;
        if snap.handoffs_refused > refused {
            self.toast(
                "Handoff refused · answer the waiting ones",
                ToastLevel::Warn,
            );
        } else if snap.handoffs_dropped > dropped {
            let kept = snap.handoffs.len();
            self.toast(
                format!("Oldest handoffs dropped · {kept} kept"),
                ToastLevel::Info,
            );
        }
        // QC4: a Quick Cast ask waiting for its Cast card.
        self.cast_ask_progress();
    }

    /// Pins the focus of the shown window (and of one waiting beneath a
    /// stacked overlay) to a card shown now, so an arriving handoff never
    /// takes it (and `y`) from the card the user reads; ids, not positions.
    fn apprentice_pin(&mut self, opening: bool) {
        let (cards, _) = cards::shown(&self.apprentice_snapshot, &self.apprentice);
        let now = self.now();
        if let Some(Overlay::Apprentice(win)) = &mut self.overlay {
            win.pin(&cards, opening, now);
        }
        if let Some(win) = &mut self.apprentice.beneath {
            win.pin(&cards, false, now);
        }
    }

    /// An engine notice of the Apprentice.
    pub(super) fn apprentice_notice(&mut self, notice: ApprenticeNotice) {
        match notice {
            // ST4: a facade queued a `ui_snapshot` / `ui_act` request.
            ApprenticeNotice::UiTree => self.serve_ui_requests(),
            ApprenticeNotice::ImportPlanned { handoff, plan } => {
                self.refresh_apprentice();
                self.apprentice_planned(handoff, plan);
            }
            ApprenticeNotice::Imported { handoff, result } => {
                if self.apprentice.importing == Some(handoff) {
                    self.apprentice.importing = None;
                }
                self.refresh_apprentice();
                match result {
                    Ok(file) => self.toast(format!("Imported recipes/{file}"), ToastLevel::Success),
                    Err(e) if e.contains("already exists") => self.toast(
                        "Import failed · name taken just now · try again",
                        ToastLevel::Error,
                    ),
                    Err(e) => self.toast(
                        format!("Import failed · {}", cards::safe(&e, 200)),
                        ToastLevel::Error,
                    ),
                }
            }
            ApprenticeNotice::Tier3Started(result) => {
                self.refresh_apprentice();
                self.apprentice_tier3_started(result);
            }
            ApprenticeNotice::MemoryFile(view) => {
                self.apprentice.memory_file = Some(view);
                self.refresh_apprentice();
            }
            ApprenticeNotice::MemoryDone { what, result } => {
                // The open file changed: open its current text again.
                if let (Some(f), Some(e)) = (self.apprentice.memory_file.take(), &self.engine) {
                    e.apprentice().memory_open(f.file.clone(), None);
                }
                self.refresh_apprentice();
                match result {
                    Ok(detail) => self.toast(cards::safe(&detail, 120), ToastLevel::Info),
                    Err(e) => self.toast(
                        format!("Memory {what} failed · {}", cards::safe(&e, 120)),
                        ToastLevel::Error,
                    ),
                }
            }
            _ => self.refresh_apprentice(),
        }
    }

    /// App-level Apprentice actions (the window is not shown): Toggle opens
    /// it, Start / Halt act from anywhere, the rest open it and act there.
    pub(super) fn apprentice_global(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Toggle => self.apprentice_open(),
            Cmd::Start => {
                self.apprentice_start(Tier::ReadOnly);
                self.apprentice_open();
            }
            Cmd::StartTier2 => self.apprentice_ask_tier2(true),
            Cmd::Halt => self.apprentice_halt(),
            Cmd::ObserveToggle => self.apprentice_observe_toggle(),
            Cmd::ClearFinished => self.apprentice_ask_clear(),
            // AP3: the lens (Go to Apprentice, a view, the window's zoom).
            Cmd::Show | Cmd::Zoom => self.apprentice_show_lens(None, None),
            Cmd::View(t) => self.apprentice_show_lens(Some(t), None),
            // A press of the lens detail's card (the lens maps its keys to
            // the press of the card it shows).
            Cmd::Press(id, which) if self.apprentice_lens_shown() => {
                self.apprentice_lens_press(id, which);
            }
            Cmd::OpenHandoff(id) => self.apprentice_show_lens(Some(LensTab::Inbox), Some(id)),
            // The lens's own keys from elsewhere (the palette): open it.
            Cmd::ViewNext | Cmd::ViewPrev | Cmd::Open | Cmd::Peek | Cmd::Select(_)
                if !self.apprentice_lens_shown() =>
            {
                self.apprentice_show_lens(None, None);
            }
            Cmd::ViewNext | Cmd::ViewPrev | Cmd::Open | Cmd::Peek | Cmd::Select(_) => {}
            // The lens's card keys with no card to act on: nothing (never
            // the window, which would show another card).
            _ if self.apprentice_lens_shown()
                && matches!(
                    cmd,
                    Cmd::Import
                        | Cmd::Copy
                        | Cmd::OpenTransmuter
                        | Cmd::Accept
                        | Cmd::Discard
                        | Cmd::Delete
                        | Cmd::DenySend
                        | Cmd::ButtonNext
                        | Cmd::ButtonPrev
                        | Cmd::FocusCard(_)
                ) => {}
            // Stopping needs no window: the answer is the user's (§4.6).
            Cmd::Stop => self.apprentice_stop(),
            // AP6 threads: a task needs the prompt's text, in the window.
            Cmd::NewTask => {
                self.apprentice_open();
                self.toast(
                    "Type the task in the prompt, then start it",
                    ToastLevel::Info,
                );
            }
            Cmd::ThreadNext
            | Cmd::ThreadPrev
            | Cmd::ShowThreadAt(_)
            | Cmd::CloseTask
            | Cmd::DeleteThread
            | Cmd::NewMainThread
            | Cmd::MemoryWipe => self.apprentice_thread_cmd(cmd),
            // The memory view's keys from elsewhere open it.
            Cmd::MemoryRevert
            | Cmd::MemoryDelete
            | Cmd::MemoryFileAt(_)
            | Cmd::MemoryVersionAt(_) => {
                self.apprentice_show_lens(Some(LensTab::Memory), None);
            }
            Cmd::MemoryProposal(id) if !self.apprentice_lens_shown() => {
                self.apprentice_show_lens(Some(LensTab::Memory), None);
                let _ = self.run_in(
                    ToolId::Apprentice,
                    &Action::Apprentice(Cmd::MemoryProposal(id)),
                );
            }
            // Approving needs the card on screen and focused: from a hidden
            // window (the palette) it only shows the window (§8). Sending
            // needs the prompt on screen too. Every other card key too
            // (QA-1823): a palette row never acts on a card not yet seen.
            Cmd::ApproveSend
            | Cmd::Send
            | Cmd::Import
            | Cmd::Copy
            | Cmd::OpenTransmuter
            | Cmd::Accept
            | Cmd::Discard
            | Cmd::Delete
            | Cmd::DenySend => self.apprentice_open(),
            // AT9: the Tier-3 panel. `Tier3Show` opens it; any other Tier-3
            // command opens it first (from the palette / a hidden window) then
            // acts, mirroring the AP6 `other` arm but on the Tier-3 window.
            Cmd::Tier3Show => self.apprentice_open_tier3(),
            // Approving needs the request on screen (the ordinary window's
            // QA-1823 rule): from a hidden panel these only show it, on the
            // approvals view, and act on the next key.
            Cmd::Tier3Approve | Cmd::Tier3ApproveAll | Cmd::Tier3AllowAlways => {
                self.apprentice_open_tier3();
                self.apprentice_overlay_action(&Action::Apprentice(Cmd::Tier3Tab(
                    crate::apprentice::Tier3Tab::Approvals,
                )));
            }
            cmd if cmd.is_tier3() => {
                self.apprentice_open_tier3();
                self.apprentice_overlay_action(&Action::Apprentice(cmd));
            }
            other => {
                self.apprentice_open();
                self.apprentice_overlay_action(&Action::Apprentice(other));
            }
        }
    }

    /// Opens the Apprentice window on the **Tier-3 autonomous-run panel** (AT9),
    /// refreshing the snapshot first. The panel comes back as it was left (its
    /// sub-view, row, queued goals and typed line), whether the window was
    /// hidden on it or the ordinary window was shown in between.
    pub(super) fn apprentice_open_tier3(&mut self) {
        // The ordinary window is on screen: leaving it follows its own rule
        // (hiding denies what it shows as pending), then this panel opens.
        if matches!(&self.overlay, Some(Overlay::Apprentice(w)) if w.tier3.is_none()) {
            self.apprentice_hide();
        }
        self.refresh_apprentice();
        let mut win = std::mem::take(&mut self.apprentice.parked);
        if win.tier3.is_none() {
            win.tier3 = Some(std::mem::take(&mut self.apprentice.tier3_parked));
        }
        win.on_prompt = false;
        if let Some(panel) = &mut win.tier3 {
            // Nothing was on screen while the panel was hidden: every
            // waiting row starts its settle time now, and an old note goes.
            panel.unsettle();
            panel.note = None;
            panel.clamp(&self.tier3_snapshot);
        }
        self.overlay = Some(Overlay::Apprentice(win));
        self.dirty = true;
        // The panel is on screen now: its clock ticks, the lens agrees.
        self.apprentice_tier3_noticed();
    }

    /// The furthest the open request detail scrolls at the last drawn size.
    fn apprentice_tier3_detail_max(&self, panel: &crate::apprentice::Tier3Panel) -> u16 {
        self.overlay_screen()
            .and_then(crate::apprentice::tier3::placement)
            .map_or(0, |place| {
                crate::apprentice::tier3::detail_scroll_max(
                    &self.theme,
                    &self.tier3_snapshot,
                    panel,
                    place,
                )
            })
    }

    /// Handles an action while a **Tier-3** Apprentice window holds focus (AT9).
    /// Reads the bytes-free [`Tier3Snapshot`](crate::engine::apprentice::Tier3Snapshot)
    /// and routes controls to the AT8 `EngineHandle::apprentice()` command
    /// surface; it never sends or approves by itself. Fail-closed: `Esc`
    /// (leaving) hides the window, which denies every parked approval.
    ///
    /// The panel is not a trap: halt, the palette, help, the quick menus,
    /// quit, the window toggle and the lens key reach their own handlers
    /// (the panel waits beneath an overlay opened from it, nothing denied),
    /// and a palette row that is not the panel's leaves it first.
    pub(super) fn apprentice_tier3_action(&mut self, action: &Action) {
        let Some(Overlay::Apprentice(win)) = &self.overlay else {
            return;
        };
        let win = win.clone();
        let Some(mut panel) = win.tier3.clone() else {
            return;
        };
        let snap = self.tier3_snapshot.clone();

        // A typed line owns the keys while it is open (the chain is a bare
        // text field then, so every printable key arrives as `Key`).
        if let Some(compose) = &mut panel.compose {
            // A text field reads `Enter` itself (the text-entry stop): it
            // arrives as a key, and submits the line.
            let enter = matches!(action, Action::Key(c)
                if c.key == crate::keymap::chord::Key::Enter
                    && c.mods == crate::keymap::Mods::NONE);
            match action {
                Action::Key(_) if !enter => {
                    compose.input.handle(action);
                    self.apprentice_tier3_put(win, panel);
                    return;
                }
                // One line: pasted line breaks become single spaces.
                Action::Paste(text) => {
                    let lines: Vec<&str> = text
                        .split(['\r', '\n'])
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .collect();
                    let line = lines.join(" ");
                    compose.input.handle(&Action::Paste(line));
                    // QA-2442: joined lines are said, before Enter sends.
                    if lines.len() > 1 {
                        self.toast(
                            format!("{} lines pasted as one · check it first", lines.len()),
                            ToastLevel::Warn,
                        );
                    }
                    // A line holds only so much: a cut paste says so (it is
                    // never sent short without a word).
                    if compose.input.truncated() {
                        self.toast(
                            format!(
                                "Pasted text cut at {} bytes · the line holds no more",
                                crate::apprentice::prompt::MAX_PROMPT
                            ),
                            ToastLevel::Warn,
                        );
                    }
                    self.apprentice_tier3_put(win, panel);
                    return;
                }
                Action::Apprentice(Cmd::Tier3Submit) | Action::Confirm | Action::Key(_) => {
                    let text = compose.input.text().trim().to_owned();
                    let kind = compose.kind;
                    if !text.is_empty() && self.apprentice_tier3_submit(kind, &text, &mut panel) {
                        panel.compose = None;
                    }
                    self.apprentice_tier3_put(win, panel);
                    return;
                }
                Action::Apprentice(Cmd::Tier3ComposeCancel) | Action::Cancel => {
                    panel.compose = None;
                    self.apprentice_tier3_put(win, panel);
                    return;
                }
                _ => {}
            }
        }

        // The open request detail: `Esc` goes back to the list (it never
        // hides the panel from here, so it never denies by surprise), the
        // row keys scroll the request.
        if panel.detail.is_some() {
            let max = self.apprentice_tier3_detail_max(&panel);
            let scroll = match action {
                Action::ScrollDown | Action::Apprentice(Cmd::Tier3SelNext) => Some(true),
                Action::ScrollUp | Action::Apprentice(Cmd::Tier3SelPrev) => Some(false),
                Action::Scroll { at, dir } if at.target == Some(HitTarget::Overlay) => match dir {
                    ScrollDir::Down => Some(true),
                    ScrollDir::Up => Some(false),
                    _ => None,
                },
                _ => None,
            };
            if let Some(forward) = scroll {
                panel.scroll_detail(forward, max);
                self.apprentice_tier3_put(win, panel);
                return;
            }
            if matches!(action, Action::Cancel | Action::Confirm) {
                panel.close_detail(&snap);
                self.apprentice_tier3_put(win, panel);
                return;
            }
        }

        match action {
            // `Enter` on a waiting request opens it in full (reading never
            // approves).
            Action::Confirm
                if panel.tab == crate::apprentice::Tier3Tab::Approvals
                    && !snap.approvals.is_empty() =>
            {
                panel.toggle_detail(&snap);
            }
            // Leaving the window (Esc, the window's own toggle) hides it,
            // denying every parked approval.
            Action::Cancel | Action::Apprentice(Cmd::Toggle) => {
                self.apprentice_tier3_put(win, panel);
                self.apprentice_hide();
                return;
            }
            // App-level surfaces open above the panel, which waits beneath
            // (nothing is denied) and returns when they close. Quit asks
            // first; confirming it denies what is parked.
            Action::CommandPalette
            | Action::Help
            | Action::Quit
            | Action::Shell(
                crate::shell::quick_menu::ShellCmd::GoMenu
                | crate::shell::quick_menu::ShellCmd::ModeMenu
                | crate::shell::quick_menu::ShellCmd::SpaceMenu,
            ) => {
                self.apprentice_tier3_put(win, panel);
                self.apprentice_stack();
                self.apply_global(action.clone());
                if self.overlay.is_none() {
                    self.apprentice_restore();
                }
                return;
            }
            // The panic button works from inside the panel too.
            Action::Apprentice(Cmd::Halt) => {
                self.apprentice_tier3_put(win, panel);
                self.apprentice_halt();
                return;
            }
            // The lens (`z`): leaving the panel for it denies what is parked.
            Action::Apprentice(Cmd::Zoom | Cmd::Show) => {
                self.apprentice_tier3_put(win, panel);
                self.apprentice_hide();
                self.apprentice_show_lens(None, None);
                return;
            }
            Action::Apprentice(Cmd::View(tab)) => {
                self.apprentice_tier3_put(win, panel);
                self.apprentice_hide();
                self.apprentice_show_lens(Some(*tab), None);
                return;
            }
            Action::FocusNext => panel.step_tab(true),
            Action::FocusPrev => panel.step_tab(false),
            Action::ScrollDown => panel.move_sel(&snap, true),
            Action::ScrollUp => panel.move_sel(&snap, false),
            Action::Scroll { at, dir } if at.target == Some(HitTarget::Overlay) => match dir {
                ScrollDir::Down => panel.move_sel(&snap, true),
                ScrollDir::Up => panel.move_sel(&snap, false),
                _ => {}
            },
            // The ordinary window's `y` / `n` actions mean the same here,
            // should a keymap bind them in this panel.
            Action::Apprentice(Cmd::ApproveSend) => {
                self.apprentice_tier3_cmd(Cmd::Tier3Approve, &mut panel, &snap);
            }
            Action::Apprentice(Cmd::DenySend) => {
                self.apprentice_tier3_cmd(Cmd::Tier3Deny, &mut panel, &snap);
            }
            Action::Apprentice(cmd) if cmd.is_tier3() => {
                if self.apprentice_tier3_cmd(*cmd, &mut panel, &snap) == After::Consent {
                    self.apprentice_tier3_put(win, panel);
                    self.apprentice_ask_consent(true);
                    return;
                }
            }
            // Any other Apprentice action (the palette, a global chord), and
            // a palette row of another tool: leave the panel (hiding denies
            // what is parked) and run it where it belongs.
            Action::Apprentice(cmd) if is_app_level(*cmd) || self.from_palette => {
                let cmd = *cmd;
                self.apprentice_tier3_put(win, panel);
                self.apprentice_hide();
                self.apprentice_global(cmd);
                return;
            }
            other if self.from_palette && other.is_bindable() => {
                let other = other.clone();
                self.apprentice_tier3_put(win, panel);
                self.apprentice_hide();
                self.apply(other);
                return;
            }
            _ => {}
        }
        self.apprentice_tier3_put(win, panel);
    }

    /// Routes one Tier-3 command to the engine and/or the local panel, and
    /// says what happened: a control that could not act names why (no false
    /// confirmation, nothing dropped silently).
    fn apprentice_tier3_cmd(
        &mut self,
        cmd: Cmd,
        panel: &mut crate::apprentice::Tier3Panel,
        snap: &crate::engine::apprentice::Tier3Snapshot,
    ) -> After {
        const NO_RUN: &str = "No run is active";
        // A note is about the input before this one.
        panel.note = None;
        match cmd {
            Cmd::Tier3Tab(t) => panel.set_tab(t),
            Cmd::Tier3TabNext => panel.step_tab(true),
            Cmd::Tier3TabPrev => panel.step_tab(false),
            Cmd::Tier3SelNext => panel.move_sel(snap, true),
            Cmd::Tier3SelPrev => panel.move_sel(snap, false),
            Cmd::Tier3SelectAt(i) => {
                panel.sel = i;
                panel.clamp(snap);
            }
            Cmd::Tier3Start => return self.apprentice_tier3_start(panel),
            Cmd::Tier3Pause => {
                if !self.apprentice_tier3_engine(|e| e.apprentice().tier3_pause()) {
                    self.toast(NO_RUN, ToastLevel::Info);
                }
            }
            Cmd::Tier3Resume => {
                if !self.apprentice_tier3_engine(|e| e.apprentice().tier3_resume()) {
                    self.toast(NO_RUN, ToastLevel::Info);
                }
            }
            Cmd::Tier3Stop => {
                let parked = snap.approvals.len();
                if self.apprentice_tier3_engine(|e| e.apprentice().tier3_stop()) {
                    self.toast(
                        match parked {
                            0 => "Run stopped".to_owned(),
                            n => format!("Run stopped · {n} pending denied"),
                        },
                        ToastLevel::Warn,
                    );
                } else {
                    self.toast(NO_RUN, ToastLevel::Info);
                }
            }
            Cmd::Tier3Approve | Cmd::Tier3Deny => {
                let approve = cmd == Cmd::Tier3Approve;
                // The open detail's request, else the selected row's.
                match panel.selected_approval(snap) {
                    Some(id) => self.apprentice_tier3_answer(id, approve, panel, snap),
                    // A request waits but is not on screen: show it first, so
                    // a key never decides a request the user is not reading.
                    None if !snap.approvals.is_empty() => {
                        panel.set_tab(crate::apprentice::Tier3Tab::Approvals);
                        self.toast("Read the request, then answer it", ToastLevel::Info);
                    }
                    None => {}
                }
            }
            Cmd::Tier3ApproveAt(id) => self.apprentice_tier3_answer(id, true, panel, snap),
            Cmd::Tier3DenyAt(id) => self.apprentice_tier3_answer(id, false, panel, snap),
            // Approve all / allow always say yes to more than one request,
            // so, like a single approve, they need the requests on screen:
            // from another view they only show them (deny all never needs
            // that, it sends nothing).
            Cmd::Tier3ApproveAll | Cmd::Tier3AllowAlways
                if panel.tab != crate::apprentice::Tier3Tab::Approvals
                    && !snap.approvals.is_empty() =>
            {
                panel.set_tab(crate::apprentice::Tier3Tab::Approvals);
                self.toast("Read the request, then answer it", ToastLevel::Info);
            }
            // Approve all answers every waiting row: each must have settled
            // where it is shown (a row that just arrived or moved has not
            // been read). Deny all needs no such wait: it sends nothing.
            Cmd::Tier3ApproveAll
                if panel.detail.is_some()
                    || !snap
                        .approvals
                        .iter()
                        .all(|a| panel.settled(a.id, self.now())) =>
            {
                if panel.detail.is_some() {
                    // The footer is not drawn over the detail: say it here.
                    self.toast(
                        "Approve all ignored · it answers from the list",
                        ToastLevel::Warn,
                    );
                } else {
                    panel.note = Some(crate::apprentice::tier3::PanelNote::ApproveIgnored);
                }
            }
            Cmd::Tier3ApproveAll | Cmd::Tier3DenyAll => {
                let approve = cmd == Cmd::Tier3ApproveAll;
                let ids: Vec<u64> = snap.approvals.iter().map(|a| a.id).collect();
                let n = ids.len();
                if n > 0
                    && self.apprentice_tier3_engine(move |e| {
                        e.apprentice().tier3_approval_batch(ids, approve)
                    })
                {
                    self.toast(
                        if approve {
                            format!("{n} approved · each is still scope-caged")
                        } else {
                            format!("{n} denied · nothing was sent")
                        },
                        ToastLevel::Warn,
                    );
                }
            }
            Cmd::Tier3AllowAlways => {
                // Only while a request waits (the control is drawn only
                // then): from the palette with nothing waiting it sets
                // nothing and says so.
                if snap.approvals.is_empty() {
                    self.toast(
                        "Allow always not set · nothing is waiting",
                        ToastLevel::Info,
                    );
                } else if !snap.rules.is_empty() {
                    self.toast("Allow always is already on", ToastLevel::Info);
                } else if self.apprentice_tier3_engine(|e| {
                    e.apprentice()
                        .tier3_allow_always(hexe_core::apprentice::tier3::AllowAlways::any())
                }) {
                    // What the rule does and does not do: it covers what
                    // comes next (still scope-caged) and never releases what
                    // already waits, which the operator was shown one by one.
                    let n = snap.approvals.len();
                    self.toast(
                        format!("Allow always on for new requests · {n} waiting still ask"),
                        ToastLevel::Warn,
                    );
                } else {
                    self.toast("Allow always not set · no run is active", ToastLevel::Warn);
                }
            }
            Cmd::Tier3CancelItem => {
                if let Some(id) = panel.selected_intent(snap) {
                    self.apprentice_tier3_cancel_item(id);
                } else if snap.running {
                    panel.set_tab(crate::apprentice::Tier3Tab::Plan);
                }
            }
            Cmd::Tier3CancelItemAt(id) => self.apprentice_tier3_cancel_item(id),
            Cmd::Tier3Compose(kind) => {
                if kind == ComposeKind::Message && !snap.running {
                    self.toast("No run is active · nothing to message", ToastLevel::Info);
                } else if snap.starting && !snap.running {
                    self.toast(
                        "The run is starting · add the goal once it runs",
                        ToastLevel::Info,
                    );
                } else {
                    panel.compose = Some(crate::apprentice::tier3::Compose {
                        kind,
                        input: crate::apprentice::PromptInput::default(),
                    });
                }
            }
            Cmd::Tier3ComposeCancel => panel.compose = None,
            Cmd::Tier3Detail => {
                if snap.approvals.is_empty() {
                    self.toast("Nothing is waiting", ToastLevel::Info);
                } else {
                    panel.set_tab(crate::apprentice::Tier3Tab::Approvals);
                    panel.clamp(snap);
                    panel.toggle_detail(snap);
                }
            }
            Cmd::Tier3ClearRules => {
                if snap.rules.is_empty() {
                    self.toast("No allow-always rule is set", ToastLevel::Info);
                } else if self.apprentice_tier3_engine(|e| e.apprentice().tier3_clear_rules()) {
                    self.toast(
                        "Allow always cleared · requests ask again",
                        ToastLevel::Info,
                    );
                } else {
                    self.toast(NO_RUN, ToastLevel::Info);
                }
            }
            Cmd::Tier3ClearGoals if !panel.goals.is_empty() => {
                panel.goals.clear();
                self.toast("Queued goals cleared", ToastLevel::Info);
            }
            _ => {}
        }
        After::Nothing
    }

    /// An answer to waiting request `id` from the panel (a key, a row's own
    /// button, the bar's): the one way an approve reaches the engine.
    ///
    /// - With a request open in full, only **that** request can be answered
    ///   (the detail is of one id), and the answer closes the detail: the
    ///   list comes back, nothing else is shown as "the request".
    /// - From the list, an **approve** applies only to a row that has been
    ///   shown where it is for the settle time; one that arrives sooner (a
    ///   repeated key or click after the rows moved) is ignored and a muted
    ///   line says so. A **deny** is immediate: denying sends nothing.
    fn apprentice_tier3_answer(
        &mut self,
        id: u64,
        approve: bool,
        panel: &mut crate::apprentice::Tier3Panel,
        snap: &crate::engine::apprentice::Tier3Snapshot,
    ) {
        use crate::apprentice::tier3::PanelNote;
        if let Some(open) = panel.detail {
            // A stale control of the list (not what is on screen), or an
            // approve before the detail has been on screen for the settle
            // time (`Enter y` on a row that just slid under the selection).
            if open != id || (approve && !panel.settled(id, self.now())) {
                if approve {
                    // The footer is not drawn over the detail: say it here.
                    self.toast("Approve ignored · read the request first", ToastLevel::Warn);
                }
                return;
            }
            self.apprentice_tier3_decide(id, approve);
            panel.close_detail(snap);
            return;
        }
        if approve {
            if panel.tab != crate::apprentice::Tier3Tab::Approvals {
                panel.set_tab(crate::apprentice::Tier3Tab::Approvals);
                self.toast("Read the request, then answer it", ToastLevel::Info);
                return;
            }
            if !panel.settled(id, self.now()) {
                panel.note = Some(PanelNote::ApproveIgnored);
                return;
            }
        }
        self.apprentice_tier3_decide(id, approve);
    }

    /// Approves or denies parked request `id` and says so (or that it is no
    /// longer waiting).
    fn apprentice_tier3_decide(&mut self, id: u64, approve: bool) {
        let waiting = self.tier3_snapshot.approvals.iter().any(|a| a.id == id);
        let acted = waiting
            && self.apprentice_tier3_engine(move |e| {
                if approve {
                    e.apprentice().tier3_approve(id)
                } else {
                    e.apprentice().tier3_deny(id)
                }
            });
        let (text, level) = match (acted, approve) {
            (true, true) => ("Approved · sent if in scope", ToastLevel::Info),
            (true, false) => ("Denied · not sent", ToastLevel::Info),
            (false, _) => ("That request is no longer waiting", ToastLevel::Warn),
        };
        self.toast(text, level);
    }

    /// Cancels work item `id` of the run and says so.
    fn apprentice_tier3_cancel_item(&mut self, id: u64) {
        use hexe_core::apprentice::tier3::IntentStatus as S;
        // What the cancel does depends on where the item is; the toast says
        // that, never a bare "cancelled" for something still in hand.
        let status = self
            .tier3_snapshot
            .intents
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.status);
        if matches!(status, Some(S::Observed | S::Failed)) {
            self.toast("That work item already finished", ToastLevel::Info);
            return;
        }
        if self.apprentice_tier3_engine(move |e| e.apprentice().tier3_control_work_item(id)) {
            let text = match status {
                Some(S::Claimed) => {
                    "Stopping work item · its waiting request is denied · a sent one finishes"
                }
                _ => "Work item cancelled · it will not run",
            };
            self.toast(text, ToastLevel::Info);
        } else {
            self.toast("No run is active", ToastLevel::Info);
        }
    }

    /// Runs `f` against the engine (`false` without one), then re-reads the
    /// Tier-3 snapshot so the view shows the result at once (the coalescing
    /// notice also arrives). Returns what the engine said: whether a run was
    /// there to act on.
    fn apprentice_tier3_engine(
        &mut self,
        f: impl FnOnce(&crate::engine::EngineHandle) -> bool,
    ) -> bool {
        let acted = self.engine.as_ref().is_some_and(f);
        self.refresh_apprentice();
        acted
    }

    /// Submits the typed line: a mid-run message, a goal added to the run, or
    /// (before a run) a goal queued for Start. Neither is a send path.
    /// Returns whether the line was taken (else it stays open with its text
    /// and a toast says why).
    fn apprentice_tier3_submit(
        &mut self,
        kind: ComposeKind,
        text: &str,
        panel: &mut crate::apprentice::Tier3Panel,
    ) -> bool {
        let owned = text.to_owned();
        match kind {
            ComposeKind::Message => {
                if self.apprentice_tier3_engine(move |e| {
                    e.apprentice().tier3_interrupt_and_message(owned)
                }) {
                    self.toast(
                        "Message queued · the planner reads it next round",
                        ToastLevel::Info,
                    );
                    true
                } else {
                    self.toast("Not delivered · no run is active", ToastLevel::Warn);
                    false
                }
            }
            ComposeKind::Goal => {
                let added = self.engine.as_ref().and_then(|e| {
                    e.apprentice().tier3_inject_goal(
                        text,
                        hexe_core::apprentice::GoalKind::Qualitative,
                        0,
                    )
                });
                self.refresh_apprentice();
                if added.is_some() {
                    self.toast("Goal added to the run", ToastLevel::Info);
                    true
                } else if panel.queue_goal(text) {
                    // No run: the goal waits here and seeds the next Start.
                    self.toast(
                        "Goal queued · Start seeds the run with it",
                        ToastLevel::Info,
                    );
                    true
                } else {
                    self.toast(
                        format!(
                            "Not queued · {} goals at most · clear some",
                            crate::apprentice::tier3::MAX_DRAFT_GOALS
                        ),
                        ToastLevel::Warn,
                    );
                    false
                }
            }
        }
    }

    /// The run panel's **Start** (AT9): a deliberate operator action that
    /// begins an autonomous Tier-3 run of the queued goals against the
    /// configured model endpoint through
    /// `EngineHandle::apprentice().tier3_start_configured` (the AP6 driver's
    /// transport, the AT10 remote gate, the AT7 policy, the ScopeCage).
    /// Nothing starts without a goal, a configured endpoint, `allow_remote`
    /// for a remote one and this session's consent to it; each refusal says
    /// which. The outcome arrives as `ApprenticeNotice::Tier3Started`.
    fn apprentice_tier3_start(&mut self, panel: &mut crate::apprentice::Tier3Panel) -> After {
        use crate::engine::apprentice::{Tier3Goal, Tier3StartError as E};
        let Some(engine) = self.engine.clone() else {
            self.toast("Not started · no project is open", ToastLevel::Warn);
            return After::Nothing;
        };
        if self.tier3_snapshot.running || self.tier3_snapshot.starting {
            self.toast("A run is already active", ToastLevel::Info);
            return After::Nothing;
        }
        // A run with no goal has nothing to do: ask for one here.
        if panel.goals.is_empty() {
            panel.set_tab(crate::apprentice::Tier3Tab::Run);
            panel.compose = Some(crate::apprentice::tier3::Compose {
                kind: ComposeKind::Goal,
                input: crate::apprentice::PromptInput::default(),
            });
            self.toast("Type a goal first · the run needs one", ToastLevel::Info);
            return After::Nothing;
        }
        let goals = panel.goals.iter().map(Tier3Goal::qualitative).collect();
        let outcome = engine.apprentice().tier3_start_configured(goals);
        self.refresh_apprentice();
        let warn = |s: &mut Self, text: String| s.toast(text, ToastLevel::Warn);
        match outcome {
            Ok(()) => self.toast("Starting the autonomous run…", ToastLevel::Info),
            Err(E::NeedsConsent) => return After::Consent,
            Err(E::RemoteNotAllowed { label }) => {
                // The verdict first, the (possibly long) host cut in the
                // middle so its port stays.
                let ep = apprentice::ellipsize_middle(&cards::safe(&label, 256), 22);
                warn(
                    self,
                    format!("Not started · allow_remote is off · remote {ep}"),
                );
            }
            Err(E::Unconfigured) => warn(
                self,
                "Not started · no model endpoint is configured".to_owned(),
            ),
            Err(E::NoProject) => warn(self, "Not started · no project is open".to_owned()),
            Err(E::AlreadyRunning) => self.toast("A run is already active", ToastLevel::Info),
            Err(e @ (E::NoGoals | E::Refused(_))) => warn(
                self,
                format!("Not started · {}", cards::safe(&e.to_string(), 200)),
            ),
        }
        After::Nothing
    }

    /// The engine's answer to Start: the run is up (its queued goals are now
    /// the run's), or why not (they stay queued).
    fn apprentice_tier3_started(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if let Some(Overlay::Apprentice(w)) = &mut self.overlay {
                    if let Some(p) = &mut w.tier3 {
                        p.goals.clear();
                    }
                }
                let extras = &mut self.apprentice;
                extras.tier3_parked.goals.clear();
                for w in [Some(&mut extras.parked), extras.beneath.as_mut()]
                    .into_iter()
                    .flatten()
                {
                    if let Some(p) = &mut w.tier3 {
                        p.goals.clear();
                    }
                }
                let remote = self
                    .tier3_snapshot
                    .upload_disclosure
                    .as_ref()
                    .filter(|d| d.leaves_box())
                    .map(|d| {
                        apprentice::ellipsize_middle(&cards::safe(d.endpoint_label(), 256), 22)
                    });
                match remote {
                    Some(ep) => self.toast(
                        format!("Run started · uploads to remote {ep}"),
                        ToastLevel::Warn,
                    ),
                    None => self.toast("Autonomous run started", ToastLevel::Info),
                }
            }
            Err(why) => self.toast(
                format!("Run not started · {}", cards::safe(&why, 200)),
                ToastLevel::Warn,
            ),
        }
        self.dirty = true;
    }

    /// Denies every approval parked on the Tier-3 run (hide, quit: leaving
    /// never approves). The run itself keeps going. Returns how many.
    pub(super) fn apprentice_tier3_deny_parked(&mut self, reason: DenyReason) -> usize {
        let Some(engine) = self.engine.clone() else {
            return 0;
        };
        let ids: Vec<u64> = engine
            .apprentice()
            .tier3_approvals()
            .into_iter()
            .map(|a| a.id)
            .collect();
        let n = ids.len();
        if n > 0 {
            engine.apprentice().tier3_deny_for(ids, reason);
        }
        self.refresh_apprentice();
        n
    }

    /// Writes the Tier-3 window state back into the overlay.
    fn apprentice_tier3_put(&mut self, mut win: Window, mut panel: crate::apprentice::Tier3Panel) {
        // A command may have shrunk the current list (a stop, an approve); keep
        // the selection inside it against the freshly re-read snapshot, and
        // start the settle time of every row that moved or came into view.
        // (A detail that closes here closed by the command itself, which
        // said so; the note stays for the list.)
        let now = self.now();
        let _ = panel.observe(&self.tier3_snapshot, now);
        win.tier3 = Some(panel);
        self.overlay = Some(Overlay::Apprentice(win));
        self.dirty = true;
    }

    /// Opens the window with focus, refreshing its snapshot first. The parked
    /// window comes back (the same exchange, scroll and prompt text); the
    /// focus starts by the fixed rule of §3.3 every time.
    pub(super) fn apprentice_open(&mut self) {
        self.refresh_apprentice();
        // What the next question is about: what is selected under the
        // window now (§3.1), read here, never while drawing.
        self.apprentice.about = self.apprentice_about();
        let mut win = std::mem::take(&mut self.apprentice.parked);
        // Focus is the prompt when it is enabled, else the newest card that
        // needs the user (§3.3; QA-2015: one fixed rule on every open). The
        // prompt keeps the focus it gets here: a prompt that turns enabled
        // while the window is shown takes the focus then, and one that
        // turns disabled leaves a card focused that acts only once a frame
        // has shown it so ([`Window::seen`]).
        win.on_prompt = true;
        win.focus = None;
        win.button = None;
        // Nothing has been seen in this window yet: the first frame shows it.
        win.seen = None;
        // The ordinary (AP6) window is never the Tier-3 panel (AT9); the
        // panel's state (its view, row, queued goals) is put aside for the
        // next time it opens.
        if let Some(panel) = win.tier3.take() {
            self.apprentice.tier3_parked = panel;
        }
        self.overlay = Some(Overlay::Apprentice(win));
        // A freshly shown window starts on the card's default button (Deny on
        // a request), never on a button filled before it was hidden.
        self.apprentice_pin(true);
        self.dirty = true;
    }

    /// Brings the window back after an overlay stacked above it closed.
    pub(super) fn apprentice_restore(&mut self) {
        if self.overlay.is_none() {
            if let Some(mut win) = self.apprentice.beneath.take() {
                // The panel was covered: what arrived or moved meanwhile was
                // not on screen, so every settle time starts again.
                if let Some(panel) = &mut win.tier3 {
                    panel.unsettle();
                }
                self.overlay = Some(Overlay::Apprentice(win));
                self.dirty = true;
            }
        }
    }

    /// Opens `overlay` above the window (palette, help, a dialog of the
    /// window): the window waits beneath and returns when it closes; nothing
    /// is denied.
    fn apprentice_stack(&mut self) {
        if let Some(Overlay::Apprentice(win)) = self.overlay.take() {
            self.apprentice.beneath = Some(win);
        }
    }

    /// Denies every pending send and check with `reason`; how many.
    pub(super) fn apprentice_deny_pending(&mut self, reason: DenyReason) -> usize {
        let n = self
            .engine
            .as_ref()
            .map_or(0, |e| e.apprentice().deny_all_pending(reason));
        self.refresh_apprentice();
        n
    }

    /// Hides the window: every pending send and check is denied (§3.3,
    /// acceptance 4); the exchange and the cards stay.
    pub(super) fn apprentice_hide(&mut self) {
        let was_tier3 = matches!(&self.overlay, Some(Overlay::Apprentice(w)) if w.tier3.is_some());
        if let Some(Overlay::Apprentice(win)) = self.overlay.take() {
            self.apprentice.parked = win;
        }
        self.dirty = true;
        // AT9 fail-closed: hiding the Tier-3 window denies every parked
        // approval (leaving the approval view never auto-approves). The run
        // itself keeps going; only the waiting sends are denied.
        if was_tier3 {
            let n = self.apprentice_tier3_deny_parked(DenyReason::WindowHidden);
            if n > 0 {
                self.toast(
                    format!("Window hidden · {n} pending denied"),
                    ToastLevel::Warn,
                );
            }
            return;
        }
        let first = self.apprentice_snapshot.pending.first().cloned();
        let n = self.apprentice_deny_pending(DenyReason::WindowHidden);
        if let Some(text) = super::apprentice_lens::denied_toast("Window hidden", n, first.as_ref())
        {
            self.toast(text, ToastLevel::Warn);
        }
    }

    /// Starts the local MCP server at `tier` (opt-in, loud).
    pub(super) fn apprentice_start(&mut self, tier: Tier) {
        let Some(engine) = &self.engine else {
            self.apprentice.unavailable = Some("No project is open".into());
            return;
        };
        match engine.apprentice().start_tier(None, tier) {
            Ok(addr) => {
                self.apprentice.unavailable = None;
                self.apprentice.halted = None;
                self.refresh_apprentice();
                self.toast(
                    format!(
                        "Apprentice MCP server listening on {addr} · {} (local only)",
                        tier.label()
                    ),
                    if tier.allows_send() {
                        ToastLevel::Warn
                    } else {
                        ToastLevel::Info
                    },
                );
            }
            Err(e) => {
                let why = cards::safe(&e, 200);
                if !e.contains("already running") {
                    self.apprentice.unavailable = Some(capitalised(&why));
                }
                self.toast(format!("Apprentice: {why}"), ToastLevel::Warn);
            }
        }
    }

    /// Halts the local MCP server: idempotent, never asks; every pending
    /// send is denied (`denied · halted`).
    pub(super) fn apprentice_halt(&mut self) {
        let was = self.apprentice_snapshot.running;
        let pending = self.apprentice_snapshot.pending.len();
        // The panic button stops the autonomous run too (AT9): its parked
        // approvals are denied and every worker is cancelled, fail closed.
        let parked = self.tier3_snapshot.approvals.len();
        let mut run = false;
        if let Some(engine) = &self.engine {
            run = engine.apprentice().tier3_stop();
            engine.apprentice().stop();
        }
        self.refresh_apprentice();
        if run {
            let text = match parked + pending {
                0 => "Apprentice halted · run stopped".to_owned(),
                n => format!("Apprentice halted · run stopped · {n} denied"),
            };
            if !was {
                self.toast(text, ToastLevel::Warn);
                return;
            }
            self.apprentice.halted = Some(Halted {
                at: apprentice::clock(std::time::SystemTime::now()),
                denied: pending,
            });
            self.toast(text, ToastLevel::Warn);
            return;
        }
        if !was {
            return;
        }
        self.apprentice.halted = Some(Halted {
            at: apprentice::clock(std::time::SystemTime::now()),
            denied: pending,
        });
        // Toasts fit 48 cells (shell spec §5): the count replaces `server
        // stopped` when there is one.
        let text = match pending {
            0 => "Apprentice halted · server stopped".to_owned(),
            n => format!("Apprentice halted · {n} pending denied"),
        };
        self.toast(text, ToastLevel::Info);
    }

    /// The cards shown now and the focused one.
    fn apprentice_cards(&self, win: &Window) -> (Vec<Card>, Option<u64>) {
        let (cards, _) = cards::shown(&self.apprentice_snapshot, &self.apprentice);
        let focus = apprentice::focused(&cards, win.focus);
        (cards, focus)
    }

    /// Handles an action while the window holds focus.
    pub(super) fn apprentice_overlay_action(&mut self, action: &Action) {
        let Some(Overlay::Apprentice(win)) = &self.overlay else {
            return;
        };
        // AT9: a Tier-3 window has its own, separate action handling.
        if win.tier3.is_some() {
            self.apprentice_tier3_action(action);
            return;
        }
        let mut win = win.clone();
        let (cards, focus) = self.apprentice_cards(&win);
        let card = focus
            .and_then(|id| cards.iter().find(|c| c.id == id))
            .cloned();
        // What to run once the window state is written back.
        let mut press: Option<(u64, CardButton)> = None;
        let snap = &self.apprentice_snapshot;
        let enabled = apprentice::prompt_enabled(snap);
        let on_prompt = apprentice::prompt_focused(snap, &win);
        // `Esc` stops a running answer first; a second one hides (§3.3, §8).
        if matches!(action, Action::Cancel) && apprentice::answering(snap) {
            self.apprentice_stop();
            return;
        }
        if on_prompt {
            match action {
                Action::Key(_) | Action::Paste(_) => {
                    if win.prompt.handle(action) {
                        self.dirty = true;
                    }
                    self.apprentice_put(win);
                    return;
                }
                Action::Apprentice(Cmd::Newline) => {
                    win.prompt.insert("\n");
                    self.apprentice_put(win);
                    return;
                }
                Action::Apprentice(Cmd::HistoryPrev | Cmd::HistoryNext) => {
                    let back = matches!(action, Action::Apprentice(Cmd::HistoryPrev));
                    self.apprentice_history(&mut win, back);
                    self.apprentice_put(win);
                    return;
                }
                Action::Apprentice(Cmd::Send) => {
                    self.apprentice_send(win);
                    return;
                }
                // `Enter` is `apprentice.send` here; nothing else confirms.
                Action::Confirm | Action::SelectAll => {
                    self.apprentice_put(win);
                    return;
                }
                // Tab: from the prompt into the card (its default button,
                // never one filled before: QA-1640).
                Action::FocusNext | Action::FocusPrev => {
                    if !cards.is_empty() {
                        win.on_prompt = false;
                        win.moved = false;
                        win.button = None;
                        let pick = if matches!(action, Action::FocusNext) {
                            cards.first()
                        } else {
                            cards.last()
                        };
                        win.focus = pick.map(|c| c.id);
                    }
                    self.apprentice_put(win);
                    return;
                }
                _ => {}
            }
        }
        // A click on the prompt rows focuses it and places the caret.
        if let Action::Click(at) = action {
            if at.target == Some(HitTarget::Overlay) && enabled {
                if let Some(geo) = self.overlay_screen().and_then(apprentice::prompt_geometry) {
                    let inside = at.column >= geo.line.x
                        && at.column < geo.line.x + geo.line.width
                        && at.row >= geo.line.y
                        && at.row < geo.line.y + geo.line.height;
                    if inside {
                        win.on_prompt = true;
                        let rows = win.prompt.rows(geo.field.width);
                        let (caret_row, _) = win.prompt.caret(&rows);
                        let first =
                            crate::apprentice::prompt_first_row(caret_row, geo.field.height);
                        let row = first + usize::from(at.row - geo.line.y);
                        let col = at.column.saturating_sub(geo.field.x);
                        win.prompt.place(&rows, row, col);
                        self.apprentice_put(win);
                        return;
                    }
                }
            }
        }
        match action {
            Action::Cancel | Action::Apprentice(Cmd::Toggle) => {
                self.apprentice_hide();
                return;
            }
            // A click outside the window hides it and is swallowed.
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                if at.target == Some(HitTarget::Backdrop) =>
            {
                self.apprentice_hide();
                return;
            }
            // QA-2173: the window is not modal for the panes behind it (they
            // draw undimmed, §3.1). A right press outside opens the menu of
            // what is under the pointer above the window, which waits
            // beneath, shown and unfocused (nothing is denied); it returns
            // when the menu closes or its row has run. A press on nothing
            // with a menu leaves the window as it was.
            Action::ContextMenuAt(at) if right_press_outside(at.target.as_ref()) => {
                self.apprentice_put(win);
                self.apprentice_stack();
                let _ = self.route_mouse(action);
                self.apprentice_restore();
                return;
            }
            Action::CommandPalette
            | Action::Help
            | Action::Quit
            | Action::Shell(
                crate::shell::quick_menu::ShellCmd::GoMenu
                | crate::shell::quick_menu::ShellCmd::ModeMenu
                | crate::shell::quick_menu::ShellCmd::SpaceMenu,
            ) => {
                self.apprentice_stack();
                self.apply_global(action.clone());
                if self.overlay.is_none() {
                    self.apprentice_restore();
                }
                return;
            }
            Action::Confirm => match &card {
                Some(c) => {
                    if let Some(b) = c.filled(win.button).and_then(|i| c.buttons.get(i)) {
                        press = Some((c.id, b.which));
                    }
                }
                None if !self.apprentice_snapshot.running => {
                    self.apprentice_start(Tier::ReadOnly);
                }
                None => {}
            },
            Action::FocusNext | Action::FocusPrev | Action::ScrollDown | Action::ScrollUp => {
                win.moved = false;
                let forward = matches!(action, Action::FocusNext | Action::ScrollDown);
                let wrap = matches!(action, Action::FocusNext | Action::FocusPrev);
                let at = focus.and_then(|id| cards.iter().position(|c| c.id == id));
                // Focus order is prompt, the card, back (§3.3): `Tab` or
                // `Shift+Tab` on any card returns to the enabled prompt in one
                // press, however many cards there are; `↑`/`↓` move between
                // cards. With the prompt disabled `Tab` cycles the cards.
                if wrap && enabled {
                    win.on_prompt = true;
                    self.apprentice_put(win);
                    return;
                }
                if let Some(at) = at {
                    let n = cards.len();
                    let next = match (forward, wrap) {
                        (true, true) => (at + 1) % n,
                        (false, true) => (at + n - 1) % n,
                        (true, false) => (at + 1).min(n - 1),
                        (false, false) => at.saturating_sub(1),
                    };
                    if next != at {
                        win.button = None;
                    }
                    win.focus = cards.get(next).map(|c| c.id);
                }
            }
            Action::PageDown => self.apprentice_scroll(&mut win, i32::from(PAGE)),
            Action::PageUp => self.apprentice_scroll(&mut win, -i32::from(PAGE)),
            // A3: the exchange's scroll bar shows the rows from `offset`.
            Action::ScrollTo { offset, .. } => {
                let max = self
                    .screen
                    .map_or(0, |area| apprentice::scroll_max(self, &win, area));
                win.scroll = u16::try_from(*offset).unwrap_or(u16::MAX).min(max);
                win.held = win.scroll < max;
            }
            Action::Scroll { at, dir } if at.target == Some(HitTarget::Overlay) => match dir {
                ScrollDir::Down => self.apprentice_scroll(&mut win, 1),
                ScrollDir::Up => self.apprentice_scroll(&mut win, -1),
                _ => {}
            },
            // The wheel outside the window scrolls the pane there and moves
            // no focus; the window stays shown (§10).
            Action::Scroll { at, .. } if at.target.as_ref().and_then(HitTarget::pane).is_some() => {
                let _ = self.route_mouse(action);
                return;
            }
            Action::Apprentice(cmd) => match *cmd {
                Cmd::ButtonNext | Cmd::ButtonPrev => {
                    win.moved = false;
                    if let Some(c) = &card {
                        win.focus = Some(c.id);
                        win.button = c.step_button(win.button, *cmd == Cmd::ButtonNext);
                    }
                }
                Cmd::FocusCard(id) => {
                    win.on_prompt = false;
                    win.moved = false;
                    if win.focus != Some(id) {
                        win.button = None;
                    }
                    win.focus = Some(id);
                }
                Cmd::Press(id, which) => {
                    // A held click changes nothing (not the filled button
                    // either, or `Enter` would approve after it).
                    if matches!(which, CardButton::Approve | CardButton::Run)
                        && win.approve_held(id, self.now())
                    {
                        self.toast(apprentice::approve_held_message(), ToastLevel::Warn);
                        return;
                    }
                    if let Some(c) = cards.iter().find(|c| c.id == id) {
                        win.on_prompt = false;
                        win.moved = false;
                        if win.focus != Some(id) {
                            win.button = None;
                        }
                        win.focus = Some(id);
                        if let Some(i) = c.buttons.iter().position(|b| b.which == which) {
                            if c.buttons.get(i).is_some_and(|b| b.enabled) {
                                win.button = Some(i);
                            }
                        }
                        press = Some((id, which));
                    }
                }
                Cmd::Import => press = card.as_ref().map(|c| (c.id, CardButton::Import)),
                Cmd::Copy => press = card.as_ref().map(|c| (c.id, CardButton::Copy)),
                Cmd::OpenTransmuter => {
                    press = card.as_ref().map(|c| (c.id, CardButton::Transmuter));
                }
                Cmd::Accept => {
                    press = card
                        .as_ref()
                        .filter(|c| c.button(CardButton::Accept).is_some())
                        .map(|c| (c.id, CardButton::Accept));
                }
                Cmd::Discard => {
                    press = card.as_ref().and_then(|c| {
                        [CardButton::Discard, CardButton::Dismiss]
                            .into_iter()
                            .find(|b| c.button(*b).is_some())
                            .or((c.kind == HandoffKind::Recipe && c.needs_me)
                                .then_some(CardButton::Dismiss))
                            .map(|b| (c.id, b))
                    });
                }
                Cmd::Delete => press = card.as_ref().map(|c| (c.id, CardButton::Delete)),
                // y / n act only on the focused pending card (after a
                // retarget the first `y` only warns, below).
                Cmd::ApproveSend | Cmd::DenySend => {
                    press = card.as_ref().filter(|c| c.pending).map(|c| {
                        let which = match (*cmd, c.kind) {
                            (Cmd::DenySend, _) => CardButton::Deny,
                            (_, HandoffKind::Check) => CardButton::Run,
                            _ => CardButton::Approve,
                        };
                        (c.id, which)
                    });
                }
                // The prompt's own keys do nothing while a card has focus;
                // the palette's Send focuses the prompt.
                Cmd::Send if enabled => win.on_prompt = true,
                Cmd::Send | Cmd::Newline | Cmd::HistoryPrev | Cmd::HistoryNext => {}
                Cmd::Stop => {
                    self.apprentice_stop();
                    return;
                }
                // UX-03-08 #1: the `about` line's menu opens whenever its
                // row is drawn (it only picks what a question attaches; a
                // disabled prompt never sends), so the click is never dead.
                Cmd::AboutMenu => {
                    self.apprentice_put(win);
                    self.apprentice_about_menu();
                    return;
                }
                Cmd::AttachSelection | Cmd::AttachRequest | Cmd::AttachNothing => {
                    self.apprentice.attach = match *cmd {
                        Cmd::AttachSelection => apprentice::Attach::Selection,
                        Cmd::AttachRequest => apprentice::Attach::Request,
                        _ => apprentice::Attach::Nothing,
                    };
                    self.dirty = true;
                }
                // (Handled above with Esc.)
                Cmd::Toggle => {}
                Cmd::Halt => self.apprentice_halt(),
                Cmd::ObserveToggle => {
                    self.apprentice_put(win);
                    self.apprentice_observe_toggle();
                    return;
                }
                Cmd::Start => self.apprentice_start(Tier::ReadOnly),
                Cmd::StartTier2 => {
                    self.apprentice_put(win);
                    self.apprentice_ask_tier2(false);
                    return;
                }
                Cmd::Zoom | Cmd::Show => {
                    self.apprentice_zoom(None);
                    return;
                }
                Cmd::View(t) => {
                    self.apprentice_zoom(Some(t));
                    return;
                }
                Cmd::OpenHandoff(id) => {
                    self.apprentice_show_lens(Some(crate::apprentice::LensTab::Inbox), Some(id));
                    return;
                }
                // The lens's own list keys do nothing in the window.
                Cmd::ViewNext | Cmd::ViewPrev | Cmd::Open | Cmd::Peek | Cmd::Select(_) => {}
                Cmd::ClearFinished => {
                    self.apprentice_ask_clear();
                    return;
                }
                // AP6 §16: a task from the prompt's text (the prompt is
                // emptied once it started).
                Cmd::NewTask => {
                    let text = win.prompt.text().to_owned();
                    if self.apprentice_new_task(&text) {
                        win.prompt.take();
                        win.history_at = None;
                    }
                }
                Cmd::ThreadNext
                | Cmd::ThreadPrev
                | Cmd::ShowThreadAt(_)
                | Cmd::CloseTask
                | Cmd::DeleteThread
                | Cmd::NewMainThread => {
                    self.apprentice_put(win);
                    self.apprentice_thread_cmd(*cmd);
                    return;
                }
                // The lens memory view's own keys: open the lens there.
                Cmd::MemoryRevert
                | Cmd::MemoryDelete
                | Cmd::MemoryFileAt(_)
                | Cmd::MemoryVersionAt(_) => {
                    self.apprentice_zoom(Some(crate::apprentice::LensTab::Memory));
                    return;
                }
                Cmd::MemoryProposal(id) => {
                    self.apprentice_put(win);
                    self.apprentice_show_lens(Some(LensTab::Memory), None);
                    let _ = self.run_in(
                        ToolId::Apprentice,
                        &Action::Apprentice(Cmd::MemoryProposal(id)),
                    );
                    return;
                }
                Cmd::MemoryWipe => {
                    self.apprentice_put(win);
                    self.apprentice_thread_cmd(*cmd);
                    return;
                }
                // AT9: Tier-3 commands never reach the AP6 window handler (a
                // Tier-3 window is routed earlier); open the Tier-3 panel and
                // dispatch there if one somehow arrives here.
                other => {
                    self.apprentice_global(other);
                    return;
                }
            },
            // A palette row that is not the window's own: leave the window
            // (hiding denies pending sends) and run it.
            other if self.from_palette => {
                let other = other.clone();
                self.apprentice_hide();
                self.apply(other);
                return;
            }
            _ => {}
        }
        // QA-2015: a card key acts only on the card the last frame showed
        // with the focus cue: never while the prompt had the focus (its
        // text never reaches a card), never on a card that took the focus
        // since (a key typed before that card was drawn). A click on a
        // button (`Press`) names a card on screen and is not held back.
        if !matches!(action, Action::Apprentice(Cmd::Press(..))) {
            if let Some((id, _)) = press {
                if win.seen != Some(id) {
                    press = None;
                }
            }
        }
        // QA-1823 (the lens's QA-1820 rule, one guard for both): the focus
        // moved to this card by itself since the user last looked, so the
        // first key, `Enter` or palette row only says so. A click on a
        // button (`Press`) names its card and was handled above.
        if !matches!(action, Action::Apprentice(Cmd::Press(..))) {
            if let Some((_, which)) = press {
                let request = card.as_ref().is_some_and(|c| c.pending);
                if let Some(warn) =
                    apprentice::check_first(&mut win.moved, which, request, false, "focused")
                {
                    press = None;
                    self.toast(warn, ToastLevel::Warn);
                }
            }
        }
        if let Some(Overlay::Apprentice(w)) = &mut self.overlay {
            *w = win;
        }
        // An approve key or a click on Approve / Run right after a request
        // took the focused place by itself is ignored, and says why: the
        // user has not had time to read it. Deny is never held.
        if let Some((id, CardButton::Approve | CardButton::Run)) = press {
            let now = self.now();
            let held =
                matches!(&self.overlay, Some(Overlay::Apprentice(w)) if w.approve_held(id, now));
            if held {
                self.toast(apprentice::approve_held_message(), ToastLevel::Warn);
                return;
            }
        }
        if let Some((id, which)) = press {
            self.apprentice_press(id, which, &cards);
        }
    }

    /// Writes `win` back into the shown window.
    fn apprentice_put(&mut self, win: Window) {
        if let Some(Overlay::Apprentice(w)) = &mut self.overlay {
            *w = win;
            self.dirty = true;
        }
    }

    /// Moves the spinner on while an answer runs (the app's timer).
    pub(super) fn apprentice_spin(&mut self, now: std::time::Instant) {
        let Some(due) = self.apprentice.spin_due else {
            return;
        };
        if due > now {
            return;
        }
        if apprentice::answering(&self.apprentice_snapshot) {
            self.apprentice.spin = self.apprentice.spin.wrapping_add(1);
            self.apprentice.spin_due = Some(now + SPIN);
            if matches!(self.overlay, Some(Overlay::Apprentice(_))) {
                self.dirty = true;
            }
        } else {
            self.apprentice.spin_due = None;
        }
    }

    /// Scrolls the exchange by `delta` rows. While the prompt has focus and
    /// the view follows the bottom, it starts from the bottom; reaching the
    /// bottom again follows it again.
    fn apprentice_scroll(&mut self, win: &mut Window, delta: i32) {
        let max = self
            .screen
            .map_or(0, |area| apprentice::scroll_max(self, win, area));
        let from = if win.on_prompt && !win.held {
            max
        } else {
            win.scroll.min(max)
        };
        let to = (i32::from(from) + delta).clamp(0, i32::from(max));
        win.scroll = u16::try_from(to).unwrap_or(0);
        win.held = win.scroll < max;
    }

    /// Walks this session's prompts (`up` older, `down` newer, back to what
    /// was typed before the walk).
    fn apprentice_history(&mut self, win: &mut Window, back: bool) {
        let history = &self.apprentice.history;
        if history.is_empty() {
            return;
        }
        let next = match (&win.history_at, back) {
            (None, true) => Some(history.len() - 1),
            (None, false) => return,
            (Some((i, _)), true) => Some(i.saturating_sub(1)),
            (Some((i, _)), false) if i + 1 < history.len() => Some(i + 1),
            (Some(_), false) => None,
        };
        match next {
            Some(i) => {
                let typed = win
                    .history_at
                    .take()
                    .map_or_else(|| win.prompt.text().to_owned(), |(_, t)| t);
                if let Some(text) = history.get(i) {
                    win.prompt.set(text);
                }
                win.history_at = Some((i, typed));
            }
            None => {
                if let Some((_, typed)) = win.history_at.take() {
                    win.prompt.set(&typed);
                }
            }
        }
    }

    /// `Enter` in the prompt: sends it to the built-in model through
    /// `ask` (references and the attached selection as the `about` line
    /// shows them). Empty: nothing. While an answer runs: nothing (the text
    /// is kept). A remote endpoint not confirmed this session asks first.
    fn apprentice_send(&mut self, mut win: Window) {
        use crate::engine::apprentice::{AskError, DriverState};
        if win.prompt.is_blank() || apprentice::answering(&self.apprentice_snapshot) {
            self.apprentice_put(win);
            return;
        }
        if self.apprentice_snapshot.driver.state == DriverState::NeedsConsent {
            self.apprentice_put(win);
            self.apprentice_ask_consent(false);
            return;
        }
        let Some(engine) = self.engine.clone() else {
            self.apprentice_put(win);
            return;
        };
        let about = self.apprentice.about.attached(self.apprentice.attach);
        let selection = about.selection.as_ref().map(|(b, _)| b.clone());
        let prompt = win.prompt.text().to_owned();
        match engine
            .apprentice()
            .ask_with(prompt.clone(), about.refs(), selection)
        {
            Ok(exchange) => {
                win.prompt.take();
                win.history_at = None;
                win.held = false;
                win.on_prompt = true;
                let extras = &mut self.apprentice;
                extras.not_sent = None;
                if extras.history.last() != Some(&prompt) {
                    extras.history.push(prompt);
                }
                let over = extras.history.len().saturating_sub(apprentice::HISTORY);
                extras.history.drain(..over);
                if extras.frozen.len() >= apprentice::FROZEN {
                    if let Some(oldest) = extras.frozen.keys().min().copied() {
                        extras.frozen.remove(&oldest);
                    }
                }
                extras.frozen.insert(exchange, about);
                self.apprentice_put(win);
                self.refresh_apprentice();
            }
            Err(e) => {
                self.apprentice_put(win);
                match e {
                    AskError::NeedsConsent => self.apprentice_ask_consent(false),
                    AskError::Busy | AskError::EmptyPrompt => {}
                    other => self.toast(
                        format!("Not sent · {}", cards::safe(&other.to_string(), 200)),
                        ToastLevel::Warn,
                    ),
                }
                self.refresh_apprentice();
            }
        }
    }

    /// Stops the running answer (its parked send is denied `answer
    /// stopped`); the exchange ends `Stopped by you` and the cards stay.
    fn apprentice_stop(&mut self) {
        if let Some(engine) = &self.engine {
            engine.apprentice().stop_answer();
        }
        self.refresh_apprentice();
    }

    /// Asks once this session (and after the endpoint changed) before a
    /// prompt and tool results go to a remote model endpoint (§3.3, §13
    /// answer 9): Cancel default, no "don't ask again", no accelerators.
    ///
    /// `run`: asked by the Tier-3 panel's Start (AT9). The same consent, but
    /// the text says what an autonomous run uploads, and a yes only records
    /// the consent: Start is pressed again, nothing starts by itself.
    fn apprentice_ask_consent(&mut self, run: bool) {
        let d = &self.apprentice_snapshot.driver;
        let ep = cards::safe(d.endpoint_label.as_deref().unwrap_or("?"), 256);
        // Says that data leaves this machine, and where to (AP6 review).
        let mut message = vec![if run {
            let wire = if d.plaintext {
                ", over an unencrypted connection"
            } else {
                ""
            };
            format!(
                "An autonomous run uploads to {ep}{wire}, continuously and for as long as it runs: its prompts, the situation and traffic digests, tool output, what it has learned and your goals."
            )
        } else if d.plaintext {
            format!(
                "Your prompt and what it reads are sent to {ep}, over an unencrypted connection."
            )
        } else {
            format!("Your prompt and what it reads are sent to {ep}.")
        }];
        if d.plaintext {
            message.push("Anyone on the network can read it.".to_owned());
        }
        if d.memory_uploaded {
            // §3.3 / user decision 5: memory goes with every prompt, as the
            // agent wrote it (not scrubbed).
            let kib = self
                .apprentice_snapshot
                .memory
                .files
                .iter()
                .find(|f| f.file == hexe_core::apprentice::memory::INDEX_FILE)
                .map_or(0, |f| f.bytes.div_ceil(1024));
            message.push(format!(
                "Project memory is uploaded with every prompt: MEMORY.md ({kib} KiB). It holds what the agent wrote, not scrubbed, so tokens or cookie values it quoted go too."
            ));
        }
        message.push(
            "The model reads this project through the Apprentice's tools. You are asked again next session and after the endpoint changes."
                .to_owned(),
        );
        let mut dialog = Dialog::confirm(
            ToolId::Transmuter,
            "Remote model endpoint",
            message,
            if run {
                "Esc starts nothing".to_owned()
            } else {
                "Esc keeps the prompt here".to_owned()
            },
            if run { "Allow" } else { "Send" },
            false,
        );
        dialog.selected = dialog::Button::Cancel;
        dialog.accelerators = false;
        dialog.purpose = dialog::Purpose::Apprentice;
        dialog.paragraphs = true;
        dialog.fit_content = true;
        self.apprentice.ask = Some(Ask::Consent);
        self.apprentice_show_dialog(dialog);
    }

    /// `apprentice.observe_toggle` (AP6 §15.6): pause or resume the
    /// observer for this session; with a remote endpoint and
    /// `observe_remote = true` it asks for the observation consent first.
    pub(super) fn apprentice_observe_toggle(&mut self) {
        use crate::engine::apprentice::ObserverPhase as P;
        self.refresh_apprentice();
        // QA-2171: a setting holds it back: Settings › Apprentice is where
        // it changes, so the click goes there.
        if let P::Off(off) = self.apprentice_snapshot.observer.phase {
            self.toast(
                format!("The observer is off · {}", cards::safe(off.why(), 80)),
                ToastLevel::Info,
            );
            if off.in_settings() {
                self.show_settings_section(crate::config::schema::SectionId::Apprentice);
            }
            self.dirty = true;
            return;
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        match self.apprentice_snapshot.observer.phase.clone() {
            P::NeedsConsent => {
                self.apprentice_ask_observe_consent();
                return;
            }
            P::Paused => {
                engine.apprentice().set_observer_paused(false);
                self.toast("Observer resumed", ToastLevel::Info);
            }
            P::Idle | P::Observing => {
                engine.apprentice().set_observer_paused(true);
                self.toast("Observer paused · this session", ToastLevel::Info);
            }
            // (Handled above.)
            P::Off(_) => {}
        }
        self.refresh_apprentice();
        self.dirty = true;
    }

    /// The observation consent (user decision 7): asked once per session,
    /// separately from the prompt consent, because the observer uploads in
    /// the background. Cancel default, no accelerators.
    fn apprentice_ask_observe_consent(&mut self) {
        let d = &self.apprentice_snapshot.driver;
        let ep = cards::safe(d.endpoint_label.as_deref().unwrap_or("?"), 256);
        let mut message = vec![format!(
            "The observer sends a digest of new traffic to {ep} in the background, without you asking: hosts, paths with parameter names, methods, statuses, sizes and timings, up to 50 requests a turn."
        )];
        // QA-2157: with no scope, every row is observed: say so, because
        // that uploads metadata of every host the browser touched.
        let unscoped = self
            .engine
            .as_ref()
            .is_none_or(|e| e.scope().get().is_empty());
        message.push(if unscoped {
            "No scope is set, so every host you browse through the proxy is included. Set a scope first to limit it to your targets.".to_owned()
        } else {
            "Only requests in scope are included.".to_owned()
        });
        message.push(
            "It also reads and writes MEMORY.md, which is uploaded with each turn. It never sends bodies, header values or parameter values (path parts that look like tokens, ids or e-mail addresses are replaced), and it never sends a request to the target."
                .to_owned(),
        );
        if d.plaintext {
            message.push(
                "The connection is unencrypted: anyone on the network can read it.".to_owned(),
            );
        }
        message.push(
            "You are asked again next session. Pause it any time from the Apprentice lens."
                .to_owned(),
        );
        let mut dialog = Dialog::confirm(
            ToolId::Transmuter,
            "Observe through a remote model",
            message,
            "Esc keeps the observer off".to_owned(),
            "Allow",
            false,
        );
        dialog.selected = dialog::Button::Cancel;
        dialog.accelerators = false;
        dialog.purpose = dialog::Purpose::Apprentice;
        dialog.paragraphs = true;
        dialog.fit_content = true;
        self.apprentice.ask = Some(Ask::ObserveConsent);
        self.apprentice_show_dialog(dialog);
    }

    /// The `about` line's menu (§3.1, §10): what the next question attaches.
    fn apprentice_about_menu(&mut self) {
        use crate::menu::{Entry, Item, Menu};
        let attach = self.apprentice.attach;
        let about = &self.apprentice.about;
        let sel = Item::new(Action::Apprentice(Cmd::AttachSelection))
            .checked(attach == apprentice::Attach::Selection)
            .enabled_if(about.selection.is_some(), "nothing is selected");
        let req = Item::new(Action::Apprentice(Cmd::AttachRequest))
            .checked(attach == apprentice::Attach::Request)
            .enabled_if(
                about.request.is_some() || about.node.is_some(),
                "no request is selected",
            );
        let none = Item::new(Action::Apprentice(Cmd::AttachNothing))
            .checked(attach == apprentice::Attach::Nothing);
        let mut menu = Menu::new(vec![Entry::Item(sel), Entry::Item(req), Entry::Item(none)]);
        menu.chain = vec![crate::keymap::Context::Apprentice];
        menu.anchor = self
            .overlay_screen()
            .and_then(apprentice::prompt_geometry)
            .map(|g| {
                let top = self
                    .overlay_screen()
                    .and_then(crate::apprentice::about_anchor)
                    .unwrap_or(g.line.y);
                ratatui::layout::Position::new(g.line.x, top)
            });
        menu.select_first();
        self.apprentice_stack();
        self.overlay = Some(Overlay::Menu(menu));
    }

    /// What is under the window now (§3.1): the selected history row (or the
    /// row a Recast tab came from) by id and start line, another node by its
    /// reference, and the focused editor's selection (at most 256 bytes),
    /// labelled by the parameter or cookie it is in, else by its escaped
    /// text. Every label is escaped and short.
    pub(crate) fn apprentice_about(&self) -> apprentice::About {
        use hexe_core::graph::NodeId;
        let mut about = apprentice::About::default();
        let Some(tool) = self.active_tool() else {
            return about;
        };
        let entity = crate::tools::graph_node_of(tool);
        let request = match entity.as_ref().and_then(|e| e.node()) {
            Some(NodeId::Request(id)) => Some(id.0),
            _ => crate::tools::sources_of(tool)
                .insertion_base_row()
                .map(|h| h.0),
        };
        if let Some(id) = request {
            let line = crate::tools::sources_of(tool)
                .compare_source(crate::tools::ComparePart::Request)
                .map(|s| start_line(s.bytes.as_bytes()))
                .unwrap_or_default();
            about.request = Some((id, line));
        }
        let selection: Option<Vec<u8>> = tool
            .focused_editor()
            .and_then(|f| f.editor.shared_selection())
            .map(|(_, bytes)| {
                bytes
                    .iter()
                    .take(apprentice::MAX_SELECTION)
                    .copied()
                    .collect::<Vec<u8>>()
            })
            .filter(|b| !b.is_empty());
        let named = |n: &str| cards::safe(n, 64);
        let mut sel_label = None;
        if let Some(e) = entity.filter(|e| !matches!(e.node(), Some(NodeId::Request(_)))) {
            // The ref text `get_entity` reads back (an old node's prints as
            // its `node_ref` did).
            let r = e.to_string();
            let node = e.to_node();
            let (name, label) = match node.as_ref() {
                None => (None, format!("node {}", cards::safe(&r, 128))),
                Some(n) => match n {
                    NodeId::ParamName(p) => (Some(named(p)), format!("param {}", named(p))),
                    NodeId::ParamValue { name, .. } => {
                        (Some(named(name)), format!("param {}", named(name)))
                    }
                    NodeId::Cookie(c) => (Some(named(c)), format!("cookie {}", named(c))),
                    NodeId::Finding(id) => (None, format!("finding #{id}")),
                    _ => (None, format!("node {}", cards::safe(&r, 128))),
                },
            };
            // The selection is in that parameter: it names it, and the node
            // is said once, by the selection (`selection qty`).
            if let (Some(name), true) = (name, selection.is_some()) {
                sel_label = Some(name);
                about.node_in_selection = true;
            }
            about.node = Some((r, label));
        }
        if let Some(bytes) = selection {
            let label = sel_label.unwrap_or_else(|| {
                let text = String::from_utf8_lossy(&bytes).replace(['\r', '\n'], " ");
                crate::ui::ellipsize(&cards::safe(&text, 256), 24)
            });
            about.selection = Some((bytes, crate::ui::ellipsize(&label, 24)));
        }
        about
    }

    /// Runs card button `which` of handoff `id` (the window's cards, and the
    /// lens detail's card, AP3).
    pub(super) fn apprentice_press(&mut self, id: u64, which: CardButton, cards: &[Card]) {
        let Some(card) = cards.iter().find(|c| c.id == id) else {
            return;
        };
        let button = card.button(which);
        if let Some(why) = button.filter(|b| !b.enabled).and_then(|b| b.why.clone()) {
            self.toast(toast_reason(&why), ToastLevel::Info);
            return;
        }
        let handoff = self
            .apprentice_snapshot
            .handoffs
            .iter()
            .find(|h| h.id == id)
            .cloned();
        let Some(handoff) = handoff else { return };
        match which {
            // QA-2350: the whole request, read-only, above the window or
            // the lens; nothing is approved, denied or hidden by it.
            CardButton::ViewRequest => {
                self.apprentice_view_request(id);
                return;
            }
            CardButton::Reveal => {
                if !self.apprentice.revealed.remove(&id) {
                    self.apprentice.revealed.insert(id);
                }
                self.apprentice_sync_lens();
                self.dirty = true;
                return;
            }
            CardButton::Copy => {
                if let Payload::Recipe(r) = &handoff.payload {
                    let n = r.share.chars().count();
                    self.copy_text(
                        r.share.clone(),
                        "Copied",
                        &format!("share string · {n} chars"),
                    );
                }
                return;
            }
            CardButton::Transmuter => {
                let Payload::Recipe(r) = &handoff.payload else {
                    return;
                };
                match self.apprentice.chains.get(&id).cloned() {
                    Some(Ok(steps)) => {
                        // Opening Transmuter hides the window (same denial
                        // rule as Esc); from the lens, leaving it denies.
                        if matches!(self.overlay, Some(Overlay::Apprentice(_))) {
                            self.apprentice_hide();
                        }
                        self.select_tool(ToolId::Transmuter.tab());
                        self.run_requests(
                            vec![AppRequest::LoadTransmuterChain {
                                input: r.sample.as_bytes().to_vec(),
                                steps,
                            }],
                            0,
                        );
                    }
                    Some(Err(why)) => self.toast(toast_reason(&why), ToastLevel::Info),
                    None => {}
                }
                return;
            }
            // QA-2402: the scan task the agent's check ran as, selected in
            // the Scanner. Hiding the window follows the Esc rule.
            CardButton::OpenTask => {
                let Payload::Check(k) = &handoff.payload else {
                    return;
                };
                let Some(n) = k
                    .result
                    .as_ref()
                    .and_then(|r| r.task.as_ref())
                    .map(|t| t.number)
                else {
                    return;
                };
                if matches!(self.overlay, Some(Overlay::Apprentice(_))) {
                    self.apprentice_hide();
                }
                self.select_tool(ToolId::Scanner.tab());
                let _ = self.run_in(
                    ToolId::Scanner,
                    &Action::Scanner(crate::tools::scanner::ScannerCmd::SelectTaskNumber(n)),
                );
                self.dirty = true;
                return;
            }
            // QC4: the configurator, prefilled; nothing runs until its Run.
            CardButton::OpenCast => {
                self.open_proposed_cast(id);
                return;
            }
            // The whole proposal, read-only, in the lens memory view (the
            // window is parked, nothing is denied).
            CardButton::View => {
                self.apprentice_show_lens(Some(apprentice::LensTab::Memory), None);
                let _ = self.run_in(
                    ToolId::Apprentice,
                    &Action::Apprentice(Cmd::MemoryProposal(id)),
                );
                self.dirty = true;
                return;
            }
            _ => {}
        }
        let Some(engine) = self.engine.clone() else {
            self.toast("The Apprentice needs an open project", ToastLevel::Warn);
            return;
        };
        let api = engine.apprentice();
        match which {
            CardButton::Import => {
                if handoff.kind() == HandoffKind::Recipe
                    && self.apprentice.importing.is_none()
                    && self.apprentice.planning.is_none()
                {
                    self.apprentice.planning = Some(id);
                    api.request_import_plan(id);
                }
            }
            // A memory proposal: Accept names the digest of the proposal
            // shown (QA-1956), so the bytes written are the bytes on the
            // card and in the memory view; a proposal no longer open (memory
            // off, expired, accepted elsewhere) writes nothing.
            CardButton::Accept if matches!(handoff.payload, Payload::Memory(_)) => {
                let shown = self
                    .apprentice_snapshot
                    .memory
                    .proposals
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| p.digest.clone());
                if !shown.is_some_and(|d| api.accept_memory(id, &d)) {
                    self.toast(
                        "That proposal is no longer open · nothing was written",
                        ToastLevel::Info,
                    );
                }
            }
            CardButton::Accept => drop(api.accept_handoff(id)),
            CardButton::View => {}
            CardButton::Discard | CardButton::Dismiss => drop(api.dismiss_handoff(id)),
            CardButton::Delete => match api.delete_handoff(id) {
                Ok(()) => {}
                Err(DeleteError::Pending) => {
                    self.toast("Deny the pending request first", ToastLevel::Info);
                }
                Err(_) => {}
            },
            CardButton::Deny => drop(api.deny_handoff(id, DenyReason::User)),
            CardButton::Approve | CardButton::Run => {
                // QA-2350: approve only the bytes this card showed (by
                // digest); a card without them approves nothing.
                let shown = card.digest.clone();
                if !shown.is_some_and(|d| api.approve_shown(id, &d)) {
                    if api.handoff(id).is_some_and(|h| h.needs_me()) {
                        self.toast(
                            "Not approved · read the request on the card first",
                            ToastLevel::Warn,
                        );
                        self.refresh_apprentice();
                        return;
                    }
                    // Say what did happen: a second Approve of a request the
                    // first one sent must not claim nothing was sent.
                    let state = api.handoff(id).map_or(handoff.state, |h| h.state);
                    if let Some(text) = apprentice::not_waiting(state) {
                        self.toast(text, ToastLevel::Info);
                    }
                }
            }
            CardButton::Copy
            | CardButton::Transmuter
            | CardButton::ViewRequest
            | CardButton::Reveal
            | CardButton::OpenTask
            | CardButton::OpenCast => {}
        }
        self.refresh_apprentice();
    }

    /// `[ View request ]` (QA-2350): the whole pending request read-only in
    /// a dialog stacked above the window or the lens; closing it returns
    /// there. Viewing is not leaving: nothing is denied.
    pub(super) fn apprentice_view_request(&mut self, handoff: u64) {
        let Some(p) = self
            .apprentice_snapshot
            .pending
            .iter()
            .find(|p| p.handoff == handoff)
            .cloned()
        else {
            self.toast("That request is no longer waiting", ToastLevel::Info);
            return;
        };
        let reveal = self.apprentice.revealed.contains(&handoff);
        let mut lines = crate::apprentice::request_view::full_lines(&p.request, reveal);
        let masked = crate::apprentice::request_view::has_secrets(&p.request) && !reveal;
        lines.insert(
            0,
            format!(
                "{} B · sha256 {} · exactly the bytes Approve sends{}",
                p.request.len(),
                p.digest.get(..16).unwrap_or(&p.digest),
                if masked {
                    " · credential values masked ([ Show values ] on the card)"
                } else {
                    ""
                }
            ),
        );
        let title = format!(
            "Request · {} {}",
            cards::safe(&p.method, 32),
            crate::ui::ellipsize(&cards::safe(&p.url, 512), 60)
        );
        let mut d = Dialog::confirm(
            ToolId::Transmuter,
            title,
            Vec::new(),
            "Enter or Esc closes · nothing is approved or denied".to_owned(),
            "Close",
            false,
        )
        .with_cancel("Back");
        d.exact = (1..lines.len()).collect();
        d.message = lines;
        d.purpose = dialog::Purpose::Apprentice;
        d.paragraphs = true;
        d.review = true;
        d.accelerators = false;
        self.apprentice.ask = Some(Ask::ViewRequest);
        self.apprentice_show_dialog(d);
    }

    /// Asks before leaving the lens while a request waits (QA-2350): the
    /// spec keeps "leaving the lens denies" (§3.3); the user is warned
    /// first, `Stay` is the default, and `Leave` denies and says so.
    pub(super) fn apprentice_ask_leave(&mut self, to: TabId) {
        let n = self.apprentice_snapshot.pending.len();
        let what = match self.apprentice_snapshot.pending.first() {
            Some(p) if n == 1 => format!(
                "{} {}",
                cards::safe(&p.method, 32),
                crate::ui::ellipsize(&cards::safe(&p.url, 512), 60)
            ),
            _ => format!("{n} pending requests"),
        };
        let mut d = Dialog::confirm(
            ToolId::Transmuter,
            if n == 1 {
                "Leaving denies 1 pending request".to_owned()
            } else {
                format!("Leaving denies {n} pending requests")
            },
            vec![
                format!("{what} waits for your answer here."),
                "A request only waits while a surface that shows it is open: leaving the lens denies it, and the Apprentice is told it was denied.".to_owned(),
            ],
            "Tab then Enter leaves · Esc stays".to_owned(),
            "Leave",
            true,
        )
        .with_cancel("Stay");
        d.selected = dialog::Button::Cancel;
        d.purpose = dialog::Purpose::Apprentice;
        d.paragraphs = true;
        d.fit_content = true;
        d.accelerators = false;
        self.apprentice.ask = Some(Ask::LeaveLens { to });
        self.apprentice_show_dialog(d);
    }

    /// The import plan arrived: ask once in a dialog naming the file (§4.1.1).
    fn apprentice_planned(&mut self, handoff: u64, plan: Result<ImportPlan, String>) {
        if self.apprentice.planning == Some(handoff) {
            self.apprentice.planning = None;
        }
        let plan = match plan {
            Ok(p) => p,
            Err(e) => {
                self.toast(
                    format!("Import failed · {}", cards::safe(&e, 200)),
                    ToastLevel::Error,
                );
                return;
            }
        };
        let file = cards::safe(&plan.file_name, 256);
        let dir = cards::safe(&format!("{}/recipes", self.config_dir), 512);
        let (message, confirm) = if plan.taken {
            let wanted = cards::safe(&plan.wanted, 256);
            let stem = file.strip_suffix(".toml").unwrap_or(&file).to_owned();
            (
                vec![
                    format!("recipes/{wanted} already exists."),
                    format!("Import as recipes/{file} instead? The existing file is not changed."),
                    dir,
                ],
                // The body names the whole file; the button keeps the tail
                // (`-2`) a long name differs by (QA-1688).
                format!(
                    "Import as {}",
                    crate::apprentice::ellipsize_middle(&stem, IMPORT_STEM_CELLS)
                ),
            )
        } else {
            (
                vec![format!("Write recipes/{file} to your recipe library?"), dir],
                "Import".to_owned(),
            )
        };
        let mut d = Dialog::confirm(
            ToolId::Transmuter,
            "Import recipe",
            message,
            "Enter imports · Esc cancels".to_owned(),
            confirm,
            false,
        );
        d.purpose = dialog::Purpose::Apprentice;
        // QA-1688: paragraphs wrap (cell-aware) instead of cutting, so the
        // file it asks about is always shown whole: a name too wide for
        // the row goes to rows of its own. Sized to the copy up to the
        // screen, so a wide terminal keeps it on one row.
        d.paragraphs = true;
        d.fit_content = true;
        self.apprentice.ask = Some(Ask::Import {
            handoff,
            file_name: plan.file_name,
        });
        self.apprentice_show_dialog(d);
    }

    /// Asks before deleting every finished handoff (Cancel default).
    fn apprentice_ask_clear(&mut self) {
        let mut d = Dialog::destructive(
            ToolId::Transmuter,
            "Delete finished handoffs",
            vec![
                "Deletes every handoff that no longer needs you, and the notes of deleted Note handoffs.".to_owned(),
                "New recipes, quarantined notes and pending requests are kept.".to_owned(),
            ],
            ("deletes", "keeps them"),
            "Delete",
            Action::Apprentice(Cmd::ClearFinished),
        );
        d.purpose = dialog::Purpose::Apprentice;
        self.apprentice.ask = Some(Ask::ClearFinished);
        self.apprentice_show_dialog(d);
    }

    /// Starts a task (AP6 §16.2) with `text` as its brief (and its title's
    /// start); says why not when refused. Returns whether it started.
    fn apprentice_new_task(&mut self, text: &str) -> bool {
        if text.trim().is_empty() {
            self.toast("Type the task in the prompt first", ToastLevel::Info);
            return false;
        }
        let Some(engine) = self.engine.clone() else {
            return false;
        };
        let about = self
            .apprentice
            .about
            .attached(self.apprentice.attach)
            .refs();
        let api = engine.apprentice();
        match api.new_task("", text.to_owned(), about) {
            Ok(id) => {
                api.show_thread(&id);
                self.refresh_apprentice();
                true
            }
            // UX 12: the cap says itself, plainly.
            Err(crate::engine::apprentice::TaskError::Full { max: 0, .. }) => {
                self.toast(
                    "Tasks are off · max_tasks is 0 in Settings › Apprentice",
                    ToastLevel::Warn,
                );
                false
            }
            Err(crate::engine::apprentice::TaskError::Full { max, .. }) => {
                self.toast(
                    format!("Task limit reached ({max}) · close one"),
                    ToastLevel::Warn,
                );
                false
            }
            Err(e) => {
                self.toast(
                    format!("No task started · {}", cards::safe(&e.to_string(), 160)),
                    ToastLevel::Warn,
                );
                false
            }
        }
    }

    /// The threads' and memory's app-level commands (AP6): switch threads,
    /// close or delete a task, a new main thread, wipe memory (these ask).
    pub(super) fn apprentice_thread_cmd(&mut self, cmd: Cmd) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let api = engine.apprentice();
        let shown = self.apprentice_snapshot.shown_thread.clone();
        match cmd {
            Cmd::ThreadNext => drop(api.cycle_thread(1)),
            Cmd::ThreadPrev => drop(api.cycle_thread(-1)),
            Cmd::ShowThreadAt(i) => {
                if let Some(t) = self.apprentice_snapshot.threads.get(usize::from(i)) {
                    api.show_thread(&t.id);
                }
            }
            Cmd::CloseTask if shown.is_main() => {
                self.toast("The main thread cannot be closed", ToastLevel::Info);
            }
            Cmd::CloseTask => {
                api.close_task(&shown);
            }
            Cmd::DeleteThread if shown.is_main() => {
                self.toast(
                    "The main thread is not deleted · Start a new main thread instead",
                    ToastLevel::Info,
                );
            }
            Cmd::DeleteThread => {
                let title = self
                    .apprentice_snapshot
                    .threads
                    .iter()
                    .find(|t| t.id == shown)
                    .map(|t| cards::safe(&t.label(), 64))
                    .unwrap_or_default();
                let mut d = Dialog::destructive(
                    ToolId::Transmuter,
                    "Delete the task",
                    vec![format!(
                        "Deletes {title} and its file. Its cards stay in the inbox."
                    )],
                    ("deletes", "keeps it"),
                    "Delete",
                    Action::Apprentice(Cmd::DeleteThread),
                );
                d.purpose = dialog::Purpose::Apprentice;
                self.apprentice.ask = Some(Ask::DeleteThread(shown));
                self.apprentice_show_dialog(d);
            }
            Cmd::NewMainThread => {
                let mut d = Dialog::destructive(
                    ToolId::Transmuter,
                    "Start a new main thread",
                    vec![
                        "The current main thread is archived (kept on disk, not loaded) and an empty one starts.".to_owned(),
                        "Project memory is kept.".to_owned(),
                    ],
                    ("starts it", "keeps this one"),
                    "Start",
                    Action::Apprentice(Cmd::NewMainThread),
                );
                d.purpose = dialog::Purpose::Apprentice;
                self.apprentice.ask = Some(Ask::NewMainThread);
                self.apprentice_show_dialog(d);
            }
            Cmd::MemoryWipe => {
                let mut d = Dialog::destructive(
                    ToolId::Transmuter,
                    "Wipe Apprentice memory",
                    vec![
                        "Removes every memory file and every kept version.".to_owned(),
                        "The write log stays (it holds no content).".to_owned(),
                    ],
                    ("wipes it", "keeps it"),
                    "Wipe",
                    Action::Apprentice(Cmd::MemoryWipe),
                );
                d.purpose = dialog::Purpose::Apprentice;
                self.apprentice.ask = Some(Ask::MemoryWipe);
                self.apprentice_show_dialog(d);
            }
            _ => {}
        }
        self.refresh_apprentice();
        self.dirty = true;
    }

    /// Shows a dialog of the window: above it when it is shown, after the
    /// open one when another overlay is up.
    fn apprentice_show_dialog(&mut self, mut d: Dialog) {
        match &self.overlay {
            Some(Overlay::Apprentice(_)) | None => {
                self.apprentice_stack();
                self.arm_dialog(&mut d);
                self.show_dialog(d);
            }
            Some(_) => self.deferred.push(d),
        }
    }

    /// The answer to the window's dialog.
    pub(super) fn apprentice_answer(&mut self, yes: bool) {
        let Some(ask) = self.apprentice.ask.take() else {
            return;
        };
        if ask == Ask::Consent {
            self.apprentice_consented(yes);
            return;
        }
        if ask == Ask::ObserveConsent {
            if let Some(engine) = &self.engine {
                engine.apprentice().consent_observe(yes);
            }
            self.refresh_apprentice();
            self.toast(
                if yes {
                    "The observer may upload traffic digests · this session"
                } else {
                    "The observer stays off · nothing was uploaded"
                },
                ToastLevel::Info,
            );
            self.dirty = true;
            return;
        }
        if !yes {
            return;
        }
        // The start says itself why it cannot run (no project open).
        if let Ask::StartTier2 { open } = ask {
            self.apprentice_start(Tier::Send);
            if open {
                self.apprentice_open();
            }
            self.dirty = true;
            return;
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        match ask {
            Ask::ViewRequest => {}
            Ask::LeaveLens { to } => {
                self.apprentice.leave_to = Some(to);
                self.select_tool(to);
                self.apprentice.leave_to = None;
            }
            Ask::Import { handoff, file_name } => {
                self.apprentice.importing = Some(handoff);
                engine.apprentice().request_import(handoff, file_name);
                // The lens's card reads `[ Importing… ]` too.
                self.apprentice_sync_lens();
            }
            Ask::Consent | Ask::ObserveConsent => {}
            Ask::ClearFinished => {
                let notes = engine.apprentice().delete_finished_handoffs();
                self.refresh_apprentice();
                let tail = match notes {
                    0 => String::new(),
                    1 => " · 1 note with them".to_owned(),
                    n => format!(" · {n} notes with them"),
                };
                self.toast(format!("Deleted finished handoffs{tail}"), ToastLevel::Info);
            }
            Ask::NewMainThread => {
                if engine.apprentice().new_thread() {
                    engine
                        .apprentice()
                        .show_thread(&hexe_core::apprentice::driver::thread::ThreadId::main());
                    self.toast(
                        "New main thread · the old one is archived",
                        ToastLevel::Info,
                    );
                } else {
                    self.toast("Stop the main thread's answer first", ToastLevel::Warn);
                }
                self.refresh_apprentice();
            }
            Ask::DeleteThread(id) => {
                if !engine.apprentice().delete_thread(&id) {
                    self.toast("Stop the task's answer first", ToastLevel::Warn);
                }
                self.refresh_apprentice();
            }
            Ask::MemoryWipe => engine.apprentice().memory_wipe(),
            Ask::StartTier2 { .. } => {}
        }
        self.dirty = true;
    }

    /// Every start at Tier 2 asks first (user decision 2026-12-06), Cancel
    /// the default: `Start the Apprentice at Tier 2? It can send requests
    /// to in-scope hosts.` A Tier 1 start never asks. While it already
    /// runs nothing is started, so nothing asks; it says so. "Runs" is the
    /// engine's live state (a stale snapshot must never skip the question),
    /// and no start is attempted then.
    pub(super) fn apprentice_ask_tier2(&mut self, open: bool) {
        let running = self
            .engine
            .as_ref()
            .map_or(self.apprentice_snapshot.running, |e| {
                e.apprentice().is_running()
            });
        if running {
            self.toast(
                "Apprentice: the Apprentice server is already running",
                ToastLevel::Warn,
            );
            if open {
                self.apprentice_open();
            }
            return;
        }
        let mut d = crate::apprentice::tier2_confirm();
        d.purpose = dialog::Purpose::Apprentice;
        self.apprentice.ask = Some(Ask::StartTier2 { open });
        self.apprentice_show_dialog(d);
    }
}

impl AppState {
    /// The answer to the remote-endpoint confirm: send the prompt now (the
    /// window comes back first), or keep it and say it was not sent.
    fn apprentice_consented(&mut self, yes: bool) {
        if let Some(engine) = &self.engine {
            engine.apprentice().consent_remote(yes);
        }
        self.refresh_apprentice();
        self.apprentice_restore();
        // Asked by the run panel's Start (AT9): the answer is only recorded;
        // the run starts on the next Start, never by itself.
        if matches!(&self.overlay, Some(Overlay::Apprentice(w)) if w.tier3.is_some()) {
            if yes {
                self.toast(
                    "Endpoint allowed this session · press Start",
                    ToastLevel::Info,
                );
            } else {
                self.toast("Not started · you declined the endpoint", ToastLevel::Info);
            }
            self.dirty = true;
            return;
        }
        if yes {
            if let Some(Overlay::Apprentice(win)) = &self.overlay {
                let win = win.clone();
                self.apprentice_send(win);
            }
        } else {
            let ep = self
                .apprentice_snapshot
                .driver
                .endpoint_label
                .as_deref()
                .map_or_else(|| "the model endpoint".to_owned(), |e| cards::safe(e, 256));
            self.apprentice.not_sent = Some(format!("Not sent · you declined {ep}"));
            self.dirty = true;
        }
    }
}

/// What the Tier-3 panel's handler does once a command has run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// Nothing more.
    Nothing,
    /// Ask for this session's consent to the remote endpoint (Start).
    Consent,
}

/// The toast for an open request detail that closed because its request
/// left the queue (the panel's muted note says the same in the list).
fn detail_closed_toast(note: crate::apprentice::tier3::PanelNote) -> &'static str {
    use crate::apprentice::tier3::PanelNote;
    match note {
        PanelNote::DetailGone { run_over: true } => {
            "Detail closed · the run stopped · that request was not sent"
        }
        _ => "Detail closed · that request is no longer waiting",
    }
}

/// Apprentice actions that are not the Tier-3 panel's and act from anywhere
/// (a global chord or a rail / status-line click reaches them while the panel
/// has focus): the panel is left first, which denies what is parked.
fn is_app_level(cmd: Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Start | Cmd::StartTier2 | Cmd::ObserveToggle | Cmd::OpenHandoff(_)
    )
}

/// `METHOD target` of a request's start line, escaped and short.
fn start_line(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|b| *b == b'\r' || *b == b'\n')
        .unwrap_or(bytes.len())
        .min(512);
    let line = String::from_utf8_lossy(bytes.get(..end).unwrap_or_default());
    let mut parts = line.split(' ').filter(|p| !p.is_empty());
    match (parts.next(), parts.next()) {
        (Some(m), Some(t)) => crate::ui::ellipsize(&cards::safe(&format!("{m} {t}"), 512), 40),
        _ => String::new(),
    }
}

/// A disabled button's reason as a toast (at most 48 cells, shell spec §5):
/// `Open in Transmuter is off: step 2 x is …` → `Step 2 x is …`.
fn toast_reason(why: &str) -> String {
    let short = why.split_once(": ").map_or(why, |(_, rest)| rest);
    crate::ui::ellipsize(&capitalised(short), 48)
}

/// `s` with its first letter in upper case.
fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// A right press outside the Apprentice window (QA-2173): on something the
/// panes or the tool drew, not on the window itself, its status hints or
/// nothing at all.
fn right_press_outside(target: Option<&HitTarget>) -> bool {
    match target {
        None | Some(HitTarget::Overlay | HitTarget::Backdrop) => false,
        Some(HitTarget::Button(a) | HitTarget::ReleaseButton(a)) => {
            !matches!(**a, Action::Apprentice(_))
        }
        Some(_) => true,
    }
}
