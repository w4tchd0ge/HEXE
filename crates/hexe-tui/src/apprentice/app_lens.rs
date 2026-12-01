//! The Apprentice lens's app-side handling (AP3, `docs/ux/apprentice.md`
//! §3.3 and §7): handing the lens the snapshot, opening it (Go to
//! Apprentice, `apprentice.zoom` from the window, a view from the window's
//! tier chip), running its card presses through the window's press path, and
//! the trust rule for leaving it: a request only waits while a surface that
//! shows it is open, so leaving the lens denies every send and check pending
//! at that moment (one arriving later waits behind the chip's warn form).

use hexe_core::apprentice::handoff::DenyReason;

use super::{AppState, Overlay};
use crate::action::Action;
use crate::apprentice::cards;
use crate::apprentice::ApprenticeCmd as Cmd;
use crate::apprentice::{CardButton, LensTab};
use crate::toast::ToastLevel;
use crate::tools::apprentice::LensData;
use crate::tools::{AppRequest, ToolCx, ToolId};

impl AppState {
    /// True while the lens is the shown tool.
    pub(crate) fn apprentice_lens_shown(&self) -> bool {
        self.active == ToolId::Apprentice.tab()
    }

    /// Hands the lens what it shows: the snapshot, what the cards read, the
    /// scope as the cage enforces it, whether the project is temporary.
    /// Called whenever the snapshot is stored (never while drawing).
    pub(super) fn apprentice_sync_lens(&mut self) {
        let snap = self.apprentice_snapshot.clone();
        let extras = crate::apprentice::Extras {
            importing: self.apprentice.importing,
            planning: self.apprentice.planning,
            chains: self.apprentice.chains.clone(),
            ran: self.apprentice.ran,
            client_seen: self.apprentice.client_seen,
            remote_used: self.apprentice.remote_used.clone(),
            halted: self.apprentice.halted.clone(),
            unavailable: self.apprentice.unavailable.clone(),
            memory_file: self.apprentice.memory_file.clone(),
            revealed: self.apprentice.revealed.clone(),
            ..crate::apprentice::Extras::default()
        };
        let (include, exclude) = match &self.engine {
            Some(e) => {
                let scope = e.scope().get();
                let text = |r: &hexe_core::scope::ScopeRule| {
                    cards::safe(&crate::tools::target::scope::rule_text(r), 512)
                };
                (
                    scope
                        .include
                        .iter()
                        .filter(|r| r.enabled)
                        .map(text)
                        .collect(),
                    scope
                        .exclude
                        .iter()
                        .filter(|r| r.enabled)
                        .map(text)
                        .collect(),
                )
            }
            None => (Vec::new(), Vec::new()),
        };
        let remote = crate::apprentice::remote_label(self);
        let endpoint = snap
            .driver
            .endpoint_label
            .as_deref()
            .map(|e| cards::safe(e, 256));
        let plaintext = snap.driver.plaintext;
        let place = crate::apprentice::place_label(self);
        let run = self.tier3_run_brief();
        let data = LensData {
            snap,
            extras,
            include,
            exclude,
            temporary: self.project.temporary,
            remote,
            endpoint,
            plaintext,
            place,
            run,
            now_ms: crate::tools::apprentice::unix_now(),
        };
        let request = AppRequest::ApprenticeLens(std::sync::Arc::new(data));
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(t) = self.tools.get_mut(ToolId::Apprentice.index()) {
            t.receive(&request, &mut cx);
        }
    }

    /// Opens the lens (Go to Apprentice), on `view` when given, with handoff
    /// `select` selected when given. The window, if shown, is parked without
    /// denying anything: the lens shows the pending card too (§3.3).
    pub(super) fn apprentice_show_lens(&mut self, view: Option<LensTab>, select: Option<u64>) {
        if let Some(Overlay::Apprentice(win)) = self.overlay.take() {
            self.apprentice.parked = win;
        }
        self.refresh_apprentice();
        self.apprentice_sync_lens();
        self.select_tool(ToolId::Apprentice.tab());
        if let Some(v) = view {
            let _ = self.run_in(ToolId::Apprentice, &Action::Apprentice(Cmd::View(v)));
        }
        if let Some(id) = select {
            let _ = self.run_in(ToolId::Apprentice, &Action::Apprentice(Cmd::Select(id)));
        }
        self.dirty = true;
    }

    /// `apprentice.zoom` from the window: the lens on the window's focused
    /// card (`view`: the tier chip opens it at `cage`).
    pub(super) fn apprentice_zoom(&mut self, view: Option<LensTab>) {
        let focus = match &self.overlay {
            Some(Overlay::Apprentice(win)) => win.focus,
            _ => None,
        };
        self.apprentice_show_lens(view, focus);
    }

    /// The lens was left for another tool: every send and check pending now
    /// is denied (a request only waits while a surface showing it is open).
    pub(super) fn apprentice_lens_left(&mut self) {
        // The window over another tool shows them still: nothing to deny.
        if matches!(self.overlay, Some(Overlay::Apprentice(_))) {
            return;
        }
        let first = self.apprentice_snapshot.pending.first().cloned();
        let n = self.apprentice_deny_pending(DenyReason::LensLeft);
        if let Some(text) = denied_toast("Lens left", n, first.as_ref()) {
            self.toast(text, ToastLevel::Warn);
        }
    }

    /// A press of the lens detail's card: the window's press path, with the
    /// card built from the same handoff by the same builder (Import asks
    /// once; Approve re-cages in the engine). The lens hands over only the
    /// press of the card it shows (a stale target is dropped there).
    pub(super) fn apprentice_lens_press(&mut self, id: u64, which: CardButton) {
        let Some(h) = self
            .apprentice_snapshot
            .handoffs
            .iter()
            .find(|h| h.id == id)
            .cloned()
        else {
            return;
        };
        let card = cards::card(&h, &self.apprentice_snapshot, &self.apprentice);
        self.apprentice_press(id, which, &[card]);
    }
}

/// The toast of a denial the user caused by hiding the window or leaving
/// the lens (QA-2350): it names the request (one) or counts them, within
/// the 48-cell toast width; `None` when nothing was denied.
pub(super) fn denied_toast(
    what: &str,
    n: usize,
    first: Option<&crate::engine::apprentice::PendingConfirmView>,
) -> Option<String> {
    match (n, first) {
        (0, _) => None,
        (1, Some(p)) => {
            let head = format!("{what} · denied {} ", cards::safe(&p.method, 16));
            let room = 48usize.saturating_sub(crate::ui::width(&head) as usize);
            let url = crate::apprentice::ellipsize_middle(&cards::safe(&p.url, 512), room as u16);
            Some(format!("{head}{url}"))
        }
        (1, None) => Some(format!("{what} · 1 pending request denied")),
        (n, _) => Some(format!("{what} · {n} pending requests denied")),
    }
}
