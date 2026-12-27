//! The Signals view (`docs/ux/signals.md`): what the user planted (Oracle
//! payloads and canaries, "tokens" here) and what came back, in one place.
//!
//! ```text
//!  ← Places                     │─ Planted · #212 · Recast ──│─ Came back · 203.0.113.7 ─
//!  / filter                     │ POST /api/import HTTP/1.1  │ GET / HTTP/1.1
//!  1 hit · 2 waiting            │ Host: shop.test            │ Host: ssrf1.c8k….oast.fun
//!                               │                            │
//!  Hits                         │ {"url":"http://ssrf1.…"}   │
//! ▸HTTP DNS  203.0.113.7  22:23 │                            │
//!    ssrf1 · POST /api/import   │                            │
//!  Waiting                      │                            │
//!    admin-id · GET /search  9m │        Show in Traffic  Send to Recast  Create finding
//! ```
//!
//! - **The list** ([`page`]) is the view's page on the left bar; without a
//!   bar (narrow terminals, `← Places`) it stands above the panes, one row
//!   a token.
//! - **Planted** is the request that carried the token, **Came back** what
//!   returned: an Oracle callback, a response with the canary, a sighting in
//!   HEXE's browser. Side by side, stacked, or one at a time.
//!
//! # Engine
//!
//! The view draws a [`Snapshot`] the engine joins off the UI thread
//! ([`EngineHandle::signals`](crate::engine::EngineHandle::signals)): one
//! request at a time, asked again when a notice or the revision says it is
//! out of date, at most every [`REFRESH`]. A pane's bytes load by
//! themselves ([`shown`]).
//!
//! # Hostile content
//!
//! Everything a callback, a response or a page reported is the target's
//! text: cleaned before it reaches a cell, marked untrusted in the tree,
//! never in a toast or a log. Paths are shown without their query values
//! (the engine hands them out that way).
//!
//! Nothing here sends traffic (rule 9).

pub mod actions;
mod commands;
pub(crate) mod page;
mod render;
mod response;
mod shown;
mod text;
mod tree;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hexe_core::canary::pairing::PairReport;
use hexe_core::canary::sightings::Sighting;
use hexe_core::canary::CanaryId;
use hexe_core::findings::Side;
use hexe_core::history::{HistoryId, ToolSource};
use hexe_core::oast::responses::ResponsesView;
use hexe_core::oast::{InteractionKind, OastSeq, PayloadId};
use hexe_core::signals::{Card, CardKey, Return, Snapshot, Token, Via};
use hexe_core::tree::SortDir;
use ratatui::layout::Rect;
use ratatui::Frame;

use self::commands::{Ask, Field};
use self::page::Page;
use self::shown::{Shown, Subject};
use super::oracle::{Oracle, OracleApi, Setup};
use super::{
    AppRequest, FocusedEditor, Handled, Hint, PaneSet, PaneSpec, RenderCx, Split, ToolCx, ToolId,
    ToolView,
};
use crate::action::{Action, CanaryCmd, MouseAt, OastCmd};
use crate::config::EditorContext;
use crate::dialog::{DialogId, Questions};
use crate::editor::Editor;
use crate::engine::{EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::menu::{Menu, MenuTarget};
use crate::tools::canary::actions::HitCol;
use crate::tools::oracle::actions::Col;
use crate::tools::tab::TabId;
use crate::tools::ToastLevel;
use crate::ui::roles::message::Pane;
use crate::ui::roles::table::SortState;

/// The request that carried the token.
pub const PLANTED: usize = 0;
/// What came back.
pub const BACK: usize = 1;
/// The list: not one of the split's panes, its number for clicks and the
/// wheel.
pub const PAGE: usize = 2;

/// Layout notes: the list's rows above the panes.
const SLOT_LIST: usize = 0;
/// The list's rows on the left bar.
const SLOT_RAIL: usize = 1;
/// The Planted editor.
const SLOT_PLANTED: usize = 2;
/// The Came back editor.
const SLOT_BACK: usize = 3;
/// One message at a time was drawn.
const SLOT_ONE: usize = 4;
/// Layout slot of the response form's headers editor.
const SLOT_FORM_HEADERS: usize = 5;
/// Layout slot of the response form's body editor.
const SLOT_FORM_BODY: usize = 6;

/// Pane number of the response form's headers editor (for hit-testing and
/// focus; not a [`PaneSet`] pane).
const FORM_HEADERS_PANE: usize = 3;
/// Pane number of the response form's body editor.
const FORM_BODY_PANE: usize = 4;

/// How often the shown view looks for changes no notice tells of, at most.
const REFRESH: Duration = Duration::from_millis(500);
/// And at least, however long a snapshot takes in a big project.
const REFRESH_MAX: Duration = Duration::from_secs(15);
/// The wait between two snapshots, in times of what the last one took: they
/// read the store that the poller and the recorder write to.
const REFRESH_COST: u32 = 10;
/// How long after a snapshot that could not be read the next is asked for.
const RETRY: Duration = Duration::from_secs(3);
/// How often a shown sighting's Oracle pairing is read again.
const PAIRING_EVERY: Duration = Duration::from_secs(5);

/// The source filters `canary.hits.source` cycles through; one past the
/// last is HEXE's browser.
const SOURCES: &[Option<ToolSource>] = &[
    None,
    Some(ToolSource::Proxy),
    Some(ToolSource::Recast),
    Some(ToolSource::Ritual),
    Some(ToolSource::Scanner),
    Some(ToolSource::Apprentice),
];

const LIST_HINTS: &[Hint] = &[
    Hint::new(Action::Canary(CanaryCmd::New), "canary"),
    Hint::new(Action::Oast(OastCmd::CopyPayload), "payload"),
    super::HINT_FILTER,
    Hint::new(Action::Canary(CanaryCmd::Copy), "copy again"),
    super::HINT_TO_RECAST,
];
const EMPTY_HINTS: &[Hint] = &[
    Hint::new(Action::Canary(CanaryCmd::New), "canary"),
    Hint::new(Action::Oast(OastCmd::CopyPayload), "payload"),
];
const FILTERED_HINTS: &[Hint] = &[
    Hint::new(Action::Oast(OastCmd::FilterClear), "clear filter"),
    Hint::new(Action::Canary(CanaryCmd::New), "canary"),
    super::HINT_TO_RECAST,
];
const PANE_HINTS: &[Hint] = &[
    super::HINT_TO_RECAST,
    Hint::with_key(
        Action::Canary(CanaryCmd::ViewNext),
        "response",
        "ctrl+shift+.",
    ),
];
const RENDERING_HINTS: &[Hint] = &[
    Hint::with_key(
        Action::Canary(CanaryCmd::ViewPrev),
        "request",
        "ctrl+shift+,",
    ),
    crate::render_view::HINT_SHOW_RAW,
    crate::render_view::HINT_CYCLE,
];
const FIELD_HINTS: &[Hint] = &[
    super::hint_field_enter("confirm"),
    Hint::new(Action::Cancel, "cancel"),
];
const FILTER_HINTS: &[Hint] = &[
    super::hint_field_enter("list"),
    Hint::new(Action::Cancel, "clear"),
];

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Planted",
        context: Context::Editor,
        empty: &["Nothing planted yet"],
        hints: PANE_HINTS,
    },
    PaneSpec {
        title: "Came back",
        context: Context::Editor,
        empty: &["Nothing came back yet"],
        hints: PANE_HINTS,
    },
];

/// The list's keymap contexts, innermost first: a row is a canary or a
/// payload, a hit or not, so the keys of all of them work on it (the first
/// that binds a key wins).
pub(crate) const LIST_CHAIN: [Context; 8] = [
    Context::List,
    Context::CanaryList,
    Context::CanaryForms,
    Context::CanaryHits,
    Context::Canary,
    Context::Interactions,
    Context::Payloads,
    Context::Oracle,
];

/// A token of the snapshot, as the list names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    /// `Snapshot::hits[i]`.
    Hit(usize),
    /// `Snapshot::waiting[i]`.
    Wait(usize),
}

/// A hit another place leads to ([`AppRequest::ShowOastHit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Goal {
    /// The hit.
    seq: OastSeq,
    /// The newest one the user has seen: those after it are new.
    after: i64,
    /// A snapshot from before the question is still on its way.
    older: bool,
}

/// What names one return across snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ReturnKey {
    Callback(OastSeq),
    Traffic(HistoryId, usize, usize),
    Dom(u64),
}

impl ReturnKey {
    fn of(r: &Return) -> Self {
        match &r.via {
            Via::Callback { seq, .. } => Self::Callback(*seq),
            Via::Traffic {
                exchange,
                form_index,
                span,
                ..
            } => Self::Traffic(exchange.entry, span.start, *form_index),
            Via::Dom { n, .. } => Self::Dom(*n),
        }
    }
}

/// What the list leaves out.
#[derive(Debug, Clone, Default)]
struct Filter {
    /// Only tokens called over one of these (empty: every token).
    kinds: Vec<InteractionKind>,
    /// Only this token.
    only: Option<Token>,
}

/// The Signals view.
pub struct Signals {
    /// The Oracle client's side: health, copying payloads, its dialogs.
    pub oracle: Oracle,
    panes: PaneSet,
    /// What the list shows.
    snap: Arc<Snapshot>,
    /// A snapshot has arrived.
    loaded: bool,
    /// Why the last one could not be read.
    error: Option<String>,
    request: Option<RequestId>,
    /// The payload the last snapshot was asked to show.
    asked_for: Option<PayloadId>,
    stale: bool,
    revision: Option<(u64, usize)>,
    next: Option<Instant>,
    /// When the snapshot on its way was asked for, and how long the last took.
    asked_at: Option<Instant>,
    cost: Duration,
    /// The view is on screen.
    on_screen: bool,
    page: Page,
    filter: Filter,
    /// The rows after the filters: hits, then waiting.
    rows: Vec<Row>,
    sel: Option<CardKey>,
    /// The user chose the selection: a new hit does not move it.
    moved: bool,
    /// A token just made, and how many more snapshots may come without it
    /// (one may have been on its way).
    wish: Option<(CardKey, u8)>,
    /// A payload whose card the snapshots hold though the list may leave it
    /// out (a scan's payload, a card beyond the cap): one of its hits was
    /// asked for.
    guest: Option<PayloadId>,
    /// The hit asked for, until a snapshot has it or the user chooses.
    goal: Option<Goal>,
    /// How many new hits the filter hides, the one asked for among them:
    /// still to be said.
    hidden_new: usize,
    /// The return shown; `None` follows the newest.
    ret: Option<ReturnKey>,
    /// The newest return when [`Self::ret`] was fixed: later ones are said to
    /// be new, not shown.
    newest_read: Option<ReturnKey>,
    plant: Option<HistoryId>,
    /// `plant` was fixed because it was being read, not stepped to.
    plant_held: bool,
    /// Source filter of a canary's returns (index into [`SOURCES`]).
    source: usize,
    /// Match forms hidden from a canary's returns.
    forms_hidden: HashSet<usize>,
    /// Order of the tokens (`None`: the newest first).
    order: Option<SortState<Col>>,
    /// Order of the returns (`None`: as they came).
    sort: Option<SortState<HitCol>>,
    planted: Shown,
    back: Shown,
    /// Raw | Render of a response that came back (R2).
    render: crate::render_view::RenderPane,
    /// The sighting shown, whole.
    sighting: Option<Sighting>,
    pairing: Option<(CanaryId, Result<PairReport, String>)>,
    pairing_request: Option<RequestId>,
    pairing_at: Option<Instant>,
    field: Option<Field>,
    asked: Questions<Ask>,
    /// One message at a time was drawn in the last frame.
    one: bool,
    /// Canary matches counted as seen, and those that came since.
    hits_seen: usize,
    hits_now: usize,
    dom_unseen: usize,
    /// A fixed "now" for ages (tests); `None` reads the clock.
    clock: Option<SystemTime>,
    /// What each link answers, as the engine last reported (K10): the list
    /// marks and the open form's state line read from it.
    responses: Arc<ResponsesView>,
    /// The open "Edit Oracle's Response" form, if any.
    response: Option<response::Form>,
    /// Payloads whose response the user saved this session, and whether a
    /// finished result has been toasted (for when the form is closed).
    saved_session: HashMap<PayloadId, bool>,
}

impl std::fmt::Debug for Signals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signals")
            .field("hits", &self.snap.hits.len())
            .field("waiting", &self.snap.waiting.len())
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

impl Default for Signals {
    fn default() -> Self {
        Self::with_setup(Setup::default())
    }
}

impl Signals {
    /// The view for the Oracle client `setup` describes.
    pub fn with_setup(setup: Setup) -> Self {
        let mut panes = PaneSet::new(PANES, Split::Cols(&[50, 50]));
        panes.show(BACK);
        Self {
            oracle: Oracle::with_setup(setup),
            panes,
            snap: Arc::default(),
            asked_for: None,
            wish: None,
            guest: None,
            goal: None,
            hidden_new: 0,
            newest_read: None,
            plant_held: false,
            loaded: false,
            error: None,
            request: None,
            stale: true,
            revision: None,
            next: None,
            asked_at: None,
            cost: Duration::ZERO,
            on_screen: false,
            page: Page::default(),
            filter: Filter::default(),
            rows: Vec::new(),
            sel: None,
            moved: false,
            ret: None,
            plant: None,
            source: 0,
            forms_hidden: HashSet::new(),
            order: None,
            sort: None,
            planted: Shown::default(),
            back: Shown::default(),
            render: crate::render_view::RenderPane::default(),
            sighting: None,
            pairing: None,
            pairing_request: None,
            pairing_at: None,
            field: None,
            asked: Questions::default(),
            one: false,
            hits_seen: 0,
            hits_now: 0,
            dom_unseen: 0,
            clock: None,
            responses: Arc::default(),
            response: None,
            saved_session: HashMap::new(),
        }
    }

    fn now(&self) -> SystemTime {
        self.clock.unwrap_or_else(SystemTime::now)
    }

    /// Nothing was planted and nothing came back.
    fn is_empty(&self) -> bool {
        self.snap.hits.is_empty() && self.snap.waiting.is_empty() && self.snap.attacks.is_empty()
    }

    /// Some filter hides rows of the list.
    fn filtering(&self) -> bool {
        !self.filter.kinds.is_empty()
            || self.filter.only.is_some()
            || !self.page.filter.text().is_empty()
    }

    /// The keys are in the list (or its filter).
    fn on_page(&self) -> bool {
        self.page.focused || self.is_empty()
    }

    // ---- the snapshot -----------------------------------------------------

    /// Asks for a fresh snapshot, unless one is on its way.
    fn ask(&mut self, cx: &ToolCx) {
        self.stale = true;
        if self.request.is_some() {
            return;
        }
        if let Some(engine) = cx.engine() {
            self.revision = Some(engine.signals_revision());
            self.asked_for = self.wanted();
            self.request = Some(engine.signals(self.asked_for.clone()));
            self.asked_at = Some(cx.now());
            self.stale = false;
        }
    }

    /// The payload shown alone or whose hit was asked for, which a snapshot
    /// must hold.
    fn wanted(&self) -> Option<PayloadId> {
        let only = self.filter.only.as_ref().and_then(payload_of);
        only.or(self.guest.as_ref()).cloned()
    }

    /// Fixes what is being read, so that what arrives does not replace it.
    fn hold(&mut self) {
        let shown = self.shown_return().map(ReturnKey::of);
        if self.ret.is_none() && shown.is_some() {
            self.ret = shown;
            self.newest_read = self.newest_return();
        }
        // Without a return the newest request is shown; with one, the request
        // it leads to, which later links may change.
        if self.plant.is_none() && (self.ret.is_none() || self.reading_request()) {
            let shown = self.selected_plant();
            self.plant = shown.and_then(|i| Some(self.card()?.plants.get(i)?.entry));
            self.plant_held = self.plant.is_some();
        }
    }

    /// The Planted pane has the keys.
    fn reading_request(&self) -> bool {
        !self.on_page() && self.panes.focus() == PLANTED
    }

    /// The wait before the next look for changes.
    fn refresh(&self) -> Duration {
        self.cost
            .saturating_mul(REFRESH_COST)
            .clamp(REFRESH, REFRESH_MAX)
    }

    fn newest_return(&self) -> Option<ReturnKey> {
        self.card()?.returns.last().map(ReturnKey::of)
    }

    /// Returns that came since the one shown was fixed.
    fn newer_returns(&self) -> usize {
        let (Some(key), Some(card)) = (&self.newest_read, self.card()) else {
            return 0;
        };
        let at = card.returns.iter().rposition(|r| ReturnKey::of(r) == *key);
        at.map_or(0, |at| card.returns.len() - 1 - at)
    }

    /// Takes a snapshot, keeping the selection and what is read in it.
    fn take(&mut self, snap: impl Into<Arc<Snapshot>>, cx: &ToolCx) {
        let snap: Arc<Snapshot> = snap.into();
        let newest = snap.hits.first().map(|c| (c.key.clone(), c.latest()));
        let was = self.snap.hits.first().map(|c| (c.key.clone(), c.latest()));
        // A new hit is shown while nobody is reading or choosing.
        let idle = !self.moved
            && self.page.focused
            && !self.page.typing
            && self.field.is_none()
            && !self.filtering();
        if !idle {
            self.hold();
        }
        self.snap = snap;
        self.loaded = true;
        self.error = None;
        if let Some((key, left)) = self.wish.take() {
            let mut here = self.snap.waiting.iter().chain(&self.snap.hits);
            if here.any(|c| c.key == key) {
                self.select_key(key);
            } else if left > 0 {
                self.wish = Some((key, left - 1));
            }
        }
        self.rebuild();
        if self.plant_held && self.shown_return().is_some() && !self.reading_request() {
            // What planted it is told by the return now. While the request
            // is being read it stays, and the title says so.
            self.plant = None;
            self.plant_held = false;
        }
        if idle && newest != was {
            if let Some((key, _)) = newest {
                if self.sel.as_ref() != Some(&key) {
                    self.select_key(key);
                }
                self.ret = None;
            }
        }
        self.land(true);
        self.sync(cx);
    }

    /// The rows after the filters, and a selection that is one of them.
    fn rebuild(&mut self) {
        let needle = self.page.filter.text().trim().to_lowercase();
        let keep = |c: &Card| {
            self.filter.only.as_ref().is_none_or(|t| *t == c.key.token)
                && (self.filter.kinds.is_empty()
                    || self.filter.kinds.iter().any(|k| {
                        0 < match k {
                            InteractionKind::Dns => c.counts.dns,
                            InteractionKind::Http => c.counts.http,
                            InteractionKind::Smtp => c.counts.smtp,
                        }
                    }))
                && (needle.is_empty() || text::matches(c, &needle))
        };
        let hits = self.snap.hits.iter().enumerate();
        let waits = self.snap.waiting.iter().enumerate();
        let mut rows: Vec<Row> = hits
            .filter(|(_, c)| keep(c))
            .map(|(i, _)| Row::Hit(i))
            .collect();
        rows.extend(waits.filter(|(_, c)| keep(c)).map(|(i, _)| Row::Wait(i)));
        if let Some(order) = self.order {
            // Hits stay above what is waiting.
            let key = |r: &Row| {
                let key = self.card_of(*r).map(|c| card_key(c, order.column));
                key.unwrap_or_default()
            };
            let hits = rows.iter().filter(|r| matches!(r, Row::Hit(_))).count();
            let (hit, wait) = rows.split_at_mut(hits);
            for part in [hit, wait] {
                part.sort_by_cached_key(key);
                if order.dir == SortDir::Desc {
                    part.reverse();
                }
            }
        }
        self.rows = rows;
        if self.selected_row().is_none() {
            // The token came back (its waiting row is gone), or its burst
            // left the list: the card with the return being read, its newest
            // card, else the first row.
            let token = self.sel.as_ref().map(|k| k.token.clone());
            let held = self.ret.as_ref().and_then(|key| {
                let mut cards = self.rows.iter().filter_map(|r| self.card_of(*r));
                cards.find(|c| {
                    Some(&c.key.token) == token.as_ref()
                        && c.returns.iter().any(|r| ReturnKey::of(r) == *key)
                })
            });
            if let Some(key) = held.map(|c| c.key.clone()) {
                // The same burst under another key: nothing else changes.
                self.sel = Some(key);
            }
        }
        if self.selected_row().is_none() {
            let token = self.sel.as_ref().map(|k| k.token.clone());
            let next = self
                .rows
                .iter()
                .filter_map(|r| self.card_of(*r))
                .find(|c| Some(&c.key.token) == token.as_ref())
                .or_else(|| self.rows.first().and_then(|r| self.card_of(*r)))
                .map(|c| c.key.clone());
            match next {
                Some(key) => self.select_key(key),
                None => self.sel = None,
            }
        }
        let n = self.returns().len();
        if n == 0 || self.selected_return().is_none() {
            self.ret = None;
            self.newest_read = None;
        }
        self.follow();
    }

    /// The selected token has returns, and its filters hide them all.
    fn filter_hides_returns(&self) -> bool {
        self.card().is_some_and(|c| !c.returns.is_empty()) && self.returns().is_empty()
    }

    fn card_of(&self, row: Row) -> Option<&Card> {
        match row {
            Row::Hit(i) => self.snap.hits.get(i),
            Row::Wait(i) => self.snap.waiting.get(i),
        }
    }

    /// The selected row's place in [`Self::rows`].
    fn selected_row(&self) -> Option<usize> {
        let key = self.sel.as_ref()?;
        self.rows
            .iter()
            .position(|r| self.card_of(*r).is_some_and(|c| c.key == *key))
    }

    /// The selected token.
    fn card(&self) -> Option<&Card> {
        self.card_of(*self.rows.get(self.selected_row()?)?)
    }

    fn select_key(&mut self, key: CardKey) {
        if self.sel.as_ref() == Some(&key) {
            return;
        }
        self.sel = Some(key);
        self.ret = None;
        self.newest_read = None;
        self.plant = None;
        self.plant_held = false;
        // One message at a time: the one that has something to say.
        let back = self.card().is_some_and(|c| !c.returns.is_empty());
        if self.page.focused {
            self.panes.show(if back { BACK } else { PLANTED });
        }
    }

    /// Shows the hit that was asked for, once the snapshot has it. When a
    /// snapshot made for it does not, its payload's newest card stands in, if
    /// there is one. The filter is the user's: when it hides the hit, what is
    /// shown stays and [`Self::say_hidden`] tells. `arrived`: this is a new
    /// snapshot, not the last one.
    fn land(&mut self, arrived: bool) {
        let (Some(payload), Some(goal)) = (self.guest.clone(), self.goal) else {
            return;
        };
        if self.page.typing {
            self.goal = None; // the user looks for something else
            return;
        }
        let token = Token::Payload(payload);
        let ret = ReturnKey::Callback(goal.seq);
        let mut cards = self.snap.hits.iter().filter(|c| c.key.token == token);
        let newest = cards.clone().next().map(|c| c.key.clone());
        let hit = cards
            .find(|c| c.returns.iter().any(|r| ReturnKey::of(r) == ret))
            .map(|c| c.key.clone());
        let (key, ret) = match hit {
            Some(key) => (Some(key), Some(ret)),
            None if arrived && self.asked_for == self.wanted() => {
                if goal.older {
                    self.goal = Some(Goal {
                        older: false,
                        ..goal
                    });
                    return;
                }
                (newest, None)
            }
            None => return,
        };
        self.goal = None;
        // A scan's payload is not in a snapshot made for another one.
        let elsewhere = self.filter.only.as_ref().is_some_and(|t| *t != token);
        let listed = |key: &CardKey| {
            let mut cards = self.rows.iter().filter_map(|r| self.card_of(*r));
            cards.any(|c| c.key == *key)
        };
        if elsewhere || key.as_ref().is_some_and(|k| !listed(k)) {
            if ret.is_some() || key.is_none() {
                self.hidden_new = self.new_hidden(goal).max(1);
            }
            return;
        }
        let Some(key) = key else { return };
        self.select_key(key);
        self.panes.show(BACK);
        self.ret = ret;
        self.newest_read = self.ret.is_some().then(|| self.newest_return()).flatten();
        self.plant = None;
        self.plant_held = false;
        self.moved = true;
        self.follow();
    }

    /// The new hits up to `goal`'s that are on no card of the list.
    fn new_hidden(&self, goal: Goal) -> usize {
        let new = |c: &Card| {
            let new = |r: &&Return| matches!(r.via, Via::Callback { seq, .. } if seq.0 > goal.after && seq <= goal.seq);
            c.returns.iter().filter(new).count()
        };
        let all: usize = self.snap.hits.iter().map(new).sum();
        let cards = self.rows.iter().filter_map(|r| self.card_of(*r));
        all.saturating_sub(cards.map(new).sum())
    }

    /// Says once that the filter hides new hits, with the key that clears it.
    fn say_hidden(&mut self, cx: &mut ToolCx) {
        let n = std::mem::take(&mut self.hidden_new);
        if n > 0 {
            let hits = if n == 1 { "hit" } else { "hits" };
            cx.toast_keys(
                format!("The filter hides {n} new {hits} · {{oast.filter.clear}} clears it"),
                ToastLevel::Info,
            );
        }
    }

    /// Selects row `i` of the list, as the user's choice.
    fn select_row(&mut self, i: usize, cx: &ToolCx) {
        let key = self
            .rows
            .get(i)
            .and_then(|r| self.card_of(*r))
            .map(|c| c.key.clone());
        if let Some(key) = key {
            self.moved = true;
            self.goal = None;
            self.select_key(key);
            self.follow();
            self.sync(cx);
        }
    }

    fn follow(&mut self) {
        let mut page = std::mem::take(&mut self.page);
        page.follow(self);
        self.page = page;
    }

    // ---- the returns ------------------------------------------------------

    /// The selected token's returns under its filters, as places in
    /// [`Card::returns`], in the order shown.
    fn returns(&self) -> Vec<usize> {
        let Some(card) = self.card() else {
            return Vec::new();
        };
        let canary = card.canary.is_some();
        let dom_only = self.source == SOURCES.len();
        let source = SOURCES.get(self.source).cloned().flatten();
        let mut out: Vec<usize> = card
            .returns
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if !canary {
                    return true;
                }
                match &r.via {
                    Via::Traffic {
                        exchange,
                        form_index,
                        ..
                    } => {
                        !dom_only
                            && source.as_ref().is_none_or(|s| *s == exchange.source)
                            && !self.forms_hidden.contains(form_index)
                    }
                    Via::Dom { .. } => dom_only || source.is_none(),
                    Via::Callback { .. } => true,
                }
            })
            .map(|(i, _)| i)
            .collect();
        if let (true, Some(sort)) = (canary, self.sort) {
            out.sort_by_cached_key(|i| card.returns.get(*i).map(|r| sort_key(r, sort.column)));
            if sort.dir == SortDir::Desc {
                out.reverse();
            }
        }
        out
    }

    /// The return shown: its place in [`Self::returns`] and in
    /// [`Card::returns`]. Until the user steps, the newest HTTP callback
    /// (it says more than its DNS lookups), else the newest return.
    fn selected_return(&self) -> Option<(usize, usize)> {
        let card = self.card()?;
        let list = self.returns();
        if let Some(key) = &self.ret {
            return list
                .iter()
                .position(|i| {
                    card.returns
                        .get(*i)
                        .is_some_and(|r| ReturnKey::of(r) == *key)
                })
                .and_then(|at| Some((at, *list.get(at)?)));
        }
        let is = |i: &usize, http: bool| {
            card.returns.get(*i).is_some_and(|r| {
                !http
                    || matches!(
                        r.via,
                        Via::Callback {
                            kind: InteractionKind::Http,
                            ..
                        }
                    )
            })
        };
        let at = list
            .iter()
            .rposition(|i| is(i, true))
            .or_else(|| list.iter().rposition(|i| is(i, false)))?;
        Some((at, *list.get(at)?))
    }

    /// The return shown.
    fn shown_return(&self) -> Option<&Return> {
        self.card()?.returns.get(self.selected_return()?.1)
    }

    /// Shows the `n`th return of [`Self::returns`].
    fn show_return(&mut self, n: usize, cx: &ToolCx) {
        let list = self.returns();
        let key = list
            .get(n)
            .and_then(|i| self.card()?.returns.get(*i))
            .map(ReturnKey::of);
        if key.is_some() {
            self.ret = key;
            self.goal = None;
            self.newest_read = self.newest_return();
            self.plant = None;
            self.plant_held = false;
            self.moved = true;
            self.sync(cx);
        }
    }

    /// The request shown: its place in [`Card::plants`]. The user's choice,
    /// else the one the return leads to, for certain or probably.
    fn selected_plant(&self) -> Option<usize> {
        let card = self.card()?;
        if let Some(at) = self
            .plant
            .and_then(|id| card.plants.iter().position(|p| p.entry == id))
        {
            return Some(at);
        }
        match self.selected_return() {
            Some((_, i)) => card.likely_of(i),
            None => card.plants.len().checked_sub(1),
        }
    }

    // ---- the panes --------------------------------------------------------

    /// Points both panes at the selection; what is new loads.
    fn sync(&mut self, cx: &ToolCx) {
        let payload = self.card().and_then(|c| match &c.key.token {
            Token::Payload(id) => Some(id.clone()),
            Token::Canary(_) => None,
        });
        let planted = self
            .selected_plant()
            .and_then(|i| self.card()?.plants.get(i))
            .map_or(Subject::Nothing, |p| Subject::Exchange {
                entry: p.entry,
                payload,
                side: Side::Request,
                span: p.span.clone(),
            });
        let back = self
            .shown_return()
            .map_or(Subject::Nothing, |r| match &r.via {
                Via::Callback { seq, .. } => Subject::Callback(*seq),
                Via::Traffic { exchange, span, .. } => Subject::Exchange {
                    entry: exchange.entry,
                    payload: None,
                    side: Side::Response,
                    span: span.clone(),
                },
                Via::Dom { n, .. } => Subject::Sighting(*n),
            });
        self.planted.show(planted, cx);
        self.back.show(back, cx);
        match self.back.subject {
            Subject::Sighting(n) => {
                if let Some(engine) = cx.engine() {
                    self.sighting = engine.sightings().snapshot().into_iter().find(|s| s.n == n);
                }
                self.pairing_due(cx);
            }
            _ => self.sighting = None,
        }
    }

    /// The pane an action without a place acts on: the one with the keys,
    /// else the request (the list's row stands for it), else what came
    /// back.
    fn acting(&self) -> usize {
        if !self.on_page() {
            return self.panes.focus();
        }
        if self.planted.record().is_some() || self.planted.subject != Subject::Nothing {
            PLANTED
        } else {
            BACK
        }
    }

    fn shown(&self, pane: usize) -> &Shown {
        if pane == PLANTED {
            &self.planted
        } else {
            &self.back
        }
    }

    fn shown_mut(&mut self, pane: usize) -> &mut Shown {
        if pane == PLANTED {
            &mut self.planted
        } else {
            &mut self.back
        }
    }

    /// The pane with the keys, when it holds a message.
    fn focused_message(&self) -> Option<&Pane> {
        if self.on_page() {
            return None;
        }
        self.shown(self.panes.focus()).pane()
    }

    /// True while the Came back pane draws a rendered response.
    fn rendering(&self) -> bool {
        self.back.response && self.render.rendering()
    }

    fn sync_render(&mut self, cx: &mut ToolCx) {
        let msg = self.back.shown_response().cloned();
        self.render.set_subject(msg.as_ref(), cx);
    }

    // ---- the pairing ------------------------------------------------------

    /// The selected canary's pairing report, once read.
    fn pair_report(&self) -> Option<&Result<PairReport, String>> {
        let Token::Canary(id) = &self.card()?.key.token else {
            return None;
        };
        self.pairing
            .as_ref()
            .filter(|(of, _)| of == id)
            .map(|(_, r)| r)
    }

    fn ask_pairing(&mut self, cx: &ToolCx) {
        let id = match self.card().map(|c| &c.key.token) {
            Some(Token::Canary(id)) => id.clone(),
            _ => return,
        };
        if let Some(engine) = cx.engine() {
            self.pairing_request = Some(engine.canary_pairing(id));
            self.pairing_at = Some(cx.now());
        }
    }

    /// While a sighting is shown, reads its canary's pairing again when it
    /// is another canary's or [`PAIRING_EVERY`] old.
    fn pairing_due(&mut self, cx: &ToolCx) {
        if !matches!(self.back.subject, Subject::Sighting(_)) || self.pairing_request.is_some() {
            return;
        }
        let stale = self
            .pairing_at
            .is_none_or(|at| cx.now().saturating_duration_since(at) >= PAIRING_EVERY);
        if self.pair_report().is_none() || stale {
            self.ask_pairing(cx);
        }
    }

    // ---- what the rail counts ----------------------------------------------

    /// Canary matches since the view was last on screen.
    fn canary_unseen(&self) -> usize {
        self.hits_now.saturating_sub(self.hits_seen) + self.dom_unseen
    }

    /// Everything so far is seen.
    fn seen(&mut self, cx: &ToolCx) {
        if let Some(engine) = cx.engine() {
            self.hits_now = engine.canary().user_hits_ever();
        }
        self.hits_seen = self.hits_now;
        self.dom_unseen = 0;
    }
}

/// A token's value in the sorted column of the list.
fn card_key(c: &Card, column: Col) -> (String, Option<SystemTime>) {
    let word = match column {
        Col::Seq | Col::Utc => String::new(),
        Col::Type => text::kinds(c),
        Col::Payload => c.text.clone(),
        Col::Custom => c.name.clone(),
        Col::Ip => text::who(c),
        Col::Detail => c.plants.last().map(text::plant).unwrap_or_default(),
    };
    (word, c.latest().or(c.created))
}

/// A return's value in the sorted column; the exchange and place break ties.
fn sort_key(r: &Return, column: HitCol) -> (String, Option<SystemTime>, i64, usize) {
    let (word, id, at) = match &r.via {
        Via::Traffic {
            exchange,
            form,
            span,
            ..
        } => (
            match column {
                HitCol::Id | HitCol::Time => String::new(),
                HitCol::Source => exchange.source.to_string(),
                HitCol::Side => "response".to_owned(),
                HitCol::Form => form.clone(),
                HitCol::Request => {
                    format!("{} {}{}", exchange.method, exchange.host, exchange.path)
                }
            },
            exchange.entry.0,
            span.start,
        ),
        Via::Dom { sink, page, .. } => (
            match column {
                HitCol::Id | HitCol::Time => String::new(),
                HitCol::Source => "browser".to_owned(),
                HitCol::Side => "DOM".to_owned(),
                HitCol::Form | HitCol::Request => (*sink).to_owned(),
            },
            page.map_or(0, |p| p.0),
            0,
        ),
        Via::Callback { seq, .. } => (String::new(), seq.0, 0),
    };
    let time = (column == HitCol::Time).then_some(r.at).flatten();
    (word, time, id, at)
}

/// What the app knows about the Signals tab: its title, keymap context,
/// `[layout.oast]` key (kept from the Oracle tab it replaced), lens
/// placement and menu rows (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Category;
    use crate::config::schema::SectionId;
    use crate::shell::lens::Lens;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[LensPlacement::home(
        Lens::Signals,
        Action::Oast(OastCmd::Show),
        Count::OastUnseen,
    )];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        6,
        "Signals",
        Action::Oast(OastCmd::Show),
        Count::OastUnseen,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Signals"),
        keymap_context: Some(Context::Oracle),
        layout_key: Cow::Borrowed("oast"),
        category: Some(Category::Oracle),
        settings_section: Some(SectionId::Oracle),
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Signals {
    fn id(&self) -> ToolId {
        ToolId::Oast
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::sources_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        tree::lens_tree(self)
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        (!self.page.places).then(|| crate::shell::bars::SidePage {
            entries: page::ENTRIES.to_vec(),
            width: Some(page::WIDTH),
        })
    }

    fn side_entry(
        &self,
        id: &str,
        at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        page::entry(self, id, at, resolve)
    }

    fn side_focus(&mut self) -> bool {
        if self.field.is_some() || self.page.places {
            return false;
        }
        self.page.focused = true;
        true
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a crate::tree::Node,
        view: &'a crate::dispatch::View,
        cx: &'a RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        page::item(self, id, node, view, cx)
    }

    fn focus_at_edge(&self, forward: bool) -> bool {
        if forward {
            self.is_empty() || (!self.page.focused && self.panes.focus() == BACK)
        } else {
            self.on_page()
        }
    }

    fn focus_edge(&mut self, first: bool) {
        let _ = self.focus_pane(if first { PAGE } else { BACK });
    }

    fn focus_pane(&mut self, pane: usize) -> bool {
        if pane == FORM_HEADERS_PANE || pane == FORM_BODY_PANE {
            if let Some(form) = &mut self.response {
                form.focus_field(if pane == FORM_HEADERS_PANE { 1 } else { 2 });
                return true;
            }
            return false;
        }
        self.page.typing = false;
        if pane == PAGE {
            self.page.focused = true;
            return true;
        }
        if self.is_empty() {
            return false;
        }
        self.page.focused = false;
        self.panes.set_focus(pane)
    }

    fn focus_next(&mut self) {
        let next = match (self.on_page(), self.panes.focus()) {
            (true, _) => PLANTED,
            (false, PLANTED) => BACK,
            _ => PAGE,
        };
        let _ = self.focus_pane(next);
    }

    fn focus_prev(&mut self) {
        let next = match (self.on_page(), self.panes.focus()) {
            (true, _) => BACK,
            (false, BACK) => PLANTED,
            _ => PAGE,
        };
        let _ = self.focus_pane(next);
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if pane == PAGE {
            return LIST_CHAIN.to_vec();
        }
        if self.shown(pane).pane().is_some_and(Pane::typing) {
            // The bar's find field has the keys.
            return vec![
                Context::TextInput,
                Context::Editor,
                Context::Canary,
                Context::Oracle,
            ];
        }
        vec![Context::Editor, Context::Canary, Context::Oracle]
    }

    fn focus_chain(&self) -> Vec<Context> {
        if let Some(form) = &self.response {
            return form.chain();
        }
        if self.field.is_some() || (self.on_page() && self.page.typing) {
            return vec![Context::TextInput, Context::Oracle];
        }
        if self.on_page() {
            return self.pane_chain(PAGE);
        }
        self.pane_chain(self.panes.focus())
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        if self.response.is_some() {
            // The form draws its own status caret (a painted `Input`).
            return None;
        }
        if self.field.is_some() {
            return self.field.as_mut().map(|f| (&mut f.text).into());
        }
        if self.on_page() {
            return self.page.typing.then(|| (&mut self.page.filter).into());
        }
        let pane = self.panes.focus();
        self.shown_mut(pane).pane_mut()?.text_field()
    }

    fn focused_title(&self) -> &str {
        if self.on_page() {
            return "List";
        }
        self.panes
            .specs()
            .get(self.panes.focus())
            .map_or("", |s| s.title)
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        match &at.target {
            Some(HitTarget::Row { row, .. }) => {
                self.select_row(usize::try_from(*row).unwrap_or(usize::MAX), cx);
            }
            Some(HitTarget::Pane { pane, .. })
                if *pane == FORM_HEADERS_PANE || *pane == FORM_BODY_PANE =>
            {
                if let Some(form) = &mut self.response {
                    form.point_at(*pane, at.column, at.row);
                }
            }
            Some(HitTarget::Pane { pane, .. }) => {
                let (column, row) = (at.column, at.row);
                if let Some(p) = self.shown_mut(*pane).pane_mut() {
                    p.point_at(column, row);
                }
            }
            _ => {}
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        self.menu(at)
    }

    fn focused_editor(&self) -> Option<FocusedEditor<'_>> {
        // The response form's own editors are not message editors.
        if self.response.is_some() {
            return None;
        }
        // The Render view hides the response's editor.
        if self.on_page() || (self.panes.focus() == BACK && self.rendering()) {
            return None;
        }
        Some(FocusedEditor {
            editor: self.focused_message()?.editor(),
            context: EditorContext::Other,
            stem: if self.panes.focus() == PLANTED {
                "signals-planted"
            } else {
                "signals-came-back"
            },
        })
    }

    fn hints(&self) -> &'static [Hint] {
        if self.field.is_some() {
            FIELD_HINTS
        } else if self.is_empty() {
            EMPTY_HINTS
        } else if self.on_page() && self.page.typing {
            FILTER_HINTS
        } else if self.on_page() && self.filtering() {
            FILTERED_HINTS
        } else if self.on_page() {
            LIST_HINTS
        } else if self.panes.focus() == BACK && self.rendering() {
            RENDERING_HINTS
        } else {
            PANE_HINTS
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        if pane == FORM_HEADERS_PANE || pane == FORM_BODY_PANE {
            if let Some(form) = &mut self.response {
                form.editor_mouse(pane, wheel);
            }
            return;
        }
        match pane {
            PAGE => {
                let mut page = std::mem::take(&mut self.page);
                page.scroll_by(self, delta);
                self.page = page;
            }
            BACK if self.rendering() => {
                self.moved = true;
                self.render.wheel(delta, wheel);
            }
            BACK if matches!(self.back.subject, Subject::Sighting(_)) => {
                self.moved = true;
                self.scroll_sighting(delta);
            }
            _ => {
                // Reading, though the keys are in the list.
                self.moved = true;
                if let Some(p) = self.shown_mut(pane).pane_mut() {
                    p.handle(wheel, cx);
                }
            }
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        let mut one = false;
        let mut list = None;
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (SLOT_LIST, LayoutNote::Area(r)) => list = Some((r.height, false)),
                (SLOT_RAIL, LayoutNote::Area(r)) => list = Some((r.height, true)),
                (SLOT_ONE, LayoutNote::Area(_)) => one = true,
                (SLOT_PLANTED, LayoutNote::Editor(view)) => {
                    if let Some(p) = self.planted.pane_mut() {
                        changed |= p.set_layout(view);
                    }
                }
                (SLOT_BACK, LayoutNote::Editor(view)) => {
                    if let Some(p) = self.back.pane_mut() {
                        changed |= p.set_layout(view);
                    }
                }
                (SLOT_FORM_HEADERS, LayoutNote::Editor(view)) => {
                    if let Some(form) = &mut self.response {
                        form.set_view(FORM_HEADERS_PANE, view);
                    }
                }
                (SLOT_FORM_BODY, LayoutNote::Editor(view)) => {
                    if let Some(form) = &mut self.response {
                        form.set_view(FORM_BODY_PANE, view);
                    }
                }
                _ => {}
            }
        }
        if let Some((height, on_rail)) = list {
            if (self.page.height, self.page.on_rail) != (height, on_rail) {
                self.page.height = height;
                self.page.on_rail = on_rail;
                self.follow();
                changed = true;
            }
        }
        if self.one != one {
            self.one = one;
            changed = true;
        }
        changed
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        self.oracle.notice(notice, cx);
        self.planted.on_engine(notice);
        self.back.on_engine(notice);
        self.render.on_engine(notice);
        match notice {
            EngineNotice::Signals { request, result } if self.request == Some(*request) => {
                self.request = None;
                if let Some(at) = self.asked_at.take() {
                    self.cost = cx.now().saturating_duration_since(at);
                }
                match result {
                    Ok(snap) => {
                        self.take(Arc::clone(snap), cx);
                        self.say_hidden(cx);
                        self.next = self.next.map(|_| cx.now() + self.refresh());
                    }
                    Err(e) => {
                        self.error = Some(e.clone());
                        // Tried again, but not at every tick.
                        self.stale = true;
                        self.next = self.next.map(|_| cx.now() + RETRY);
                    }
                }
                if result.is_ok() && self.asked_for != self.wanted() {
                    self.ask(cx);
                }
            }
            EngineNotice::OastStatus(_)
            | EngineNotice::OastInteraction(_)
            | EngineNotice::OastResync { .. } => self.stale = true,
            EngineNotice::OastResponses(view) => {
                self.responses = Arc::clone(view);
                self.stale = true;
                if self.response.is_none() {
                    self.toast_saved_results(cx);
                }
            }
            EngineNotice::CanarySighted(_) => {
                self.stale = true;
                if !self.on_screen {
                    self.dom_unseen = self.dom_unseen.saturating_add(1);
                }
            }
            EngineNotice::HistoryAdded { .. } | EngineNotice::HistoryUpdated { .. } => {
                if let Some(engine) = cx.engine() {
                    self.hits_now = engine.canary().user_hits_ever();
                    if self.on_screen {
                        self.hits_seen = self.hits_now;
                    }
                }
            }
            EngineNotice::CanaryPairing {
                request,
                canary,
                result,
            } if self.pairing_request == Some(*request) => {
                self.pairing_request = None;
                self.pairing = Some((canary.clone(), result.clone()));
            }
            _ => {}
        }
        self.sync_render(cx);
    }

    /// Show interactions for a payload from another tool (a Ritual result
    /// row, K6): the list filtered to it.
    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        match request {
            AppRequest::ShowOastPayload(id) => {
                self.show_only(Token::Payload(id.clone()), cx);
            }
            AppRequest::ShowOastHit {
                payload,
                seq,
                after,
            } => {
                self.guest = Some(payload.clone());
                self.goal = Some(Goal {
                    seq: *seq,
                    after: *after,
                    older: self.request.is_some() && self.asked_for == self.wanted(),
                });
                // The list has the keys, so that the one that clears its
                // filter works; what was typed stays.
                self.focus_pane(PAGE);
                self.land(false);
                self.say_hidden(cx);
                self.sync(cx);
                self.ask(cx);
            }
            _ => return false,
        }
        true
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let handled = self.act(action, cx);
        self.sync_render(cx);
        handled
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

impl Signals {
    /// Shows `token` alone.
    fn show_only(&mut self, token: Token, cx: &ToolCx) {
        self.goal = None;
        self.filter = Filter {
            only: Some(token),
            ..Filter::default()
        };
        self.page.filter.clear();
        self.page.focused = true;
        self.page.typing = false;
        self.moved = true;
        self.rebuild();
        self.sync(cx);
        self.ask(cx);
    }
}

impl crate::tools::Modal for Signals {
    fn modal_open(&self) -> bool {
        self.field.is_some() || self.response.is_some()
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        if let Some(Ask::Delete(canary)) = self.asked.answer(id) {
            if confirmed {
                if let Some(engine) = cx.engine() {
                    engine.canary_remove(&canary);
                }
                self.ask(cx);
            }
            return;
        }
        let api = cx.engine().cloned();
        let next = self
            .oracle
            .answer(id, confirmed, api.as_ref().map(|a| a as &dyn OracleApi));
        if let Some(next) = next {
            cx.request(AppRequest::ConfirmWhenFree(Box::new(next)));
        }
    }

    fn on_dialog_extra(&mut self, id: DialogId, _n: u8, cx: &mut ToolCx) {
        // Only Oracle's identity question has a third button.
        if let Some(next) = self.oracle.answer_extra(id) {
            cx.request(AppRequest::ConfirmWhenFree(Box::new(next)));
        }
    }
}

impl crate::tools::Lifecycle for Signals {
    fn deadline(&self) -> Option<Instant> {
        [
            self.next,
            self.planted.pane().and_then(|p| p.editor().next_deadline()),
            self.back.pane().and_then(|p| p.editor().next_deadline()),
            self.render.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        self.render.on_tick(now, cx);
        for shown in [&mut self.planted, &mut self.back] {
            if let Some(p) = shown.pane_mut() {
                let editor: &mut Editor = p.editor_mut();
                editor.tick();
            }
        }
        if self.next.is_some_and(|at| at <= now) {
            let changed = cx
                .engine()
                .is_some_and(|e| self.revision != Some(e.signals_revision()));
            if changed || self.stale {
                self.ask(cx);
            }
            self.pairing_due(cx);
            self.next = Some(now + self.refresh());
        }
    }

    fn render_config(
        &mut self,
        enabled: bool,
        timeout: Duration,
        renderers: hexe_core::render::Choices,
        cx: &mut ToolCx,
    ) {
        self.render.configure(enabled, timeout, renderers, cx);
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        self.on_screen = true;
        self.page.places = false;
        self.seen(cx);
        self.ask(cx);
        self.sync(cx);
        self.next = Some(cx.now() + REFRESH);
        // R5 QA-543: re-render what a left tab cancelled.
        self.render.attach(cx);
    }

    fn on_reselect(&mut self) {
        self.page.places = false;
    }

    fn on_hide(&mut self, cx: &mut ToolCx) {
        self.on_screen = false;
        self.next = None;
        self.render.on_hidden(cx);
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        if !self.on_screen {
            // The hits an earlier session left are not news.
            self.seen(cx);
        }
        self.ask(cx);
        self.sync(cx);
        self.render.attach(cx);
    }
}

impl crate::tools::LensData for Signals {
    /// Canary matches since the view was last shown; the app adds them to
    /// the Oracle hits it counts itself.
    fn menu_count(&self) -> Option<u64> {
        u64::try_from(self.canary_unseen()).ok()
    }

    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        render::context_line(self, cx)
    }

    fn strip_row(&self) -> bool {
        false
    }
}

impl crate::tools::Resizable for Signals {
    fn split_panes(&self) -> &PaneSet {
        &self.panes
    }

    fn split_panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }
}

/// Home/End/page through the shared list navigation (roles-tables §2.2).
impl super::list_nav::ListNav for Signals {
    fn nav_len(&self) -> usize {
        self.rows.len()
    }

    fn nav_selected(&self) -> Option<usize> {
        self.selected_row()
    }

    fn nav_select(&mut self, i: usize, cx: &mut ToolCx) {
        self.select_row(i, cx);
    }

    /// Home is the newest hit: from there the list follows new ones again.
    fn nav_edge(&mut self, edge: super::list_nav::NavEdge, cx: &mut ToolCx) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        match edge {
            super::list_nav::NavEdge::Top => {
                self.select_row(0, cx);
                self.moved = false;
            }
            super::list_nav::NavEdge::Bottom => self.select_row(last, cx),
        }
    }
}

/// The payload a token is, if it is one.
fn payload_of(token: &Token) -> Option<&PayloadId> {
    match token {
        Token::Payload(id) => Some(id),
        Token::Canary(_) => None,
    }
}
