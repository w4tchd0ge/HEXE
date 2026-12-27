//! The tutorial engine (Q6; brief `docs/design/tutorial.md`, spec
//! `docs/ux/tour.md`).
//!
//! - [`model`]: the tutorial as data — chapters of Look / Press / Do steps,
//!   first-visit tours, live tips, practice tasks — compiled in from
//!   `assets/tutorial/*.toml`.
//! - [`anchor`]: what a step lights, resolved against the frame's hit map
//!   and the named regions surfaces record ([`crate::hit::HitMap::name`]).
//! - [`check`]: the fixed set of named state checks over a [`check::Probe`].
//! - [`words`]: `{action.id}` placeholders from the live keymap.
//! - [`progress`]: `<state dir>/tutorial.toml`.
//! - [`Runner`]: the state machine (start, step, complete, back, skip,
//!   leave, the stuck ladder) — pure, driven by the app.
//!
//! The app side (`tutorial/app_tutorial.rs`, a child of `app`) gates every
//! [`Action`] at the one choke point (`AppState::apply`), takes the probe
//! after each state change, runs `[ Show me ]` / `[ Take me back ]`, and
//! contains panics (a panic in tutorial code ends the tutorial with a toast,
//! never the session). Rendering (`ui/tutorial.rs`) is pure: it resolves
//! the anchors in the frame being drawn, dims the rest and places the
//! callout.

pub mod anchor;
pub mod check;
pub mod model;
pub mod progress;
pub mod words;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::action::{Action, Category};
use check::{Baseline, Probe};
use model::{Completes, Kind, Step, Tutorial};

/// How long without the right action before the plain words show
/// (`tour.md` §5.5).
pub const STUCK_AFTER: Duration = Duration::from_secs(10);
/// Keys in a row that do nothing before the help hint lights.
pub const DEAD_KEYS: u8 = 3;
/// How long `[ Show me ]` waits for its scripted actions' answers (an
/// engine query, a load) before it counts the step as done anyway.
pub const SHOW_GRACE: Duration = Duration::from_millis(1500);

/// How long `[ Show me ]` leaves what it opened on screen before it goes
/// on (`hold`: a menu it closes again, a view it switches back; P-DE-1).
pub const SHOW_HOLD: Duration = Duration::from_millis(2500);

/// How much longer a `wait` holds when the `select <path>` after it has no
/// row yet (a tree built off the UI thread, EG5), or the `point` after it no
/// request: then it runs anyway.
pub const SELECT_GRACE: Duration = Duration::from_secs(10);

/// `[tutorial] mode` (`tour.md` §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Mode {
    /// The tutorial, tips and tours.
    Full,
    /// Tips and tours only (also an unset or unknown value).
    #[default]
    Tips,
    /// Nothing appears by itself; `tutorial.start` still works.
    Off,
}

/// The values `[tutorial] mode` accepts, for the warning.
pub const MODE_VALUES: &str = r#""full", "tips" or "off""#;

impl Mode {
    /// Parses `full`, `tips` or `off`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "full" => Some(Mode::Full),
            "tips" => Some(Mode::Tips),
            "off" => Some(Mode::Off),
            _ => None,
        }
    }

    /// The value written to `[tutorial] mode`.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Full => "full",
            Mode::Tips => "tips",
            Mode::Off => "off",
        }
    }

    /// The three answers of the first-start question, in order.
    pub const ALL: [Mode; 3] = [Mode::Full, Mode::Tips, Mode::Off];

    /// The question's row: name, time, what it means (storyboard A).
    pub fn row(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Mode::Full => ("Full tutorial", "10 min", "find three flaws in a demo shop"),
            Mode::Tips => ("Live tips only", "", "one line, when it is useful"),
            Mode::Off => ("No tutorial", "", "no tour and no tips"),
        }
    }
}

/// A button of the tutorial map or the last card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardButton {
    /// Map: the current step (or the unfinished chapter's first).
    Continue,
    /// Map: chapter 1 again, progress forgotten.
    StartOver,
    /// Map / last card: close.
    Close,
    /// Last card: keep exploring the example project.
    KeepExploring,
    /// Last card: HEXE's own browser (`browser.launch`; playtest B4, the
    /// first of the two browser offers).
    OpenBrowser,
    /// Last card: the browser setup (the walkthrough's certificate steps).
    SetUpBrowser,
    /// Last card: the project picker.
    OpenProject,
    /// The first-start question: take the selected answer.
    Start,
    /// Practice list outside the example project: open it.
    OpenExample,
}

impl CardButton {
    /// The button's text.
    pub fn label(self) -> &'static str {
        match self {
            CardButton::Continue => "Continue",
            CardButton::StartOver => "Start over",
            CardButton::Close => "Close",
            CardButton::KeepExploring => "Keep exploring",
            CardButton::OpenBrowser => "Open HEXE's browser",
            CardButton::SetUpBrowser => "Set up my own browser",
            CardButton::OpenProject => "Open a project",
            CardButton::Start => "Start",
            CardButton::OpenExample => "Open example project",
        }
    }
}

impl CardButton {
    /// What `Enter` does on the button, for the card's status line.
    pub fn verb(self) -> &'static str {
        match self {
            CardButton::Continue => "continue",
            CardButton::StartOver => "start over",
            CardButton::Close => "close",
            CardButton::KeepExploring => "keep exploring",
            CardButton::OpenBrowser => "open HEXE's browser",
            CardButton::SetUpBrowser => "set up my own browser",
            CardButton::OpenProject => "open a project",
            CardButton::Start => "start",
            CardButton::OpenExample => "open example project",
        }
    }
}

/// The last card's buttons in the order they are drawn and `Tab` walks
/// them (playtest B4): the browser offers first (HEXE's own, then the
/// user's; only the second when HEXE's cannot start), then the row
/// `[ Keep exploring ]  [ Open a project ]`. The second value is how many
/// lead as the browser offer.
pub fn last_buttons(browser_offered: bool) -> (Vec<CardButton>, usize) {
    let mut v = Vec::new();
    if browser_offered {
        v.push(CardButton::OpenBrowser);
    }
    v.push(CardButton::SetUpBrowser);
    let offers = v.len();
    v.push(CardButton::KeepExploring);
    v.push(CardButton::OpenProject);
    (v, offers)
}

/// The last card's selected button: `row` counts `Tab` steps from the
/// default, `[ Keep exploring ]`.
pub fn last_selected(row: usize, browser_offered: bool) -> CardButton {
    let (buttons, offers) = last_buttons(browser_offered);
    buttons
        .get((offers + row) % buttons.len().max(1))
        .copied()
        .unwrap_or(CardButton::KeepExploring)
}

/// A tutorial command (`[tutorial]` keymap context; the callout's and the
/// cards' buttons carry the mouse forms).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TutorialCmd {
    /// Open the tutorial map, or start chapter 1 with no progress.
    Start,
    /// Leave (pause) the tutorial.
    Leave,
    /// Next (a Look step or the closing line).
    Next,
    /// The previous step.
    Back,
    /// Leave this chapter; the next one's first step is offered.
    Skip,
    /// Do the step, and say what was done.
    ShowMe,
    /// Back to the state the step starts from.
    TakeBack,
    /// Forget the tutorial's progress.
    Reset,
    /// A card button (mouse; a card's `Enter` runs its default).
    Card(CardButton),
    /// A chapter row of the map (mouse): replay it.
    Chapter(usize),
    /// Open the practice list (Q8; the example project's tasks).
    Practice,
    /// A practice row's `[ Hint ]` (mouse): show its hint.
    PracticeHint(usize),
    /// A question row (mouse): select it.
    QuestionRow(usize),
    /// The tip strip's `[ OK ]`: close the tip.
    TipOk,
    /// `[ Don't show again ]`: the tip (or tour) on screen never shows
    /// again (`[tip]` context; never a tip already closed, QA-1934).
    TipNever,
    /// A first-visit tour's `[ OK ]`: seen (a tour is one card, QA-2304).
    TourNext,
    /// Settings › Tutorial: tick or untick tip `n`'s box.
    TipBox(usize),
    /// Settings › Tutorial: every tip on (`true`) or off.
    TipsAll(bool),
}

impl TutorialCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<TutorialCmd> {
        use TutorialCmd::*;
        vec![
            Start, Leave, Next, Back, Skip, ShowMe, TakeBack, Reset, Practice, TipOk, TipNever,
        ]
    }

    /// Keymap id, title and category.
    pub fn meta(&self) -> (&'static str, &'static str, Category) {
        use TutorialCmd::*;
        match self {
            Start => ("tutorial.start", "Start the tutorial", Category::App),
            Leave => ("tutorial.leave", "Leave the tutorial", Category::App),
            Next => ("tutorial.next", "Tutorial: next", Category::App),
            Back => ("tutorial.back", "Tutorial: previous step", Category::App),
            Skip => (
                "tutorial.skip",
                "Tutorial: skip this chapter",
                Category::App,
            ),
            ShowMe => ("tutorial.show_me", "Tutorial: show me", Category::App),
            TakeBack => (
                "tutorial.take_back",
                "Tutorial: take me back",
                Category::App,
            ),
            Reset => ("tutorial.reset", "Reset tutorial progress", Category::App),
            Card(_) => ("tutorial.card", "Tutorial card button", Category::Mouse),
            Chapter(_) => (
                "tutorial.chapter",
                "Replay tutorial chapter",
                Category::Mouse,
            ),
            Practice => ("tutorial.practice", "Practice tasks", Category::App),
            PracticeHint(_) => ("practice.hint", "Show the task's hint", Category::Mouse),
            QuestionRow(_) => ("tutorial.question_row", "Select a choice", Category::Mouse),
            TipOk => ("tip.ok", "Tip: OK", Category::App),
            TipNever => (
                "tip.dismiss_forever",
                "Don't show this tip again",
                Category::App,
            ),
            TourNext => ("tour.next", "Tour: OK", Category::Mouse),
            TipBox(_) => ("tip.box", "Show or hide a tip", Category::Mouse),
            TipsAll(_) => ("tip.all", "Show or hide every tip", Category::Mouse),
        }
    }
}

/// One tip as Settings › Tutorial lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TipRow {
    /// The tip's short line, its keys filled in.
    pub text: String,
    /// Times shown.
    pub shown: u8,
    /// Most showings.
    pub max: u8,
    /// The box is ticked: it may show (not dismissed).
    pub on: bool,
}

/// What Settings › Tutorial shows besides `[tutorial] mode` (handed over by
/// the app, which holds the progress).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsRows {
    /// Every tip, in data order.
    pub tips: Vec<TipRow>,
    /// This run is the example project.
    pub example: bool,
}

/// Which card is up (an [`crate::app::Overlay::Tutorial`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    /// The tutorial map (storyboard C).
    Map,
    /// The last card (storyboard D).
    Last,
    /// The first-start question (storyboard A).
    Question,
    /// The practice list (Q8).
    Practice,
}

/// The map or the last card, with its selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
    /// Which card.
    pub kind: CardKind,
    /// The selected chapter row (map); on the last card, the `Tab` steps
    /// from its default button ([`last_selected`]).
    pub row: usize,
}

/// Where the runner is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// The chapter index.
    pub chapter: usize,
    /// The step index; `steps.len()` is the chapter's closing line.
    pub step: usize,
}

/// The live state of the step on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepState {
    /// When it started (the app's clock).
    pub started: Instant,
    /// Ten seconds passed without the right action: show the plain words.
    pub stuck: bool,
    /// A Press's action fired; its `then` check is awaited.
    pub armed: bool,
    /// The Do step's parts done so far.
    pub parts_done: Vec<bool>,
    /// A gated action was tried: the `Not yet ·` line shows.
    pub not_yet: bool,
    /// What `[ Show me ]` did.
    pub said: Option<String>,
    /// The step was completed by `[ Show me ]` without its check holding
    /// (the tutorial test refuses this for a step not on its pending list).
    pub forced: bool,
    /// The anchor was not in the last frame (`[ Take me back ]` offered).
    pub wandered: bool,
    /// `[ Show me ]` ran its scripts at this time and waits for their
    /// answers ([`SHOW_GRACE`]).
    pub showing: Option<Instant>,
    /// The probe at the start (relative checks).
    pub baseline: Baseline,
    /// The step asks for `{nav.cancel}` and one `Esc` that changed nothing
    /// was taken as the step's own (QA-2011); the next one leaves.
    pub esc_taken: bool,
    /// The step's `wrong` check held at the last state change: the
    /// callout says what went wrong and how to retry (QA-2050).
    pub wrong: bool,
    /// The gate refused a wrong try before it ran (QA-2303: another scan
    /// check): the `wrong` line stays while the menu it was tried in is
    /// open (`Run the lit row` names nothing once it is closed).
    pub wrong_refused: bool,
}

impl StepState {
    fn new(now: Instant, parts: usize, probe: &Probe) -> Self {
        Self {
            started: now,
            stuck: false,
            armed: false,
            parts_done: vec![false; parts],
            not_yet: false,
            said: None,
            forced: false,
            wandered: false,
            showing: None,
            baseline: Baseline::of(probe),
            esc_taken: false,
            wrong: false,
            wrong_refused: false,
        }
    }

    /// A fresh state for the step it already belongs to (`[ Take me back ]`).
    pub fn restart(&mut self, now: Instant, probe: &Probe) {
        *self = Self::new(now, self.parts_done.len(), probe);
    }
}

/// What a runner transition did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// Nothing changed.
    Stay,
    /// Another step (or the closing line) is on.
    Step,
    /// The tutorial finished: show the last card.
    Finished,
}

/// The tutorial's runtime state (in [`crate::app::AppState`]).
#[derive(Debug, Clone)]
pub struct Runner {
    /// The data.
    pub data: &'static Tutorial,
    /// Where the tutorial is; `None` while it is not running (never
    /// started, left, finished).
    pub at: Option<Position>,
    /// The step on screen.
    pub step: Option<StepState>,
    /// The leads found this session (and remembered).
    pub leads: BTreeSet<u8>,
    /// Chapters finished.
    pub done: BTreeSet<usize>,
    /// The position left from, for `[ Continue ]`.
    pub left_at: Option<Position>,
    /// Steps completed, for the tests and the map (`chapter, step`).
    pub completed: Vec<(usize, usize)>,
    /// Steps `[ Show me ]` counted as done although their check did not
    /// hold (the tutorial test refuses these outside its pending list).
    pub forced: Vec<(usize, usize)>,
    /// The tutorial ended because its code panicked (shown once).
    pub failed: Option<String>,
    /// The session is the example project, whose one scope is the loopback
    /// demo shop (set by whoever opens it, Q7). Until then a chapter that
    /// sends (`sends = true`) is skipped: the tutorial never casts or scans
    /// at the user's own targets (`tour.md` §2 rule 2).
    pub example: bool,
    /// A sending chapter [`Runner::go`] skipped (the app says so once).
    pub withheld: Option<usize>,
    /// The screen is at least two columns wide: a step's `wide` variant
    /// is the one on screen (set by the app as it draws).
    pub wide: bool,
    /// Findings written down during the tutorial's steps: the project's
    /// count when a step completed, less its count when the step started
    /// (0 while the count is unknown). The last card names them.
    pub findings_made: usize,
}

impl Runner {
    /// A runner over `data`, not running.
    pub fn new(data: &'static Tutorial) -> Self {
        Self {
            data,
            at: None,
            step: None,
            leads: BTreeSet::new(),
            done: BTreeSet::new(),
            left_at: None,
            completed: Vec::new(),
            forced: Vec::new(),
            failed: None,
            example: false,
            withheld: None,
            wide: false,
            findings_made: 0,
        }
    }

    /// True if chapter `chapter` may play here: it sends nothing, or this
    /// is the example project.
    pub fn playable(&self, chapter: usize) -> bool {
        self.example || !self.data.chapters.get(chapter).is_some_and(|c| c.sends)
    }

    /// True once left mid-way (UX-03-03 #3: the Go menu row then reads
    /// `Continue the tutorial`).
    pub fn paused(&self) -> bool {
        self.at.is_none() && self.left_at.is_some()
    }

    /// True while a step or closing line is on.
    pub fn running(&self) -> bool {
        self.at.is_some()
    }

    /// The step on screen (`None` on a closing line or when not running).
    pub fn current(&self) -> Option<&'static Step> {
        let at = self.at?;
        let step = self.data.chapters.get(at.chapter)?.steps.get(at.step)?;
        // From two columns a step may differ (data only).
        Some(match (&step.wide, self.wide) {
            (Some(w), true) => w,
            _ => step,
        })
    }

    /// True on a chapter's closing line (`Learned · …`).
    pub fn closing(&self) -> bool {
        self.at.is_some_and(|at| {
            self.data
                .chapters
                .get(at.chapter)
                .is_some_and(|c| at.step >= c.steps.len())
        })
    }

    /// True while the step on screen reads as a Look (the closing line
    /// does too): `[tutorial]` is on the key chain for `tutorial.next`.
    pub fn on_look(&self) -> bool {
        self.closing() || self.current().is_some_and(|s| s.kind == Kind::Look)
    }

    /// Starts chapter `chapter` at step 1.
    pub fn start(&mut self, chapter: usize, now: Instant, probe: &Probe) {
        let chapter = chapter.min(self.data.chapters.len().saturating_sub(1));
        self.forced.retain(|(c, _)| *c != chapter);
        self.go(Position { chapter, step: 0 }, now, probe);
    }

    /// Puts the step `at` on screen, fresh (tests jump; the app moves by
    /// the transitions above).
    ///
    /// A chapter that sends is never entered outside the example project:
    /// the next one that may play starts instead (or the tutorial stops).
    pub fn go(&mut self, at: Position, now: Instant, probe: &Probe) {
        let mut at = at;
        if !self.playable(at.chapter) {
            self.withheld = Some(at.chapter);
            match (at.chapter + 1..self.data.chapters.len()).find(|c| self.playable(*c)) {
                Some(chapter) => at = Position { chapter, step: 0 },
                None => {
                    self.at = None;
                    self.step = None;
                    return;
                }
            }
        }
        self.at = Some(at);
        let parts = self.current().map_or(0, |s| s.parts.len());
        self.step = Some(StepState::new(now, parts, probe));
    }

    /// Leaves: remembers where, stops.
    pub fn leave(&mut self) {
        if let Some(at) = self.at.take() {
            self.left_at = Some(Position {
                chapter: at.chapter,
                step: at.step.min(
                    self.data
                        .chapters
                        .get(at.chapter)
                        .map_or(0, |c| c.steps.len().saturating_sub(1)),
                ),
            });
        }
        self.step = None;
    }

    /// `[ Continue ]`: back where the user left (or chapter 1).
    pub fn resume(&mut self, now: Instant, probe: &Probe) {
        let at = self.left_at.take().unwrap_or(Position {
            chapter: self.first_unfinished(),
            step: 0,
        });
        self.go(at, now, probe);
    }

    /// The first chapter not finished (or the last).
    pub fn first_unfinished(&self) -> usize {
        (0..self.data.chapters.len())
            .find(|c| !self.done.contains(c))
            .unwrap_or(self.data.chapters.len().saturating_sub(1))
    }

    /// `[ Start over ]`: everything forgotten, chapter 1.
    pub fn start_over(&mut self, now: Instant, probe: &Probe) {
        self.leads.clear();
        self.done.clear();
        self.left_at = None;
        self.findings_made = 0;
        self.start(0, now, probe);
    }

    /// `tutorial.next`, `[ Next ]` or a completed step: on to the next
    /// step, the closing line, the next chapter or the end.
    pub fn advance(&mut self, now: Instant, probe: &Probe) -> Moved {
        let Some(at) = self.at else {
            return Moved::Stay;
        };
        let Some(ch) = self.data.chapters.get(at.chapter) else {
            return Moved::Stay;
        };
        if at.step < ch.steps.len() {
            // What a step of this chapter could not show is no lead.
            let missed = self.forced.iter().any(|(c, _)| *c == at.chapter);
            if let Some(lead) = ch.steps.get(at.step).and_then(|s| s.lead) {
                if !missed {
                    self.leads.insert(lead);
                }
            }
            let before = self.step.as_ref().and_then(|s| s.baseline.findings);
            if let (Some(now), Some(before)) = (probe.tool.findings, before) {
                self.findings_made = self
                    .findings_made
                    .saturating_add(now.saturating_sub(before));
            }
            self.completed.push((at.chapter, at.step));
            self.go(
                Position {
                    chapter: at.chapter,
                    step: at.step + 1,
                },
                now,
                probe,
            );
            return Moved::Step;
        }
        // The closing line: the chapter is done.
        self.done.insert(at.chapter);
        self.next_chapter(at.chapter, now, probe)
    }

    fn next_chapter(&mut self, from: usize, now: Instant, probe: &Probe) -> Moved {
        if from + 1 < self.data.chapters.len() {
            self.start(from + 1, now, probe);
            Moved::Step
        } else {
            self.at = None;
            self.step = None;
            self.left_at = None;
            Moved::Finished
        }
    }

    /// `[ Back ]`: the previous step of the chapter (the first stays).
    pub fn back(&mut self, now: Instant, probe: &Probe) -> Moved {
        match self.at {
            Some(at) if at.step > 0 => {
                self.go(
                    Position {
                        chapter: at.chapter,
                        step: at.step - 1,
                    },
                    now,
                    probe,
                );
                Moved::Step
            }
            _ => Moved::Stay,
        }
    }

    /// `[ Skip ]`: leaves the chapter; the next chapter's first step.
    pub fn skip(&mut self, now: Instant, probe: &Probe) -> Moved {
        match self.at {
            Some(at) => self.next_chapter(at.chapter, now, probe),
            None => Moved::Stay,
        }
    }

    /// Whether `action` may run during the step (`tour.md` §5.3): the
    /// step's own action(s), moving and scrolling, help, `Esc`, quit and
    /// Halt always; everything else is not run.
    pub fn allows(&self, action: &Action) -> bool {
        if always_allowed(action) {
            return true;
        }
        if self.closing() {
            return false;
        }
        let Some(step) = self.current() else {
            return true;
        };
        let own = |a: &Action| {
            step.allowed.iter().any(|m| m.matches(a))
                || matches!(&step.completes, Completes::Action { actions, .. } if actions.iter().any(|m| m.matches(a)))
                || step.show_me.iter().any(|s| match s {
                    model::Script::Act(id) => a.id() == id,
                    model::Script::Menu(id, _) | model::Script::Quick(id) => a.id() == id,
                    _ => false,
                })
        };
        match action {
            Action::Key(_) | Action::Paste(_) | Action::InsertText(_) => step.typing,
            // A double click on a row opens it: as `Enter` does.
            Action::DoubleClick(at) | Action::TripleClick(at)
                if matches!(at.target, Some(crate::hit::HitTarget::Row { .. })) =>
            {
                own(&Action::Confirm)
            }
            Action::DoubleClick(_) | Action::TripleClick(_) => true,
            a => own(a),
        }
    }

    /// An `Esc` that changed nothing, on a step whose words ask for
    /// `{nav.cancel}` (`Esc goes back…`): the first one is the step's own
    /// key, not a leave (QA-2011: beside the exchange column there may be
    /// nothing left to go back from); true if it was taken. The next `Esc`
    /// leaves, so the tutorial never traps.
    pub fn take_esc(&mut self) -> bool {
        let Some(step) = self.current() else {
            return false;
        };
        let asks = [&step.words, &step.plain].iter().any(|t| {
            words::placeholders(t)
                .iter()
                .any(|p| p.split('@').next() == Some("nav.cancel"))
        });
        match self.step.as_mut() {
            Some(state) if asks && !state.esc_taken => {
                state.esc_taken = true;
                true
            }
            _ => false,
        }
    }

    /// An action ran (it was allowed): true if it completes the step
    /// (Press without `then`), or arms its `then`.
    pub fn on_action(&mut self, action: &Action) -> bool {
        let Some(step) = self.current() else {
            return false;
        };
        let Some(state) = self.step.as_mut() else {
            return false;
        };
        // Pointer motion and the wheel do not clear the `Not yet ·` line (a
        // wheel over the tab bar is the gated tab switch itself, QA-1860).
        if !matches!(
            action,
            Action::PointerMoved(_)
                | Action::Scroll { .. }
                | Action::Resize { .. }
                | Action::FocusChanged(_)
                | Action::Drag { .. }
        ) {
            state.not_yet = false;
        }
        if let Completes::Action { actions, then } = &step.completes {
            if actions.iter().any(|m| m.matches(action)) {
                if then.is_none() {
                    return true;
                }
                state.armed = true;
            }
        }
        false
    }

    /// The state changed: ticks the parts; true if the step's check (or
    /// the armed `then`) holds now.
    pub fn satisfied(&mut self, probe: &Probe) -> bool {
        let Some(step) = self.current() else {
            return false;
        };
        let Some(state) = self.step.as_mut() else {
            return false;
        };
        // What went wrong, while it holds (a wrong result never completes).
        state.wrong_refused &= probe.overlay == Some("menu");
        state.wrong = state.wrong_refused
            || step
                .wrong
                .as_ref()
                .is_some_and(|(c, _)| c.holds(probe, &state.baseline));
        // A part once done stays done, and parts are done in order
        // (`show raw`, then `back to brief`): a part is not ticked while
        // an earlier one is open, so one whose check already holds as the
        // step comes on (the view is brief) waits its turn (QA-2907).
        for (i, part) in step.parts.iter().enumerate() {
            let Some(done) = state.parts_done.get_mut(i) else {
                break;
            };
            *done = *done || part.check.holds(probe, &state.baseline);
            if !*done {
                break;
            }
        }
        if !step.parts.is_empty() && matches!(step.completes, Completes::Check(_)) {
            return state.parts_done.iter().all(|d| *d);
        }
        match &step.completes {
            Completes::Next => false,
            Completes::Action { then: Some(c), .. } => {
                state.armed && c.holds(probe, &state.baseline)
            }
            Completes::Action { then: None, .. } => false,
            Completes::Check(c) => c.holds(probe, &state.baseline),
        }
    }

    /// A Do step without parts whose check holds as it comes on (QA-2080:
    /// the move that finished the last step already did this one). Parts
    /// are left alone: a part latched at entry would skip its order.
    pub fn holds_on_entry(&self, probe: &Probe) -> bool {
        let (Some(step), Some(state)) = (self.current(), self.step.as_ref()) else {
            return false;
        };
        match &step.completes {
            Completes::Check(c) if step.parts.is_empty() => c.holds(probe, &state.baseline),
            _ => false,
        }
    }

    /// A gated action was tried: the `Not yet ·` line.
    pub fn refused(&mut self) {
        if let Some(s) = self.step.as_mut() {
            s.not_yet = true;
        }
    }

    /// The clock moved: true if the step became stuck (copy changes only).
    pub fn tick(&mut self, now: Instant) -> bool {
        match self.step.as_mut() {
            Some(s) if !s.stuck && now.saturating_duration_since(s.started) >= STUCK_AFTER => {
                s.stuck = true;
                true
            }
            _ => false,
        }
    }

    /// When the step becomes stuck, or `[ Show me ]` stops waiting.
    pub fn deadline(&self) -> Option<Instant> {
        let s = self.step.as_ref().filter(|_| self.current().is_some())?;
        let stuck = (!s.stuck).then(|| s.started + STUCK_AFTER);
        let shown = s.showing.map(|t| t + SHOW_GRACE);
        stuck.into_iter().chain(shown).min()
    }

    /// True once `[ Show me ]` has waited [`SHOW_GRACE`] for a check that
    /// did not come to hold.
    pub fn show_due(&self, now: Instant) -> bool {
        self.step
            .as_ref()
            .and_then(|s| s.showing)
            .is_some_and(|t| now.saturating_duration_since(t) >= SHOW_GRACE)
    }

    /// The `n of m` of the step on screen (the closing line is not
    /// counted).
    pub fn count(&self) -> Option<(usize, usize)> {
        let at = self.at?;
        let ch = self.data.chapters.get(at.chapter)?;
        (at.step < ch.steps.len()).then_some((at.step + 1, ch.steps.len()))
    }
}

/// Actions that always work during a step: moving and scrolling, focus,
/// help, `Esc`, quit, the tutorial's own, the pointer, and the keys that
/// stop something: Halt, denying an agent's pending send, the Apprentice
/// window (where its sends are answered; opening it pauses the tutorial)
/// and the intercept toggle. The tutorial never swallows those.
fn always_allowed(action: &Action) -> bool {
    use crate::action::ApprenticeCmd;
    matches!(
        action,
        Action::ScrollUp
            | Action::ScrollDown
            | Action::ScrollTop
            | Action::ScrollBottom
            | Action::PageUp
            | Action::PageDown
            | Action::Scroll { .. }
            | Action::PointerMoved(_)
            | Action::Resize { .. }
            | Action::FocusChanged(_)
            | Action::FocusNext
            | Action::FocusPrev
            | Action::Help
            // QA-2010: an action with no key here is named by its palette
            // route (`palette › …`), so the palette always opens; what it
            // then runs goes through the gate like a key (and its typed
            // text stays in the palette, never reaching the pane).
            | Action::CommandPalette
            | Action::Cancel
            | Action::Quit
            | Action::Tutorial(_)
            | Action::Click(_)
            | Action::Drag { .. }
            | Action::DragEnd { .. }
            | Action::MenuPage { .. }
            | Action::Apprentice(
                ApprenticeCmd::Halt | ApprenticeCmd::DenySend | ApprenticeCmd::Toggle
            )
            | Action::ToggleIntercept
    )
}

#[cfg(test)]
mod dead_end_tests;
#[cfg(test)]
mod fix_tests;
#[cfg(test)]
pub(crate) mod headless_tests;
#[cfg(test)]
mod last_fix_tests;
#[cfg(test)]
mod late_anchor_tests;
#[cfg(test)]
mod mouse_tests;
#[cfg(test)]
mod playtest_tests;
#[cfg(test)]
mod tests;
