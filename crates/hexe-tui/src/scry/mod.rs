//! Scry: the shared comparison component. Spec: `docs/ux/scry.md`
//! (§10).
//!
//! # Pieces
//!
//! - [`view::DiffView`]: two read-only editors with the differences as
//!   overlays (side by side) or one line-oriented pane ([`unified`]), a
//!   current-difference cursor and synced scrolling. The Scry tab's
//!   comparison is one; so is the overlay's.
//! - [`ScryOverlay`]: the overlay. An app-level field (`AppState::scry`), not an
//!   `Overlay` variant (it holds editors), drawn over the current tool with
//!   its own keymap context `[scry_overlay]`. It compares two [`ScryItem`]s (a
//!   request/response pair each) part by part: `Request | Response`,
//!   words or bytes, side by side or unified.
//! - The anchor flow: `scry.anchor` copies the active tool's
//!   [`Sources::scry_source`](crate::tools::Sources::scry_source) into the
//!   app as anchor **A** (it survives navigation, tab switches and closes);
//!   `scry.compare` opens the overlay A vs the current source. Other tools
//!   open it with two items through `AppRequest::OpenScry`.
//!
//! # Off the UI thread
//!
//! # Decoded bodies
//!
//! The response part compares the **decoded** messages (head as sent, body
//! de-chunked and content-decoded through R1's bounded
//! [`decode_body`]) when every side that declares a coding decodes, the
//! view Ritual's `W`/`L` columns read (QA-2420); the summary says
//! `decoded body`. `scry_overlay.decoded` switches to the raw bytes (authoritative,
//! always reachable) and back. A side that fails to decode, names a coding
//! HEXE cannot undo, or exceeds the caps ([`DECODE_INPUT_MAX`] raw,
//! [`DECODE_OUTPUT_MAX`] decoded: the decode runs on the UI thread) falls
//! back to the raw bytes with the reason. The Scry tab still diffs raw.
//!
//! A comparison runs through the Scry's [`CompareJob`]: small pairs
//! inline ([`CompareJob::run_inline`]), larger ones on the engine's
//! blocking pool through its own lane (so a Scry comparison never cancels
//! the Scry tab's, or the other way round); until the answer lands the
//! overlay says `comparing…`. A side over [`MAX_INPUT`] is refused before
//! any work (`too large to compare`).

pub mod actions;
pub mod marks;
pub mod render;
#[cfg(test)]
mod tests;
pub mod unified;
pub mod view;

use hexe_core::compare::{Comparison, Mode, Side, MAX_INPUT};
use hexe_core::http::decode::{decode_body, DecodeLimits, DecodeStatus};
use hexe_core::http::HttpMessage;
use ratatui::layout::{Position, Rect};

pub use self::actions::ScryOverlayCmd;
use self::view::{diff_options, DiffLayout, DiffView, Step};
use crate::action::{Action, MouseAt, ScrollDir};
use crate::editor::{EditorOutcome, EditorView};
use crate::engine::compare::CompareJob;
use crate::engine::{EngineHandle, RequestId};
use crate::hit::{HitMap, LayoutNote};
use crate::toast::ToastLevel;
use crate::tools::scry::ScryApi;

/// The layout-note "tool" index the overlay records its geometry under.
/// Its own number: `usize::MAX - 3` is the tutorial's (its failed-draw slot
/// read Scry's notes and stopped a running tutorial).
pub const SCRY_NOTE: usize = usize::MAX - 8;
/// Note slot of the unified pane (slots 0 and 1 are the two editors).
pub const SLOT_UNIFIED: usize = 2;
/// The scroll bar part of side A's editor (side B is the next part):
/// [`crate::hit::ScrollOwner::Overlay`] parts of the Scry overlay (QA-2955).
pub const BAR_PART: usize = 100;
/// Below this many columns the overlay takes the whole screen and opens
/// unified.
pub const WIDE: u16 = 100;
/// Bytes sniffed for binary content.
const SNIFF: usize = 64 * 1024;
/// Rows the wheel scrolls.
const WHEEL_ROWS: isize = 3;
/// Largest raw body Scry decodes (the decode runs on the UI thread, so it
/// stays a few milliseconds); a larger one is compared raw.
pub const DECODE_INPUT_MAX: usize = 128 * 1024;
/// Largest decoded body; one that would be larger is compared raw.
pub const DECODE_OUTPUT_MAX: u64 = 2 * 1024 * 1024;

/// Which body bytes a response comparison shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyView {
    /// Neither side declares a coding or chunking: raw is all there is.
    Plain,
    /// Both sides decoded; the diff reads the decoded bodies.
    Decoded,
    /// The operator asked for the raw bytes.
    Raw,
    /// Decoding a side did not work (why); the diff reads the raw bytes.
    RawFallback(String),
}

/// True if `m` declares chunking or a content coding.
fn has_coding(m: &HttpMessage) -> bool {
    let d = m.body_detection();
    d.chunked || !d.content_encoding.is_empty()
}

/// `m` with its body decoded (`None`: nothing to decode), or why not.
fn decoded_message(m: &HttpMessage) -> Result<Option<HttpMessage>, String> {
    if !has_coding(m) {
        return Ok(None);
    }
    if m.body().len() > DECODE_INPUT_MAX {
        return Err(format!(
            "body over {} KiB, not decoded",
            DECODE_INPUT_MAX / 1024
        ));
    }
    let d = decode_body(
        m,
        &DecodeLimits {
            max_output: DECODE_OUTPUT_MAX,
        },
    );
    match d.status {
        DecodeStatus::Complete => m
            .with_replaced_span(m.body_span(), &d.bytes)
            .map(Some)
            .map_err(|_| "body does not decode".to_owned()),
        DecodeStatus::Truncated { .. } => Err(format!(
            "decoded body over {} MiB",
            DECODE_OUTPUT_MAX / (1024 * 1024)
        )),
        DecodeStatus::Unsupported(_) => Err("coding not supported".to_owned()),
        DecodeStatus::Failed(_) => Err("body does not decode".to_owned()),
    }
}

/// The engine's Scry lane ([`EngineHandle::compare_scry`]) as a
/// [`ScryApi`].
#[derive(Debug, Clone, Copy)]
pub struct ScryLane<'a>(pub &'a EngineHandle);

impl ScryApi for ScryLane<'_> {
    fn compare(&self, job: CompareJob) -> RequestId {
        self.0.compare_scry(job)
    }
}

/// Which message of a pair is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScryPart {
    /// The requests.
    Request,
    /// The responses.
    Response,
}

impl ScryPart {
    /// `Request` / `Response`.
    pub fn label(self) -> &'static str {
        match self {
            ScryPart::Request => "Request",
            ScryPart::Response => "Response",
        }
    }

    /// The other part.
    pub fn other(self) -> Self {
        match self {
            ScryPart::Request => ScryPart::Response,
            ScryPart::Response => ScryPart::Request,
        }
    }

    /// `request` / `response`, in sentences.
    pub fn noun(self) -> &'static str {
        match self {
            ScryPart::Request => "request",
            ScryPart::Response => "response",
        }
    }
}

/// One compared item: a request/response pair (either may be missing)
/// and where it came from.
#[derive(Debug, Clone)]
pub struct ScryItem {
    /// Where it came from (`Recast GET /a · #2 · 200`), already safe to
    /// draw.
    pub label: String,
    /// The request, if the item has one.
    pub request: Option<HttpMessage>,
    /// The response, if the item has one.
    pub response: Option<HttpMessage>,
    /// What the item stands for (`recast:3:1`), so marking the same one
    /// again clears the anchor; `None` never matches.
    pub key: Option<String>,
}

impl ScryItem {
    /// Its message of `part`, if it has one.
    pub fn part(&self, part: ScryPart) -> Option<&HttpMessage> {
        match part {
            ScryPart::Request => self.request.as_ref(),
            ScryPart::Response => self.response.as_ref(),
        }
    }

    /// True if `other` is the same source (both keys set and equal).
    pub fn same_source(&self, other: &ScryItem) -> bool {
        self.key.is_some() && self.key == other.key
    }
}

/// True for bytes that look binary: a NUL, or invalid UTF-8 inside the
/// first [`SNIFF`] bytes (a sequence cut at the sniff edge does not count).
pub fn is_binary(bytes: &[u8]) -> bool {
    let sample = bytes.get(..bytes.len().min(SNIFF)).unwrap_or(bytes);
    if sample.contains(&0) {
        return true;
    }
    match std::str::from_utf8(sample) {
        Ok(_) => false,
        Err(e) => e.error_len().is_some() || sample.len() == bytes.len(),
    }
}

/// Where a comparison stands.
#[derive(Debug)]
pub enum ScryState {
    /// A side has no message of this part (`a` / `b`: that side lacks it).
    Missing {
        /// Item A lacks the part.
        a: bool,
        /// Item B lacks the part.
        b: bool,
    },
    /// A side is over [`MAX_INPUT`]; nothing ran.
    TooLarge {
        /// Which side.
        side: Side,
        /// Its length in bytes.
        len: usize,
    },
    /// Waiting for a side's history row (marked rows, SCRY2).
    Loading,
    /// A side's history row did not load (`a` / `b`: why, for that side).
    LoadFailed {
        /// Why item A did not load.
        a: Option<String>,
        /// Why item B did not load.
        b: Option<String>,
    },
    /// Running on the engine (`request` is `None` until it is sent).
    Comparing {
        /// The engine request.
        request: Option<RequestId>,
        /// What runs.
        job: Box<CompareJob>,
    },
    /// On screen.
    Ready(Box<DiffView>),
    /// Why it did not run.
    Failed(String),
}

/// What an action did to the overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Not an overlay action.
    Ignored,
    /// Done.
    Handled,
    /// Done; say this.
    Toast(String, ToastLevel),
    /// Close the overlay.
    Close,
    /// Add both messages of the shown part to the Scry tab.
    ToTab,
    /// Copy this text (the selection of the focused side).
    Copy(String),
}

/// The Scry overlay (see the module docs).
#[derive(Debug)]
pub struct ScryOverlay {
    /// Item A (left).
    pub a: ScryItem,
    /// Item B (right).
    pub b: ScryItem,
    part: ScryPart,
    mode: Mode,
    layout: DiffLayout,
    state: ScryState,
    /// The compared part looks binary.
    binary: bool,
    /// The operator asked for raw response bodies (`scry_overlay.decoded`).
    raw: bool,
    /// Which body bytes the response comparison shows.
    body_view: BodyView,
    /// The side clicked last (copy takes its selection).
    focus: usize,
    /// Each editor's geometry at the last frame.
    views: [Option<EditorView>; 2],
    /// The box at the last frame (a click outside it closes).
    area: Option<Rect>,
    /// The user switched the layout: a resize no longer picks it.
    layout_pinned: bool,
    /// Opened by `scry.compare` from anchor A (closing it says A is kept).
    pub from_anchor: bool,
    /// History loads still out, per side (marked rows, SCRY2).
    loads: [Option<RequestId>; 2],
    /// Why a side's load failed.
    load_errors: [Option<String>; 2],
}

impl ScryOverlay {
    /// A Scry of `a` against `b`, laid out for a `width`-column screen:
    /// the responses when both have one, unified below [`WIDE`] columns.
    /// Nothing is compared until [`Scry::start`].
    pub fn new(a: ScryItem, b: ScryItem, width: u16) -> Self {
        let part = Self::default_part(&a, &b);
        Self {
            a,
            b,
            part,
            mode: Mode::Words,
            layout: Self::layout_for(width),
            state: ScryState::Missing { a: true, b: true },
            binary: false,
            raw: false,
            body_view: BodyView::Plain,
            focus: 0,
            views: [None, None],
            area: None,
            layout_pinned: false,
            from_anchor: false,
            loads: [None, None],
            load_errors: [None, None],
        }
    }

    /// The part to open on: the responses when both have one, else the
    /// requests when both have one, else the responses.
    fn default_part(a: &ScryItem, b: &ScryItem) -> ScryPart {
        if a.response.is_some() && b.response.is_some() {
            ScryPart::Response
        } else if a.request.is_some() && b.request.is_some() {
            ScryPart::Request
        } else {
            ScryPart::Response
        }
    }

    /// Side `side` (0 = A) fills from history request `request` when its
    /// record arrives ([`Scry::on_history`]); `None` (no engine to ask)
    /// fails that side at once. Call [`Scry::start`] after the last one.
    pub fn await_load(&mut self, side: usize, request: Option<RequestId>) {
        match request {
            Some(r) => {
                if let Some(slot) = self.loads.get_mut(side) {
                    *slot = Some(r);
                }
            }
            None => {
                if let Some(slot) = self.load_errors.get_mut(side) {
                    *slot = Some("the engine is not ready".to_owned());
                }
            }
        }
    }

    /// The engine answered history request `request`: fills that side
    /// (a missing row or an error fails it) and compares once both are
    /// in. False if the request is not one of ours.
    pub fn on_history(
        &mut self,
        request: RequestId,
        result: &Result<Option<Box<hexe_core::history::HistoryRecord>>, String>,
        api: Option<&dyn ScryApi>,
    ) -> bool {
        let Some(side) = self.loads.iter().position(|l| *l == Some(request)) else {
            return false;
        };
        if let Some(slot) = self.loads.get_mut(side) {
            *slot = None;
        }
        let item = if side == 0 { &mut self.a } else { &mut self.b };
        match result {
            Ok(Some(record)) => {
                let status = record
                    .response
                    .as_ref()
                    .and_then(HttpMessage::status_code)
                    .map_or_else(|| "no response".to_owned(), |c| c.to_string());
                item.label = format!("{} · {status}", item.label);
                item.request = Some(record.request.clone());
                item.response = record.response.clone().filter(|r| !r.is_empty());
            }
            Ok(None) => {
                if let Some(slot) = self.load_errors.get_mut(side) {
                    *slot = Some("no longer in history".to_owned());
                }
            }
            Err(e) => {
                if let Some(slot) = self.load_errors.get_mut(side) {
                    *slot = Some(e.clone());
                }
            }
        }
        if self.loads.iter().all(Option::is_none) {
            self.part = Self::default_part(&self.a, &self.b);
            self.start(api);
        }
        true
    }

    /// True while a side's history row is still loading.
    pub fn loading(&self) -> bool {
        self.loads.iter().any(Option::is_some)
    }

    /// Which sides are still loading (A, B).
    pub fn loading_sides(&self) -> [bool; 2] {
        self.loads.map(|l| l.is_some())
    }

    /// The layout a `width`-column screen opens with.
    fn layout_for(width: u16) -> DiffLayout {
        if width < WIDE {
            DiffLayout::Unified
        } else {
            DiffLayout::SideBySide
        }
    }

    /// The terminal is `width` columns wide now: the layout follows it
    /// unless the user picked one.
    pub fn resized(&mut self, width: u16) {
        let layout = Self::layout_for(width);
        if !self.layout_pinned && layout != self.layout {
            self.layout = layout;
            if let Some(v) = self.view_mut() {
                v.set_layout(layout);
            }
        }
    }

    /// The engine request a comparison waits for, if one runs.
    pub fn pending_request(&self) -> Option<RequestId> {
        match &self.state {
            ScryState::Comparing { request, .. } => *request,
            _ => None,
        }
    }

    /// The part compared.
    pub fn part(&self) -> ScryPart {
        self.part
    }

    /// Words or bytes.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Side by side or unified.
    pub fn layout(&self) -> DiffLayout {
        self.layout
    }

    /// Where the comparison stands.
    pub fn state(&self) -> &ScryState {
        &self.state
    }

    /// The comparison on screen, if it is ready.
    pub fn view(&self) -> Option<&DiffView> {
        match &self.state {
            ScryState::Ready(v) => Some(v),
            _ => None,
        }
    }

    fn view_mut(&mut self) -> Option<&mut DiffView> {
        match &mut self.state {
            ScryState::Ready(v) => Some(v),
            _ => None,
        }
    }

    /// The compared part looks binary.
    pub fn binary(&self) -> bool {
        self.binary
    }

    /// Which body bytes the comparison shows.
    pub fn body_view(&self) -> &BodyView {
        &self.body_view
    }

    /// Decoded ⇄ raw response bodies (recomparing; a no-op toast when
    /// there is nothing to decode).
    pub fn toggle_decoded(&mut self, api: Option<&dyn ScryApi>) -> Outcome {
        if self.part != ScryPart::Response || self.body_view == BodyView::Plain {
            return Outcome::Toast(
                "Nothing to decode · the bodies are plain".into(),
                ToastLevel::Info,
            );
        }
        if matches!(self.body_view, BodyView::RawFallback(_)) && !self.raw {
            return Outcome::Toast(
                "Decoding did not work · showing the raw bytes".into(),
                ToastLevel::Info,
            );
        }
        self.raw = !self.raw;
        // Raw compressed bytes switch a word diff to bytes (as on open); the
        // decoded text that switch was for reads as words again.
        if !self.raw && self.binary && self.mode == Mode::Bytes {
            self.mode = Mode::Words;
        }
        self.binary = false;
        self.start(api);
        Outcome::Handled
    }

    /// True if item A / item B has the shown part.
    pub fn has_part(&self, part: ScryPart) -> [bool; 2] {
        [self.a.part(part).is_some(), self.b.part(part).is_some()]
    }

    /// `Scry · A: <label>  ↔  B: <label>`.
    pub fn title(&self) -> String {
        format!("Scry · A: {}  ↔  B: {}", self.a.label, self.b.label)
    }

    /// Compares the shown part of A and B: inline when small, else on the
    /// engine (`api`; without one the job waits for [`Scry::dispatch`]).
    /// Binary content switches a word diff to bytes.
    pub fn start(&mut self, api: Option<&dyn ScryApi>) {
        self.views = [None, None];
        if self.loading() {
            self.state = ScryState::Loading;
            return;
        }
        if self.load_errors.iter().any(Option::is_some) {
            let [a, b] = self.load_errors.clone();
            self.state = ScryState::LoadFailed { a, b };
            return;
        }
        self.body_view = BodyView::Plain;
        let (mut left, mut right) = match (self.a.part(self.part), self.b.part(self.part)) {
            (Some(l), Some(r)) => (l.clone(), r.clone()),
            (l, r) => {
                self.binary = false;
                self.state = ScryState::Missing {
                    a: l.is_none(),
                    b: r.is_none(),
                };
                return;
            }
        };
        for (side, m) in [(Side::Left, &left), (Side::Right, &right)] {
            if m.len() > MAX_INPUT {
                self.binary = false;
                self.state = ScryState::TooLarge { side, len: m.len() };
                return;
            }
        }
        if self.part == ScryPart::Response && (has_coding(&left) || has_coding(&right)) {
            self.body_view = if self.raw {
                BodyView::Raw
            } else {
                match (decoded_message(&left), decoded_message(&right)) {
                    (Ok(l), Ok(r)) => {
                        left = l.unwrap_or(left);
                        right = r.unwrap_or(right);
                        BodyView::Decoded
                    }
                    (Err(why), _) => BodyView::RawFallback(format!("A {why}")),
                    (_, Err(why)) => BodyView::RawFallback(format!("B {why}")),
                }
            };
        }
        let binary = is_binary(left.as_bytes()) || is_binary(right.as_bytes());
        if binary && !self.binary && self.mode == Mode::Words {
            self.mode = Mode::Bytes;
        }
        self.binary = binary;
        let job = CompareJob {
            left,
            right,
            mode: self.mode,
        };
        match job.run_inline() {
            Some(result) => self.finish(&job, result.map_err(|e| e.to_string())),
            None => {
                let request = api.map(|api| api.compare(job.clone()));
                self.state = ScryState::Comparing {
                    request,
                    job: Box::new(job),
                };
            }
        }
    }

    /// Sends a job that waited for the engine.
    pub fn dispatch(&mut self, api: Option<&dyn ScryApi>) {
        if let (ScryState::Comparing { request, job }, Some(api)) = (&mut self.state, api) {
            if request.is_none() {
                *request = Some(api.compare((**job).clone()));
            }
        }
    }

    /// The engine answered request `id` (ignored unless it is ours).
    pub fn on_compared(&mut self, id: RequestId, result: &Result<Box<Comparison>, String>) -> bool {
        let job = match &self.state {
            ScryState::Comparing { request, job } if *request == Some(id) => (**job).clone(),
            _ => return false,
        };
        self.finish(&job, result.clone().map(|c| *c));
        true
    }

    fn finish(&mut self, job: &CompareJob, result: Result<Comparison, String>) {
        self.state = match result {
            Ok(c) => ScryState::Ready(Box::new(DiffView::new(
                job.left.clone(),
                job.right.clone(),
                c,
                diff_options(false),
                self.layout,
            ))),
            Err(reason) => ScryState::Failed(reason),
        };
    }

    /// Shows `part` (recomparing).
    pub fn set_part(&mut self, part: ScryPart, api: Option<&dyn ScryApi>) {
        if self.part != part {
            self.part = part;
            self.binary = false;
            self.start(api);
        }
    }

    /// Words ⇄ bytes (recomparing).
    pub fn toggle_mode(&mut self, api: Option<&dyn ScryApi>) {
        self.mode = match self.mode {
            Mode::Words => Mode::Bytes,
            Mode::Bytes => Mode::Words,
        };
        // An explicit choice stands, binary or not.
        let binary = self.binary;
        self.start(api);
        if binary && self.mode == Mode::Words {
            self.binary = true;
        }
    }

    /// Side by side ⇄ unified.
    pub fn toggle_layout(&mut self) {
        self.layout = self.layout.toggled();
        let layout = self.layout;
        if let Some(v) = self.view_mut() {
            v.set_layout(layout);
        }
    }

    /// Scrolls the comparison by `rows`.
    fn scroll(&mut self, rows: isize) {
        if let Some(v) = self.view_mut() {
            v.scroll(rows);
        }
    }

    /// Shows bar offset `to` in side `side`'s editor (a scroll bar drag,
    /// QA-2955): the editor jumps there as from its own bar in a pane. The
    /// focus does not move, so the other side can follow.
    pub fn bar_to(&mut self, side: usize, to: u64) {
        use crate::hit::{HitTarget, ScrollAxis, ScrollBar, ScrollOwner};
        let Some(ed) = self.view_mut().and_then(|v| v.editor_mut(side)) else {
            return;
        };
        let wheel = Action::Scroll {
            at: MouseAt {
                column: 0,
                row: 0,
                target: Some(HitTarget::ScrollBar(Box::new(ScrollBar {
                    owner: ScrollOwner::Overlay {
                        part: BAR_PART + side,
                    },
                    axis: ScrollAxis::Vertical,
                    total: 0,
                    view: 0,
                    offset: 0,
                    goto: Some(to),
                    jump: false,
                }))),
                mods: crate::keymap::Mods::default(),
            },
            dir: ScrollDir::Down,
        };
        let _ = ed.handle(&wheel);
    }

    /// Rows a page moves.
    fn page(&self) -> isize {
        match self.view() {
            Some(v) if v.layout() == DiffLayout::Unified => v.page_rows(),
            _ => {
                let h = self
                    .views
                    .iter()
                    .flatten()
                    .map(|v| v.text.height)
                    .max()
                    .unwrap_or(10);
                isize::try_from(h.saturating_sub(1)).unwrap_or(1).max(1)
            }
        }
    }

    /// The editor side whose area holds `at`.
    fn side_at(&self, at: &MouseAt) -> Option<usize> {
        let p = Position::new(at.column, at.row);
        self.views
            .iter()
            .position(|v| v.is_some_and(|v| v.area.contains(p)))
    }

    /// True if `at` is outside the box (on the dimmed backdrop).
    fn outside(&self, at: &MouseAt) -> bool {
        self.area
            .is_some_and(|r| !r.contains(Position::new(at.column, at.row)))
    }

    /// Steps to the next or previous difference.
    fn step(&mut self, forward: bool) -> Outcome {
        let Some(v) = self.view_mut() else {
            return Outcome::Handled;
        };
        match v.step(forward) {
            Step::Moved => Outcome::Handled,
            Step::Identical => {
                Outcome::Toast("Identical · nothing to step".into(), ToastLevel::Info)
            }
            Step::AtLast => Outcome::Toast("Last difference".into(), ToastLevel::Info),
            Step::AtFirst => Outcome::Toast("First difference".into(), ToastLevel::Info),
        }
    }

    /// A Scry command.
    fn command(&mut self, cmd: ScryOverlayCmd, api: Option<&dyn ScryApi>) -> Outcome {
        match cmd {
            ScryOverlayCmd::NextDiff => return self.step(true),
            ScryOverlayCmd::PrevDiff => return self.step(false),
            ScryOverlayCmd::Layout => {
                self.layout_pinned = true;
                self.toggle_layout();
            }
            ScryOverlayCmd::Mode => self.toggle_mode(api),
            ScryOverlayCmd::Decoded => return self.toggle_decoded(api),
            ScryOverlayCmd::Part => self.set_part(self.part.other(), api),
            ScryOverlayCmd::ShowPart(p) => self.set_part(p, api),
            ScryOverlayCmd::ToTab => return Outcome::ToTab,
            ScryOverlayCmd::Anchor | ScryOverlayCmd::Compare | ScryOverlayCmd::ClearAnchor => {
                return Outcome::Ignored
            }
        }
        Outcome::Handled
    }

    /// Routes a mouse action to editor `side`.
    fn route_editor(&mut self, side: usize, action: &Action) -> Outcome {
        self.focus = side;
        let Some(ed) = self.view_mut().and_then(|v| v.editor_mut(side)) else {
            return Outcome::Handled;
        };
        match ed.handle(action) {
            EditorOutcome::Rejected(r) => Outcome::Toast(r.message().to_owned(), ToastLevel::Info),
            _ => Outcome::Handled,
        }
    }

    /// The selected text of the focused side (as text: lossy UTF-8).
    fn copy(&self) -> Outcome {
        let Some(ed) = self.view().and_then(|v| v.editor(self.focus)) else {
            return Outcome::Handled;
        };
        match ed.selection() {
            Some(span) => {
                let bytes = ed.message().span_bytes(span);
                Outcome::Copy(String::from_utf8_lossy(bytes).into_owned())
            }
            None => Outcome::Toast("Select text in A or B first".into(), ToastLevel::Info),
        }
    }

    /// Handles `action` while the overlay is open. Everything that is not
    /// the overlay's is [`Outcome::Ignored`] (the app decides).
    pub fn handle(&mut self, action: &Action, api: Option<&dyn ScryApi>) -> Outcome {
        let unified = self.layout == DiffLayout::Unified;
        match action {
            Action::Cancel => Outcome::Close,
            Action::ScryOverlay(cmd) => self.command(*cmd, api),
            Action::ScrollUp => {
                self.scroll(-1);
                Outcome::Handled
            }
            Action::ScrollDown => {
                self.scroll(1);
                Outcome::Handled
            }
            Action::PageUp => {
                self.scroll(-self.page());
                Outcome::Handled
            }
            Action::PageDown => {
                self.scroll(self.page());
                Outcome::Handled
            }
            Action::ScrollTop | Action::ScrollBottom => {
                let top = *action == Action::ScrollTop;
                if let Some(v) = self.view_mut() {
                    v.scroll_to(top);
                }
                Outcome::Handled
            }
            Action::Scroll { dir, .. } => {
                match dir {
                    ScrollDir::Up => self.scroll(-WHEEL_ROWS),
                    ScrollDir::Down => self.scroll(WHEEL_ROWS),
                    ScrollDir::Left | ScrollDir::Right => {}
                }
                Outcome::Handled
            }
            Action::Copy => self.copy(),
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if self.outside(at) {
                    return Outcome::Close;
                }
                match self.side_at(at).filter(|_| !unified) {
                    Some(side) => self.route_editor(side, action),
                    None => Outcome::Handled,
                }
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                match self.side_at(from).filter(|_| !unified) {
                    Some(side) => self.route_editor(side, action),
                    None => Outcome::Handled,
                }
            }
            // Right clicks have no menu here; swallowed so nothing opens
            // underneath.
            Action::ContextMenuAt(_) | Action::ContextMenu => Outcome::Handled,
            _ => Outcome::Ignored,
        }
    }

    /// The frame drew the overlay: the editors learn their geometry, and a
    /// fresh comparison puts its current difference in view. True if that
    /// changed what is drawn.
    pub fn on_layout(&mut self, hits: &HitMap) -> bool {
        self.views = [None, None];
        let mut unified_rows = None;
        let mut area = None;
        for (slot, note) in hits.notes_for(SCRY_NOTE) {
            match note {
                LayoutNote::Editor(view) => {
                    if let Some(v) = self.views.get_mut(slot) {
                        *v = Some(view);
                    }
                }
                LayoutNote::Area(r) if slot == SLOT_UNIFIED => unified_rows = Some(r),
                LayoutNote::Area(r) => area = Some(r),
            }
        }
        self.area = area;
        let views = self.views;
        let Some(v) = self.view_mut() else {
            return false;
        };
        for (i, view) in views.iter().enumerate() {
            if let (Some(view), Some(ed)) = (view, v.editor_mut(i)) {
                ed.set_view(*view);
            }
        }
        let laid_out = views.iter().all(Option::is_some) || unified_rows.is_some();
        laid_out && v.laid_out(unified_rows)
    }

    /// The editors' timers.
    pub fn tick(&mut self) {
        if let Some(v) = self.view_mut() {
            v.tick();
        }
    }

    /// When an editor's timer is due.
    pub fn deadline(&self) -> Option<std::time::Instant> {
        self.view().and_then(DiffView::next_deadline)
    }
}
