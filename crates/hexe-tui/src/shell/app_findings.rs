//! The stats bar and the findings menu, app side (lens shell,
//! `docs/design/lens-shell-bench-statsbar.md` Part 2).
//!
//! The bar's sampler is a re-arming one-second deadline in
//! [`AppState::next_deadline`]: it starts when the engine attaches,
//! reads three atomics, the issue counts (one short lock) and the wall
//! clock, and marks the frame dirty only when what the bar draws changed.
//! The findings menu is [`Overlay::Findings`]: its rows are asked of the
//! engine (ranked off the UI thread), its detail's evidence loads through
//! the shared evidence viewer, and Send to Recast hands that request to
//! Recast as a new item (never sent).

use hexe_core::scanner::{IssueQuery, IssueSource};

use super::{AppState, Overlay};
use crate::action::{Action, ScrollDir};
use crate::engine::EngineNotice;
use crate::hit::HitTarget;
use crate::shell::findings_menu::{FindingsMenu, View, LIST_LIMIT};
use crate::shell::quick_menu::ShellCmd;
use crate::shell::stats_bar::{self, Bar, Raw, SAMPLE_EVERY};
use crate::shell::top_panel;
use crate::toast::ToastLevel;
use crate::tools::evidence::SendTo;
use crate::tools::ToolCx;

impl AppState {
    /// The screen row of the context line: the first below the top bar's
    /// panel ([`top_panel::rows`]), and the waiting line while it shows, on
    /// the screen last drawn.
    pub(crate) fn context_row(&self) -> u16 {
        self.context_row_at(self.screen.map_or(0, |r| r.height))
    }

    /// [`Self::context_row`] on a screen `height` rows high.
    pub(crate) fn context_row_at(&self, height: u16) -> u16 {
        top_panel::rows(height).saturating_add(self.waiting_rows())
    }

    /// Where an overlay is placed on the screen last drawn
    /// ([`top_panel::overlay_area`]), as the renderer places it.
    pub(crate) fn overlay_screen(&self) -> Option<ratatui::layout::Rect> {
        self.screen.map(top_panel::overlay_area)
    }

    /// Starts the bar's sampler: one sample now, the next a second later.
    pub(crate) fn stats_arm(&mut self) {
        let now = self.now();
        if self.stats_sample(now) {
            self.dirty = true;
        }
    }

    /// The bar's due sample, if its timer runs.
    pub(super) fn stats_due(&self) -> Option<std::time::Instant> {
        self.stats.due
    }

    /// The timer: one sample when due, re-armed a second from `now`.
    pub(super) fn stats_tick(&mut self, now: std::time::Instant) {
        // Only the lens shell draws the bar: the classic one never redraws
        // for it.
        if self.stats.due.is_some_and(|d| d <= now) && self.stats_sample(now) {
            self.dirty = true;
        }
    }

    /// Takes one sample at `now` and re-arms; true when what the bar draws
    /// changed.
    fn stats_sample(&mut self, now: std::time::Instant) -> bool {
        let raw = self.stats_raw();
        let clock = stats_bar::clock(crate::tools::wall_now(), stats_bar::local_offset());
        self.stats.due = Some(now + SAMPLE_EVERY);
        let changed = self.stats.sample(raw, now, clock);
        self.findings_menu_follow(raw.newest_seq);
        changed
    }

    /// One reading: the engine's counters (tests: the injected feed, else
    /// zeros and no RAM) and the issue counts.
    fn stats_raw(&self) -> Raw {
        let seen = self.stats.seen_seq;
        // No engine (yet): the counts stay as last known.
        let shown = &self.stats.shown;
        let (findings, unseen, newest_seq) =
            self.engine
                .as_ref()
                .map_or((shown.findings, shown.unseen, shown.newest_seq), |e| {
                    let (c, unseen) = e.scan_issue_counts(seen);
                    (c.total, unseen, c.newest_seq)
                });
        #[cfg(not(test))]
        let (bytes, resident) = self
            .engine
            .as_ref()
            .map_or(((0, 0), None), |e| (e.proxy_bytes(), e.resident_bytes()));
        #[cfg(test)]
        let (bytes, resident) = self.stats.feed.as_ref().map_or(((0, 0), None), |f| {
            let bytes = *f
                .bytes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let resident = *f
                .resident
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (bytes, resident)
        });
        Raw {
            bytes,
            resident,
            findings,
            unseen,
            newest_seq,
            rules: self.rules_on(),
            rules_waiting: self.rules_waiting(),
            ext: self.engine.as_ref().map_or(0, |e| e.browser_ext_loaded()),
            upstream: self.upstream_state(),
        }
    }

    /// Proxy match-and-replace rules that are on (MR; 0 while paused or
    /// with no engine).
    pub(crate) fn rules_on(&self) -> usize {
        self.engine.as_ref().map_or(0, |e| {
            if e.proxy_rules_paused() {
                return 0;
            }
            e.hooks().active_proxy_rules().count()
        })
    }

    /// An upstream proxy can be used, and whether the last try failed.
    fn upstream_state(&self) -> Option<bool> {
        let up = self.engine.as_ref()?.upstream();
        up.is_active().then(|| up.is_failing())
    }

    /// The project's proxy rules waiting for consent that are on (MR
    /// review): the chip says so.
    pub(crate) fn rules_waiting(&self) -> usize {
        self.engine.as_ref().map_or(0, |e| {
            e.hooks()
                .waiting_for_consent()
                .filter(|h| h.enabled)
                .count()
        })
    }

    /// The `M&R n` chip follows a rule change at once (not at the next
    /// sample).
    pub(crate) fn rules_chip_follow(&mut self) {
        let (n, w) = (self.rules_on(), self.rules_waiting());
        if self.stats.shown.rules != n || self.stats.shown.rules_waiting != w {
            self.stats.shown.rules = n;
            self.stats.shown.rules_waiting = w;
            self.dirty = true;
        }
        // BX-E: the `ext n` chip follows a launch or a close.
        let ext = self.engine.as_ref().map_or(0, |e| e.browser_ext_loaded());
        if self.stats.shown.ext != ext {
            self.stats.shown.ext = ext;
            self.dirty = true;
        }
        let upstream = self.upstream_state();
        if self.stats.shown.upstream != upstream {
            self.stats.shown.upstream = upstream;
            self.dirty = true;
        }
    }

    /// The bar's model for the renderer.
    pub(crate) fn stats_bar_model(&self) -> Bar {
        let project = self
            .example_rail_name()
            .or_else(|| (!self.project.name.is_empty()).then(|| self.project.name.clone()));
        Bar {
            intercept: self.proxy.intercept,
            held: self.proxy.pending,
            shown: self.stats.shown.clone(),
            project,
            glyphs: self.theme.glyphs,
        }
    }

    /// An issue notice (active or passive) moves the count at once, not
    /// at the next sample.
    pub(super) fn findings_notice(&mut self, notice: &EngineNotice) {
        match notice {
            EngineNotice::Scan {
                update: crate::engine::ScanUpdate::Issue(_),
                ..
            }
            | EngineNotice::ScanLate { .. }
            | EngineNotice::PassiveIssue { .. } => {
                let Some(engine) = &self.engine else {
                    return;
                };
                let (counts, unseen) = engine.scan_issue_counts(self.stats.seen_seq);
                if self
                    .stats
                    .set_findings(counts.total, unseen, counts.newest_seq)
                {
                    self.dirty = true;
                }
                self.findings_menu_follow(counts.newest_seq);
            }
            EngineNotice::ScanIssueList { request, rows } => {
                if let Some(Overlay::Findings(m)) = &mut self.overlay {
                    if m.req == Some(*request) {
                        m.set_rows(rows.clone());
                        self.dirty = true;
                        self.findings_menu_settle();
                    }
                }
            }
            EngineNotice::HistoryRecord { .. } => {
                let mut cx = ToolCx::at(self.engine.clone(), self.now());
                let mut hit = false;
                if let Some(Overlay::Findings(m)) = &mut self.overlay {
                    hit = m.evidence.on_engine(notice, &mut cx)
                        != crate::tools::evidence::Loaded::NotMine;
                }
                if hit {
                    self.dirty = true;
                    // A send asked for while it loaded went out: close.
                    let requests = cx.take_requests();
                    if requests
                        .iter()
                        .any(|r| matches!(r, crate::tools::AppRequest::SendToRecast { .. }))
                    {
                        self.overlay = None;
                    }
                    self.run_requests(requests, 0);
                }
            }
            _ => {}
        }
    }

    /// While the menu is open, a newer book (`newest`) asks for the list
    /// again.
    fn findings_menu_follow(&mut self, newest: u64) {
        let ask = matches!(&self.overlay, Some(Overlay::Findings(m)) if m.asked_at != newest);
        if ask {
            self.findings_menu_ask();
        }
    }

    /// Asks the engine for the menu's rows (with no engine: an empty list).
    fn findings_menu_ask(&mut self) {
        let engine = self.engine.clone();
        let newest = self.stats.shown.newest_seq;
        let Some(Overlay::Findings(m)) = &mut self.overlay else {
            return;
        };
        m.asked_at = newest;
        match engine {
            Some(e) => {
                m.req = Some(e.scan_issue_list(IssueQuery {
                    source: m.filter,
                    limit: LIST_LIMIT,
                }));
            }
            None => {
                m.req = None;
                m.loaded = true;
            }
        }
        self.dirty = true;
    }

    /// `shell.findings_menu`: opens the menu under the bar's findings
    /// segment (closes it when it is open). Opening marks every finding
    /// seen.
    pub(crate) fn open_findings_menu(&mut self) {
        match &self.overlay {
            Some(Overlay::Findings(_)) => {
                self.overlay = None;
                self.dirty = true;
                return;
            }
            Some(Overlay::Menu(_) | Overlay::Quick(_)) | None => {}
            Some(Overlay::Apprentice(_)) => {
                if let Some(Overlay::Apprentice(win)) = self.overlay.take() {
                    self.apprentice.beneath = Some(win);
                }
            }
            Some(_) => return,
        }
        let (counts, passive_on) = self.engine.as_ref().map_or_else(
            || (hexe_core::scanner::IssueCounts::default(), true),
            |e| (e.scan_issue_counts(0).0, e.passive_enabled()),
        );
        let newest = counts.newest_seq.max(self.stats.shown.newest_seq);
        let mut menu =
            FindingsMenu::new(self.stats.seen_seq, counts.stored_seq, self.findings_anchor);
        menu.passive_on = passive_on;
        // Opening clears the bar's `· M new`; the rows keep their `•`.
        self.stats.seen_seq = newest;
        let total = if self.engine.is_some() {
            counts.total
        } else {
            self.stats.shown.findings
        };
        self.stats.set_findings(total, 0, newest);
        self.overlay = Some(Overlay::Findings(Box::new(menu)));
        self.pivot = None;
        self.dirty = true;
        self.findings_menu_ask();
    }

    /// The panel's rect on the last frame's screen.
    fn findings_panel(&self, m: &FindingsMenu) -> ratatui::layout::Rect {
        let screen = self
            .overlay_screen()
            .unwrap_or_else(|| ratatui::layout::Rect::new(0, 0, 80, 24));
        crate::ui::findings_menu::panel(screen, m.anchor)
    }

    /// The selection changed: keep it in view and load its evidence (Send
    /// to Recast and the detail then have it at hand).
    fn findings_menu_settle(&mut self) {
        let engine = self.engine.clone();
        let now = self.now();
        let Some(Overlay::Findings(m)) = &self.overlay else {
            return;
        };
        let visible = crate::ui::findings_menu::visible_rows(self.findings_panel(m));
        let Some(Overlay::Findings(m)) = &mut self.overlay else {
            return;
        };
        m.reveal(visible);
        let want = m
            .current()
            .and_then(|r| r.evidence.map(|t| (t, r.marks.clone())));
        match want {
            Some((txn, marks)) => {
                let marks = marks
                    .into_iter()
                    .map(|mk| {
                        (
                            mk.side,
                            hexe_core::http::Span::new(mk.range.start, mk.range.end),
                        )
                    })
                    .collect();
                let cx = ToolCx::at(engine, now);
                m.evidence.show(
                    hexe_core::history::HistoryId(txn.0),
                    hexe_core::findings::Side::Request,
                    marks,
                    &cx,
                );
            }
            None => m.evidence.clear(),
        }
    }

    /// Handles an action while the findings menu holds focus.
    pub(super) fn findings_menu_action(&mut self, action: Action) {
        let Some(Overlay::Findings(m)) = &self.overlay else {
            return;
        };
        let page = crate::ui::findings_menu::visible_rows(self.findings_panel(m)).max(1);
        let detail = m.view == View::Detail;
        let step = |s: &mut Self, delta: isize| {
            if let Some(Overlay::Findings(m)) = &mut s.overlay {
                if m.view == View::Detail {
                    m.scroll = m.scroll.saturating_add_signed(delta);
                    s.findings_detail_clamp();
                    return;
                }
                m.step(delta);
            }
            s.findings_menu_settle();
        };
        let page_i = isize::try_from(page).unwrap_or(isize::MAX);
        match &action {
            Action::Cancel => {
                if detail {
                    if let Some(Overlay::Findings(m)) = &mut self.overlay {
                        m.view = View::List;
                    }
                } else {
                    self.overlay = None;
                }
            }
            Action::Shell(ShellCmd::FindingsMenu) | Action::ContextMenuAt(_) => {
                self.overlay = None;
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                if matches!(at.target, None | Some(HitTarget::Backdrop)) =>
            {
                self.overlay = None;
            }
            Action::ScrollUp => step(self, -1),
            Action::ScrollDown => step(self, 1),
            Action::Scroll { dir, .. } => {
                let d = if matches!(dir, ScrollDir::Down) {
                    1
                } else {
                    -1
                };
                step(self, if detail { 3 * d } else { d });
            }
            // A3: the scroll bar shows the view from `offset`; in the list
            // the selection comes along into it.
            Action::ScrollTo { offset, view, .. } => {
                if let Some(Overlay::Findings(m)) = &mut self.overlay {
                    if detail {
                        m.scroll = *offset;
                    } else {
                        let last = m.rows.len().saturating_sub(1);
                        m.top = (*offset).min(last);
                        let end = offset.saturating_add(view.saturating_sub(1)).min(last);
                        m.selected = m.selected.clamp(m.top, end.max(m.top));
                    }
                }
                if detail {
                    self.findings_detail_clamp();
                } else {
                    self.findings_menu_settle();
                }
            }
            Action::PageUp => step(self, -page_i),
            Action::PageDown => step(self, page_i),
            Action::ScrollTop => step(self, isize::MIN / 2),
            Action::ScrollBottom => step(self, isize::MAX / 2),
            Action::Confirm => self.findings_open_detail(None),
            Action::ActivateMenuRow { level: 0, row } => self.findings_open_detail(Some(*row)),
            Action::ActivateMenuRow { level: 1, row } => {
                let pick = crate::ui::findings_menu::FILTERS.get(*row).copied();
                if let Some(f) = pick {
                    self.findings_set_filter(f);
                }
            }
            Action::Shell(ShellCmd::FindingsFilter) => {
                let next = match &self.overlay {
                    Some(Overlay::Findings(m)) => m.filter.next(),
                    _ => IssueSource::All,
                };
                self.findings_set_filter(next);
            }
            Action::SendToRecast => self.findings_send_to_recast(),
            // Deliberate global chords still work and replace the menu.
            Action::CommandPalette | Action::Help | Action::Quit => {
                self.overlay = None;
                self.apply_global(action);
            }
            Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt) => self.apprentice_halt(),
            // Anything else is ignored: no fall-through to the pane.
            _ => {}
        }
        self.dirty = true;
    }

    /// Keeps the detail's scroll inside its lines.
    fn findings_detail_clamp(&mut self) {
        let Some(Overlay::Findings(m)) = &self.overlay else {
            return;
        };
        let panel = self.findings_panel(m);
        let cols = panel.width.saturating_sub(4);
        let lines = crate::ui::findings_menu::detail_lines(self, m, cols).len();
        let visible = crate::ui::findings_menu::visible_rows(panel);
        let max = lines.saturating_sub(visible);
        if let Some(Overlay::Findings(m)) = &mut self.overlay {
            m.scroll = m.scroll.min(max);
        }
    }

    /// Opens the detail of row `row` (the selected one with `None`).
    fn findings_open_detail(&mut self, row: Option<usize>) {
        let Some(Overlay::Findings(m)) = &mut self.overlay else {
            return;
        };
        if let Some(r) = row {
            m.selected = r.min(m.rows.len().saturating_sub(1));
        }
        if m.current().is_none() {
            return;
        }
        m.view = View::Detail;
        m.scroll = 0;
        self.findings_menu_settle();
    }

    /// Switches the filter and asks for its rows.
    fn findings_set_filter(&mut self, filter: IssueSource) {
        if let Some(Overlay::Findings(m)) = &mut self.overlay {
            m.filter = filter;
            m.view = View::List;
            m.selected = 0;
            m.top = 0;
            m.rows.clear();
            m.loaded = false;
            m.evidence.clear();
        }
        self.findings_menu_ask();
    }

    /// `recast.send_to` in the menu: the selected finding's evidence
    /// request becomes a new Recast item (never sent); the menu closes.
    fn findings_send_to_recast(&mut self) {
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        let Some(Overlay::Findings(m)) = &mut self.overlay else {
            return;
        };
        let why = match m.current() {
            None => Some("No finding selected"),
            Some(r) if r.evidence.is_none() => Some("This finding has no evidence request"),
            Some(r) if r.third_party => Some(crate::tools::scanner::THIRD_PARTY_NOT_SENT),
            Some(_) if m.evidence.record().is_some() => None,
            Some(_) if m.evidence.loading() => Some("The evidence is still loading · try again"),
            Some(_) => Some("That request is no longer in history"),
        };
        if let Some(why) = why {
            self.toast(why, ToastLevel::Info);
            return;
        }
        if m.evidence.send(SendTo::Recast, &mut cx) {
            self.overlay = None;
        }
        self.run_requests(cx.take_requests(), 0);
    }

    /// `text` with `{action.id}` keys filled for the findings menu's chain.
    pub(crate) fn fill_keys_for_menu(&self, text: &str) -> String {
        let chain = [crate::keymap::Context::FindingsMenu];
        crate::tools::fill_placeholders(text, &chain, &self.labeler(), &self.values())
    }

    /// Tests: puts `rows` in the open menu as if the engine answered.
    #[cfg(test)]
    pub(crate) fn findings_menu_put_rows(&mut self, rows: Vec<hexe_core::scanner::IssueSummary>) {
        if let Some(Overlay::Findings(m)) = &mut self.overlay {
            m.set_rows(rows);
        }
        self.findings_menu_settle();
        self.dirty = true;
    }
}
