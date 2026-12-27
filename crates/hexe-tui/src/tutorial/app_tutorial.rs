//! The tutorial's app side (Q6, `tour.md` §5): a child of `app` so it
//! reaches the app's private state.
//!
//! - **The gate** sits at the one `Action` choke point
//!   ([`AppState::apply`]): while a step is on, an action the step does not
//!   allow is not run and the callout adds `Not yet · …` (no error, no
//!   beep, no toast). Keys and clicks are the same `Action`s, so a click on
//!   a dimmed control is gated like its key.
//! - **Completion**: after each applied action (and each engine notice or
//!   tick) the app takes a [`Probe`] and the runner checks the step's action
//!   or named check. Never in render.
//! - **Scripts**: `[ Show me ]` and `[ Take me back ]` apply the step's
//!   scripted actions as the user's own (the gate lets them through; scope
//!   and confirm dialogs do not).
//! - **Containment**: the tutorial's own code runs under
//!   [`hexe_core::contain::contained`]; a panic in it ends the tutorial
//!   with a toast and never reaches the terminal-restore panic hook. The
//!   scripted actions are **not** contained (QA-1862): tutorial code queues
//!   them ([`Job`]) and they run after its contained part returned, through
//!   the ordinary dispatcher, so a bug in the app's own handling of one
//!   surfaces exactly as it would for a key press instead of being
//!   swallowed with the app's state half-changed. What the tutorial does
//!   after them (count the step done, take a baseline) is contained again.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use super::*;
use crate::tutorial::check::{ListFacts, Probe};
use crate::tutorial::model::{Script, Step};
use crate::tutorial::progress::{self, Progress};
use crate::tutorial::{words, Card, CardButton, CardKind, Mode, Moved, Runner, TutorialCmd};

/// Layout note of the tutorial layer: slot 0 the lit anchor, slot 1 the
/// callout, slot 2 a render failure.
pub const TUTORIAL_NOTE: usize = usize::MAX - 3;
/// [`TUTORIAL_NOTE`] slot of the resolved anchor.
pub const ANCHOR_SLOT: usize = 0;
/// [`TUTORIAL_NOTE`] slot of the callout.
pub const CALLOUT_SLOT: usize = 1;
/// [`TUTORIAL_NOTE`] slot noting that drawing the layer panicked.
pub const FAILED_SLOT: usize = 2;

/// Most moves a `point` script makes.
const POINT_STEPS: usize = 64;
/// Most queued jobs one drain runs (a job's follow-up may queue the next
/// chapter's start; nothing chains further).
const MAX_JOBS: usize = 16;

/// Scripted moves the tutorial's code asked for, run outside its
/// containment (QA-1862), then what the tutorial does after them.
#[derive(Debug, Clone)]
struct Job {
    /// The scripted moves, as the user's own input.
    scripts: Vec<Script>,
    /// An action to apply after them (a card's `[ Set up my browser ]`).
    action: Option<Action>,
    /// The tutorial's follow-up (contained).
    then: Then,
    /// Deferred by a `hold`: runs once its time is up, whatever loaded.
    hold: bool,
}

impl Job {
    /// The moves up to the next `wait`: what a deferred job waits for is
    /// what these work on, the later ones have their own.
    fn next_moves(&self) -> impl Iterator<Item = &Script> {
        self.scripts
            .iter()
            .take_while(|s| !matches!(s, Script::Wait | Script::Hold))
    }
}

/// What the tutorial does once a [`Job`]'s moves ran.
#[derive(Debug, Clone)]
enum Then {
    /// Nothing.
    Nothing,
    /// The chapter's start state is set: step 1's baseline is taken now.
    ChapterStart,
    /// The step's `setup` ran: its baseline is taken again. What
    /// `[ Show me ]` said of the step before stays on the card.
    Setup,
    /// `[ Take me back ]`: the step starts afresh from the restored state.
    TakeBack,
    /// The step at this position came on (its setup ran): a Do step whose
    /// check already holds completes (QA-2080).
    Entered(Option<crate::tutorial::Position>),
    /// `[ Show me ]` did the step: count it done, or wait for its answers.
    ShowMe {
        /// Where the tutorial was when it was pressed.
        at: Option<crate::tutorial::Position>,
        /// What it says it did.
        said: String,
    },
}

/// The tutorial's state in [`AppState`].
#[derive(Debug)]
pub struct TutorialState {
    /// The runner; `None` only if the compiled-in data is broken.
    pub runner: Option<Runner>,
    /// `[tutorial] mode`.
    pub mode: Mode,
    /// `<state dir>/tutorial.toml`; `None` keeps progress in memory
    /// (tests, no state directory).
    pub path: Option<PathBuf>,
    /// What was read and is written back.
    pub progress: Progress,
    pub(crate) writer: progress::Writer,
    /// Keys in a row that did nothing (gated, unbound, no-op).
    pub dead_keys: u8,
    /// The current action did nothing (set by the app's no-op arm).
    pub(super) dead: bool,
    /// Scripted actions run: the gate lets them through.
    pub(super) scripting: bool,
    /// The scripted actions build a step's start state: they are not the
    /// step, so nothing is judged by them.
    restoring: bool,
    /// Scripted moves queued by tutorial code, run outside its containment.
    queue: std::collections::VecDeque<Job>,
    /// The rest of a job after its `wait`, and until when it waits.
    deferred: Option<(Job, Instant)>,
    /// The step that was on screen when the job was deferred: a job held
    /// past its grace for a `select` row is dropped once that step is gone
    /// (it was the step's own setup).
    deferred_at: Option<crate::tutorial::Position>,
    /// Test hook: whether each scripted action ran inside a containment.
    #[cfg(test)]
    pub scripts_contained: Vec<bool>,
    /// The status line's slot (`tour.md` §5.2), set by whoever opens the
    /// tutorial session (Q7: `example project · nothing leaves this
    /// machine`); `None` reads the data's neutral label.
    pub label: Option<String>,
    /// `Without sending` was chosen in the switch question (Q7): the
    /// tutorial runs here, its sending chapters skipped.
    pub here: bool,
    /// Test hook: the next tutorial entry point panics.
    #[cfg(test)]
    pub panic_next: bool,
    /// Test hook: drawing the callout or a card panics while set.
    #[cfg(test)]
    pub panic_render: std::cell::Cell<bool>,
    /// `config.toml` sets `[tutorial] mode` (an explicit choice; unset is
    /// read as `tips`, Q8).
    pub mode_set: bool,
    /// The live tip on screen (index into [`crate::tutorial::model::tips`]).
    pub tip: Option<usize>,
    /// The tip on screen was counted as shown: only once a frame drew its
    /// strip (QA: a tip closed or covered before any frame drew it never
    /// counts toward its showings).
    pub tip_counted: bool,
    /// The first-visit tour on screen: (index into
    /// [`crate::tutorial::model::tours`], step).
    pub tour: Option<(usize, usize)>,
    /// The practice task whose hint is shown.
    pub hint: Option<usize>,
    /// The walkthrough the first-start question resumes when it closes.
    pub(super) resume_walk: Option<crate::onboarding::Walkthrough>,
    /// The `[tutorial] mode` write in flight (J5).
    pub(super) mode_write: Option<ModeWrite>,
    /// Chapter 7's preview layer (Q8, brief Open 1): the config in effect
    /// before the chapter. While set, Settings applies its changes in
    /// memory only and nothing is written; it is put back when the chapter
    /// ends, the tutorial is left or stops.
    pub(super) preview: Option<std::sync::Arc<crate::config::Config>>,
    /// The focused editor wrapped a long line at the last frame (the wrap
    /// tip fires on the rising edge only).
    pub(super) wrapped: bool,
    /// The Map card showed an intrusive Next row in the last check (U9:
    /// the `!` tip is a rising edge).
    pub(super) intrusive: bool,
    /// The Scanner showed a pair issue in the last check (SC5: the pair
    /// tip is a rising edge).
    pub(super) pair_issue: bool,
    /// SC7: the insertion reveal showed layered points last time we
    /// looked (the `layered-reveal` tip is a rising edge).
    pub(super) layered_reveal: bool,
    /// QA-2903: Traffic › `proxy` showed rows hidden by its hide list last
    /// time we looked (the `assets-hidden` tip is a rising edge).
    pub(super) assets_hidden: bool,
    /// G2: the typed Edit command was open last time we looked (the
    /// `edit-command` tip is a rising edge).
    pub(super) edit_command: bool,
    /// E9: Traffic › `proxy` was filtered by words alone last time we
    /// looked (the `filter-terms` tip is a rising edge).
    pub(super) plain_filter: bool,
    /// E3: a Traffic peek was on screen after the last action.
    pub(super) peek_open: bool,
    /// E3: the `recast-layout` tip had its moment this session.
    pub(super) recast_stacked: bool,
    /// An insertion dropdown listed a check that takes parameters (SC5: the
    /// params tour shows once the menu is closed).
    pub(super) params_row_seen: bool,
    /// The Map card showed a busy untagged host in the last check (EG5b:
    /// the tags tip is a rising edge).
    pub(super) untagged_host: bool,
    /// The Transmuter panels chain held three transforms at the last check
    /// (TX-T8: the from-panels tip's rising edge).
    pub(super) transmuter_chain: bool,
    /// The recipe view showed an empty recipe over some input at the last
    /// check (TX-T17: the Suggest tip's rising edge).
    pub(super) transmuter_suggest: bool,
    /// The Map tour ended during this visit to the Map (EG5 §10 item 8:
    /// the Facts tour waits for a later visit, so two Map cards never come
    /// one after the other). Cleared when the Map is left.
    pub(super) map_toured_here: bool,
    /// The Apprentice threads/memory tip showed this session (AP6 §16.2:
    /// it waits until no overlay is up, then shows once).
    pub(super) apprentice_noted: bool,
    /// The hook-flag tip showed this session (P0.5: shown on the first
    /// flag that may show it, then never again this session).
    pub(super) hook_flag_noted: bool,
    /// MR: the `rule-rewrote` tip showed this session.
    pub(super) rule_rewrote_noted: bool,
    /// The plugin error-pane tip was offered this session (TV4).
    pub(super) plugin_error_noted: bool,
    /// The withheld-variable card or tip showed this session (P0.2: on the
    /// first cast that left a `{{name}}` as typed and may show it).
    pub(crate) vars_withheld_noted: bool,
    /// The authorized-use statement was acknowledged for the first time in
    /// this session: the first-start question follows it.
    pub first_start: bool,
    /// The user has acted in this session (a key, a click, a paste): no
    /// live tip shows before (QA-2013).
    pub user_acted: bool,
    /// No first-visit tour until then: the quiet minutes after the
    /// tutorial's last card or leaving it (QA-2304).
    pub quiet_until: Option<Instant>,
    /// The key chain where the step on screen came on (its first frame):
    /// a key its words name is read there when focus has since moved into
    /// a field or a menu that shadows it (QA-2301: `/` read `palette ›
    /// Search or filter` once the filter prompt had the keyboard).
    pub(super) step_chain: Option<(crate::tutorial::Position, Vec<crate::keymap::Context>)>,
    /// The Scanner was last told a chapter is running (SC2): it lists
    /// active issues only until the chapter ends.
    pub(crate) scan_quiet: bool,
}

/// The first-start answer's write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ModeWrite {
    /// Waiting for the engine (and its write queue).
    Pending(Mode),
    /// Queued as this request.
    Sent(crate::engine::RequestId),
}

impl Default for TutorialState {
    fn default() -> Self {
        Self {
            runner: crate::tutorial::model::builtin().map(Runner::new),
            mode: Mode::default(),
            path: None,
            progress: Progress::default(),
            writer: progress::Writer::default(),
            dead_keys: 0,
            dead: false,
            scripting: false,
            restoring: false,
            queue: std::collections::VecDeque::new(),
            deferred: None,
            deferred_at: None,
            #[cfg(test)]
            scripts_contained: Vec::new(),
            label: None,
            here: false,
            #[cfg(test)]
            panic_next: false,
            #[cfg(test)]
            panic_render: std::cell::Cell::new(false),
            mode_set: false,
            tip: None,
            tip_counted: false,
            tour: None,
            hint: None,
            resume_walk: None,
            mode_write: None,
            preview: None,
            wrapped: false,
            intrusive: false,
            pair_issue: false,
            layered_reveal: false,
            assets_hidden: false,
            edit_command: false,
            plain_filter: false,
            peek_open: false,
            recast_stacked: false,
            params_row_seen: false,
            untagged_host: false,
            transmuter_chain: false,
            transmuter_suggest: false,
            map_toured_here: false,
            apprentice_noted: false,
            hook_flag_noted: false,
            rule_rewrote_noted: false,
            plugin_error_noted: false,
            vars_withheld_noted: false,
            first_start: false,
            user_acted: false,
            quiet_until: None,
            step_chain: None,
            scan_quiet: false,
        }
    }
}

impl TutorialState {
    /// True while a step or closing line is on.
    pub fn running(&self) -> bool {
        self.runner.as_ref().is_some_and(Runner::running)
    }

    /// The status line's slot.
    pub fn label(&self) -> String {
        self.label.clone().unwrap_or_else(|| {
            self.runner
                .as_ref()
                .map(|r| r.data.label.clone())
                .unwrap_or_default()
        })
    }

    /// The help hint is lit: three keys in a row did nothing.
    pub fn help_lit(&self) -> bool {
        self.dead_keys >= crate::tutorial::DEAD_KEYS
    }
}

/// The probe's name for an overlay.
/// The lens ([`Probe::lens`]) a navigation action lands in, for deciding
/// which place a tutorial step belongs to (QA-TUT-1). Only the actions a
/// step's restore uses to switch tool are listed; anything else is `None`.
fn lens_of_action(id: &str) -> Option<&'static str> {
    Some(match id {
        "lens.traffic" => "traffic",
        "lens.map" | "target.show_site_map" => "map",
        "lens.findings" | "findings.show" => "findings",
        "settings.show" => "settings",
        "scanner.show" => "jobs",
        "recast.switch_to" => "recast",
        _ => return None,
    })
}

fn overlay_name(o: &Overlay) -> &'static str {
    match o {
        Overlay::Palette(_) => "palette",
        Overlay::Dialog(_) => "dialog",
        Overlay::Menu(_) => "menu",
        Overlay::Projects(_) => "projects",
        Overlay::Help(_) => "help",
        Overlay::Walkthrough(_) => "walkthrough",
        Overlay::Terminal(_) => "terminal",
        Overlay::Colours(_) => "colours",
        Overlay::Setup(_) => "your setup",
        Overlay::Apprentice(_) => "apprentice",
        Overlay::Quick(q) => match q.kind {
            crate::shell::quick_menu::QuickKind::Go => "go menu",
            crate::shell::quick_menu::QuickKind::Mode => "mode menu",
            crate::shell::quick_menu::QuickKind::Space => "space menu",
        },
        Overlay::GoToId(_) => "go to id",
        Overlay::Tutorial(_) => "tutorial",
        Overlay::CastForm(_) => "cast form",
        Overlay::EntityEdit(_) => "tags or note",
        Overlay::ScanParams(_) => "scan params form",
        Overlay::PortInUse(_) => "port in use",
        Overlay::Findings(_) => "findings menu",
        Overlay::Messages(_) => "messages",
        Overlay::Consent(_) => "plugin consent",
        Overlay::Field(_) => "enlarged text field",
    }
}

/// True for overlays a step may ask for (they work normally and the
/// callout stays); any other pauses the tutorial (`tour.md` §5.3). The
/// Apprentice window's own menu (its `about` line) pauses it as the window
/// does; a pane's menu opened over the window (QA-2173) does not.
fn asked_for(o: &Overlay) -> bool {
    match o {
        Overlay::Menu(m) => m.chain.first() != Some(&crate::keymap::Context::Apprentice),
        Overlay::Palette(_) | Overlay::Help(_) | Overlay::Quick(_) | Overlay::GoToId(_) => true,
        _ => false,
    }
}

impl AppState {
    /// True while a tutorial step is on and not paused (the callout shows,
    /// the gate holds).
    pub fn tutorial_live(&self) -> bool {
        self.tutorial.running() && !self.tutorial_paused()
    }

    /// The tutorial is running but paused: an overlay it did not ask for is
    /// open, or the screen is below the minimum size (`tour.md` §5.6).
    pub fn tutorial_paused(&self) -> bool {
        if self.overlay.as_ref().is_some_and(|o| !asked_for(o)) {
            return true;
        }
        self.screen
            .is_some_and(|r| r.width < crate::ui::MIN_WIDTH || r.height < crate::ui::MIN_HEIGHT)
    }

    /// True while `[tutorial]` is innermost on the key chain: a Look step
    /// or the closing line with no overlay over it (C44).
    pub fn tutorial_on_look(&self) -> bool {
        self.overlay.is_none()
            && self.tutorial_live()
            && self.tutorial.runner.as_ref().is_some_and(Runner::on_look)
    }

    /// The probe the named checks read.
    pub fn tutorial_probe(&self) -> Probe {
        let tool = self.active_tool();
        let lens = self
            .lens_shown()
            .map(|l| l.def().id.to_owned())
            .or_else(|| {
                let desc = self.tools.desc(self.active);
                desc.map(|d| d.layout_key.clone().into_owned())
            })
            .unwrap_or_default();
        let mut facts = tool
            .map(crate::tools::tutorial_facts_of)
            .unwrap_or_default();
        if facts.task_state.is_none() {
            // The scan tasks, from any lens (QA-2083: which check the
            // newest one runs, and how many there are, for `scan started`).
            if let Some(scans) = self
                .tools
                .get(ToolId::Scanner.index())
                .map(|t| crate::tools::tutorial_facts_of(t.as_ref()))
            {
                facts.task_state = scans.task_state;
                facts.task_check = scans.task_check;
                if facts.tasks.is_none() {
                    facts.tasks = scans.tasks;
                    facts.recipe_tasks = scans.recipe_tasks;
                }
            }
        }
        // Q8: what chapter 7's preview layer changed (`setting changed`).
        if facts.settings_changed.is_empty() {
            facts.settings_changed = self.preview_changed();
        }
        if facts.findings.is_none() {
            facts.findings = self
                .tools
                .get(ToolId::Findings.index())
                .and_then(|t| crate::tools::tutorial_facts_of(t.as_ref()).findings);
        }
        let point = self
            .insertion
            .as_ref()
            .filter(|v| v.tool() == self.active)
            .and_then(|v| v.hot_point())
            .map(point_label);
        let overlay = self.overlay.as_ref().map(overlay_name);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (
            self.active,
            overlay,
            self.mode.is_some(),
            &lens,
            &facts.view,
        )
            .hash(&mut h);
        (&facts.selection, &point, self.insertion.is_some()).hash(&mut h);
        facts
            .list
            .as_ref()
            .map(|l: &ListFacts| (l.shown, l.total))
            .hash(&mut h);
        if let Some(t) = tool {
            t.panes().focus().hash(&mut h);
        }
        self.chain().hash(&mut h);
        Probe {
            lens,
            overlay,
            tool: facts,
            point,
            nav: h.finish(),
        }
    }

    /// The gate (`tour.md` §5.3): true if `action` must not run now.
    pub(super) fn tutorial_blocks(&mut self, action: &Action) -> bool {
        if self.tutorial.scripting || !self.tutorial_live() {
            return false;
        }
        // An overlay the step asked for works normally.
        if self.overlay.is_some() {
            return false;
        }
        self.tutorial_judge(action)
    }

    /// A menu row is about to run `action` (the menu still open): true if
    /// the step does not allow it — the menu then stays open and nothing
    /// runs (QA-2303: a check the Scan step does not ask for is refused
    /// before anything is sent, not noticed after). The highlight goes back
    /// to the row it does ask for.
    pub(super) fn tutorial_refuses_row(&mut self, action: &Action) -> bool {
        if self.tutorial.scripting || !self.tutorial_live() {
            return false;
        }
        let refused = self.tutorial_judge(action);
        if refused {
            self.tutorial_select_lit();
        }
        refused
    }

    /// The scan check `action` would run (`Action::InsertionScan`'s row
    /// in the hot point's matched list), by id.
    fn tutorial_scan_check(&self, action: &Action) -> Option<String> {
        let Action::InsertionScan { check } = action else {
            return None;
        };
        let point = self.insertion.as_ref().and_then(|v| v.hot_point())?;
        let checks = self.engine.as_ref()?.scanner_checks(point);
        checks.get(*check).map(|c| c.id().to_owned())
    }

    /// The gate's verdict on `action` (refused: the `Not yet ·` line, the
    /// dead-key count).
    fn tutorial_judge(&mut self, action: &Action) -> bool {
        // QA-2303: a step that names the checks it runs refuses any other
        // before it is sent, with its `wrong` line.
        let only = self
            .tutorial_step()
            .map(|s| s.scan_checks.clone())
            .unwrap_or_default();
        if !only.is_empty() && matches!(action, Action::InsertionScan { .. }) {
            let id = self.tutorial_scan_check(action);
            if !id.as_ref().is_some_and(|id| only.contains(id)) {
                if let Some(s) = self.tutorial.runner.as_mut().and_then(|r| r.step.as_mut()) {
                    s.wrong = true;
                    s.wrong_refused = true;
                    s.not_yet = true;
                }
                self.tutorial.dead_keys = self.tutorial.dead_keys.saturating_add(1);
                self.dirty = true;
                return true;
            }
        }
        let judged = self.tutorial_as_key(action);
        let blocked = self
            .tutorial_contained(|s| {
                s.tutorial
                    .runner
                    .as_ref()
                    .is_some_and(|r| !r.allows(judged.as_ref().unwrap_or(action)))
            })
            .unwrap_or(false);
        if blocked {
            if let Some(r) = self.tutorial.runner.as_mut() {
                r.refused();
            }
            self.tutorial.dead_keys = self.tutorial.dead_keys.saturating_add(1);
            self.dirty = true;
        }
        blocked
    }

    /// Before an action runs: what the `Esc` rule compares with (the
    /// navigation fingerprint), when it matters.
    pub(super) fn tutorial_before(&self, action: &Action) -> Option<(u64, bool)> {
        if *action != Action::Cancel || !self.tutorial_live() || self.tutorial.scripting {
            return None;
        }
        // The probe reads the tools: contained like every tutorial entry
        // point (a panic here is met again, and stops the tutorial, in
        // `tutorial_after`'s contained probe).
        let nav = hexe_core::contain::contained(|| self.tutorial_probe().nav).ok()?;
        Some((nav, self.overlay.is_some()))
    }

    /// QA-2052: a double click on a list row opens it as `Enter` does in
    /// that place (the tools do so), so the tutorial judges it as the action
    /// `Enter` runs there (`nav.confirm` in Traffic, `scanner.open` on a
    /// scan's issue): key and mouse alike.
    fn tutorial_as_key(&self, action: &Action) -> Option<Action> {
        match action {
            Action::DoubleClick(at) if matches!(at.target, Some(HitTarget::Row { .. })) => {
                let enter = crate::keymap::KeyChord::new(
                    crate::keymap::Mods::NONE,
                    crate::keymap::chord::Key::Enter,
                );
                Some(
                    self.keymap
                        .lookup(&self.chain_inner(), &enter)
                        .cloned()
                        .unwrap_or(Action::Confirm),
                )
            }
            _ => None,
        }
    }

    /// After an action ran: the dead-key count, completion, and `Esc`
    /// leaving when it changed nothing (`tour.md` §5.6: the tutorial never
    /// traps). The moves that build a step's start state are not the step:
    /// halfway there an old filter would complete it.
    pub(super) fn tutorial_after(&mut self, action: &Action, before: Option<(u64, bool)>) {
        if self.tutorial.restoring {
            self.tutorial.dead = false;
            return;
        }
        if !is_motion_action(action) {
            if std::mem::take(&mut self.tutorial.dead) {
                self.tutorial.dead_keys = self.tutorial.dead_keys.saturating_add(1);
            } else if !matches!(action, Action::Tutorial(_)) {
                self.tutorial.dead_keys = 0;
            }
        }
        if !self.tutorial_live() {
            return;
        }
        let judged = self.tutorial_as_key(action);
        let r = self.tutorial_contained(|s| {
            let action = judged.as_ref().unwrap_or(action);
            let probe = s.tutorial_probe();
            if let Some((nav, had_overlay)) = before {
                if !had_overlay && s.overlay.is_none() && probe.nav == nav {
                    // QA-2011: a step that asks for `Esc` takes the first
                    // one that changed nothing; the next leaves.
                    if s.tutorial.runner.as_mut().is_some_and(Runner::take_esc) {
                        s.dirty = true;
                    } else {
                        s.tutorial_leave();
                        return;
                    }
                }
            }
            let Some(runner) = s.tutorial.runner.as_mut() else {
                return;
            };
            let fired = runner.on_action(action);
            let done = fired || runner.satisfied(&probe);
            if done {
                s.tutorial_complete();
            }
        });
        if r.is_none() {
            self.dirty = true;
        }
        self.tutorial_drain();
    }

    /// The state changed without an action (an engine notice, a tick):
    /// checks the step again.
    pub(crate) fn tutorial_recheck(&mut self) {
        if !self.tutorial_live() {
            return;
        }
        self.tutorial_contained(|s| {
            let probe = s.tutorial_probe();
            let done = s
                .tutorial
                .runner
                .as_mut()
                .is_some_and(|r| r.satisfied(&probe));
            if done {
                s.tutorial_complete();
            }
        });
        self.tutorial_drain();
        self.preview_sync();
    }

    /// The clock moved: the stuck ladder (copy only, never state).
    pub(crate) fn tutorial_tick(&mut self, now: Instant) {
        // A `wait` past its grace runs at the next frame.
        if self
            .tutorial
            .deferred
            .as_ref()
            .is_some_and(|(_, until)| now >= *until)
        {
            self.dirty = true;
        }
        if !self.tutorial_live() {
            return;
        }
        if self.tutorial.runner.as_mut().is_some_and(|r| r.tick(now)) {
            self.dirty = true;
        }
        if self
            .tutorial
            .runner
            .as_ref()
            .is_some_and(|r| r.show_due(now))
        {
            self.tutorial_contained(|s| s.tutorial_show_due());
            self.tutorial_drain();
        }
    }

    /// When the stuck ladder's next rung is due.
    pub(crate) fn tutorial_deadline(&self) -> Option<Instant> {
        // Past its grace a `wait` holding for a `select` row is woken by the
        // build's notice; its clock only bounds it (never a busy loop).
        // A `hold` runs at the frame its own time brings.
        let waiting = self.tutorial.deferred.as_ref().map(|(job, until)| {
            if !job.hold && self.now() >= *until {
                *until + crate::tutorial::SELECT_GRACE
            } else {
                *until
            }
        });
        if !self.tutorial_live() {
            return waiting;
        }
        let step = self.tutorial.runner.as_ref().and_then(Runner::deadline);
        step.into_iter().chain(waiting).min()
    }

    /// A frame was drawn: whether the anchor was on it (`[ Take me back ]`
    /// is offered when it was not) and whether drawing the layer failed.
    pub(crate) fn tutorial_drawn(&mut self, hits: &HitMap) {
        let mut anchored = false;
        let mut failed = false;
        for (slot, _) in hits.notes_for(TUTORIAL_NOTE) {
            match slot {
                ANCHOR_SLOT => anchored = true,
                FAILED_SLOT => failed = true,
                _ => {}
            }
        }
        if failed {
            self.tutorial_stop("drawing the callout");
            return;
        }
        self.tutorial_sync_width();
        if !self.tutorial_live() {
            return;
        }
        let at = self.tutorial.runner.as_ref().and_then(|r| r.at);
        if let Some(at) = at {
            if self.tutorial.step_chain.as_ref().map(|(p, _)| *p) != Some(at) {
                self.tutorial.step_chain = Some((at, self.chain_inner()));
            }
        }
        if let Some(s) = self.tutorial.runner.as_mut().and_then(|r| r.step.as_mut()) {
            let wandered = !anchored;
            if s.wandered != wandered {
                s.wandered = wandered;
                self.dirty = true;
            }
        }
    }

    /// After a frame was drawn and laid out (the tools' `on_layout` ran):
    /// a job's moves after its `wait`.
    pub(crate) fn tutorial_resume(&mut self) {
        let Some((job, until)) = &self.tutorial.deferred else {
            return;
        };
        let (until, hold) = (*until, job.hold);
        if hold {
            let here = self.tutorial.runner.as_ref().and_then(|r| r.at);
            if !self.tutorial.running() || here != self.tutorial.deferred_at {
                // The user finished the step (or left) meanwhile: the rest
                // would run into another one.
                self.tutorial.deferred = None;
                self.tutorial_drain();
            } else if self.now() >= until {
                self.tutorial_run_deferred();
            }
            return;
        }
        let loaded = self.tutorial_loaded();
        if !loaded && self.now() < until && self.tutorial.running() {
            return;
        }
        // A `select <path>` after the wait needs its row: a tree built off
        // the UI thread (the Map's `target.expand_all`) may land after the
        // grace under load, so the wait holds on until the row is listed,
        // at most [`crate::tutorial::SELECT_GRACE`] more. So does one before
        // a `point`: over the request shown before, that one's points opened.
        let here = self.tutorial.runner.as_ref().and_then(|r| r.at);
        if self.tutorial.running() && self.tutorial_unready_or_moved(here, loaded) {
            if here != self.tutorial.deferred_at {
                // Held past its grace while its step was completed: the
                // rest (that step's setup) is not run.
                self.tutorial.deferred = None;
                self.tutorial_drain();
                return;
            }
            if self.now() < until + crate::tutorial::SELECT_GRACE {
                return;
            }
        }
        self.tutorial_run_deferred();
    }

    /// Runs the held job's rest now.
    fn tutorial_run_deferred(&mut self) {
        if let Some((job, _)) = self.tutorial.deferred.take() {
            if self.tutorial.running() {
                self.tutorial.queue.push_front(job);
                self.tutorial_drain();
                self.dirty = true;
            } else {
                self.tutorial_drop_jobs();
            }
        }
    }

    /// True while `[ Show me ]` leaves something on screen to be seen.
    pub(crate) fn tutorial_holding(&self) -> bool {
        self.tutorial.deferred.as_ref().is_some_and(|(j, _)| j.hold)
    }

    /// True while a step's moves wait for what they work on.
    #[cfg(test)]
    pub(crate) fn tutorial_waiting(&self) -> bool {
        self.tutorial
            .deferred
            .as_ref()
            .is_some_and(|(j, _)| !j.hold)
    }

    /// [`Self::tutorial_waiting`], and only an answer ends it: their row is
    /// not listed, or its request not read.
    #[cfg(test)]
    pub(crate) fn tutorial_due(&self) -> bool {
        self.tutorial_waiting()
            && self.tutorial_unready_or_moved(self.tutorial.deferred_at, self.tutorial_loaded())
    }

    /// True once the shown exchange's request was read.
    fn tutorial_loaded(&self) -> bool {
        self.active_tool()
            .is_some_and(|t| crate::tools::tutorial_facts_of(t).request.is_some())
    }

    /// True while a held job must not run yet: its moves up to the next
    /// `wait` have no row to select or no request to show the points of
    /// (`loaded`), or (past the grace) its step is no longer on screen.
    fn tutorial_unready_or_moved(
        &self,
        here: Option<crate::tutorial::Position>,
        loaded: bool,
    ) -> bool {
        let Some((job, _)) = &self.tutorial.deferred else {
            return false;
        };
        let selects = job.next_moves().any(|s| matches!(s, Script::Select(_)));
        let points = job.next_moves().any(Script::shows_points);
        // A move that lands on a row (`nav.top` ending a restore) needs the
        // list to have read its rows first, or it selects nothing and the
        // step's start is read with no selection (QA-TUT-1).
        let needs_row = job.next_moves().any(|s| {
            matches!(s, Script::Act(id)
                if matches!(id.as_str(), "nav.top" | "nav.bottom" | "nav.up" | "nav.down" | "nav.confirm"))
        });
        let list_loading = needs_row
            && self.active_tool().is_some_and(|t| {
                crate::tools::tutorial_facts_of(t)
                    .list
                    .is_some_and(|l| l.loading)
            });
        (selects || points || list_loading)
            && (here != self.tutorial.deferred_at
                || !self.tutorial_select_ready()
                || (points && !loaded)
                || list_loading)
    }

    /// True unless the deferred job's first `select <path>` names a row the
    /// active tool does not list yet.
    fn tutorial_select_ready(&self) -> bool {
        let Some((job, _)) = &self.tutorial.deferred else {
            return true;
        };
        let Some(path) = job.next_moves().find_map(|s| match s {
            Script::Select(p) => Some(p.as_str()),
            _ => None,
        }) else {
            return true;
        };
        self.active_tool().is_some_and(|t| {
            crate::tools::tutorial_facts_of(t)
                .list
                .and_then(|l| l.rows)
                .is_some_and(|rows| rows.iter().any(|r| r.path.starts_with(path)))
        })
    }

    /// Runs `f` under the containment of `hexe_core::contain`: a panic in
    /// it ends the tutorial with a toast (`tour.md` §2 rule 4).
    fn tutorial_contained<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> Option<T> {
        let r = hexe_core::contain::contained(|| {
            #[cfg(test)]
            if std::mem::take(&mut self.tutorial.panic_next) {
                panic!("tutorial test panic");
            }
            f(self)
        });
        match r {
            Ok(v) => Some(v),
            Err(what) => {
                self.tutorial.scripting = false;
                // Nothing the failed code asked for runs.
                self.tutorial.queue.clear();
                tracing::error!("tutorial stopped by a panic in its code: {what}");
                self.tutorial_stop(&what);
                None
            }
        }
    }

    /// Queues scripted moves (and an action) for [`Self::tutorial_drain`],
    /// with the tutorial's follow-up.
    fn tutorial_queue(&mut self, scripts: Vec<Script>, action: Option<Action>, then: Then) {
        self.tutorial.queue.push_back(Job {
            scripts,
            action,
            then,
            hold: false,
        });
    }

    /// Runs the queued jobs: their moves through the ordinary dispatcher,
    /// **outside** any containment (a panic there is the app's and is
    /// treated as one, QA-1862), then each follow-up contained. Called at
    /// the end of every tutorial entry point. They run in their order: while
    /// one waits, the ones behind it (the step's own `setup`) do too.
    fn tutorial_drain(&mut self) {
        for _ in 0..MAX_JOBS {
            if self.tutorial.deferred.is_some() {
                return;
            }
            let Some(job) = self.tutorial.queue.pop_front() else {
                return;
            };
            self.tutorial.restoring =
                matches!(job.then, Then::ChapterStart | Then::Setup | Then::TakeBack);
            let held = self.tutorial_scripts(&job.scripts);
            self.tutorial.restoring = false;
            if let Some((rest, hold)) = held {
                // A `wait` or a `hold`: the rest (and the follow-up) after
                // the frame, or once what it shows was seen.
                let until = self.now()
                    + if hold {
                        crate::tutorial::SHOW_HOLD
                    } else {
                        crate::tutorial::SHOW_GRACE
                    };
                self.tutorial.deferred_at = self.tutorial.runner.as_ref().and_then(|r| r.at);
                self.tutorial.deferred = Some((
                    Job {
                        scripts: rest,
                        hold,
                        ..job
                    },
                    until,
                ));
                self.dirty = true;
                continue;
            }
            if let Some(a) = job.action {
                self.apply(a);
            }
            self.tutorial_contained(|s| s.tutorial_then(job.then));
        }
        if !self.tutorial.queue.is_empty() && self.tutorial.deferred.is_none() {
            tracing::warn!("tutorial: queued moves dropped (more than {MAX_JOBS})");
            self.tutorial.queue.clear();
        }
    }

    /// Another place is on, or none: moves still waiting for the last one do
    /// not run into it.
    fn tutorial_drop_jobs(&mut self) {
        self.tutorial.deferred = None;
        self.tutorial.queue.clear();
    }

    /// A job's follow-up.
    fn tutorial_then(&mut self, then: Then) {
        match then {
            Then::Nothing => {}
            Then::ChapterStart => {
                // A chapter's steps are about the tool's panes: the rail
                // gives focus back (the playtest's arrows moved the rail).
                self.rail.focused = false;
                // The step's baseline is taken after the chapter's start
                // state.
                let now = self.now();
                let probe = self.tutorial_probe();
                if let Some(r) = self.tutorial.runner.as_mut() {
                    if let Some(at) = r.at {
                        if at.step == 0 {
                            r.start(at.chapter, now, &probe);
                        }
                    }
                }
            }
            Then::Setup | Then::TakeBack => {
                let now = self.now();
                let probe = self.tutorial_probe();
                let came_on = matches!(then, Then::Setup);
                if let Some(s) = self.tutorial.runner.as_mut().and_then(|r| r.step.as_mut()) {
                    let said = s.said.take().filter(|_| came_on);
                    s.restart(now, &probe);
                    s.said = said;
                }
                if !came_on {
                    // The arrows are the step's again, as on a chapter's start.
                    self.rail.focused = false;
                }
                self.dirty = true;
            }
            Then::ShowMe { at, said } => self.tutorial_shown(at, said),
            Then::Entered(at) => {
                let probe = self.tutorial_probe();
                let done = self
                    .tutorial
                    .runner
                    .as_ref()
                    .is_some_and(|r| r.at == at && r.holds_on_entry(&probe));
                if done {
                    self.tutorial_complete();
                }
            }
        }
    }

    /// Ends the tutorial after a failure: `Tutorial stopped · <what>`.
    pub(super) fn tutorial_stop(&mut self, what: &str) {
        self.tutorial_drop_jobs();
        if let Some(r) = self.tutorial.runner.as_mut() {
            r.leave();
            r.failed = Some(what.to_owned());
        }
        // Q8: chapter 7's previewed settings go back at once.
        self.preview_end();
        if matches!(self.overlay, Some(Overlay::Tutorial(_))) {
            self.overlay = None;
        }
        let what: String = what.chars().take(28).collect();
        self.toast(format!("Tutorial stopped · {what}"), ToastLevel::Warn);
    }

    /// The step on screen is done: lead, next step, closing line, next
    /// chapter or the last card; progress saved.
    fn tutorial_complete(&mut self) {
        let now = self.now();
        let probe = self.tutorial_probe();
        self.tutorial_drop_jobs();
        let Some(r) = self.tutorial.runner.as_mut() else {
            return;
        };
        let from = r.at.map(|a| a.chapter);
        let moved = r.advance(now, &probe);
        let to = r.at.map(|a| a.chapter);
        self.dirty = true;
        match moved {
            Moved::Finished => {
                self.tutorial_save();
                self.tutorial_quiet();
                self.overlay = Some(Overlay::Tutorial(Card {
                    kind: CardKind::Last,
                    row: 0,
                }));
            }
            Moved::Step if to != from => {
                self.tutorial_save();
                self.tutorial_chapter_restore();
            }
            Moved::Step => {
                // QA-2051: the closing line takes `Enter` itself; a menu the
                // last step opened (chapter 5's checks) would take it
                // instead, so it closes (the next chapter's start state
                // opens it again).
                let closing = self.tutorial.runner.as_ref().is_some_and(Runner::closing);
                if closing && matches!(self.overlay, Some(Overlay::Menu(_))) {
                    self.overlay = None;
                    self.pivot = None;
                }
                self.tutorial_setup();
                // After the setup (and its fresh baseline): a Do step
                // already done by the last move completes (QA-2080).
                let at = self.tutorial.runner.as_ref().and_then(|r| r.at);
                self.tutorial_queue(Vec::new(), None, Then::Entered(at));
            }
            Moved::Stay => {}
        }
        self.tutorial_say_withheld();
    }

    /// Runs the chapter's `restore` before its first step (a start, a
    /// replay, the next chapter).
    fn tutorial_chapter_restore(&mut self) {
        // UX-03-06 #1: a chapter skipped or changed leaves no mode on.
        self.tutorial_drop_jobs();
        self.tutorial_end_modes();
        let Some(r) = self.tutorial.runner.as_ref() else {
            return;
        };
        let Some(at) = r.at else { return };
        let scripts = r
            .data
            .chapters
            .get(at.chapter)
            .map(|c| c.restore.clone())
            .unwrap_or_default();
        // Run after this contained code returns; step 1's baseline after.
        self.tutorial_queue(scripts, None, Then::ChapterStart);
        self.tutorial_setup();
    }

    /// The step on screen came on: an open list goes to the row it lights,
    /// its `setup` is queued (run as the user's own moves after this code
    /// returns), then its baseline is taken again.
    fn tutorial_setup(&mut self) {
        self.tutorial_sync_width();
        self.tutorial_select_lit();
        let Some(step) = self.tutorial.runner.as_ref().and_then(Runner::current) else {
            return;
        };
        if step.setup.is_empty() {
            return;
        }
        self.tutorial_queue(step.setup.clone(), None, Then::Setup);
    }

    /// From two columns a step's `wide` variant is on screen: the runner
    /// follows the screen's width (a change restarts the step's state).
    fn tutorial_sync_width(&mut self) {
        let wide = self
            .screen
            .is_some_and(|r| r.width >= crate::shell::levels::TWO_COLUMNS);
        let now = self.now();
        let probe = self.tutorial_probe();
        if let Some(r) = self.tutorial.runner.as_mut() {
            if r.wide != wide {
                r.wide = wide;
                let parts = r.current().map_or(0, |s| s.parts.len());
                let on = r.running();
                if let Some(s) = r.step.as_mut() {
                    s.restart(now, &probe);
                    s.parts_done = vec![false; parts];
                }
                // Only a step on screen changes what is drawn.
                self.dirty |= on;
            }
        }
    }

    /// Writes the progress file (off the UI thread).
    pub(super) fn tutorial_save(&mut self) {
        let Some(r) = self.tutorial.runner.as_ref() else {
            return;
        };
        let p = &mut self.tutorial.progress;
        p.chapters_done = r
            .done
            .iter()
            .filter_map(|i| r.data.chapters.get(*i).map(|c| c.id.clone()))
            .collect();
        p.current =
            r.at.or(r.left_at)
                .and_then(|a| r.data.chapters.get(a.chapter))
                .map(|c| c.id.clone());
        p.leads = r.leads.iter().copied().collect();
        if let Some(path) = self.tutorial.path.clone() {
            let text = self.tutorial.progress.to_toml();
            self.tutorial.writer.save(&path, text);
        }
    }

    /// Quit (QA-1867): a running tutorial's chapter is remembered, and the
    /// progress writer is ended; the shutdown joins the returned thread
    /// (bounded, off the UI loop) so the last write is not lost.
    pub(crate) fn tutorial_finish(&mut self) -> Option<std::thread::JoinHandle<()>> {
        if self.tutorial.running() {
            self.tutorial_save();
        }
        self.tutorial.writer.finish()
    }

    /// Reads the progress file into the runner (startup).
    pub fn tutorial_load(&mut self, path: Option<PathBuf>) {
        self.tutorial.path = path.clone();
        let Some(path) = path else { return };
        match progress::load(&path) {
            progress::Loaded::Read(p) => self.tutorial_adopt(p),
            progress::Loaded::Missing => {}
            progress::Loaded::Bad(why) => {
                tracing::warn!("tutorial progress unreadable, starting afresh: {why}");
                self.toast(
                    "Tutorial progress unreadable · starting afresh",
                    ToastLevel::Warn,
                );
            }
        }
    }

    /// Takes `p` as the remembered progress.
    fn tutorial_adopt(&mut self, p: Progress) {
        if let Some(r) = self.tutorial.runner.as_mut() {
            r.done = p
                .chapters_done
                .iter()
                .filter_map(|id| r.data.chapters.iter().position(|c| &c.id == id))
                .collect();
            r.leads = p.leads.iter().copied().collect();
            // After a restart the unfinished chapter starts over: the
            // example project is temporary (`tour.md` §5.6).
            r.left_at = p
                .current
                .as_ref()
                .and_then(|id| r.data.chapters.iter().position(|c| &c.id == id))
                .map(|chapter| crate::tutorial::Position { chapter, step: 0 });
        }
        self.tutorial.progress = p;
    }

    /// `[tutorial] mode` changed (hot reload): switching to `off` while the
    /// tutorial runs pauses it (`tour.md` §3.3).
    pub(super) fn tutorial_mode(&mut self, mode: Mode) {
        let was = self.tutorial.mode;
        self.tutorial.mode = mode;
        // Q8: `off` removes what appears by itself at once.
        if mode == Mode::Off && (self.tutorial.tip.is_some() || self.tutorial.tour.is_some()) {
            self.tutorial.tip = None;
            self.tutorial.tour = None;
            self.dirty = true;
        }
        if was != mode {
            self.live_share();
        }
        if mode == Mode::Off && was != Mode::Off && self.tutorial.running() {
            self.tutorial_leave();
        }
    }

    /// The quiet minutes after the tutorial start now (QA-2304).
    fn tutorial_quiet(&mut self) {
        self.tutorial.quiet_until = Some(self.now() + crate::app::live_app::TOUR_QUIET);
    }

    /// UX-03-06 #1: ends any mode (Insertion, Mark rows, Resize panes) and
    /// closes what a step asks for (a menu, the palette, the help): a skipped
    /// chapter or a left tutorial never leaves `INSERTION` on, nor the list
    /// of checks of a point that is no longer shown, nor the palette over the
    /// next chapter's first card. One over the Apprentice window stays: the
    /// window waits beneath it and comes back when it closes.
    pub(super) fn tutorial_end_modes(&mut self) {
        self.leave_mode();
        self.leave_insertion();
        self.tutorial_close_over();
    }

    fn tutorial_close_over(&mut self) {
        if self.overlay.as_ref().is_some_and(asked_for) && self.apprentice.beneath.is_none() {
            self.overlay = None;
            self.pivot = None;
            self.quick_cast = None;
        }
    }

    /// Leaves at once: `Tutorial paused · <key> continues`.
    pub(super) fn tutorial_leave(&mut self) {
        self.tutorial_drop_jobs();
        self.tutorial_end_modes();
        self.tutorial_quiet();
        if let Some(r) = self.tutorial.runner.as_mut() {
            r.leave();
        }
        self.tutorial_save();
        let chain = self.tool_chain();
        let labels = self.labeler();
        let key = words::key("tutorial.start", &chain, &labels).unwrap_or_default();
        // QA-2306: its key is the navigation menu's letter (`Ctrl+G k`),
        // not the palette.
        let go = words::key("shell.go_menu", &chain, &labels).unwrap_or_default();
        let letter = words::key("tutorial.start@go_menu", &chain, &labels).unwrap_or_default();
        let text = if !key.starts_with(words::PALETTE_ROUTE) {
            format!("Tutorial paused · {key} continues")
        } else if !go.starts_with(words::PALETTE_ROUTE) && !letter.starts_with(words::PALETTE_ROUTE)
        {
            format!("Tutorial paused · {go} {letter} continues")
        } else {
            "Tutorial paused · palette: Start the tutorial".to_owned()
        };
        self.toast(text, ToastLevel::Info);
        // UX-03-07 #5: the paused line is a link that continues it.
        if let Some(t) = self.toast.as_mut() {
            t.link = Some(Action::Tutorial(TutorialCmd::Start));
        }
        self.dirty = true;
    }

    /// A tutorial command (bindable, or a button of the callout or a card).
    pub(super) fn tutorial_command(&mut self, cmd: TutorialCmd) {
        if self.tutorial.runner.is_none() {
            self.toast("The tutorial could not load", ToastLevel::Warn);
            return;
        }
        self.tutorial_contained(|s| s.tutorial_command_inner(cmd));
        self.tutorial_drain();
        self.tutorial_say_withheld();
        self.preview_sync();
    }

    /// A chapter that sends was skipped (not the example project): say so
    /// once, `Recast needs the example project · skipped`.
    fn tutorial_say_withheld(&mut self) {
        let Some(r) = self.tutorial.runner.as_mut() else {
            return;
        };
        let Some(i) = r.withheld.take() else { return };
        let title = r
            .data
            .chapters
            .get(i)
            .map_or_else(String::new, |c| c.title.clone());
        self.toast(
            format!("{title} needs the example project · skipped"),
            ToastLevel::Info,
        );
    }

    /// True if the scripted action may run: a sending action only in the
    /// example project (a second lock behind [`Runner::go`]'s chapter skip,
    /// so tutorial data can never cast or scan at the user's own targets).
    fn tutorial_script_may_send(&self, id: &str) -> bool {
        !crate::tutorial::model::sends(id)
            || self.tutorial.runner.as_ref().is_some_and(|r| r.example)
    }

    fn tutorial_command_inner(&mut self, cmd: TutorialCmd) {
        self.tutorial_sync_width();
        let now = self.now();
        self.dirty = true;
        // Q7 (`tour.md` §4.1): the tutorial runs only in the example
        // project, whose only scope is the demo shop. Anywhere else,
        // starting it asks to switch there first; it never casts or scans
        // against the user's scope.
        // (`Without sending` in that question runs the chapters that send
        // nothing here; the runner skips the others.)
        // The full example project's rows are not the ones its steps name.
        let elsewhere = !self.in_example() || self.example_full() == Some(true);
        if cmd == TutorialCmd::Start && elsewhere && !self.tutorial.here {
            if matches!(self.overlay, Some(Overlay::Tutorial(_))) {
                self.overlay = None;
            }
            self.example_open(true);
            return;
        }
        match cmd {
            TutorialCmd::Start => self.tutorial_start(),
            TutorialCmd::Leave => {
                if self.tutorial.running() {
                    self.tutorial_leave();
                }
            }
            TutorialCmd::Next => {
                let look = self
                    .tutorial
                    .runner
                    .as_ref()
                    .is_some_and(|r| r.running() && r.on_look());
                if look {
                    self.tutorial_complete();
                } else if self.tour_up() {
                    // Q8: a first-visit tour's step is a Look too.
                    self.live_command(TutorialCmd::TourNext);
                }
            }
            TutorialCmd::Back => {
                let probe = self.tutorial_probe();
                if let Some(r) = self.tutorial.runner.as_mut() {
                    r.back(now, &probe);
                }
                self.tutorial_take_back();
            }
            TutorialCmd::Skip => {
                let probe = self.tutorial_probe();
                let moved = self
                    .tutorial
                    .runner
                    .as_mut()
                    .map_or(Moved::Stay, |r| r.skip(now, &probe));
                match moved {
                    Moved::Finished => {
                        self.tutorial_drop_jobs();
                        self.tutorial_end_modes();
                        self.tutorial_save();
                        self.tutorial_quiet();
                        self.overlay = Some(Overlay::Tutorial(Card {
                            kind: CardKind::Last,
                            row: 0,
                        }));
                    }
                    Moved::Step => {
                        self.tutorial_save();
                        self.tutorial_chapter_restore();
                    }
                    Moved::Stay => {}
                }
            }
            TutorialCmd::ShowMe => self.tutorial_show_me(),
            TutorialCmd::TakeBack => self.tutorial_take_back(),
            TutorialCmd::Reset => self.tutorial_reset_ask(),
            TutorialCmd::Card(b) => self.tutorial_card_button(b),
            TutorialCmd::Chapter(i) => self.tutorial_replay(i),
            // Q8's commands (`app_live.rs`).
            other => self.live_command(other),
        }
    }

    /// `Reset tutorial progress`: asks first (`tour.md` §16, Cancel the
    /// default).
    fn tutorial_reset_ask(&mut self) {
        if matches!(self.overlay, Some(Overlay::Tutorial(_))) {
            self.overlay = None;
        }
        if self.overlay.is_some() {
            return;
        }
        // Cancel is the default (destructive), so Enter alone stays
        // (QA-2082): the key line names the routes to `[ Forget ]`.
        let keys = self.reset_dialog_keys();
        let mut d = Dialog::confirm(
            ToolId::Settings,
            "Forget tutorial progress?",
            vec!["Chapters, tours, tips and practice start over.".to_owned()],
            keys,
            "Forget",
            true,
        );
        d.selected = dialog::Button::Cancel;
        d.purpose = dialog::Purpose::TutorialReset;
        self.overlay = Some(Overlay::Dialog(d));
    }

    /// The reset dialog's key line (QA-2082), from the live keymap: `Y`
    /// (the dialog's own accelerator) or the focus-next key then Enter
    /// forget; Enter alone and Esc stay. `Y or Tab, Enter forgets · Enter
    /// or Esc stays` with the defaults.
    pub(super) fn reset_dialog_keys(&self) -> String {
        let labels = self.labeler();
        let label = |a: &Action, fallback: &str| {
            labels
                .primary_full(a, &[])
                .unwrap_or_else(|| fallback.to_owned())
        };
        let next = label(&Action::FocusNext, "Tab");
        let enter = label(&Action::Confirm, "Enter");
        let esc = label(&Action::Cancel, "Esc");
        format!("Y or {next}, {enter} forgets · {enter} or {esc} stays")
    }

    /// The reset was confirmed: everything the tutorial remembers is
    /// forgotten (the mode in `config.toml` stays).
    pub(super) fn tutorial_reset_confirmed(&mut self) {
        if let Some(r) = self.tutorial.runner.as_mut() {
            r.leave();
            r.leads.clear();
            r.done.clear();
            r.left_at = None;
            r.completed.clear();
            r.findings_made = 0;
        }
        self.tutorial.tip = None;
        self.tutorial.tour = None;
        self.tutorial.hint = None;
        self.tutorial.progress.reset();
        self.tutorial_save();
        self.live_share();
        self.toast("Tutorial progress forgotten", ToastLevel::Info);
    }

    /// `tutorial.start`: the map when there is progress, else chapter 1.
    /// Works in every mode.
    fn tutorial_start(&mut self) {
        // Before the exchange closes: its points are marked in its editor.
        self.tutorial_end_modes();
        // UX-01-03: the tutorial never starts inside an opened exchange.
        self.pop_traffic_tops();
        let Some(r) = self.tutorial.runner.as_mut() else {
            return;
        };
        if r.running() {
            r.leave();
        }
        let progress = !r.done.is_empty() || r.left_at.is_some() || !r.leads.is_empty();
        if progress {
            let row = r
                .left_at
                .map_or_else(|| r.first_unfinished(), |a| a.chapter);
            self.overlay = Some(Overlay::Tutorial(Card {
                kind: CardKind::Map,
                row,
            }));
        } else {
            self.tutorial_replay(0);
        }
    }

    /// Starts chapter `i` at its step 1, from its start state.
    fn tutorial_replay(&mut self, i: usize) {
        if matches!(self.overlay, Some(Overlay::Tutorial(_))) {
            self.overlay = None;
        }
        let now = self.now();
        let probe = self.tutorial_probe();
        if let Some(r) = self.tutorial.runner.as_mut() {
            r.left_at = None;
            r.start(i, now, &probe);
        }
        self.tutorial_chapter_restore();
    }

    /// A card's button.
    fn tutorial_card_button(&mut self, b: CardButton) {
        let close = |s: &mut Self| {
            if matches!(s.overlay, Some(Overlay::Tutorial(_))) {
                s.overlay = None;
            }
        };
        match b {
            CardButton::Continue => {
                close(self);
                let now = self.now();
                let probe = self.tutorial_probe();
                let first = self.tutorial.runner.as_mut().map(|r| {
                    r.resume(now, &probe);
                    r.at.is_some_and(|a| a.step == 0)
                });
                if first == Some(true) {
                    self.tutorial_chapter_restore();
                } else {
                    // The map closed the exchange, and the user may have gone
                    // anywhere since: the step's place comes back with it.
                    self.tutorial_take_back();
                }
            }
            CardButton::StartOver => {
                close(self);
                // UX-01-03: a restart never lands in an opened exchange.
                self.pop_traffic_tops();
                let now = self.now();
                let probe = self.tutorial_probe();
                if let Some(r) = self.tutorial.runner.as_mut() {
                    r.start_over(now, &probe);
                }
                self.tutorial_save();
                self.tutorial_chapter_restore();
            }
            CardButton::Close | CardButton::KeepExploring => close(self),
            CardButton::OpenBrowser => {
                close(self);
                // Playtest B4: the same action as the palette's and the
                // navigation menu's (its confirm dialog follows).
                let launch = Action::Browser(crate::tools::jobs::browser::BrowserCmd::Launch);
                self.tutorial_queue(Vec::new(), Some(launch), Then::Nothing);
            }
            CardButton::SetUpBrowser => {
                close(self);
                let open = Action::Walkthrough(crate::onboarding::WalkCmd::Open);
                self.tutorial_queue(Vec::new(), Some(open), Then::Nothing);
            }
            CardButton::OpenProject => {
                close(self);
                self.tutorial_queue(Vec::new(), Some(Action::ProjectOpen), Then::Nothing);
            }
            CardButton::Start => {
                let row = match self.overlay {
                    Some(Overlay::Tutorial(c)) => c.row,
                    _ => 0,
                };
                self.question_answer(Mode::ALL.get(row).copied().unwrap_or(Mode::Full));
            }
            CardButton::OpenExample => {
                close(self);
                self.tutorial_queue(Vec::new(), Some(Action::ExampleOpen), Then::Nothing);
            }
        }
    }

    /// Keys and clicks while a card is up (the overlay traps them).
    pub(super) fn tutorial_card_action(&mut self, action: &Action) {
        let Some(Overlay::Tutorial(card)) = self.overlay else {
            return;
        };
        if matches!(card.kind, CardKind::Question | CardKind::Practice) {
            self.live_card_action(card, action);
            return;
        }
        let chapters = self
            .tutorial
            .runner
            .as_ref()
            .map_or(0, |r| r.data.chapters.len());
        let set_row = |s: &mut Self, row: usize| {
            if let Some(Overlay::Tutorial(c)) = &mut s.overlay {
                c.row = row;
            }
        };
        match action {
            Action::ScrollUp if card.kind == CardKind::Map => {
                set_row(self, card.row.saturating_sub(1));
            }
            Action::ScrollDown if card.kind == CardKind::Map => {
                set_row(self, (card.row + 1).min(chapters.saturating_sub(1)));
            }
            // Playtest B4: Tab walks the last card's buttons (the browser
            // offers, Keep exploring, Open a project); Enter runs the
            // selected one, Keep exploring until Tab moved.
            Action::FocusNext | Action::FocusPrev if card.kind == CardKind::Last => {
                let n = crate::tutorial::last_buttons(self.browser_offer.offered())
                    .0
                    .len()
                    .max(1);
                let step = if *action == Action::FocusNext {
                    1
                } else {
                    n - 1
                };
                set_row(self, (card.row % n + step) % n);
                self.dirty = true;
            }
            Action::Confirm | Action::Tutorial(TutorialCmd::Next) => match card.kind {
                CardKind::Last => {
                    let b = crate::tutorial::last_selected(card.row, self.browser_offer.offered());
                    self.tutorial_command(TutorialCmd::Card(b))
                }
                CardKind::Map => {
                    let resume = self.tutorial.runner.as_ref().map(|r| {
                        r.left_at
                            .map_or_else(|| r.first_unfinished(), |a| a.chapter)
                    });
                    if resume == Some(card.row) {
                        self.tutorial_command(TutorialCmd::Card(CardButton::Continue));
                    } else {
                        self.tutorial_command(TutorialCmd::Chapter(card.row));
                    }
                }
                CardKind::Question | CardKind::Practice => {}
            },
            Action::Cancel => self.overlay = None,
            Action::Tutorial(cmd) => self.tutorial_command(*cmd),
            Action::Quit => self.overlay = Some(Overlay::Dialog(self.quit_dialog())),
            _ => {}
        }
    }

    /// `[ Show me ]`: does the step as the user would, says what it did,
    /// and counts the step as done (`tour.md` §5.5): at once when its
    /// scripts made it hold, else when the answers they asked for arrive,
    /// and after [`crate::tutorial::SHOW_GRACE`] anyway. A Look and the
    /// closing line have nothing to show: they go on, as `[ Next ]` (the
    /// button they draw) does.
    fn tutorial_show_me(&mut self) {
        if self.tutorial_holding() {
            return;
        }
        let step = self.tutorial.runner.as_ref().and_then(Runner::current);
        let Some(step) = step.filter(|s| s.kind != crate::tutorial::model::Kind::Look) else {
            self.tutorial_complete();
            return;
        };
        let at = self.tutorial.runner.as_ref().and_then(|r| r.at);
        // Said in the keys of the place it was done in.
        let said = self.tutorial_fill(&step.show_me_says);
        let here_lens = self.tutorial_probe().lens;
        let home = self.tutorial_home_lens();
        let state = self.tutorial.runner.as_ref().and_then(|r| r.step.as_ref());
        let start = state.and_then(|s| s.baseline.overlay);
        // The place was left if its anchor is not drawn, or the active tool is
        // not the one the step belongs to — another tool's look-alike control
        // may answer the step's anchor (Findings also has a search line, so
        // `context:nav.search` resolves there, QA-TUT-1). Either way the moves
        // and the check belong to the step's own place, so it comes back first.
        let away =
            state.is_some_and(|s| s.wandered) || home.is_some_and(|h| h != here_lens.as_str());
        let mut moves = step.show_me.clone();
        if away {
            self.tutorial_take_back();
            // The restore brings the place back, but a list loads off the UI
            // thread. A first `select`, or a first navigation that *moves* the
            // selection onto a row (`nav.top`/`down`/…), needs the list's rows
            // first, so it waits for them (`select_ready`, or `list.loading`
            // bounded by `SELECT_GRACE`). `nav.confirm` is different: it acts on
            // the row the restore already selected, so it runs at once — and a
            // wait on the Map, whose list does not read off-thread, would never
            // come, the app's clock standing still without an answer to move it
            // (QA-TUT-1). Other moves run at once too.
            let waits_for_list = match moves.first() {
                Some(Script::Select(_)) => true,
                Some(Script::Act(id)) => {
                    matches!(
                        id.as_str(),
                        "nav.top" | "nav.bottom" | "nav.up" | "nav.down"
                    )
                }
                _ => false,
            };
            if waits_for_list {
                moves.insert(0, Script::Wait);
            }
        } else if self.overlay.as_ref().map(overlay_name) != start {
            // The help, or a menu opened half way, would take them.
            self.tutorial_close_over();
        }
        self.tutorial_queue(moves, None, Then::ShowMe { at, said });
    }

    /// `[ Show me ]`'s moves ran: the step is done if they made it hold,
    /// else it waits for their answers.
    fn tutorial_shown(&mut self, at: Option<crate::tutorial::Position>, said: String) {
        let still = self.tutorial.runner.as_ref().and_then(|r| r.at) == at;
        if still {
            let probe = self.tutorial_probe();
            let holds = self
                .tutorial
                .runner
                .as_mut()
                .is_some_and(|r| r.satisfied(&probe));
            if holds {
                self.tutorial_complete();
            } else {
                let now = self.now();
                if let Some(s) = self.tutorial.runner.as_mut().and_then(|r| r.step.as_mut()) {
                    s.showing = Some(now);
                }
            }
        }
        if let Some(s) = self.tutorial.runner.as_mut().and_then(|r| r.step.as_mut()) {
            s.said = Some(said);
        }
    }

    /// `[ Show me ]` waited long enough: the step counts as done, marked
    /// forced (the tutorial test refuses that outside its pending list).
    fn tutorial_show_due(&mut self) {
        if let Some(r) = self.tutorial.runner.as_mut() {
            if let Some(at) = r.at {
                r.forced.push((at.chapter, at.step));
            }
            if let Some(s) = r.step.as_mut() {
                s.forced = true;
            }
        }
        self.tutorial_complete();
        // What it would have said is not true.
        if let Some(s) = self.tutorial.runner.as_mut().and_then(|r| r.step.as_mut()) {
            s.said = Some("That did not work here, going on".to_owned());
        }
    }

    /// The moves that bring the start state of the step on screen back: its
    /// own, for a chapter's first step the chapter's. No step is without
    /// (`every_step_has_a_way_back`).
    fn tutorial_way_back(&self) -> &'static [Script] {
        let Some(r) = self.tutorial.runner.as_ref() else {
            return &[];
        };
        let first = r.at.filter(|at| at.step == 0);
        let chapter = first.and_then(|at| r.data.chapters.get(at.chapter));
        match (r.current(), chapter) {
            (Some(step), Some(chapter)) if step.restore.is_empty() => &chapter.restore,
            (Some(step), _) => &step.restore,
            (None, _) => &[],
        }
    }

    /// The lens the step belongs to (QA-TUT-1): the last tool its way-back
    /// navigates to, matched against [`Probe::lens`]. `None` when the restore
    /// does not switch tool (the step's place is wherever the list already
    /// is), so `[ Show me ]` then goes by the drawn anchor alone.
    fn tutorial_home_lens(&self) -> Option<&'static str> {
        self.tutorial_way_back().iter().rev().find_map(|s| match s {
            Script::Act(id) => lens_of_action(id),
            _ => None,
        })
    }

    /// `[ Take me back ]` (and `[ Back ]`, `[ Continue ]`): the step's start
    /// state, built from a plain screen (no mode on, nothing open over it),
    /// then the step's own `setup`.
    fn tutorial_take_back(&mut self) {
        if self.tutorial_step().is_some() {
            self.tutorial_drop_jobs();
            self.tutorial_end_modes();
            let moves = self.tutorial_way_back().to_vec();
            self.tutorial_queue(moves, None, Then::TakeBack);
            self.tutorial_setup();
        }
    }

    /// Applies scripted moves as the user's own input (never inside a
    /// containment: [`Self::tutorial_drain`] runs them). At a `wait` or a
    /// `hold` it stops and returns the moves after it (true: a `hold`).
    fn tutorial_scripts(&mut self, scripts: &[Script]) -> Option<(Vec<Script>, bool)> {
        let was = std::mem::replace(&mut self.tutorial.scripting, true);
        let mut rest = None;
        for (i, s) in scripts.iter().enumerate() {
            if matches!(s, Script::Wait | Script::Hold) {
                let after = scripts.get(i + 1..).unwrap_or_default().to_vec();
                rest = Some((after, *s == Script::Hold));
                break;
            }
            self.tutorial_script(s);
        }
        self.tutorial.scripting = was;
        rest
    }

    fn tutorial_script(&mut self, s: &Script) {
        if s.action_id()
            .is_some_and(|id| !self.tutorial_script_may_send(id))
        {
            tracing::warn!("tutorial: refused a sending script outside the example project");
            return;
        }
        #[cfg(test)]
        self.tutorial
            .scripts_contained
            .push(hexe_core::contain::is_contained());
        match s {
            Script::Act(id) => {
                if let Some(a) = Action::from_id(id) {
                    self.apply(a);
                }
            }
            Script::Type(text) => {
                for c in text.chars() {
                    self.apply(Action::Key(crate::keymap::KeyChord::new(
                        crate::keymap::Mods::NONE,
                        crate::keymap::chord::Key::Char(c),
                    )));
                }
            }
            Script::Select(path) => {
                let id = self.active_tool().and_then(|t| {
                    crate::tools::tutorial_facts_of(t).list.and_then(|l| {
                        l.rows.and_then(|rows| {
                            rows.into_iter()
                                .find(|r| r.path.starts_with(path.as_str()))
                                .and_then(|r| r.id)
                        })
                    })
                });
                if let Some(id) = id {
                    let mut cx = ToolCx::at(self.engine.clone(), self.now());
                    if let Some(tool) = self
                        .tools
                        .view_mut(self.active)
                        .and_then(|t| t.lens_data_mut())
                    {
                        let _ = tool.go_to_id(hexe_core::history::HistoryId(id as i64), &mut cx);
                    }
                    self.run_requests(cx.take_requests(), 0);
                    self.dirty = true;
                }
            }
            Script::Point(label) => {
                // The points are revealed first when they are not (a
                // chapter's start state may begin with them hidden).
                if !self
                    .insertion
                    .as_ref()
                    .is_some_and(|v| v.tool() == self.active)
                {
                    self.apply(Action::Insertion(crate::action::InsertionCmd::Toggle));
                }
                for _ in 0..POINT_STEPS {
                    if self.tutorial_probe().point.as_deref() == Some(label.as_str()) {
                        break;
                    }
                    self.apply(Action::Insertion(crate::action::InsertionCmd::Next));
                }
            }
            Script::Menu(id, label) => {
                let row = match &self.overlay {
                    Some(Overlay::Menu(m)) => m.levels().iter().enumerate().find_map(|(li, l)| {
                        l.entries.iter().enumerate().find_map(|(ri, e)| match e {
                            crate::menu::Entry::Item(it)
                                if it.action.id() == id
                                    && label.as_ref().is_none_or(|w| {
                                        crate::tutorial::anchor::label_matches(&it.label, w)
                                    }) =>
                            {
                                Some((li, ri))
                            }
                            _ => None,
                        })
                    }),
                    _ => None,
                };
                if let Some((level, row)) = row {
                    self.apply(Action::ActivateMenuRow { level, row });
                }
            }
            Script::Replace(from, to) => {
                let active = self.active;
                let selected = self
                    .tools
                    .view_mut(active)
                    .and_then(|t| t.sources_mut())
                    .and_then(|s| s.insertion_host())
                    .is_some_and(|(_, ed)| {
                        let at = ed
                            .message()
                            .as_bytes()
                            .windows(from.len())
                            .position(|w| w == from.as_bytes());
                        at.map(|i| ed.set_selection(hexe_core::http::Span::new(i, i + from.len())))
                            .is_some()
                    });
                if selected {
                    self.apply(Action::InsertText(to.clone()));
                }
            }
            Script::Wait | Script::Hold => {}
            Script::Quick(id) => {
                if let Some(a) = Action::from_id(id) {
                    if matches!(self.overlay, Some(Overlay::Quick(_))) {
                        self.apply(a);
                    }
                }
            }
        }
    }

    /// The chains a step's keys are read in, first that binds wins: where
    /// focus is now, then where the step came on (QA-2301), then the
    /// tool's own pane chain (an app-level mode such as insertion points
    /// is in the first).
    pub(crate) fn tutorial_chains(&self) -> Vec<Vec<crate::keymap::Context>> {
        let mut chains = vec![self.chain_inner()];
        let at = self.tutorial.runner.as_ref().and_then(|r| r.at);
        if let Some((p, c)) = &self.tutorial.step_chain {
            if Some(*p) == at {
                chains.push(c.clone());
            }
        }
        chains.push(self.tool_chain());
        chains
    }

    /// `text` with its placeholders from the live keymap.
    pub(crate) fn tutorial_fill(&self, text: &str) -> String {
        // The place's own keys (`[tutorial]` would shadow `Enter` there);
        // the tutorial's keys from `[tutorial]`.
        let text = text.replace("{tutorial.next}", "{tutorial.next@tutorial}");
        let text = text.as_str();
        let n = self
            .active_tool()
            .and_then(|t| crate::tools::tutorial_facts_of(t).list)
            // Playtest B8: Proxy history hides page assets by default, so
            // the list may show fewer rows than were recorded; the count is
            // only said when the list shows them all (else `the requests`).
            .and_then(|l| l.total.filter(|t| l.shown == Some(*t)));
        words::fill_first(
            text,
            &self.tutorial_chains(),
            &self.labeler(),
            words::Values { n },
        )
        .0
    }

    /// A chapter's closing line with its keys: the place's own first, then
    /// any place's (QA-2053: after a mouse run the focus may be somewhere
    /// `/` or `v` is not bound, and the line read `palette › …`; what the
    /// chapter taught is the key where it was taught).
    pub(crate) fn tutorial_fill_learned(&self, text: &str) -> String {
        let text = text.replace("{tutorial.next}", "{tutorial.next@tutorial}");
        // The place's chain, then each context on its own (QA-2084: one
        // chain of them all let a later context shadow `?` and `Esc`).
        let place = self.chain_inner();
        let chains: Vec<Vec<crate::keymap::Context>> = std::iter::once(place)
            .chain(self.keymap.contexts().map(|c| vec![c]))
            .collect();
        words::fill_first(&text, &chains, &self.labeler(), words::Values::default()).0
    }

    /// The step on screen, for the renderer.
    pub(crate) fn tutorial_step(&self) -> Option<&'static Step> {
        self.tutorial.runner.as_ref().and_then(Runner::current)
    }

    /// The step on screen lights a context-line item running `action` (a
    /// `context:` anchor, QA-2052): the line keeps it while others give way,
    /// since the step's words tell the user to click it.
    pub(crate) fn tutorial_lights(&self, action: &Action) -> bool {
        use crate::tutorial::anchor::Anchor;
        self.tutorial_live()
            && self.tutorial_step().is_some_and(|s| {
                s.anchors
                    .iter()
                    .chain(s.also.iter())
                    .any(|a| matches!(a, Anchor::Context(m) if m.matches(action)))
            })
    }

    /// The root row of the open list `menu` the step on screen lights (a
    /// `button:` anchor). The list keeps it in sight and leaves the callout
    /// its rows (`ui::menu`), however long it is.
    pub(crate) fn tutorial_lit_row(&self, menu: &Menu) -> Option<usize> {
        let step = self.tutorial_step().filter(|_| self.tutorial_live())?;
        step.anchors.iter().find_map(|a| {
            menu.entries().iter().position(
                |e| matches!(e, crate::menu::Entry::Item(i) if a.lights_row(&i.action, &i.label)),
            )
        })
    }

    /// The list of checks opens at the step's own point: the one its
    /// `restore` goes to, else its chapter's (only the Scan chapter names
    /// one). `Tab`, a hover or a click may have made another point hot: the
    /// check the step names is not in every point's list, and at `sort` it
    /// finds nothing. A request without that point is another one: the step
    /// is taken back to its own instead, and no list opens (false).
    pub(super) fn tutorial_point(&mut self) -> bool {
        let Some(r) = self.tutorial.runner.as_ref() else {
            return true;
        };
        let chapter = r.at.and_then(|at| r.data.chapters.get(at.chapter));
        let label = r
            .current()
            .map(|s| &s.restore)
            .into_iter()
            .chain(chapter.map(|c| &c.restore))
            .flatten()
            .find_map(|s| match s {
                Script::Point(label) => Some(label.as_str()),
                _ => None,
            });
        let (Some(label), Some(view)) = (label, self.insertion.as_mut()) else {
            return true;
        };
        let at =
            (0..view.total()).find(|i| view.point_at(*i).is_some_and(|p| point_label(p) == label));
        let Some(at) = at else {
            // Not from the step's own moves: they would ask for it for ever
            // where its request was deleted.
            if !self.tutorial.scripting {
                self.tutorial_take_back();
            }
            return false;
        };
        view.set_hot(at);
        self.sync_insertion_overlays();
        true
    }

    /// Highlights the row of the open list the step on screen lights, if it
    /// lights one: when the list of checks opens, when the step comes on over
    /// an open list and after a refused row, so `Enter` runs what the step
    /// asks for.
    pub(crate) fn tutorial_select_lit(&mut self) {
        let Some(Overlay::Menu(menu)) = &self.overlay else {
            return;
        };
        let row = self
            .tutorial_lit_row(menu)
            .and_then(|row| menu.entries().get(row));
        let Some(crate::menu::Entry::Item(lit)) = row.cloned() else {
            return;
        };
        if let Some(Overlay::Menu(menu)) = self.overlay.as_mut() {
            menu.select_action(&lit.action);
        }
        self.dirty = true;
    }
}

/// The insertion point's label as the checks name it (`param.value q`).
pub fn point_label(p: &hexe_core::insertion::InsertionPoint) -> String {
    if p.name.is_empty() {
        p.context.taxonomy()
    } else {
        format!("{} {}", p.context.taxonomy(), p.name)
    }
}

/// Pointer motion and terminal events: they neither count as a dead key
/// nor reset the count.
fn is_motion_action(a: &Action) -> bool {
    matches!(
        a,
        Action::PointerMoved(_)
            | Action::Scroll { .. }
            | Action::Resize { .. }
            | Action::FocusChanged(_)
            | Action::Drag { .. }
    )
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
