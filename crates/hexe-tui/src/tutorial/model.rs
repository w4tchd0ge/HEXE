//! The tutorial as data (Q6, `docs/ux/tour.md` §18): chapters of Look /
//! Press / Do steps, first-visit tours, live tips and practice tasks.
//!
//! Everything here is plain, serialisable data compiled into the binary
//! (`assets/tutorial/*.toml`). A step names its anchors (things rendering
//! already records, [`super::anchor`]), its words with `{action.id}`
//! placeholders ([`super::words`]), what completes it (an action id or one
//! of the fixed named checks of [`super::check`], never free code), what
//! else it allows, and the scripted actions of `[ Show me ]` and
//! `[ Take me back ]` ([`Script`]). Unknown keys are refused at every level
//! and every string is parsed into a closed type at load, so a typo fails
//! the build's tutorial test instead of a user's tutorial.

use serde::Deserialize;

use super::anchor::Anchor;
use super::check::CheckExpr;

/// The chapters, compiled in.
pub const CHAPTERS_TOML: &str = include_str!("../../assets/tutorial/chapters.toml");
/// The first-visit tours (their runtime surface is Q8).
pub const TOURS_TOML: &str = include_str!("../../assets/tutorial/tours.toml");
/// The live tips (their runtime surface is Q8).
pub const TIPS_TOML: &str = include_str!("../../assets/tutorial/tips.toml");
/// The practice tasks (their runtime surface is Q8).
pub const PRACTICE_TOML: &str = include_str!("../../assets/tutorial/practice.toml");

/// Most steps a chapter may hold (a hostile or broken data file stays
/// bounded; the shipped chapters have at most eight).
const MAX_STEPS: usize = 16;
/// Most chapters.
const MAX_CHAPTERS: usize = 16;

/// What kind of step this is (`tour.md` §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Read about the lit area; `tutorial.next` or `[ Next ]` completes it.
    Look,
    /// Press one key or click the lit thing: an action completes it.
    Press,
    /// A small task: a named check (or all of its parts) completes it.
    Do,
}

impl Kind {
    /// Lowercase name (snapshots, test messages).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Look => "look",
            Kind::Press => "press",
            Kind::Do => "do",
        }
    }
}

/// An action id a step waits for or allows: exact (`app.help`), or a
/// family (`bench.open.*`, `recast.history_select`, which also matches the
/// payload forms that share the id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionMatcher {
    /// The id, without a trailing `.*`.
    pub id: String,
    /// Matches every id starting with `id.` too.
    pub family: bool,
}

impl ActionMatcher {
    /// Parses `app.help` or `bench.open.*`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s.is_empty() || s.chars().any(char::is_whitespace) {
            return Err(format!("bad action id `{s}`"));
        }
        Ok(match s.strip_suffix(".*") {
            Some(id) => Self {
                id: id.to_owned(),
                family: true,
            },
            None => Self {
                id: s.to_owned(),
                family: false,
            },
        })
    }

    /// True if `action` is this one.
    pub fn matches(&self, action: &crate::action::Action) -> bool {
        let id = action.id();
        id == self.id
            || (self.family
                && id
                    .strip_prefix(self.id.as_str())
                    .is_some_and(|r| r.starts_with('.')))
    }

    /// An action of this id that can be bound or run (`None` for a family
    /// or a payload action such as `insertion.scan`).
    pub fn action(&self) -> Option<crate::action::Action> {
        (!self.family)
            .then(|| crate::action::Action::from_id(&self.id))
            .flatten()
    }
}

/// What completes a step (`tour.md` §6.2).
#[derive(Debug, Clone, PartialEq)]
pub enum Completes {
    /// `tutorial.next` or `[ Next ]` (Look steps).
    Next,
    /// The action (one of them) fires; with `then`, the check must hold
    /// afterwards (`A then C`).
    Action {
        /// The completing actions (`a | b` in the data).
        actions: Vec<ActionMatcher>,
        /// The state that must follow it.
        then: Option<CheckExpr>,
    },
    /// The named check holds (Do steps; with parts, every part).
    Check(CheckExpr),
}

/// One `✓`/`○` part of a Do step (storyboard B).
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The line shown after the mark (placeholders allowed).
    pub label: String,
    /// When it is done.
    pub check: CheckExpr,
}

/// One scripted move of `[ Show me ]` or `[ Take me back ]`: performed as
/// the user's own input (the gate does not stop it; scope and confirm
/// dialogs still do).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Script {
    /// Run a bindable action by id (`act app.help`).
    Act(String),
    /// Type text into the focused field, a character at a time
    /// (`type export`).
    Type(String),
    /// Select the Traffic row whose path starts with this
    /// (`select /api/v1/cart`).
    Select(String),
    /// Reveal the insertion points when they are hidden, then step through
    /// them until the one with this label is hot (`point param.value q`), at
    /// most 64 steps.
    Point(String),
    /// Run the open menu's row whose action has this id, optionally with
    /// this label text (`menu insertion.scan reflected`).
    Menu(String, Option<String>),
    /// Run the open quick menu's row whose action has this id
    /// (`quick lens.map`).
    Quick(String),
    /// In the focused request editor, select the first occurrence of the
    /// bytes before ` with ` and type the bytes after it over them, as one
    /// edit (`replace "qty":3 with "qty":-3`).
    Replace(String, String),
    /// Wait before the rest runs (`wait`): until a frame was laid out
    /// with the shown exchange's request loaded (an opened row's bytes
    /// arrive from the store), at most [`crate::tutorial::SHOW_GRACE`]
    /// (QA-2051: its insertion points are shown after it).
    Wait,
    /// Leave the screen as it is for [`crate::tutorial::SHOW_HOLD`] before
    /// the rest runs (`hold`): what a move showed is seen before the next
    /// one takes it away.
    Hold,
}

impl Script {
    /// True for a move that shows the open request's insertion points.
    pub fn shows_points(&self) -> bool {
        matches!(self, Script::Point(_))
            || matches!(self, Script::Act(id) if id == "insertion.toggle")
    }

    /// Parses `<verb> <argument>`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s == "wait" {
            return Ok(Script::Wait);
        }
        if s == "hold" {
            return Ok(Script::Hold);
        }
        let (verb, rest) = s.split_once(' ').unwrap_or((s, ""));
        let rest = rest.trim();
        let need = |what: &str| -> Result<String, String> {
            if rest.is_empty() {
                Err(format!("`{verb}` needs {what}"))
            } else {
                Ok(rest.to_owned())
            }
        };
        Ok(match verb {
            "act" => {
                let id = need("an action id")?;
                if crate::action::Action::from_id(&id).is_none() {
                    return Err(format!("`act {id}`: no such bindable action"));
                }
                Script::Act(id)
            }
            "type" => Script::Type(need("text")?),
            "select" => Script::Select(need("a path")?),
            "point" => Script::Point(need("a point label")?),
            "quick" => Script::Quick(need("an action id")?),
            "replace" => {
                let arg = need("`<bytes> with <bytes>`")?;
                match arg.split_once(" with ") {
                    Some((from, to)) if !from.is_empty() => {
                        Script::Replace(from.to_owned(), to.to_owned())
                    }
                    _ => return Err(format!("`replace {arg}`: `<bytes> with <bytes>`")),
                }
            }
            "menu" => {
                let arg = need("an action id")?;
                let (id, label) = match arg.split_once(' ') {
                    Some((id, l)) => (id.to_owned(), Some(l.trim().to_owned())),
                    None => (arg, None),
                };
                Script::Menu(id, label)
            }
            other => return Err(format!("unknown script verb `{other}`")),
        })
    }
}

/// One step of a chapter.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Look, Press or Do.
    pub kind: Kind,
    /// What is lit: the first that resolves in the frame wins (fallbacks
    /// for other widths and shells).
    pub anchors: Vec<Anchor>,
    /// A second lit thing (the status-line hint for the step's key).
    pub also: Option<Anchor>,
    /// What the callout must leave in sight besides what is lit (QA-2300):
    /// the rows the words tell the user to read (the filtered row, the
    /// request a Look describes). Never lit, never required to resolve.
    pub keep: Vec<Anchor>,
    /// At most two lines (placeholders allowed).
    pub words: String,
    /// The words under 70 columns and in the strip form (≤ 56 cells).
    pub short: Option<String>,
    /// The plainest instruction, shown after about ten seconds.
    pub plain: String,
    /// The `Not yet ·` line's instruction (the step's own key).
    pub nudge: String,
    /// The same while what the step lights is not on screen, for a step
    /// whose key does something else there (its points hidden, its list
    /// closed): the button that brings it back.
    pub nudge_lost: Option<String>,
    /// What completes it.
    pub completes: Completes,
    /// The `✓`/`○` parts of a Do step.
    pub parts: Vec<Part>,
    /// Other actions it allows (besides its own, moving, help and Esc).
    pub allowed: Vec<ActionMatcher>,
    /// Typing into the lit field is allowed (a Do step's filter, search).
    pub typing: bool,
    /// What `[ Show me ]` does. Empty for a Look: it has nothing to show,
    /// so its button is `[ Next ]` (P-DE-1).
    pub show_me: Vec<Script>,
    /// What `[ Show me ]` says it did (empty for a Look).
    pub show_me_says: String,
    /// How `[ Take me back ]` re-establishes the step's start.
    pub restore: Vec<Script>,
    /// The lead (1–3) this step finds when it completes.
    pub lead: Option<u8>,
    /// What runs when the step comes on screen (its start state: a view to
    /// show, a mode to set), before its baseline is taken.
    pub setup: Vec<Script>,
    /// The step from [`crate::shell::levels::TWO_COLUMNS`] cells (data
    /// only: another kind, anchor or words where the wide layout differs).
    pub wide: Option<Box<Step>>,
    /// The UI names this step shows first (`Space menu`): no earlier step
    /// may use them (`tour.md` §5.7, the words test).
    pub introduces: Vec<String>,
    /// A named check that holds when the user did the step but it went
    /// wrong (the cast came back `4xx`), and what the callout then says
    /// and how to retry (QA-2050): the step stays on.
    pub wrong: Option<(CheckExpr, String)>,
    /// The scan checks (by id) an `insertion.scan` may run during the step;
    /// any other is refused before it is sent (QA-2303). Empty: any.
    pub scan_checks: Vec<String>,
}

/// A chapter.
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    /// Stable id (progress file).
    pub id: String,
    /// Title (`Traffic`).
    pub title: String,
    /// Target minutes.
    pub minutes: u8,
    /// What it teaches, for the tutorial map.
    pub summary: String,
    /// The closing line (`Learned · …`), its own Look card.
    pub learned: String,
    /// What `[ Take me back ]` runs before step 1 when the chapter is
    /// started or replayed.
    pub restore: Vec<Script>,
    /// The chapter sends requests (a cast, a scan): it plays only in the
    /// example project, whose one scope is the loopback demo shop
    /// (`tour.md` §2 rule 2); anywhere else it is skipped. The loader
    /// refuses a sending action in a chapter not marked so.
    pub sends: bool,
    /// The steps.
    pub steps: Vec<Step>,
}

/// The whole tutorial.
#[derive(Debug, Clone, PartialEq)]
pub struct Tutorial {
    /// The status-line slot for the whole tutorial (`example project ·
    /// nothing leaves this machine` once Q7 makes it true).
    pub label: String,
    /// The mission line.
    pub mission: String,
    /// The flaw left for practice (the last card).
    pub left_for_you: String,
    /// The chapters, in order.
    pub chapters: Vec<Chapter>,
    /// The keys table of the last card: `(action id, what it does)`.
    pub last_keys: Vec<(String, String)>,
}

/// When a first-visit tour shows (`tour.md` §11): the lens or tool is on
/// screen **and has something in it** (a closed set the app recognises
/// from state, never from render).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TourWhen {
    /// Held is shown and a request is held.
    Held,
    /// The Map is shown and a host exists.
    Map,
    /// The Map is shown, a host exists and the Map tour was seen on an
    /// earlier visit (EG5 §10 item 8: the card's Facts, its own card).
    MapFacts,
    /// Findings is shown and a finding exists.
    Findings,
    /// Signals is shown (first visit).
    Signals,
    /// Jobs is shown (first visit).
    Jobs,
    /// The second item is pinned on the bench.
    Bench,
    /// Ritual is shown with a request in it.
    Ritual,
    /// Recast is shown with an item in it, and chapter 4 was not played.
    Recast,
    /// Transmuter is shown (first visit).
    Transmuter,
    /// Transmuter's recipe view is shown (first time, TX-T8).
    TransmuterRecipe,
    /// The Apprentice lens is shown (first start).
    Apprentice,
    /// Recast shows an attempt that left a `{{name}}` as typed
    /// (`variables.md` tutorial checklist).
    RecastWithheld,
    /// A plugin's tab is shown with its view in it (`plugin-views.md`
    /// tutorial checklist): the first time any plugin tab is.
    PluginTab,
    /// An insertion dropdown listed a check that takes parameters (its row
    /// ends in `…`, its params form follows; SC5, `scanner-params.md`
    /// tutorial checklist). Shown once the menu is closed (a tour never
    /// covers an overlay).
    ParamsCheckRow,
    /// The Scanner is shown with an out-of-band task listening or reopened
    /// late (SC3, `scanner-oast.md` tutorial checklist).
    ScanOast,
    /// The insertion reveal drew an Inside strip (SC7,
    /// `insertion-layered.md` tutorial checklist).
    InsertionInside,
    /// Target's typed Edit command dialog is open (playtest G2,
    /// `map.md` §26 tutorial checklist): the card lights its parts.
    EditCommand,
    /// Traffic › proxy's filter field opened (playtest E9,
    /// `proxy-history.md` tutorial checklist): the filter language.
    TrafficFilter,
    /// Settings › Proxy with a match-and-replace rule selected (MR,
    /// `settings.md` §19 tutorial checklist).
    MatchReplace,
}

/// One step of a first-visit tour: a Look line at an anchor.
#[derive(Debug, Clone, PartialEq)]
pub struct TourStep {
    /// What it lights (the first that resolves wins).
    pub anchors: Vec<Anchor>,
    /// One or two lines (placeholders allowed).
    pub words: String,
}

/// A first-visit tour (`tour.md` §11): one look-only card (QA-2304).
#[derive(Debug, Clone, PartialEq)]
pub struct Tour {
    /// Stable id (`held`, `map`): `tours_seen` in the progress file.
    pub id: String,
    /// The lens or tool's title (` Tour · <Lens> `).
    pub title: String,
    /// When it is shown.
    pub when: TourWhen,
    /// The tutorial chapter (by id) that already teaches this lens: a user
    /// who finished it is not shown the tour (QA-2304).
    pub covered_by: Option<String>,
    /// Its one card (a list of one, so the card is a [`TourStep`]).
    pub steps: Vec<TourStep>,
}

/// The moment a live tip waits for (`tour.md` §12.2): a closed set the app
/// detects from state changes at the `Action` and notice level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Moment {
    /// The first selection in a request.
    RequestSelection,
    /// A scan finished while the user was elsewhere.
    ScanDoneElsewhere,
    /// The first proxied request outside a scope that has a rule.
    OutOfScope,
    /// The rail hid because the window narrowed.
    RailHidden,
    /// A long line wrapped in a message editor.
    LineWraps,
    /// Intercept was switched on.
    InterceptOn,
    /// A curl command was pasted somewhere other than Recast.
    CurlPasted,
    /// Three keys in a row did nothing.
    DeadKeys,
    /// The Apprentice started its first task or wrote (or proposed) project
    /// memory (AP6, `apprentice.md` §16.2).
    ApprenticeThreadsOrMemory,
    /// The Map card showed a Next row marked `!` (intrusive) for the first
    /// time (U9, `map.md` tutorial checklist).
    IntrusiveNext,
    /// A hook raised its first flag this session (P0.5, `hooks.md`
    /// tutorial checklist).
    HookFlag,
    /// A cast left a `{{name}}` as typed for the first time this session
    /// (QA-2431, `variables.md` tutorial checklist).
    VarsWithheld,
    /// A plugin tab showed its error pane for the first time this session
    /// (`plugin-views.md` tutorial checklist).
    PluginError,
    /// A key a plugin suggested lost to one of hexe's or the user's for
    /// the first time this session (`plugin-views.md` tutorial checklist).
    PluginKeyLost,
    /// A host card with five or more requests and no tags opened (EG5b,
    /// `entity-graph.md` tutorial checklist).
    UntaggedHost,
    /// The Transmuter panels view reached three transforms for the first
    /// time (TX-T8, `transmuter-recipe.md` tutorial checklist).
    TransmuterChain,
    /// The recipe view shows an empty recipe over some input (TX-T17,
    /// `transmuter-recipe.md` tutorial checklist).
    TransmuterSuggest,
    /// A passive issue appeared while the Scanner was not on screen (SC2,
    /// `scanner-issues.md` tutorial checklist).
    PassiveIssueElsewhere,
    /// A pair issue's strip was opened for the first time (SC5,
    /// `scanner-params.md` tutorial checklist).
    PairIssueOpened,
    /// A finished out-of-band scan got a late Oracle reply while the
    /// Scanner was not on screen (SC3, `scanner-oast.md` tutorial checklist).
    LateHitElsewhere,
    /// The insertion reveal showed points inside an encoded value for the
    /// first time (SC7, `insertion-layered.md` tutorial checklist).
    LayeredReveal,
    /// Traffic › `proxy` showed its hide list hiding rows for the first
    /// time (playtest B8, QA-2903; `proxy-history.md` tutorial checklist).
    AssetsHidden,
    /// Traffic › proxy was filtered by words alone for the first time
    /// (playtest E9, `proxy-history.md` tutorial checklist).
    FilterPlainText,
    /// HEXE's browser moved the TUI for the first time (`hexe.go`; BX3,
    /// `hexglass.md` tutorial checklist).
    BrowserJump,
    /// Target's typed Edit command dialog opened (playtest G2, `map.md`
    /// §26 tutorial checklist).
    EditCommandOpened,
    /// A Traffic peek opened for the first time this session (playtest
    /// E3, `proxy-history.md` tutorial checklist).
    PeekOpened,
    /// Recast drew its request above its response for the first time this
    /// session (playtest E3, `recast.md` tutorial checklist).
    RecastStacked,
    /// A match-and-replace rule changed a proxied request, the first time
    /// this session (MR, `settings.md` §19 tutorial checklist).
    RuleRewrote,
    /// HEXE's browser started with user extensions loaded, the first time
    /// this session (BX-E, `browser.md` tutorial checklist).
    BrowserExtensions,
    /// The waiting line shows in a project opened again (`no-dashboard.md`
    /// tutorial checklist).
    WaitingLine,
    /// The first error or warning of the session was kept
    /// (`no-dashboard.md` tutorial checklist).
    MessageKept,
    /// Vim mode was switched on (`editor-vim.md` tutorial checklist).
    VimMode,
}

/// A live tip (`tour.md` §12).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tip {
    /// Stable id: counts and dismissals in the progress file.
    pub id: String,
    /// The moment that shows it.
    pub moment: Moment,
    /// The one line (placeholders allowed).
    pub text: String,
    /// The line under 70 columns.
    pub short: String,
    /// Most showings in total.
    #[serde(default = "three")]
    pub max_showings: u8,
}

fn three() -> u8 {
    3
}

/// A practice task (`tour.md` §15).
#[derive(Debug, Clone, PartialEq)]
pub struct Practice {
    /// Stable id: `practice_done` in the progress file.
    pub id: String,
    /// The task.
    pub task: String,
    /// The hint, never the answer.
    pub hint: String,
    /// Where the hint points (the first that resolves on the screen the
    /// task starts from wins; the tutorial test resolves each).
    pub anchors: Vec<Anchor>,
    /// When it is done.
    pub check: CheckExpr,
}

// ---- the TOML shape --------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTutorial {
    label: String,
    mission: String,
    left_for_you: String,
    #[serde(default)]
    last_keys: Vec<RawKey>,
    #[serde(rename = "chapter")]
    chapters: Vec<RawChapter>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKey {
    action: String,
    does: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChapter {
    id: String,
    title: String,
    minutes: u8,
    summary: String,
    learned: String,
    #[serde(default)]
    restore: Vec<String>,
    #[serde(default)]
    sends: bool,
    #[serde(rename = "step")]
    steps: Vec<RawStep>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    kind: Kind,
    anchors: Vec<String>,
    #[serde(default)]
    also: Option<String>,
    #[serde(default)]
    keep: Vec<String>,
    words: String,
    #[serde(default)]
    short: Option<String>,
    plain: String,
    nudge: String,
    #[serde(default)]
    nudge_lost: Option<String>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    then: Option<String>,
    #[serde(default)]
    check: Option<String>,
    #[serde(default)]
    parts: Vec<RawPart>,
    #[serde(default)]
    allowed: Vec<String>,
    #[serde(default)]
    typing: bool,
    #[serde(default)]
    show_me: Vec<String>,
    #[serde(default)]
    show_me_says: String,
    #[serde(default)]
    restore: Vec<String>,
    #[serde(default)]
    lead: Option<u8>,
    #[serde(default)]
    setup: Vec<String>,
    #[serde(default)]
    wide: Option<Box<RawStep>>,
    #[serde(default)]
    introduces: Vec<String>,
    #[serde(default)]
    wrong: Option<String>,
    #[serde(default)]
    wrong_says: Option<String>,
    #[serde(default)]
    scan_checks: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPart {
    label: String,
    check: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTours {
    #[serde(rename = "tour", default)]
    tours: Vec<RawTour>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTour {
    id: String,
    title: String,
    when: TourWhen,
    #[serde(default)]
    covered_by: Option<String>,
    #[serde(rename = "step")]
    steps: Vec<RawTourStep>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTourStep {
    anchors: Vec<String>,
    words: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTips {
    #[serde(rename = "tip", default)]
    tips: Vec<Tip>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPractices {
    #[serde(rename = "task", default)]
    tasks: Vec<RawPractice>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPractice {
    id: String,
    task: String,
    hint: String,
    anchors: Vec<String>,
    check: String,
}

/// Actions that send to a target (or let a held request go): a step that
/// names one, as its action, an allowed action or a script, must be in a
/// chapter marked `sends = true`, which plays only in the example project.
pub const SENDING: &[&str] = &[
    "recast.cast",
    "recast.cast_group",
    "recast.send",
    "insertion.scan",
    "insertion.quick_scan",
    "scanner.rerun",
    "scanner.rerun_edit",
    "jobs.rerun",
    "ritual.start",
    "proxy.forward",
    "proxy.forward_all",
    "proxy.forward_all_upto",
    "proxy.forward_kind",
    "proxy.forward_kind_upto",
    "proxy.forward_item",
    "apprentice.send_approve",
];

/// True if the action id (or family `id.*`) can send (see [`SENDING`]).
pub fn sends(id: &str) -> bool {
    let (base, family) = match id.strip_suffix(".*") {
        Some(b) => (b, true),
        None => (id, false),
    };
    SENDING.iter().any(|s| {
        *s == base
            || s.strip_prefix(base)
                .is_some_and(|r| family && r.starts_with('.'))
            || base.strip_prefix(s).is_some_and(|r| r.starts_with('.'))
    })
}

impl Script {
    /// The action id this script runs, if it runs one.
    pub fn action_id(&self) -> Option<&str> {
        match self {
            Script::Act(id) | Script::Menu(id, _) | Script::Quick(id) => Some(id),
            _ => None,
        }
    }
}

impl Step {
    /// True if the step names a sending action anywhere.
    pub fn names_sending(&self) -> bool {
        let matchers = self.allowed.iter().chain(match &self.completes {
            Completes::Action { actions, .. } => actions.as_slice(),
            _ => &[],
        });
        matchers
            .map(|m| {
                if m.family {
                    format!("{}.*", m.id)
                } else {
                    m.id.clone()
                }
            })
            .any(|id| sends(&id))
            || self
                .show_me
                .iter()
                .chain(&self.restore)
                .chain(&self.setup)
                .filter_map(Script::action_id)
                .any(sends)
            || self.wide.as_ref().is_some_and(|w| w.names_sending())
    }
}

fn scripts(list: &[String], at: &str) -> Result<Vec<Script>, String> {
    list.iter()
        .map(|s| Script::parse(s).map_err(|e| format!("{at}: {e}")))
        .collect()
}

impl RawStep {
    fn build(self, at: &str) -> Result<Step, String> {
        let err = |e: String| format!("{at}: {e}");
        if self.anchors.is_empty() {
            return Err(err("a step needs an anchor".into()));
        }
        if self.kind == Kind::Look && !self.show_me.is_empty() {
            return Err(err("a look has nothing to show: no `show_me`".into()));
        }
        let anchors = self
            .anchors
            .iter()
            .map(|a| Anchor::parse(a))
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let also = self
            .also
            .as_deref()
            .map(Anchor::parse)
            .transpose()
            .map_err(err)?;
        let keep = self
            .keep
            .iter()
            .map(|a| Anchor::parse(a))
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let then = self
            .then
            .as_deref()
            .map(CheckExpr::parse)
            .transpose()
            .map_err(err)?;
        let check = self
            .check
            .as_deref()
            .map(CheckExpr::parse)
            .transpose()
            .map_err(err)?;
        let action = self
            .action
            .as_deref()
            .map(|a| {
                a.split('|')
                    .map(ActionMatcher::parse)
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
            .map_err(err)?;
        let parts = self
            .parts
            .into_iter()
            .map(|p| {
                Ok(Part {
                    check: CheckExpr::parse(&p.check)?,
                    label: p.label,
                })
            })
            .collect::<Result<Vec<_>, String>>()
            .map_err(err)?;
        let completes = match (self.kind, action, check) {
            (Kind::Look, None, None) if then.is_none() => Completes::Next,
            (Kind::Press, Some(actions), None) => Completes::Action { actions, then },
            // A Press may wait for a state instead (`selection is moved`:
            // any of the moving actions, key or wheel or click).
            (Kind::Press, None, Some(c)) if then.is_none() => Completes::Check(c),
            (Kind::Do, None, Some(c)) if then.is_none() => Completes::Check(c),
            (Kind::Do, None, None) if !parts.is_empty() && then.is_none() => Completes::Check(
                CheckExpr::All(parts.iter().map(|p| p.check.clone()).collect()),
            ),
            (kind, ..) => {
                return Err(err(format!(
                    "a {} step needs {}",
                    kind.name(),
                    match kind {
                        Kind::Look => "no action and no check",
                        Kind::Press => "an `action` (with an optional `then`) or a `check`",
                        Kind::Do => "a `check` or `parts`",
                    }
                )))
            }
        };
        if self.lead.is_some_and(|l| !(1..=3).contains(&l)) {
            return Err(err("`lead` is 1, 2 or 3".into()));
        }
        let restore = scripts(&self.restore, at)?;
        let wide = match self.wide {
            Some(w) if w.wide.is_some() => {
                return Err(err("a `wide` step has no `wide` of its own".into()))
            }
            Some(w) => {
                let mut wide = w.build(&format!("{at} (wide)"))?;
                // The same place, unless it names another.
                if wide.restore.is_empty() {
                    wide.restore.clone_from(&restore);
                }
                Some(Box::new(wide))
            }
            None => None,
        };
        let setup = scripts(&self.setup, at)?;
        let wrong = match (self.wrong, self.wrong_says) {
            (Some(c), Some(says)) => Some((CheckExpr::parse(&c).map_err(err)?, says)),
            (None, None) => None,
            _ => return Err(err("`wrong` and `wrong_says` go together".into())),
        };
        Ok(Step {
            wrong,
            scan_checks: self.scan_checks,
            keep,
            setup,
            wide,
            kind: self.kind,
            anchors,
            also,
            words: self.words,
            short: self.short,
            plain: self.plain,
            nudge: self.nudge,
            nudge_lost: self.nudge_lost,
            completes,
            parts,
            allowed: self
                .allowed
                .iter()
                .map(|a| ActionMatcher::parse(a))
                .collect::<Result<_, _>>()
                .map_err(err)?,
            typing: self.typing,
            show_me: scripts(&self.show_me, at)?,
            show_me_says: self.show_me_says,
            restore,
            lead: self.lead,
            introduces: self.introduces,
        })
    }
}

/// Parses the chapters file.
pub fn parse_tutorial(text: &str) -> Result<Tutorial, String> {
    let raw: RawTutorial = toml::from_str(text).map_err(|e| e.to_string())?;
    if raw.chapters.is_empty() || raw.chapters.len() > MAX_CHAPTERS {
        return Err(format!("1 to {MAX_CHAPTERS} chapters"));
    }
    let mut chapters = Vec::new();
    for (ci, c) in raw.chapters.into_iter().enumerate() {
        if c.steps.is_empty() || c.steps.len() > MAX_STEPS {
            return Err(format!("chapter {}: 1 to {MAX_STEPS} steps", ci + 1));
        }
        if chapters.iter().any(|x: &Chapter| x.id == c.id) {
            return Err(format!("chapter {}: duplicate id `{}`", ci + 1, c.id));
        }
        let restore = scripts(&c.restore, &format!("chapter {}", ci + 1))?;
        let steps = c
            .steps
            .into_iter()
            .enumerate()
            .map(|(si, s)| s.build(&format!("chapter {} step {}", ci + 1, si + 1)))
            .collect::<Result<Vec<_>, _>>()?;
        let restore_sends = restore.iter().filter_map(Script::action_id).any(sends);
        if !c.sends && (restore_sends || steps.iter().any(Step::names_sending)) {
            return Err(format!(
                "chapter {}: names a sending action but is not `sends = true`",
                ci + 1
            ));
        }
        chapters.push(Chapter {
            id: c.id,
            title: c.title,
            minutes: c.minutes,
            summary: c.summary,
            learned: c.learned,
            restore,
            sends: c.sends,
            steps,
        });
    }
    Ok(Tutorial {
        label: raw.label,
        mission: raw.mission,
        left_for_you: raw.left_for_you,
        chapters,
        last_keys: raw
            .last_keys
            .into_iter()
            .map(|k| (k.action, k.does))
            .collect(),
    })
}

/// Parses anchors, refusing an empty list.
fn anchors(list: &[String], at: &str) -> Result<Vec<Anchor>, String> {
    if list.is_empty() {
        return Err(format!("{at}: needs an anchor"));
    }
    list.iter()
        .map(|a| Anchor::parse(a).map_err(|e| format!("{at}: {e}")))
        .collect()
}

/// Parses the tours file.
pub fn parse_tours(text: &str) -> Result<Vec<Tour>, String> {
    let raw: RawTours = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut out: Vec<Tour> = Vec::new();
    for t in raw.tours {
        // QA-2304: a tour is one card (its two or three facts in its
        // words), never a run of cards.
        if t.steps.len() != 1 {
            return Err(format!("tour `{}`: one card", t.id));
        }
        if out.iter().any(|o| o.id == t.id || o.when == t.when) {
            return Err(format!("tour `{}`: a duplicate id or moment", t.id));
        }
        let steps = t
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                Ok(TourStep {
                    anchors: anchors(&s.anchors, &format!("tour `{}` step {}", t.id, i + 1))?,
                    words: s.words.clone(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        out.push(Tour {
            id: t.id,
            title: t.title,
            when: t.when,
            covered_by: t.covered_by,
            steps,
        });
    }
    Ok(out)
}

/// Parses the tips file.
pub fn parse_tips(text: &str) -> Result<Vec<Tip>, String> {
    let raw: RawTips = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut seen = std::collections::HashSet::new();
    for t in &raw.tips {
        if !seen.insert(t.id.as_str()) || t.max_showings == 0 {
            return Err(format!("tip `{}`: a duplicate id or no showings", t.id));
        }
    }
    Ok(raw.tips)
}

/// Parses the practice file.
pub fn parse_practice(text: &str) -> Result<Vec<Practice>, String> {
    let raw: RawPractices = toml::from_str(text).map_err(|e| e.to_string())?;
    raw.tasks
        .into_iter()
        .map(|t| {
            Ok(Practice {
                check: CheckExpr::parse(&t.check).map_err(|e| format!("task `{}`: {e}", t.id))?,
                anchors: anchors(&t.anchors, &format!("task `{}`", t.id))?,
                id: t.id,
                task: t.task,
                hint: t.hint,
            })
        })
        .collect()
}

/// The compiled-in tours, parsed once (empty only if the shipped data is
/// broken, which the tutorial test catches).
pub fn tours() -> &'static [Tour] {
    static T: std::sync::OnceLock<Vec<Tour>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        parse_tours(TOURS_TOML).unwrap_or_else(|e| {
            tracing::error!("tutorial tours: {e}");
            Vec::new()
        })
    })
}

/// The compiled-in live tips.
pub fn tips() -> &'static [Tip] {
    static T: std::sync::OnceLock<Vec<Tip>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        parse_tips(TIPS_TOML).unwrap_or_else(|e| {
            tracing::error!("tutorial tips: {e}");
            Vec::new()
        })
    })
}

/// The compiled-in practice tasks.
pub fn practice() -> &'static [Practice] {
    static T: std::sync::OnceLock<Vec<Practice>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        parse_practice(PRACTICE_TOML).unwrap_or_else(|e| {
            tracing::error!("tutorial practice: {e}");
            Vec::new()
        })
    })
}

/// The compiled-in tutorial, parsed once. `None` only if the shipped data
/// is broken, which the tutorial test catches before a release.
pub fn builtin() -> Option<&'static Tutorial> {
    static T: std::sync::OnceLock<Option<Tutorial>> = std::sync::OnceLock::new();
    T.get_or_init(|| match parse_tutorial(CHAPTERS_TOML) {
        Ok(t) => Some(t),
        Err(e) => {
            tracing::error!("tutorial data: {e}");
            None
        }
    })
    .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tab::TabId;

    #[test]
    fn the_shipped_data_parses() {
        let t = parse_tutorial(CHAPTERS_TOML).unwrap_or_else(|e| panic!("{e}"));
        // Seven chapters and the Map's (U9).
        assert_eq!(t.chapters.len(), 8);
        let tours = parse_tours(TOURS_TOML).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            tours.len(),
            20,
            "one tour per lens or tool of the brief, the withheld variable's, the \
             plugin tab's (TV4), the Map card's Facts (EG5), the Transmuter \
             recipe view's (TX-T8), the params check row's (SC5), the out-of-band scan's (SC3 `scan-oast`), \
             the Inside strip's (SC7 `insertion-inside`), the filter field's (PT-E9.1) \
             the typed Edit command's (G2) and match and replace's (MR)"
        );
        let tips = parse_tips(TIPS_TOML).unwrap_or_else(|e| panic!("{e}"));
        // QA-2609.3: no count trivia. Every moment of the closed set has
        // exactly one tip (the exhaustive match below stops a new moment
        // compiling until it is listed here), and ids are unique.
        use std::collections::HashSet;
        fn listed(m: Moment) -> bool {
            use Moment::*;
            match m {
                RequestSelection
                | ScanDoneElsewhere
                | OutOfScope
                | RailHidden
                | LineWraps
                | InterceptOn
                | CurlPasted
                | DeadKeys
                | ApprenticeThreadsOrMemory
                | IntrusiveNext
                | HookFlag
                | VarsWithheld
                | PluginError
                | PluginKeyLost
                | UntaggedHost
                | TransmuterChain
                | TransmuterSuggest
                | PassiveIssueElsewhere
                | PairIssueOpened
                | LateHitElsewhere
                | LayeredReveal
                | AssetsHidden
                | FilterPlainText
                | BrowserJump
                | EditCommandOpened
                | PeekOpened
                | RecastStacked
                | RuleRewrote
                | BrowserExtensions
                | WaitingLine
                | MessageKept
                | VimMode => true,
            }
        }
        let every_moment = {
            use Moment::*;
            [
                RequestSelection,
                ScanDoneElsewhere,
                OutOfScope,
                RailHidden,
                LineWraps,
                InterceptOn,
                CurlPasted,
                DeadKeys,
                ApprenticeThreadsOrMemory,
                IntrusiveNext,
                HookFlag,
                VarsWithheld,
                PluginError,
                PluginKeyLost,
                UntaggedHost,
                TransmuterChain,
                TransmuterSuggest,
                PassiveIssueElsewhere,
                PairIssueOpened,
                LateHitElsewhere,
                LayeredReveal,
                AssetsHidden,
                FilterPlainText,
                BrowserJump,
                EditCommandOpened,
                PeekOpened,
                RecastStacked,
                RuleRewrote,
                BrowserExtensions,
                WaitingLine,
                MessageKept,
                VimMode,
            ]
        };
        assert!(every_moment.iter().all(|m| listed(*m)));
        for m in every_moment {
            let n = tips.iter().filter(|t| t.moment == m).count();
            assert_eq!(
                n, 1,
                "moment {m:?} has {n} tips; every moment has exactly one"
            );
        }
        assert_eq!(tips.len(), every_moment.len(), "a tip for no moment");
        assert_eq!(
            tips.iter()
                .map(|t| t.id.as_str())
                .collect::<HashSet<_>>()
                .len(),
            tips.len(),
            "tip ids are not unique"
        );
        let practice = parse_practice(PRACTICE_TOML).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            practice
                .iter()
                .map(|p| p.id.as_str())
                .collect::<HashSet<_>>()
                .len(),
            practice.len(),
            "practice ids are not unique"
        );
        for p in &practice {
            assert!(
                !p.task.trim().is_empty() && !p.hint.trim().is_empty() && !p.anchors.is_empty(),
                "practice `{}` lacks a task, hint or anchor",
                p.id
            );
        }
        // The tasks earlier items promised are all still there.
        for id in [
            "redirect",
            "account",
            "group",
            "recipe",
            "decode",
            "unseen",
            "variable",
            "tag-host",
            "tag-request",
            "recipe-dark",
            "passive-issue",
        ] {
            assert!(
                practice.iter().any(|p| p.id == id),
                "practice task `{id}` is missing"
            );
        }
        assert_eq!(tours.len(), self::tours().len());
        assert_eq!(tips.len(), self::tips().len());
        assert_eq!(practice.len(), self::practice().len());
        assert!(parse_tips("[[tip]]\nid=\"a\"\nmoment=\"nope\"\ntext=\"t\"\nshort=\"s\"").is_err());
        let one = "[[tour]]\nid=\"a\"\ntitle=\"A\"\nwhen=\"map\"\n[[tour.step]]\nanchors=[\"region:list\"]\nwords=\"w\"";
        assert!(parse_tours(one).is_ok(), "one card");
        let two = format!("{one}\n[[tour.step]]\nanchors=[\"region:list\"]\nwords=\"w\"");
        assert!(parse_tours(&two).is_err(), "QA-2304: never two cards");
    }

    #[test]
    fn unknown_keys_and_bad_strings_are_refused() {
        let base = r#"label = "x"
mission = "m"
left_for_you = "l"
[[chapter]]
id = "a"
title = "A"
minutes = 1
summary = "s"
learned = "Learned"
[[chapter.step]]
kind = "look"
anchors = ["region:list"]
words = "w"
plain = "p"
nudge = "n"
"#;
        assert!(parse_tutorial(base).is_ok());
        let look_that_shows = base.replace(
            "nudge = \"n\"",
            "nudge = \"n\"\nshow_me = [\"act app.help\"]",
        );
        assert!(parse_tutorial(&look_that_shows).is_err_and(|e| e.contains("nothing to show")));
        let typo = base.replace("nudge = \"n\"", "nudge = \"n\"\nnudj = 1");
        assert!(parse_tutorial(&typo).is_err());
        let bad_anchor = base.replace("region:list", "pixel:3,4");
        assert!(parse_tutorial(&bad_anchor).is_err());
        let look_with_action =
            base.replace("nudge = \"n\"", "nudge = \"n\"\naction = \"app.help\"");
        assert!(parse_tutorial(&look_with_action).is_err());
        let bad_script = base.replace("nudge = \"n\"", "nudge = \"n\"\nshow_me = [\"rm -rf\"]");
        assert!(parse_tutorial(&bad_script).is_err());
        let bad_act = base.replace(
            "nudge = \"n\"",
            "nudge = \"n\"\nshow_me = [\"act no.such\"]",
        );
        assert!(parse_tutorial(&bad_act).is_err());
        // A sending action outside a `sends = true` chapter is refused.
        let cast = base.replace(
            "kind = \"look\"",
            "kind = \"press\"\naction = \"recast.cast\"",
        );
        assert!(parse_tutorial(&cast).is_err_and(|e| e.contains("sends")));
        let marked = cast.replace(
            "learned = \"Learned\"",
            "learned = \"Learned\"\nsends = true",
        );
        assert!(parse_tutorial(&marked).is_ok());
        let show = base.replace(
            "nudge = \"n\"",
            "nudge = \"n\"\nshow_me = [\"menu insertion.scan reflected\"]",
        );
        assert!(parse_tutorial(&show).is_err());
    }

    /// P-DE-1: a step the user does can be shown, and says what it did.
    #[test]
    fn every_step_to_do_has_something_to_show() {
        let t = builtin().unwrap_or_else(|| panic!("data"));
        for s in t.chapters.iter().flat_map(|c| &c.steps) {
            for s in std::iter::once(s).chain(s.wide.as_deref()) {
                let look = s.kind == Kind::Look;
                assert_eq!(s.show_me.is_empty(), look, "{}", s.words);
                assert_eq!(s.show_me_says.is_empty(), look, "{}", s.words);
            }
        }
    }

    #[test]
    fn only_the_two_sending_chapters_send() {
        let t = builtin().unwrap_or_else(|| panic!("data"));
        let sending: Vec<&str> = t
            .chapters
            .iter()
            .filter(|c| c.sends)
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(sending, ["recast", "scan"]);
        assert!(!sends("bench.open.*") && sends("recast.cast") && sends("proxy.forward.*"));
    }

    #[test]
    fn action_matchers_match_families() {
        use crate::action::Action;
        let m = ActionMatcher::parse("recast.history_select").unwrap_or_else(|e| panic!("{e}"));
        assert!(m.matches(&Action::RecastHistorySelect(Some(0))));
        let f = ActionMatcher::parse("tab.select.*").unwrap_or_else(|e| panic!("{e}"));
        assert!(f.matches(&Action::SelectTab(TabId(2))));
        assert!(!f.matches(&Action::Help));
        assert!(ActionMatcher::parse("two words").is_err());
    }
}
