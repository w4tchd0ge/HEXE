//! The waiting line and where the project was left, app side
//! (`docs/ux/no-dashboard.md`).
//!
//! A project opens in the view it was left in: the view's own navigation
//! action runs once at start, which sends nothing and starts nothing (rule
//! 9). Where the user is goes to `left.json` whenever it changes, written
//! by the engine off the UI thread.

use hexe_core::project::left::LeftOff;
use hexe_core::waiting::{LastSession, Waits};

use super::{AppState, Overlay};
use crate::action::{Action, OastCmd};
use crate::engine::waiting::WaitingQuery;
use crate::engine::EngineNotice;
use crate::hit::HitTarget;
use crate::shell::lens::{Lens, LensView};
use crate::shell::waiting::{Line, Place, WaitingCmd};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolId};
use crate::tutorial::model::Moment;

/// `view`'s name in `left.json` (`traffic.proxy`).
fn view_key(lens: Lens, view: LensView) -> String {
    format!("{}.{:?}", lens.def().id, view).to_lowercase()
}

/// What opens the place `key` names, if this build has one that is worth
/// coming back to: Held and Ritual hold nothing after a restart.
fn place_action(key: &str) -> Option<Action> {
    // Oracle and Canary were two views of Signals; they are one now.
    let key = match key {
        "signals.oracle" | "signals.canary" => Lens::Signals.def().id,
        key => key,
    };
    if key == Lens::Held.def().id || key == ToolId::Ritual.config_id() {
        return None;
    }
    for lens in Lens::ALL {
        if let Some(v) = lens.views().iter().find(|v| view_key(lens, **v) == key) {
            return Some(v.action());
        }
        if lens.def().id == key {
            return Some(lens.go_action());
        }
    }
    ToolId::ALL
        .into_iter()
        .find(|t| t.config_id() == key)
        .map(|t| Action::SelectTab(t.tab()))
}

fn wall_ms() -> u64 {
    crate::tools::wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl AppState {
    /// Where the user is: a built-in's shown view. `None` on a plugin tab,
    /// which may not be there next time.
    fn place_now(&self) -> Option<Place> {
        let tool = self.active_builtin()?;
        let view = self.active_tool()?;
        let cx = self.render_cx(false);
        let line = crate::tools::context_line_of(view, &cx);
        let active = |s: &crate::shell::context_line::Switcher| {
            s.items
                .iter()
                .enumerate()
                .find(|(_, i)| i.active)
                .map(|(n, i)| (n, i.press.clone()))
        };
        if let Some(lens) = line.lens {
            let views = lens.views();
            let shown = line
                .switcher
                .as_ref()
                .and_then(active)
                .and_then(|(_, press)| views.iter().find(|v| v.action() == press))
                .or_else(|| views.iter().find(|v| v.def().tool == tool));
            return Some(match shown {
                Some(v) => Place {
                    key: view_key(lens, *v),
                    action: v.action(),
                    label: lens.title().to_owned(),
                },
                None => Place {
                    key: lens.def().id.to_owned(),
                    action: lens.go_action(),
                    label: lens.title().to_owned(),
                },
            });
        }
        // A tool with its own tabs keeps the open one; its number is
        // enough (a tab's name can be a target's text).
        let tab = line
            .switcher
            .as_ref()
            .filter(|s| s.tabs.is_some())
            .and_then(active)
            .map(|(n, _)| n + 1);
        Some(Place {
            key: tool.config_id().to_owned(),
            action: Action::SelectTab(tool.tab()),
            label: match tab {
                Some(n) => format!("{} {n}", tool.title()),
                None => tool.title().to_owned(),
            },
        })
    }

    /// The word whose place the shown view is, and the view's tool (the
    /// stopped work has two places).
    fn waiting_place(&self) -> Option<(WaitingCmd, ToolId)> {
        let tool = self.active_builtin()?;
        let word = match tool {
            ToolId::Findings => WaitingCmd::Findings,
            ToolId::Oast => WaitingCmd::Signals,
            ToolId::Tools | ToolId::Scanner => WaitingCmd::Jobs,
            _ => return None,
        };
        Some((word, tool))
    }

    /// Opens the project where `left` says it was left (Traffic when
    /// nothing is known) and notes the start of this session.
    pub(super) fn open_where_left(&mut self, left: Option<LeftOff>) {
        let now_ms = wall_ms();
        let known = left.is_some();
        let left = left.unwrap_or_default();
        let w = &mut self.waiting;
        w.last = LastSession {
            // Without a last session nothing of it was stopped.
            opened_ms: if known { left.opened_ms } else { now_ms },
            closed_ms: left.closed_ms,
            now_ms,
        };
        let action = place_action(&left.view);
        w.left = LeftOff {
            view: left.view,
            opened_ms: now_ms,
            closed_ms: 0,
            hits_seen: left.hits_seen,
        };
        if let Some(action) = action {
            // Not `apply`: the user did not do this, so it is no first
            // action for the tips and no first visit for the tours, whose
            // progress is not even loaded yet.
            self.apply_action(action);
        }
        self.waiting.at = self.waiting_place();
    }

    /// The engine is up: saves where the user is and asks what waits.
    pub(super) fn waiting_engine_up(&mut self) {
        if let Some(p) = self.place_now() {
            self.waiting.left.view = p.key;
        }
        self.left_save();
        self.waiting_ask();
    }

    fn left_save(&self) {
        if self.waiting.ended || self.in_example() {
            return;
        }
        if let Some(e) = &self.engine {
            e.save_left(self.waiting.left.clone());
        }
    }

    /// Asks for the counts. One question at a time: under a stream of
    /// changes the next one waits for the answer.
    fn waiting_ask(&mut self) {
        if self.in_example() {
            return;
        }
        let w = &mut self.waiting;
        if w.request.is_some() {
            w.again = true;
            return;
        }
        w.again = false;
        w.hits_stale = false;
        w.polled = w.after_poll;
        let query = WaitingQuery {
            last: w.last,
            hits_seen: w.left.hits_seen,
            hits_upto: w.hits_upto,
        };
        w.request = self.engine.as_ref().map(|e| e.waiting(query));
    }

    /// After an action: saves a changed place, and takes a word off the
    /// line once the user has been at its place and left it.
    pub(super) fn waiting_after(&mut self) {
        if !self.waiting.tip && self.waiting_line().is_some() {
            self.waiting.tip = true;
            self.offer_tip(Moment::WaitingLine);
        }
        let at = self.waiting_place();
        if self.waiting.at != at {
            if let Some(was) = std::mem::replace(&mut self.waiting.at, at) {
                self.waiting_seen(was);
            }
        }
        if at.is_none() && self.waiting.back.take().is_some() {
            self.dirty = true;
        }
        if let Some(p) = self.place_now() {
            if p.key != self.waiting.left.view {
                self.waiting.left.view = p.key;
                self.left_save();
            }
        }
    }

    /// The user has been at the place of `was`.
    fn waiting_seen(&mut self, (was, tool): (WaitingCmd, ToolId)) {
        let w = &mut self.waiting;
        match was {
            WaitingCmd::Signals => {
                w.counts.hits = Waits::default();
                w.counts.unseen = None;
                if w.hits_newest > w.left.hits_seen {
                    w.left.hits_seen = w.hits_newest;
                    self.left_save();
                }
                // A count on its way was asked before this.
                if self.waiting.request.is_some() {
                    self.waiting.hits_stale = true;
                    self.waiting.again = true;
                }
            }
            WaitingCmd::Jobs => {
                w.tools_seen |= tool == ToolId::Tools;
                w.scans_seen |= tool == ToolId::Scanner;
                w.counts.jobs = w.counts.stopped.left(w.tools_seen, w.scans_seen);
            }
            // Findings wait until they are decided.
            _ => {}
        }
        self.dirty = true;
    }

    /// The engine's side of the line: the counts, and what changes them.
    pub(super) fn waiting_notice(&mut self, notice: &EngineNotice) {
        match notice {
            EngineNotice::Waiting { request, result } if self.waiting.request == Some(*request) => {
                let w = &mut self.waiting;
                w.request = None;
                w.hits_newest = w.hits_newest.max(result.newest_hit);
                if w.left.hits_seen.is_none() && result.newest_hit.is_some() {
                    // The first time this project is asked: what is there
                    // already was there to see.
                    w.left.hits_seen = result.newest_hit;
                    self.left_save();
                } else if w.hits_newest.is_some() && w.left.hits_seen > w.hits_newest {
                    // Seen more than there is: the hits were deleted or the
                    // file is not this project's. The next hit is news.
                    w.left.hits_seen = w.hits_newest;
                    self.left_save();
                }
                let w = &mut self.waiting;
                if w.polled && w.hits_upto.is_none() {
                    w.hits_upto = w.hits_newest;
                }
                w.counts = result.clone();
                if w.hits_stale {
                    // The user went to the hits before this count said how
                    // far they go: all it knows of are seen.
                    w.counts.hits = Waits::default();
                    w.counts.unseen = None;
                    if result.newest_hit > w.left.hits_seen {
                        w.left.hits_seen = result.newest_hit;
                        self.left_save();
                    }
                }
                let w = &mut self.waiting;
                w.counts.jobs = w.counts.stopped.left(w.tools_seen, w.scans_seen);
                if w.again {
                    self.waiting_ask();
                }
                self.dirty = true;
            }
            // The first poll that works brings the hits of the time HEXE
            // was closed; one that failed brought none.
            EngineNotice::OastPolled(report) if report.ok && !self.waiting.after_poll => {
                self.waiting.after_poll = true;
                self.waiting_ask();
            }
            EngineNotice::OastInteraction(hit) => {
                self.waiting.hits_newest = self.waiting.hits_newest.max(Some(hit.seq.0));
            }
            EngineNotice::OastResync { .. } => self.waiting_ask(),
            // Deciding on a finding takes it off the line.
            EngineNotice::FindingsChanged(_) | EngineNotice::FindingsResync
                if self.waiting.counts.findings.count > 0 =>
            {
                self.waiting_ask();
            }
            _ => {}
        }
    }

    /// The last state of `left.json`: closed in good order, now.
    pub(super) fn left_at_exit(&mut self) {
        if let Some(at) = self.waiting.at {
            self.waiting_seen(at);
        }
        self.waiting.left.closed_ms = wall_ms();
        self.left_save();
        self.waiting.ended = true;
    }

    /// The first start's cards are on: one is open, or one waits under the
    /// "Your terminal" or "Your colours" it opened. Each opens the next in
    /// one step, so no frame is between them; `tutorial.first_start` says
    /// less, it stays set when the user leaves the cards for the palette.
    fn first_start_on(&self) -> bool {
        self.overlay.as_ref().is_some_and(Overlay::is_start_card)
            || self.setup_parked.as_ref().is_some_and(|c| c.first_start)
    }

    /// The waiting line, while it shows: something waits, the user did not
    /// close it, and nothing of the first start, the tutorial or the
    /// example is on.
    pub(crate) fn waiting_line(&self) -> Option<Line<'_>> {
        let w = &self.waiting;
        if w.closed
            || w.counts.is_empty()
            || self.first_start_on()
            || self.in_example()
            || self.tutorial.running()
        {
            return None;
        }
        let over = self
            .pointer
            .as_ref()
            .and_then(|p| p.region.as_ref())
            .and_then(|r| match &r.target {
                HitTarget::Button(a) => match **a {
                    Action::Waiting(cmd) => Some(cmd),
                    _ => None,
                },
                _ => None,
            });
        Some(Line {
            counts: &w.counts,
            back: w.back.as_ref().map(|p| p.label.as_str()),
            over,
        })
    }

    /// Rows the waiting line takes under the top bar.
    pub(crate) fn waiting_rows(&self) -> u16 {
        u16::from(self.waiting_line().is_some())
    }

    /// Runs a [`WaitingCmd`]: every one only shows a place or the line.
    pub(super) fn waiting_action(&mut self, cmd: WaitingCmd) {
        self.dirty = true;
        match cmd {
            WaitingCmd::Show => {
                self.waiting.closed = false;
                if self.waiting.counts.is_empty() {
                    self.toast("Nothing waits for you", ToastLevel::Info);
                }
            }
            WaitingCmd::Close => {
                self.waiting.closed = true;
                self.waiting.back = None;
            }
            WaitingCmd::Back => match self.waiting.back.take() {
                Some(p) => self.apply(p.action),
                None => self.toast("Nowhere to go back to", ToastLevel::Info),
            },
            WaitingCmd::Findings => {
                self.waiting_go(Lens::Findings.go_action());
                // Not while the Apprentice asks first whether to leave.
                let there = self.active == ToolId::Findings.tab();
                if let (true, Some(id)) = (there, self.waiting.counts.newest_finding) {
                    self.run_requests(vec![AppRequest::ShowNewFinding(id)], 0);
                }
            }
            WaitingCmd::Signals => {
                // The word names the newest hit not seen: show that one.
                let unseen = self.waiting.counts.unseen.clone();
                let after = self.waiting.left.hits_seen.unwrap_or(0);
                self.waiting_go(Action::Oast(OastCmd::Show));
                // Not while the Apprentice asks first whether to leave.
                let there = self.active == ToolId::Oast.tab();
                if let (true, Some((payload, seq))) = (there, unseen) {
                    let show = AppRequest::ShowOastHit {
                        payload,
                        seq,
                        after,
                    };
                    self.run_requests(vec![show], 0);
                }
            }
            WaitingCmd::Jobs => {
                let w = &self.waiting;
                let tools = w.counts.stopped.tools.count > 0 && !w.tools_seen;
                let scans = w.counts.stopped.scans.count > 0 && !w.scans_seen && !tools;
                let view = if scans {
                    LensView::Scans
                } else {
                    LensView::Tools
                };
                let newest = w.counts.stopped.newest_tool.filter(|_| tools);
                self.waiting_go(view.action());
                // The Jobs view shows one host at a time: to the stopped
                // one's.
                if let Some(id) = newest {
                    self.run_requests(vec![AppRequest::ShowJob(id)], 0);
                }
            }
        }
    }

    /// Opens a word's place and keeps the way back to where the user was
    /// before the first word.
    fn waiting_go(&mut self, action: Action) {
        let from = self.place_now();
        let was = self.waiting_place();
        self.apply(action);
        let moved = self.place_now().map(|p| p.key) != from.as_ref().map(|p| p.key.clone());
        if moved && was.is_none() && self.waiting_place().is_some() {
            self.waiting.back = from;
        }
    }
}

/// Every view has a name in `left.json` that fits the file and leads back
/// to it.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::lens::VIEWS;

    #[test]
    fn every_place_has_a_name_that_leads_back() {
        for def in VIEWS {
            let lens = Lens::ALL
                .into_iter()
                .find(|l| l.views().contains(&def.view))
                .unwrap();
            let key = view_key(lens, def.view);
            assert!(key.len() <= hexe_core::project::left::MAX_VIEW, "{key}");
            assert_eq!(place_action(&key), Some(def.view.action()), "{key}");
        }
        assert_eq!(
            place_action("recast"),
            Some(Action::SelectTab(ToolId::Recast.tab()))
        );
    }

    /// `left.json` from when Oracle and Canary were two views.
    #[test]
    fn the_old_signals_views_open_signals() {
        let signals = place_action("signals");
        assert!(signals.is_some());
        for key in ["signals.oracle", "signals.canary"] {
            assert_eq!(place_action(key), signals, "{key}");
        }
    }

    #[test]
    fn places_that_come_back_empty_or_are_gone_open_traffic() {
        for key in ["held", "ritual", "dashboard", "", "traffic.nope", "plugin"] {
            assert_eq!(place_action(key), None, "{key}");
        }
    }
}

/// The line and the way back in the whole app.
#[cfg(test)]
#[path = "app_waiting_tests.rs"]
mod app_tests;
