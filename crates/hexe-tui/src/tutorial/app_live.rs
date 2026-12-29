//! Q8's app side (`docs/design/tutorial.md` §3, §7–§10; `docs/ux/tour.md`
//! §3, §11–§16): a child of `app`, so it reaches the app's private state.
//!
//! - **The first-start question** (storyboard A): after the authorized-use
//!   statement and "Your terminal", once; `Enter` chooses, `Esc` decides
//!   later (it returns at the next start). The answer is `[tutorial] mode`,
//!   written through the J5 queue (comments kept, off the UI thread).
//! - **Live tips** (storyboard E): one strip above the bottom line when a
//!   [`Moment`] comes, detected here from state changes around each
//!   [`Action`] and engine notice (never in render). A tip takes no focus
//!   and stops no key: any key carries on, counts as OK and still does its
//!   own job. At most three showings, never after `Don't show again`.
//! - **First-visit tours**: one card (QA-2304) the first time a lens or
//!   tool is shown with something in it, never for a lens a finished
//!   tutorial chapter taught (`covered_by`), never in the quiet minutes
//!   after the tutorial ([`TOUR_QUIET`]). Like a tip it takes no key: any
//!   key carries on, counts as `[ OK ]` (seen) and still does its job.
//! - **Practice**: the example project's tasks tick themselves off when
//!   their named check holds.
//! - **Chapter 7's preview layer**: while the Settings chapter runs,
//!   Settings applies its changes in memory (a config built from the edited
//!   text, never written); the stored config is put back when the chapter
//!   ends, the tutorial is left, or stops on a panic.
//!
//! Tips and tours follow the mode (off with `off`), never show during the
//! tutorial or over an overlay.

use super::tutorial_app::ModeWrite;
use super::*;
use crate::tutorial::check::Baseline;
use crate::tutorial::model::{self, Moment, TourWhen};
use crate::tutorial::{Card, CardKind, Mode, SettingsRows, TipRow, TutorialCmd};

/// What [`AppState::live_after`] compares with: the state before the
/// action.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LiveBefore {
    intercept: bool,
    rail: bool,
    selection: bool,
    vim: bool,
}

/// How long after the tutorial's last card (or leaving it) no first-visit
/// tour shows (QA-2304: right after the tutorial they came as a wall).
pub const TOUR_QUIET: std::time::Duration = std::time::Duration::from_secs(180);

/// The id of chapter 7, whose changes are previewed (brief Open 1).
pub const PREVIEW_CHAPTER: &str = "settings";

/// The part of `action` [`AppState::live_after`] reads (the action itself
/// moves into the dispatcher): its kind, and the text of a paste.
/// `None` for pointer motion and the wheel, which make no moment.
pub(crate) fn seen(action: &Action) -> Option<Action> {
    match action {
        Action::PointerMoved(_) | Action::Scroll { .. } => None,
        Action::Resize { .. } | Action::Paste(_) => Some(action.clone()),
        _ => Some(Action::Help),
    }
}

/// True if `text` reads as a curl command line.
fn is_curl(text: &str) -> bool {
    let t = text.trim_start();
    t.strip_prefix("curl")
        .is_some_and(|r| r.starts_with(char::is_whitespace))
}

/// Actions that do not carry on past a tip: pointer motion, the wheel,
/// terminal events, the tip's own buttons, and opening the palette (the
/// strip's key line names the palette route to `Don't show again`, which
/// must still find the tip there, QA-1934).
fn carries_on(a: &Action) -> bool {
    !matches!(
        a,
        Action::PointerMoved(_)
            | Action::Scroll { .. }
            | Action::Resize { .. }
            | Action::FocusChanged(_)
            | Action::Drag { .. }
            | Action::DragEnd { .. }
            | Action::CommandPalette
            | Action::Tutorial(TutorialCmd::TipOk | TutorialCmd::TipNever)
    )
}

impl AppState {
    // ---- modes -------------------------------------------------------------

    /// Tips and tours may appear by themselves now: the lens shell, a mode
    /// other than `off`, the tutorial not running.
    /// A config must be loaded: its `[tutorial] mode` decides (the bare
    /// state of unit tests has none, so they see no tips or tours).
    pub fn live_on(&self) -> bool {
        self.config.is_some() && self.tutorial.mode != Mode::Off && !self.tutorial.running()
    }

    /// Something the user is answering covers the screen: an overlay, or
    /// a tool's own modal (Recast's `[ Group… ]` dialog, a rename). Tips
    /// and tours never show over it and wait for it to close (QA-2016).
    pub fn live_covered(&self) -> bool {
        self.overlay.is_some()
            || self
                .active_tool()
                .and_then(|t| t.modal())
                .is_some_and(|m| m.modal_open() && !m.modal_hosts_cards())
    }

    /// A first-visit tour is on screen with nothing over it.
    pub fn tour_up(&self) -> bool {
        self.tutorial.tour.is_some() && !self.live_covered() && !self.tutorial.running()
    }

    /// The tip strip is drawn: a tip is up, nothing over it, the tutorial
    /// not running.
    pub fn tip_up(&self) -> bool {
        self.tutorial.tip.is_some() && !self.live_covered() && !self.tutorial.running()
    }

    // ---- around every action ------------------------------------------------

    /// Before an action runs: a tip closes when the user carries on (the
    /// key still does its job: nothing is swallowed); a tour takes only
    /// `Esc` (skip). True if the action was taken here.
    pub(crate) fn live_before(&mut self, action: &Action) -> (bool, LiveBefore) {
        // QA-2013: no tip before the user's first action (a startup, an
        // example project's seeding, a notice is not one).
        if !matches!(
            action,
            Action::PointerMoved(_)
                | Action::Resize { .. }
                | Action::FocusChanged(_)
                | Action::Scroll { .. }
        ) && !self.tutorial.scripting
        {
            self.tutorial.user_acted = true;
        }
        if self.tutorial.tip.is_some() && self.overlay.is_none() && carries_on(action) {
            // Carrying on counts as OK.
            self.tutorial.tip = None;
            self.dirty = true;
        }
        // QA-2304: a tour is never modal. Carrying on (any key, `Esc`
        // too) counts as `[ OK ]`: seen, and the key still does its job.
        if self.tour_up()
            && carries_on(action)
            && !matches!(action, Action::Tutorial(TutorialCmd::TourNext))
            && !matches!(
                action,
                Action::Click(_) | Action::DoubleClick(_) | Action::TripleClick(_)
            )
        {
            self.tour_end();
        }
        let before = LiveBefore {
            intercept: self.proxy.intercept,
            rail: self.rail_shown(),
            selection: self.editor_selected(),
            vim: crate::editor::vim::on(),
        };
        (false, before)
    }

    /// After an action ran: the moments it made, a tour now due, practice
    /// done, and chapter 7's preview layer kept in step.
    pub(crate) fn live_after(&mut self, action: &Option<Action>, before: LiveBefore) {
        self.preview_sync();
        // The tutorial started: a tip or tour on screen gives way (a tour
        // not seen this way shows the next time its lens opens).
        if self.tutorial.running() {
            self.tutorial.tip = None;
            self.tutorial.tour = None;
        }
        let Some(action) = action else {
            return;
        };
        self.practice_check();
        if !self.live_on() {
            return;
        }
        if !before.intercept && self.proxy.intercept {
            self.offer_tip(Moment::InterceptOn);
        }
        if matches!(action, Action::Resize { .. }) && before.rail && !self.rail_shown() {
            self.offer_tip(Moment::RailHidden);
        }
        if let Action::Paste(text) = action {
            if is_curl(text) && self.active != ToolId::Recast.tab() {
                self.offer_tip(Moment::CurlPasted);
            }
        }
        if self.tutorial.dead_keys == crate::tutorial::DEAD_KEYS {
            self.offer_tip(Moment::DeadKeys);
        }
        if !before.vim && crate::editor::vim::on() {
            self.offer_tip(Moment::VimMode);
        }
        if !before.selection && self.editor_selected() {
            self.offer_tip(Moment::RequestSelection);
        }
        self.apprentice_moment();
        self.intrusive_moment();
        self.untagged_host_moment();
        self.transmuter_chain_moment();
        self.transmuter_suggest_moment();
        self.pair_issue_moment();
        self.layered_reveal_moment();
        self.assets_hidden_moment();
        self.edit_command_moment();
        self.plain_filter_moment();
        self.peek_opened_moment();
        self.params_row_moment();
        self.offer_tour();
        // After the tours: a first-visit tour of Recast goes first, the tip
        // waits for it.
        self.recast_stacked_moment();
    }

    /// SC5: the first time a pair issue's strip is on screen (a rising
    /// edge, checked after actions, never in render).
    fn pair_issue_moment(&mut self) {
        let now = self.live_on()
            && self.active == ToolId::Scanner.tab()
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.pair_issue_on_screen());
        let was = std::mem::replace(&mut self.tutorial.pair_issue, now);
        if now && !was {
            self.offer_tip(Moment::PairIssueOpened);
        }
    }

    /// SC7: the insertion reveal on the active tool shows an Inside strip
    /// (a rising edge, checked after actions, never in render).
    fn layered_reveal_moment(&mut self) {
        let now = self.live_on() && self.layered_reveal_shown();
        let was = std::mem::replace(&mut self.tutorial.layered_reveal, now);
        if now && !was {
            self.offer_tip(Moment::LayeredReveal);
        }
    }

    /// QA-2903 (playtest B8): Traffic › `proxy` is on screen and its hide
    /// list, nothing else, hides rows (a rising edge, checked after
    /// actions, never in render). The tip names the chip; it asks for
    /// nothing.
    fn assets_hidden_moment(&mut self) {
        let now = self.live_on()
            && self.active == ToolId::Proxy.tab()
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.assets_hidden_on_screen());
        let was = std::mem::replace(&mut self.tutorial.assets_hidden, now);
        if now && !was {
            self.offer_tip(Moment::AssetsHidden);
        }
    }

    /// Playtest G2: the typed Edit command opened (a rising edge, checked
    /// after actions, never in render). The tip says the Command line is
    /// what runs; the tour follows once it is gone.
    fn edit_command_moment(&mut self) {
        let now = self.live_on() && self.edit_command_open();
        let was = std::mem::replace(&mut self.tutorial.edit_command, now);
        if now && !was {
            self.offer_tip(Moment::EditCommandOpened);
        }
    }

    /// The active tool shows a modal the cards may light (the typed Edit
    /// command) and no overlay covers it.
    fn edit_command_open(&self) -> bool {
        self.overlay.is_none()
            && self
                .active_tool()
                .and_then(|t| t.modal())
                .is_some_and(|m| m.modal_open() && m.modal_hosts_cards())
    }

    /// E9: Traffic › `proxy` is filtered by words alone, the field closed
    /// (a rising edge, checked after actions, never in render). The tip
    /// names a few terms; it asks for nothing.
    fn plain_filter_moment(&mut self) {
        let now = self.live_on()
            && self.active == ToolId::Proxy.tab()
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.plain_filter_on_screen());
        let was = std::mem::replace(&mut self.tutorial.plain_filter, now);
        if now && !was {
            self.offer_tip(Moment::FilterPlainText);
        }
    }

    /// E3: a Traffic peek is on screen (a rising edge, checked after
    /// actions, never in render). The tip names the drag; it asks for
    /// nothing.
    fn peek_opened_moment(&mut self) {
        let traffic = self.active == ToolId::Proxy.tab() || self.active == ToolId::Logger.tab();
        let now = self.live_on()
            && traffic
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.peek_on_screen());
        let was = std::mem::replace(&mut self.tutorial.peek_open, now);
        if now && !was {
            self.offer_tip(Moment::PeekOpened);
        }
    }

    /// E3: Recast shows an item with its request above its response (the
    /// first time this session the tip can show: checked after actions,
    /// never in render, and not spent while a tour, a tip or a dialog is
    /// up; the width is the last frame's, less the rail). The tip names the
    /// drag and the layouts; it asks for nothing.
    fn recast_stacked_moment(&mut self) {
        if self.tutorial.recast_stacked {
            return;
        }
        let width = self.screen.map_or(0, |r| r.width);
        let rail = if self.rail_shown() {
            self.rail_cols(width)
        } else {
            0
        };
        let free = self.tutorial.user_acted
            && self.tutorial.tip.is_none()
            && self.tutorial.tour.is_none()
            && !self.live_covered();
        let now = self.live_on()
            && free
            && self.active == ToolId::Recast.tab()
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.panes_stacked_at(width.saturating_sub(rail)));
        if now {
            self.tutorial.recast_stacked = true;
            self.offer_tip(Moment::RecastStacked);
        }
    }

    /// The insertion reveal is on the active tool with layered points.
    fn layered_reveal_shown(&self) -> bool {
        self.insertion
            .as_ref()
            .is_some_and(|v| v.tool() == self.active && !v.layered().is_empty())
    }

    /// SC5: the open list of checks holds one that takes parameters (a form
    /// follows its row); the tour shows once the list is closed. The checks
    /// say so, not their rows: a name that is only cut ends in `…` as well.
    fn params_row_moment(&mut self) {
        fn has(entries: &[crate::menu::Entry]) -> bool {
            entries.iter().any(|e| match e {
                crate::menu::Entry::Item(i) => matches!(i.action, Action::InsertionScan { .. }),
                crate::menu::Entry::Submenu(s) => has(&s.entries),
                _ => false,
            })
        }
        if self.tutorial.params_row_seen
            || !matches!(&self.overlay, Some(Overlay::Menu(m)) if has(m.entries()))
        {
            return;
        }
        let point = self.insertion.as_ref().and_then(|v| v.hot_point());
        if let (Some(engine), Some(point)) = (&self.engine, point) {
            self.tutorial.params_row_seen = engine
                .scanner_checks(point)
                .iter()
                .any(|c| !c.params().is_empty());
        }
    }

    /// TX-T8: the first time the Transmuter panels view holds a chain of
    /// three transforms: a rising edge, checked after actions (never in
    /// render).
    fn transmuter_chain_moment(&mut self) {
        let now = self.live_on()
            && self.active == ToolId::Transmuter.tab()
            && self.active_tool().is_some_and(|t| {
                let f = crate::tools::tutorial_facts_of(t);
                f.view.is_empty() && f.panel_steps.is_some_and(|n| n >= 3)
            });
        let was = std::mem::replace(&mut self.tutorial.transmuter_chain, now);
        if now && !was {
            self.offer_tip(Moment::TransmuterChain);
        }
    }

    /// TX-T17: the recipe view shows an empty recipe over some input (a
    /// rising edge, checked after actions, never in render): Suggest can
    /// guess the layers.
    fn transmuter_suggest_moment(&mut self) {
        let now = self.live_on()
            && self.active == ToolId::Transmuter.tab()
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.empty_recipe_over_input());
        let was = std::mem::replace(&mut self.tutorial.transmuter_suggest, now);
        if now && !was {
            self.offer_tip(Moment::TransmuterSuggest);
        }
    }

    /// U9: the first time the Map card shows a Next row marked `!`
    /// (intrusive): a rising edge, checked after actions and notices
    /// (never in render).
    fn intrusive_moment(&mut self) {
        let now = self.live_on()
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.intrusive_on_screen());
        let was = std::mem::replace(&mut self.tutorial.intrusive, now);
        if now && !was {
            self.offer_tip(Moment::IntrusiveNext);
        }
    }

    /// EG5b: the first time a host card with five or more requests and no
    /// tags shows: a rising edge, checked after actions and notices (the
    /// card lands as a notice), never in render.
    pub(crate) fn untagged_host_moment(&mut self) {
        let now = self.live_on()
            && self
                .active_tool()
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.untagged_busy_host_on_screen());
        let was = std::mem::replace(&mut self.tutorial.untagged_host, now);
        if now && !was {
            let before = self.tutorial.tip;
            self.offer_tip(Moment::UntaggedHost);
            let shown = self.tutorial.tip.is_some() && self.tutorial.tip != before;
            // QA-EG5b-4: a moment that came while something hid the tip
            // (the first-visit Map tour above all) is not used up: the
            // edge stays armed and the tip shows once the card is still
            // there and nothing covers it. A tip that may not show any
            // more (its count, `Don't show again`) uses it up.
            if !shown && self.untagged_tip_may_show() {
                self.tutorial.untagged_host = false;
            }
        }
    }

    /// True while the tags tip may still show (its count and `Don't show
    /// again` allow it).
    fn untagged_tip_may_show(&self) -> bool {
        model::tips()
            .iter()
            .find(|t| t.moment == Moment::UntaggedHost)
            .is_some_and(|t| self.tutorial.progress.tip_may_show(&t.id, t.max_showings))
    }

    /// AP6 §16.2: the first task or memory write of the Apprentice. Level
    /// checked after actions and notices, so a moment that came while the
    /// window was up shows once it is hidden (a tip never covers an
    /// overlay); at most once a session.
    fn apprentice_moment(&mut self) {
        if self.tutorial.apprentice_noted || !self.live_on() || self.overlay.is_some() {
            return;
        }
        let snap = &self.apprentice_snapshot;
        let came = snap.threads.len() > 1
            || snap
                .handoffs
                .iter()
                .any(|h| h.kind() == hexe_core::apprentice::handoff::HandoffKind::Memory);
        if !came {
            return;
        }
        let before = self.tutorial.tip;
        self.offer_tip(Moment::ApprenticeThreadsOrMemory);
        if self.tutorial.tip.is_some() && self.tutorial.tip != before {
            self.tutorial.apprentice_noted = true;
        }
    }

    /// An engine notice: the moments it brings, a tour its content makes
    /// due, practice done.
    /// `intercept_was`: the intercept flag before the notice was applied
    /// (the flag follows the engine's `InterceptToggled`, QA-2012).
    pub(crate) fn live_notice(&mut self, notice: &EngineNotice, intercept_was: bool) {
        if !intercept_was && self.proxy.intercept && self.live_on() {
            self.offer_tip(Moment::InterceptOn);
        }
        match notice {
            // BX-E: the first launch with user extensions loaded.
            EngineNotice::Browser(crate::engine::browser::BrowserNotice::Started {
                extensions,
                ..
            }) if *extensions > 0 && self.live_on() => {
                self.offer_tip(Moment::BrowserExtensions);
                return;
            }
            EngineNotice::HistoryAdded { summary, .. }
                if summary.source == hexe_core::history::ToolSource::Proxy && self.live_on() =>
            {
                let out = self.engine.as_ref().is_some_and(|e| {
                    let scope = e.scope().get();
                    // The summary's `url` is the path and query only, so it
                    // cannot be parsed as an absolute URL: the parts come
                    // from the summary's own scheme, host and port
                    // (QA-2460: parsing the path made every row look out of
                    // scope and the tip fired for in-scope rows).
                    let parts = hexe_core::scope::UrlParts::new(
                        summary.scheme,
                        &summary.host,
                        summary.port,
                        &summary.url,
                    );
                    !scope.is_empty() && !scope.is_in_scope(&parts)
                });
                if out {
                    self.offer_tip(Moment::OutOfScope);
                }
                // MR: the first request a rule changed this session.
                if summary.rewritten_by.is_some() && !self.tutorial.rule_rewrote_noted {
                    let before = self.tutorial.tip;
                    self.offer_tip(Moment::RuleRewrote);
                    if self.tutorial.tip.is_some() && self.tutorial.tip != before {
                        self.tutorial.rule_rewrote_noted = true;
                    }
                }
                return;
            }
            EngineNotice::Scan {
                update: crate::engine::ScanUpdate::Ended { .. },
                ..
            } if self.live_on() => {
                // Elsewhere: not in the Scanner, not on the Jobs lens.
                let here = self.active == ToolId::Scanner.tab()
                    || self.lens_shown() == Some(crate::shell::lens::Lens::Jobs);
                if !here {
                    self.offer_tip(Moment::ScanDoneElsewhere);
                }
            }
            // SC2: a passive issue appeared while the Scanner is not on
            // screen (`scanner-issues.md` tutorial checklist).
            EngineNotice::PassiveIssue { new: true, .. } if self.live_on() => {
                let here = self.active == ToolId::Scanner.tab()
                    || self.lens_shown() == Some(crate::shell::lens::Lens::Jobs);
                if !here {
                    self.offer_tip(Moment::PassiveIssueElsewhere);
                }
            }
            // SC3: a late Oracle reply reopened a finished scan while the
            // Scanner is not on screen (`scanner-oast.md` tutorial checklist).
            EngineNotice::Scan {
                update: crate::engine::ScanUpdate::Interactions(view),
                ..
            } if self.live_on() && view.late_by_ms.is_some() => {
                let here = self.active == ToolId::Scanner.tab()
                    || self.lens_shown() == Some(crate::shell::lens::Lens::Jobs);
                if !here {
                    self.offer_tip(Moment::LateHitElsewhere);
                }
            }
            // TV4: the first error pane of a plugin tab on screen, and the
            // first suggested key that lost, each bring their tip once it
            // can show.
            EngineNotice::PluginView { .. } | EngineNotice::PluginViews(_)
                if self.live_on()
                    && (!self.tutorial.plugin_error_noted || self.plugin_key_lost) =>
            {
                // The tab's first-visit card goes first: it says what the
                // tab is; a tip about its keys waits for the next notice.
                self.offer_tour();
                let before = self.tutorial.tip;
                let faulted = self
                    .active_plugin_tab()
                    .is_some_and(|t| t.fault().is_some());
                if faulted && !self.tutorial.plugin_error_noted {
                    self.offer_tip(Moment::PluginError);
                    if self.tutorial.tip.is_some() && self.tutorial.tip != before {
                        self.tutorial.plugin_error_noted = true;
                    }
                } else if self.plugin_key_lost {
                    self.offer_tip(Moment::PluginKeyLost);
                    if self.tutorial.tip.is_some() && self.tutorial.tip != before {
                        self.plugin_key_lost = false;
                    }
                }
            }
            // P0.5: the first hook flag of the session (a finding, not a
            // script's note) brings its tip, once it can show.
            EngineNotice::PluginActivity(a)
                if a.hook.is_some()
                    && !a.findings.is_empty()
                    && !self.tutorial.hook_flag_noted
                    && self.live_on() =>
            {
                let before = self.tutorial.tip;
                self.offer_tip(Moment::HookFlag);
                if self.tutorial.tip.is_some() && self.tutorial.tip != before {
                    self.tutorial.hook_flag_noted = true;
                }
            }
            // P0.2 (QA-2431): the first cast of the session that left a
            // `{{name}}` as typed. The first-visit card lights the note the
            // first time; in later sessions the one-line tip reminds.
            EngineNotice::Recast(event)
                if crate::app::verbs_app::withheld_of(event).is_some()
                    && !self.tutorial.vars_withheld_noted
                    && self.live_on() =>
            {
                self.offer_withheld();
            }
            EngineNotice::HistoryAdded { .. }
            | EngineNotice::WsRecord { .. }
            | EngineNotice::Rendered { .. } => return,
            _ => {}
        }
        self.practice_check();
        if self.live_on() {
            self.apprentice_moment();
            self.intrusive_moment();
            self.untagged_host_moment();
            self.offer_tour();
        }
    }

    /// A frame was drawn: the wrap moment reads the editor geometry it
    /// learned (a rising edge only, so a closed tip does not come back on
    /// the next frame).
    pub(crate) fn live_drawn(&mut self) {
        // Nothing per frame once the wrap tip can no longer show.
        let may = model::tips()
            .iter()
            .find(|t| t.moment == Moment::LineWraps)
            .is_some_and(|t| self.tutorial.progress.tip_may_show(&t.id, t.max_showings));
        let wraps = may
            && self.live_on()
            && self
                .active_tool()
                .and_then(|t| t.focused_editor())
                .is_some_and(|fe| fe.editor.wraps_a_line());
        let was = std::mem::replace(&mut self.tutorial.wrapped, wraps);
        if wraps && !was {
            self.offer_tip(Moment::LineWraps);
        }
    }

    /// True if the focused editor holds a selection.
    fn editor_selected(&self) -> bool {
        self.active_tool()
            .and_then(|t| t.focused_editor())
            .is_some_and(|fe| fe.editor.selection().is_some())
    }

    /// A cast left a `{{name}}` as typed (P0.2): the first-visit card when
    /// it is due (Recast shows the attempt; it lights the note), else the
    /// one-line tip. Never both; whichever showed, the session is done.
    pub(crate) fn offer_withheld(&mut self) {
        self.offer_tour();
        let carded = self
            .tutorial
            .tour
            .and_then(|(i, _)| model::tours().get(i))
            .is_some_and(|t| t.when == TourWhen::RecastWithheld);
        let before = self.tutorial.tip;
        if !carded && self.tutorial.tour.is_none() {
            self.offer_tip(Moment::VarsWithheld);
        }
        if carded || (self.tutorial.tip.is_some() && self.tutorial.tip != before) {
            self.tutorial.vars_withheld_noted = true;
        }
    }

    // ---- tips -------------------------------------------------------------

    /// The moment `m` came: its tip shows, unless it may not (another tip
    /// or a tour is up, an overlay is open, the tutorial runs, the mode is
    /// `off`, three showings or `Don't show again`). A dropped moment is not
    /// counted.
    pub(crate) fn offer_tip(&mut self, m: Moment) {
        if !self.live_on()
            || !self.tutorial.user_acted
            || self.example_seeding()
            || self.live_covered()
            || self.tutorial.tip.is_some()
            || self.tutorial.tour.is_some()
        {
            return;
        }
        let Some((i, tip)) = model::tips()
            .iter()
            .enumerate()
            .find(|(_, t)| t.moment == m)
        else {
            return;
        };
        if !self
            .tutorial
            .progress
            .tip_may_show(&tip.id, tip.max_showings)
        {
            return;
        }
        // Counted when a frame draws its strip ([`Self::live_tip_drawn`]).
        self.tutorial.tip = Some(i);
        self.tutorial.tip_counted = false;
        self.dirty = true;
    }

    /// A frame was drawn: the tip on screen counts as shown once its strip
    /// was on it (never while the callout, an overlay or a modal hid it, or
    /// when it closed before any frame).
    pub(crate) fn live_tip_drawn(&mut self, hits: &crate::hit::HitMap) {
        let Some(i) = self.tutorial.tip else { return };
        if self.tutorial.tip_counted {
            return;
        }
        let drawn = hits.notes_for(crate::ui::live::LIVE_NOTE).any(|(slot, n)| {
            slot == crate::ui::live::TIP_STRIP
                && matches!(n, crate::hit::LayoutNote::Area(r) if r.area() > 0)
        });
        if !drawn {
            return;
        }
        let Some(tip) = model::tips().get(i) else {
            return;
        };
        self.tutorial.tip_counted = true;
        self.tutorial.progress.tip_shown(&tip.id);
        self.tutorial_save();
        self.live_share();
    }

    /// The example project is still recording its session (QA-2013: its
    /// seeded rows make no moment).
    fn example_seeding(&self) -> bool {
        self.example
            .as_ref()
            .and_then(|e| e.info.as_ref())
            .is_some_and(|i| i.shop.is_some() && i.seeded.is_none())
    }

    // ---- tours ------------------------------------------------------------

    /// The tours whose moment holds now.
    fn tours_ready(&self) -> Vec<TourWhen> {
        let lens = self.lens_shown();
        let count = |t: ToolId| {
            self.tools
                .get(t.index())
                .and_then(|v| v.lens_data().and_then(|l| l.menu_count()))
                .unwrap_or(0)
        };
        let active = |t: ToolId| self.active == t.tab();
        let tool = self.active_tool();
        use crate::shell::lens::Lens;
        let mut out = Vec::new();
        if lens == Some(Lens::Held) && self.proxy.pending > 0 {
            out.push(TourWhen::Held);
        }
        if lens == Some(Lens::Map) && count(ToolId::Target) > 0 {
            out.push(TourWhen::Map);
            if self.tutorial.progress.toured("map") && !self.tutorial.map_toured_here {
                out.push(TourWhen::MapFacts);
            }
        }
        if lens == Some(Lens::Findings) && count(ToolId::Findings) > 0 {
            out.push(TourWhen::Findings);
        }
        if lens == Some(Lens::Signals) {
            out.push(TourWhen::Signals);
        }
        if lens == Some(Lens::Jobs) {
            out.push(TourWhen::Jobs);
        }
        if lens == Some(Lens::Apprentice) {
            out.push(TourWhen::Apprentice);
        }
        // Two or more items across the Bench tools.
        if self.bench_total() >= 2 {
            out.push(TourWhen::Bench);
        }
        if active(ToolId::Ritual)
            && tool.is_some_and(|t| {
                crate::tools::marks_of(t).bench_count() > 0
                    || t.focused_editor()
                        .is_some_and(|e| !e.editor.message().as_bytes().is_empty())
            })
        {
            out.push(TourWhen::Ritual);
        }
        if active(ToolId::Recast)
            && tool.is_some_and(|t| crate::tools::tutorial_facts_of(t).request.is_some())
        {
            out.push(TourWhen::Recast);
        }
        if active(ToolId::Transmuter) {
            // Each view has its own card (the panels card names panel keys).
            if tool.is_some_and(|t| crate::tools::tutorial_facts_of(t).view == "recipe") {
                out.push(TourWhen::TransmuterRecipe);
            } else {
                out.push(TourWhen::Transmuter);
            }
        }
        if active(ToolId::Recast)
            && tool.is_some_and(|t| {
                crate::tools::tutorial_facts_of(t)
                    .withheld
                    .is_some_and(|n| n > 0)
            })
        {
            out.push(TourWhen::RecastWithheld);
        }
        // SC3: the Scanner (its tab, or Jobs › scans) with an out-of-band
        // task listening or reopened late.
        let scanner_shown = active(ToolId::Scanner) || lens == Some(Lens::Jobs);
        if scanner_shown
            && self
                .tools
                .get(ToolId::Scanner.index())
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.oob_task_on_screen())
        {
            out.push(TourWhen::ScanOast);
        }
        // TV4: a plugin's tab with its view in it (not its loading text
        // or its error pane: the card names the strip's buttons).
        if self
            .active_plugin_tab()
            .is_some_and(|t| t.model().is_some() && t.fault().is_none())
        {
            out.push(TourWhen::PluginTab);
        }
        if self.tutorial.params_row_seen {
            out.push(TourWhen::ParamsCheckRow);
        }
        // E9: Traffic › proxy's filter field is open.
        if active(ToolId::Proxy)
            && tool
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.filter_field_open())
        {
            out.push(TourWhen::TrafficFilter);
        }
        // SC7: the reveal drew an Inside strip.
        if self.layered_reveal_shown() {
            out.push(TourWhen::InsertionInside);
        }
        // G2: the typed Edit command is open (its card lights its parts).
        if self.edit_command_open() {
            out.push(TourWhen::EditCommand);
        }
        // MR: a match-and-replace rule selected in Settings › Proxy.
        if active(ToolId::Settings)
            && tool
                .and_then(|t| t.tutorial())
                .is_some_and(|t| t.rule_row_selected())
        {
            out.push(TourWhen::MatchReplace);
        }
        out
    }

    /// True if `tour` teaches what a finished tutorial chapter already
    /// taught (QA-2304).
    pub(crate) fn tour_covered(&self, tour: &model::Tour) -> bool {
        tour.covered_by
            .as_ref()
            .is_some_and(|c| self.tutorial.progress.chapters_done.iter().any(|d| d == c))
    }

    /// Shows the first tour that is due and not seen: never in the quiet
    /// minutes after the tutorial, never one a finished chapter covered.
    fn offer_tour(&mut self) {
        if self.lens_shown() != Some(crate::shell::lens::Lens::Map) {
            self.tutorial.map_toured_here = false;
        }
        if !self.live_on()
            || self.live_covered()
            || self.tutorial.tour.is_some()
            || self.tutorial.tip.is_some()
            || self.tutorial.quiet_until.is_some_and(|t| self.now() < t)
        {
            return;
        }
        let tours = model::tours();
        let open = |t: &model::Tour| !self.tutorial.progress.toured(&t.id) && !self.tour_covered(t);
        if !tours.iter().any(open) {
            return;
        }
        let ready = self.tours_ready();
        let due = tours
            .iter()
            .enumerate()
            .find(|(_, t)| ready.contains(&t.when) && open(t));
        if let Some((i, _)) = due {
            self.tutorial.tour = Some((i, 0));
            self.dirty = true;
        }
    }

    /// The tour on screen is done (`[ OK ]`, or the user carried on):
    /// remembered as seen.
    fn tour_end(&mut self) {
        if let Some((i, _)) = self.tutorial.tour.take() {
            if let Some(t) = model::tours().get(i) {
                self.tutorial.progress.tour_seen(&t.id);
                if t.when == TourWhen::Map {
                    self.tutorial.map_toured_here = true;
                }
            }
            self.tutorial_save();
        }
        self.dirty = true;
    }

    // ---- commands ----------------------------------------------------------

    /// Q8's tutorial commands.
    pub(crate) fn live_command(&mut self, cmd: TutorialCmd) {
        self.dirty = true;
        match cmd {
            TutorialCmd::TipOk => {
                if self.tutorial.tip.take().is_none() && self.tutorial.tour.is_none() {
                    self.toast("No tip on screen", ToastLevel::Info);
                }
            }
            TutorialCmd::TipNever => {
                if let Some((i, _)) = self.tutorial.tour {
                    // A tour's `Don't show again`: this tour only (the
                    // switch for every tour is Settings › Tutorial).
                    if let Some(t) = model::tours().get(i) {
                        self.tutorial.progress.tour_seen(&t.id);
                        if t.when == TourWhen::Map {
                            self.tutorial.map_toured_here = true;
                        }
                    }
                    self.tutorial.tour = None;
                    self.tutorial_save();
                    self.toast("Tour hidden · Settings › Tutorial", ToastLevel::Info);
                    return;
                }
                // The tip on screen (or under the palette that ran this),
                // never one shown earlier (QA-1934).
                let Some(i) = self.tutorial.tip.take() else {
                    self.toast("No tip on screen", ToastLevel::Info);
                    return;
                };
                if let Some(t) = model::tips().get(i) {
                    self.tutorial.progress.tip_dismiss(&t.id);
                }
                self.tutorial_save();
                self.live_share();
                self.toast(
                    "Tip hidden · Settings › Tutorial brings it back",
                    ToastLevel::Info,
                );
            }
            // A tour is one card (QA-2304): `[ OK ]` ends it.
            TutorialCmd::TourNext => self.tour_end(),
            TutorialCmd::TipBox(n) => {
                if let Some(t) = model::tips().get(n) {
                    if self.tutorial.progress.tip_may_show(&t.id, t.max_showings)
                        || self
                            .tutorial
                            .progress
                            .tips
                            .get(&t.id)
                            .is_some_and(|m| !m.dismissed)
                    {
                        self.tutorial.progress.tip_dismiss(&t.id);
                    } else {
                        self.tutorial.progress.tip_restore(&t.id);
                    }
                }
                self.tutorial_save();
                self.live_share();
            }
            TutorialCmd::TipsAll(on) => {
                for t in model::tips() {
                    if on {
                        self.tutorial.progress.tip_restore(&t.id);
                    } else {
                        self.tutorial.progress.tip_dismiss(&t.id);
                    }
                }
                if !on {
                    self.tutorial.tip = None;
                }
                self.tutorial_save();
                self.live_share();
            }
            TutorialCmd::Practice => {
                self.tutorial.hint = None;
                // Over a card, a quick menu or the palette that ran it; a
                // dialog keeps its question.
                if !matches!(self.overlay, Some(Overlay::Dialog(_))) {
                    self.overlay = Some(Overlay::Tutorial(Card {
                        kind: CardKind::Practice,
                        row: 0,
                    }));
                }
            }
            TutorialCmd::PracticeHint(i) => {
                self.tutorial.hint = (self.tutorial.hint != Some(i)).then_some(i);
                if let Some(Overlay::Tutorial(c)) = &mut self.overlay {
                    if c.kind == CardKind::Practice {
                        c.row = i;
                    }
                }
            }
            TutorialCmd::QuestionRow(i) => {
                if let Some(Overlay::Tutorial(c)) = &mut self.overlay {
                    if c.kind == CardKind::Question {
                        c.row = i.min(Mode::ALL.len() - 1);
                    }
                }
            }
            _ => {}
        }
    }

    /// Keys and clicks while the question or the practice list is up.
    pub(crate) fn live_card_action(&mut self, card: Card, action: &Action) {
        let rows = match card.kind {
            CardKind::Question => Mode::ALL.len(),
            _ => model::practice().len(),
        };
        let set_row = |s: &mut Self, row: usize| {
            if let Some(Overlay::Tutorial(c)) = &mut s.overlay {
                c.row = row;
            }
        };
        match action {
            Action::ScrollUp => set_row(self, card.row.saturating_sub(1)),
            Action::ScrollDown => set_row(self, (card.row + 1).min(rows.saturating_sub(1))),
            Action::Confirm | Action::Tutorial(TutorialCmd::Next) => match card.kind {
                CardKind::Question => {
                    self.question_answer(Mode::ALL.get(card.row).copied().unwrap_or(Mode::Full));
                }
                _ if self.in_example() => self.live_command(TutorialCmd::PracticeHint(card.row)),
                _ => self
                    .tutorial_command(TutorialCmd::Card(crate::tutorial::CardButton::OpenExample)),
            },
            // The row's number chooses (storyboard A).
            Action::Key(k) if card.kind == CardKind::Question => {
                if let crate::keymap::chord::Key::Char(c) = k.key {
                    if let Some(d) = c.to_digit(10) {
                        let d = d as usize;
                        if (1..=rows).contains(&d) {
                            set_row(self, d - 1);
                        }
                    }
                }
            }
            Action::DoubleClick(at) | Action::Click(at) => {
                let row = match &at.target {
                    Some(crate::hit::HitTarget::Button(a)) => match a.as_ref() {
                        Action::Tutorial(TutorialCmd::QuestionRow(i)) => Some(*i),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(i) = row {
                    set_row(self, i);
                    if matches!(action, Action::DoubleClick(_)) {
                        self.question_answer(Mode::ALL.get(i).copied().unwrap_or(Mode::Full));
                    }
                }
            }
            Action::Cancel => match card.kind {
                CardKind::Question => self.question_later(),
                _ => {
                    self.overlay = None;
                    self.tutorial.hint = None;
                }
            },
            Action::Tutorial(cmd) => self.tutorial_command(*cmd),
            Action::Quit => self.overlay = Some(Overlay::Dialog(self.quit_dialog())),
            _ => {}
        }
    }

    // ---- the first-start question -------------------------------------------

    /// True if the first-start flow asks the question now: the lens shell,
    /// a config directory, no `[tutorial] mode` and no answer yet.
    pub fn question_due(&self) -> bool {
        !self.tutorial.mode_set
            && !self.tutorial.progress.answered
            && self
                .config
                .as_ref()
                .is_some_and(|c| !c.dir.as_os_str().is_empty())
    }

    /// At start (no walkthrough): the question put off with `Esc` last time
    /// returns. An existing user (no question pending) is not asked.
    pub fn question_at_start(&mut self) {
        if self.question_due() && self.tutorial.progress.question_pending {
            self.question_open(None);
        }
    }

    /// Opens the question, `walk` waiting under it (the walkthrough at
    /// step 2, resumed when the question closes).
    pub(crate) fn question_open(&mut self, walk: Option<crate::onboarding::Walkthrough>) {
        self.tutorial.resume_walk = walk;
        self.overlay = Some(Overlay::Tutorial(Card {
            kind: CardKind::Question,
            row: 0,
        }));
        // Asked: it returns at the next start until it is answered.
        if !self.tutorial.progress.question_pending {
            self.tutorial.progress.question_pending = true;
            self.tutorial_save();
        }
        self.dirty = true;
    }

    /// The walkthrough (at step 2) is the overlay and the question is due:
    /// it waits under the question (`onboarding.md` §1 order: statement,
    /// Your terminal, the question, then the certificate steps).
    pub(crate) fn question_after_statement(&mut self) {
        if !self.tutorial.first_start || !self.question_due() {
            return;
        }
        self.tutorial.first_start = false;
        let walk = match self.overlay.take() {
            Some(Overlay::Walkthrough(w)) => Some(w),
            other => {
                self.overlay = other;
                if self.overlay.is_some() {
                    return;
                }
                None
            }
        };
        self.question_open(walk);
    }

    /// `Esc`: decide later. Nothing is written; the walkthrough goes on.
    fn question_later(&mut self) {
        self.overlay = self.tutorial.resume_walk.take().map(Overlay::Walkthrough);
        self.toast(
            "Asked again next start · Settings › Tutorial changes it",
            ToastLevel::Info,
        );
        self.dirty = true;
    }

    /// The answer: the mode applies at once and is written; `full` asks to
    /// restart into the example project (the certificate steps wait for the
    /// last card), the others go on with the walkthrough.
    pub(crate) fn question_answer(&mut self, mode: Mode) {
        if matches!(self.overlay, Some(Overlay::Tutorial(_))) {
            self.overlay = None;
        }
        self.tutorial_mode(mode);
        self.tutorial.mode_set = true;
        self.tutorial.progress.answered = true;
        self.tutorial.progress.question_pending = false;
        self.tutorial_save();
        self.write_tutorial_mode(mode);
        let walk = self.tutorial.resume_walk.take();
        match mode {
            Mode::Full => {
                // The certificate steps wait for the last card only when
                // the restart really happens: kept for the restart
                // question's Cancel, and resumed now when there is no
                // question (no re-exec here, no loopback; QA-1935).
                self.tutorial.resume_walk = walk;
                self.example_open(true);
                let asks = matches!(
                    &self.overlay,
                    Some(Overlay::Dialog(d)) if matches!(d.purpose, dialog::Purpose::Example { .. })
                );
                if !asks {
                    self.walk_resume();
                }
            }
            Mode::Tips | Mode::Off => self.overlay = walk.map(Overlay::Walkthrough),
        }
        self.live_share();
        self.dirty = true;
    }

    /// The walkthrough the question held comes back (Full whose restart
    /// was cancelled or could not be offered, QA-1935): it goes on as for
    /// `tips`; the mode stays what the user chose.
    pub(crate) fn walk_resume(&mut self) {
        if let Some(w) = self.tutorial.resume_walk.take() {
            if self.overlay.is_none() {
                self.overlay = Some(Overlay::Walkthrough(w));
                self.dirty = true;
            }
        }
    }

    /// The restart into the example project was confirmed or the tutorial
    /// runs here: the walkthrough's certificate steps wait for the last
    /// card.
    pub(crate) fn walk_forget(&mut self) {
        self.tutorial.resume_walk = None;
    }

    /// Writes `[tutorial] mode` through the J5 queue (comments kept, off
    /// the UI thread), or holds it until the engine is up.
    fn write_tutorial_mode(&mut self, mode: Mode) {
        let Some(config) = &self.config else {
            return;
        };
        if config.dir.as_os_str().is_empty() {
            return;
        }
        let Some(e) = &self.engine else {
            self.tutorial.mode_write = Some(ModeWrite::Pending(mode));
            return;
        };
        let edit = crate::config::edit::KeyEdit::set(
            &["tutorial"],
            "mode",
            crate::config::edit::EditValue::Str(mode.as_str().to_owned()),
        );
        let mut edit = crate::config::edit::SettingsEdit::new(edit, None);
        edit.force = true;
        let request = e.save_settings(config.dir.clone(), edit);
        self.tutorial.mode_write = Some(ModeWrite::Sent(request));
    }

    /// A write held while the engine started.
    pub(crate) fn tutorial_mode_engine_up(&mut self) {
        if let Some(ModeWrite::Pending(mode)) = self.tutorial.mode_write {
            self.write_tutorial_mode(mode);
        }
    }

    /// The answer to [`Self::write_tutorial_mode`]: quiet on success; a
    /// failed write toasts and the question returns at the next start.
    pub(crate) fn tutorial_mode_saved(
        &mut self,
        request: crate::engine::RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        if self.tutorial.mode_write != Some(ModeWrite::Sent(request)) {
            return;
        }
        self.tutorial.mode_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => {
                self.tutorial.progress.answered = false;
                self.tutorial.progress.question_pending = true;
                self.tutorial_save();
                self.toast(
                    crate::ui::ellipsize(&format!("Choice not remembered · {}", err.reason()), 60),
                    ToastLevel::Warn,
                );
            }
        }
    }

    // ---- practice ----------------------------------------------------------

    /// In the example project, every open task whose check holds now is
    /// done: ticked, remembered and said once.
    pub(crate) fn practice_check(&mut self) {
        if !self.in_example() || self.tutorial.running() {
            return;
        }
        let tasks = model::practice();
        if tasks
            .iter()
            .all(|t| self.tutorial.progress.practiced(&t.id))
        {
            return;
        }
        let probe = self.tutorial_probe();
        let base = Baseline::default();
        let done: Vec<&model::Practice> = tasks
            .iter()
            .filter(|t| !self.tutorial.progress.practiced(&t.id) && t.check.holds(&probe, &base))
            .collect();
        for t in &done {
            self.tutorial.progress.practice(&t.id);
            self.toast(format!("Practice · done: {}", t.task), ToastLevel::Success);
        }
        if !done.is_empty() {
            self.tutorial_save();
            self.dirty = true;
        }
    }

    // ---- chapter 7's preview layer ----------------------------------------

    /// True while chapter 7's preview layer holds: no config write of any
    /// kind may start (QA-1930: a gutter drag's `[layout]`, Render's "Save
    /// as default", a wordlist, "Your terminal"'s answer all went to the
    /// J5 queue during the chapter).
    pub(crate) fn previewing(&self) -> bool {
        self.tutorial.preview.is_some()
    }

    /// True while chapter 7 (Settings) is on.
    fn on_preview_chapter(&self) -> bool {
        self.tutorial.runner.as_ref().is_some_and(|r| {
            r.at.and_then(|a| r.data.chapters.get(a.chapter))
                .is_some_and(|c| c.id == PREVIEW_CHAPTER)
        })
    }

    /// Starts or ends the preview layer with the chapter: on entering it the
    /// config in effect is kept and Settings previews; on any way out (the
    /// closing line, `Esc`, `[ Skip ]`, a panic) it is put back at once.
    pub(crate) fn preview_sync(&mut self) {
        self.scan_quiet_sync();
        let on = self.on_preview_chapter();
        match (on, self.tutorial.preview.is_some()) {
            (true, false) => {
                let Some(stored) = self.config.clone() else {
                    return;
                };
                self.tutorial.preview = Some(stored);
                if let Some(t) = self
                    .tools
                    .get_mut(ToolId::Settings.index())
                    .and_then(|t| t.tutorial_mut())
                {
                    t.tutorial_preview(true);
                }
            }
            (false, true) => self.preview_end(),
            _ => {}
        }
    }

    /// SC2: while a chapter runs, the Scanner lists active issues only, so
    /// chapter 6's `One issue` is the scan it ran; the demo shop's passive
    /// issues show once the chapter ends (the practice task finds one).
    fn scan_quiet_sync(&mut self) {
        let quiet = self.tutorial.running();
        if quiet == self.tutorial.scan_quiet {
            return;
        }
        self.tutorial.scan_quiet = quiet;
        if let Some(t) = self
            .tools
            .get_mut(ToolId::Scanner.index())
            .and_then(|t| t.tutorial_mut())
        {
            t.tutorial_running(quiet);
            self.dirty = true;
        }
    }

    /// Puts the stored config back and ends Settings' preview.
    pub(crate) fn preview_end(&mut self) {
        let Some(stored) = self.tutorial.preview.take() else {
            return;
        };
        if let Some(t) = self
            .tools
            .get_mut(ToolId::Settings.index())
            .and_then(|t| t.tutorial_mut())
        {
            t.tutorial_preview(false);
        }
        let _ = self.config_loaded(&stored, true);
        self.dirty = true;
    }

    /// A config read from disk (the watcher, a reload): while chapter 7
    /// previews, it becomes the config put back when the chapter ends (the
    /// screen keeps the preview until then); otherwise it applies as usual.
    pub(crate) fn config_from_disk(
        &mut self,
        config: &std::sync::Arc<crate::config::Config>,
        quiet: bool,
    ) -> bool {
        if self.tutorial.preview.is_some() {
            self.tutorial.preview = Some(std::sync::Arc::clone(config));
            return false;
        }
        self.config_loaded(config, quiet)
    }

    /// Settings previewed a change: the config built from its edited text
    /// applies in memory (nothing is written).
    pub(crate) fn preview_apply(&mut self, config: std::sync::Arc<crate::config::Config>) {
        if self.tutorial.preview.is_none() {
            // The chapter ended meanwhile: nothing previews.
            return;
        }
        let _ = self.config_loaded(&config, true);
        self.dirty = true;
    }

    /// The previewed settings that differ from the stored ones (the
    /// `setting changed` check).
    pub(crate) fn preview_changed(&self) -> Vec<String> {
        let (Some(stored), Some(now)) = (&self.tutorial.preview, &self.config) else {
            return Vec::new();
        };
        let (a, b) = (&stored.settings.ui, &now.settings.ui);
        let mut out = Vec::new();
        if a.theme != b.theme {
            out.push("ui.theme".to_owned());
        }
        if a.color != b.color {
            out.push("ui.color".to_owned());
        }
        if a.key_labels != b.key_labels {
            out.push("ui.key_labels".to_owned());
        }
        out
    }

    // ---- Settings › Tutorial -----------------------------------------------

    /// Hands Settings › Tutorial what it lists: the tips with their boxes
    /// and counts.
    pub(crate) fn live_share(&mut self) {
        let tips = model::tips()
            .iter()
            .map(|t| {
                let m = self.tutorial.progress.tips.get(&t.id);
                TipRow {
                    text: self.live_fill(&t.short),
                    shown: m.map_or(0, |m| m.shown),
                    max: t.max_showings,
                    on: m.is_none_or(|m| !m.dismissed),
                }
            })
            .collect();
        let rows = SettingsRows {
            tips,
            example: self.in_example(),
        };
        if let Some(t) = self
            .tools
            .get_mut(ToolId::Settings.index())
            .and_then(|t| t.tutorial_mut())
        {
            t.tutorial_rows(rows);
        }
    }

    /// `text` with its placeholders from the live keymap: the current
    /// chain first, then every context (a key of another place), else the
    /// palette route.
    pub(crate) fn live_fill(&self, text: &str) -> String {
        let mut chain = self.tool_chain();
        for c in self.keymap.contexts() {
            // (Vim mode's level would end the search there.)
            if !chain.contains(&c) && !c.is_closed() {
                chain.push(c);
            }
        }
        let filled = crate::tutorial::words::fill(
            text,
            &chain,
            &self.labeler(),
            crate::tutorial::words::Values::default(),
        )
        .0;
        // QA-2561: a card that names the plugin marker names the one on
        // screen (`~` in plain glyphs), never a glyph the tab does not
        // draw.
        if self.theme.glyphs == crate::shell::glyphs::Glyphs::Plain {
            filled.replace(
                crate::tools::plugin_tab::MARKER,
                crate::tools::plugin_tab::MARKER_PLAIN,
            )
        } else {
            filled
        }
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn a_curl_command_is_told_apart() {
        assert!(is_curl("curl https://x"));
        assert!(is_curl("  curl\t-H 'a: b' x"));
        assert!(!is_curl("curly"));
        assert!(!is_curl("echo curl x"));
    }

    #[test]
    fn the_pointer_and_the_tips_own_buttons_do_not_carry_on() {
        assert!(!carries_on(&Action::Tutorial(TutorialCmd::TipNever)));
        assert!(!carries_on(&Action::Resize {
            width: 80,
            height: 24
        }));
        assert!(carries_on(&Action::ScrollDown));
        assert!(carries_on(&Action::Help));
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
