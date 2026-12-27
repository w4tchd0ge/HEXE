//! **Cast Settings** (Q4, `docs/ux/recast.md` §C; named by the user): a
//! pane of the Recast view, under the response (a third column from 182
//! cells of Recast area), with four views on its rule:
//!
//! - `selection`: what the selected bytes are (length, `line, col`, the
//!   insertion taxonomy), the bytes as sent, one line per layer Transmuter's
//!   smart decode can peel, and `[ Edit decoded ]` / `[ Transmute… ]` /
//!   `[ Copy decoded ]`;
//! - `request` / `response`: the overview rows (query, body, cookies,
//!   headers, insertion points; status, type, size, time, Set-Cookie,
//!   title); a row with a span selects it in the editor;
//! - `options`: the request's HTTP version and follow redirects (per tab,
//!   saved with it).
//!
//! Raw bytes stay authoritative (rule 2): the pane only *reads* spans; every
//! change goes back through the host editor's own edit path
//! ([`crate::editor::Editor::replace_selection`]) as one undoable edit. The
//! encode-back and the selection transform are core functions
//! ([`hexe_core::transmuter::selection`]) Cauldron N4 reuses.
//!
//! State here is the pane's own (view, cursor, decode cache, the two
//! dialogs); the host ([`crate::tools::recast::Recast`]) hands it a
//! [`Subject`] (borrowed messages, the selection, the options) each time it
//! syncs, so the pane never owns message bytes it could get out of step
//! with.

pub mod actions;
pub mod form;
pub mod render;

use std::borrow::Cow;
use std::time::{Duration, Instant};

use hexe_core::http::{HttpMessage, MessageKind, Span};
use hexe_core::insertion::{discover_with, DiscoverOptions, Encoding};
use hexe_core::recast::{ProtocolPreference, RedirectPolicy, TabOptions};
use hexe_core::transmuter::selection::{self, Layers};
use hexe_core::transmuter::Transform;

use self::actions::CastSettingsCmd;
use crate::action::Action;
use crate::engine::RequestId;
use crate::tools::recast::input::LineInput;

/// Selections up to this size are decoded on the UI thread (bounded, never
/// decompressing); larger ones go to the blocking pool.
pub const QUICK_DECODE: usize = 4 * 1024;
/// How long a selection must stay put before a worker decode starts.
pub const DEBOUNCE: Duration = Duration::from_millis(120);
/// How long a worker decode runs before `decoding…` shows.
pub const PENDING_SHOWN: Duration = Duration::from_millis(150);
/// The overview parses at most this much of a message.
pub const OVERVIEW_CAP: usize = 1024 * 1024;
/// Rows listed per overview group.
pub const GROUP_ROWS: usize = 20;
/// Cells shown of a value (`as sent`, decoded layers).
pub const VALUE_CHARS: usize = 200;

/// Which message a selection or a row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// The request.
    Request,
    /// The response.
    Response,
}

/// The views on the pane's rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// What the selection is and its decode layers.
    Selection,
    /// The request overview.
    Request,
    /// The response overview.
    Response,
    /// HTTP version and follow redirects.
    Options,
}

impl View {
    /// The views in rule order.
    pub const ALL: [View; 4] = [
        View::Selection,
        View::Request,
        View::Response,
        View::Options,
    ];

    /// The rule label.
    pub fn label(self) -> &'static str {
        match self {
            View::Selection => "selection",
            View::Request => "request",
            View::Response => "response",
            View::Options => "options",
        }
    }

    /// The command that shows it.
    pub fn cmd(self) -> CastSettingsCmd {
        match self {
            View::Selection => CastSettingsCmd::ViewSelection,
            View::Request => CastSettingsCmd::ViewRequest,
            View::Response => CastSettingsCmd::ViewResponse,
            View::Options => CastSettingsCmd::ViewOptions,
        }
    }

    /// The view after (`forward`) or before this one, wrapping.
    pub fn step(self, forward: bool) -> View {
        let i = View::ALL.iter().position(|v| *v == self).unwrap_or(0);
        let n = View::ALL.len();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        View::ALL.get(j).copied().unwrap_or(View::Selection)
    }
}

/// The selection the pane looks at.
#[derive(Debug, Clone, Copy)]
pub struct Sel<'a> {
    /// Which message.
    pub side: Side,
    /// The selected bytes.
    pub span: Span,
    /// The message they are in.
    pub msg: &'a HttpMessage,
}

/// What the host shows, borrowed for one sync or one frame.
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    /// The shown request (`None`: no item).
    pub request: Option<&'a HttpMessage>,
    /// The shown response.
    pub response: Option<&'a HttpMessage>,
    /// The focused editor's selection.
    pub selection: Option<Sel<'a>>,
    /// The request editor takes edits (Recast: yes; an opened exchange: no).
    pub request_editable: bool,
    /// Wall-clock time of the shown attempt.
    pub elapsed: Option<Duration>,
    /// A cast is in flight.
    pub sending: bool,
    /// Why the shown attempt failed.
    pub error: Option<&'a str>,
    /// The request's options (`None`: the host has none).
    pub options: Option<&'a TabOptions>,
    /// The target is `https`.
    pub https: bool,
    /// The shown `3xx` can be followed by hand (`[ Follow redirect ]`).
    pub follow_offered: bool,
    /// Why "follow redirects" stopped at the shown `3xx` (QA-1849).
    pub redirect_held: Option<&'a str>,
    /// Which message pane has (or last had) focus.
    pub focus: Side,
}

/// One overview item: `name = value` and the span a click selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Escaped name.
    pub name: String,
    /// Escaped (and, for query values, url-decoded) value.
    pub value: String,
    /// The bytes it stands for.
    pub span: Span,
    /// Its value, when it has one to edit in the row.
    pub edit: Option<ValueAt>,
    /// The value's length when it is a secret: the screen shows it, the
    /// semantic tree holds its length only.
    pub secret: Option<usize>,
}

/// Whether a header, cookie or parameter called `name` holds a secret: the
/// names jobs and exports redact and those the Map card masks.
pub fn secret_name(name: &str) -> bool {
    hexe_core::redact::secret_header_name(name)
        || hexe_core::apprentice::observer::secret_name(name)
}

/// A value that can be edited in its row (P-DE-13): where it is and how its
/// place writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueAt {
    /// The value's bytes (empty for `name=`).
    pub span: Span,
    /// How the place writes a value.
    pub place: Place,
}

/// How a value is read and written where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Read decoded, written encoded (query, form, JSON, …).
    Encoded(Encoding),
    /// A cookie: read and written as it is on the wire (cookies have no
    /// encoding of their own); only a `;`, which would end it, is escaped.
    Cookie,
    /// A header value: as it is on the wire.
    Header,
}

impl Place {
    /// `raw` as the row shows it.
    pub fn read(&self, raw: &[u8]) -> Vec<u8> {
        match self {
            Place::Encoded(e) => e.decode(raw),
            Place::Cookie | Place::Header => raw.to_vec(),
        }
    }

    /// `raw` changed to read `new`; bytes that did not change stay.
    pub fn write(&self, raw: &[u8], new: &[u8]) -> Vec<u8> {
        match self {
            Place::Encoded(e) => e.rewrite(raw, new),
            Place::Cookie => Encoding::url_chars(";").apply(new),
            Place::Header => new.to_vec(),
        }
    }
}

/// The value being edited in its row (P-DE-13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueEdit {
    /// Where it is written back.
    pub at: ValueAt,
    /// The bytes that were there when the edit began.
    pub raw: Vec<u8>,
    /// What they read as.
    pub before: String,
    /// What is typed.
    pub input: LineInput,
    /// Why it could not be written, shown under the row.
    pub error: Option<String>,
    /// The tab and attempt it was opened on (QA-1848).
    pub origin: Origin,
}

impl ValueEdit {
    /// The bytes to write, `None` when nothing was changed.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        let text = self.input.text();
        (text != self.before).then(|| self.at.place.write(&self.raw, text.as_bytes()))
    }
}

/// The request overview (C.7), computed when the request changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestOverview {
    /// Query parameters.
    pub query: Vec<Item>,
    /// Body parameters (form, JSON leaves, multipart parts).
    pub body: Vec<Item>,
    /// Cookies.
    pub cookies: Vec<Item>,
    /// Headers.
    pub headers: Vec<Item>,
    /// Insertion points discovery found.
    pub points: usize,
    /// Only the first [`OVERVIEW_CAP`] bytes were read.
    pub cut: bool,
}

/// The response overview (C.7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResponseOverview {
    /// Status and reason.
    pub status: Option<(u16, String)>,
    /// `Content-Type`.
    pub content_type: Option<String>,
    /// `Content-Encoding`.
    pub encoding: Option<String>,
    /// Body bytes.
    pub body_len: usize,
    /// Whole message bytes.
    pub total_len: usize,
    /// `Set-Cookie`: names and flags, never values.
    pub set_cookies: Vec<String>,
    /// `Location`, escaped.
    pub location: Option<String>,
    /// An HTML `<title>`, escaped.
    pub title: Option<String>,
    /// Header count.
    pub headers: usize,
    /// Only the first [`OVERVIEW_CAP`] bytes were read.
    pub cut: bool,
}

/// What a selection is, for the `Selection` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionFacts {
    /// Bytes selected.
    pub len: usize,
    /// 1-based line.
    pub line: usize,
    /// 1-based column (characters).
    pub col: usize,
    /// `param.value q`, `partly …`, `not an insertion point`, `response
    /// body`.
    pub what: String,
    /// It touches a secret value ([`secret_name`]): the semantic tree holds
    /// its length only.
    pub secret: bool,
}

/// Where the selection's decode is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decode {
    /// Nothing selected (or not looked at yet).
    Idle,
    /// Waiting for the selection to settle before a worker decode.
    Waiting {
        /// The selection's identity.
        key: Key,
        /// When the job starts.
        due: Instant,
    },
    /// A worker decode runs.
    Pending {
        /// The selection's identity.
        key: Key,
        /// The engine request.
        request: RequestId,
        /// When `decoding…` shows.
        shown_at: Instant,
        /// The selected bytes (kept for the result).
        input: Vec<u8>,
    },
    /// The layers.
    Ready {
        /// The selection's identity.
        key: Key,
        /// What smart decode found.
        layers: Layers,
    },
    /// Over [`selection::MAX_INPUT`].
    TooLarge {
        /// The selection's identity.
        key: Key,
        /// Its length.
        len: usize,
    },
    /// No engine to run a large decode on.
    Unavailable {
        /// The selection's identity.
        key: Key,
    },
}

impl Decode {
    fn key(&self) -> Option<Key> {
        match self {
            Decode::Idle => None,
            Decode::Waiting { key, .. }
            | Decode::Pending { key, .. }
            | Decode::Ready { key, .. }
            | Decode::TooLarge { key, .. }
            | Decode::Unavailable { key } => Some(*key),
        }
    }
}

/// A cheap identity of a selection: side, span and the message buffer
/// (an edit makes a new buffer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    side: Side,
    span: Span,
    buf: (usize, usize),
}

impl Key {
    fn of(sel: &Sel<'_>) -> Self {
        Self {
            side: sel.side,
            span: sel.span,
            buf: buf_id(sel.msg),
        }
    }
}

fn buf_id(m: &HttpMessage) -> (usize, usize) {
    let b = m.as_bytes();
    (b.as_ptr() as usize, b.len())
}

/// The Edit decoded dialog (C.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditDialog {
    /// The selection it replaces.
    pub span: Span,
    /// The layers it encodes back through.
    pub layers: Layers,
    /// The layer whose value is edited.
    pub depth: usize,
    /// The decoded value being edited.
    pub input: LineInput,
    /// Why Apply refused, shown under the field.
    pub error: Option<String>,
    /// The tab and attempt it was opened on (QA-1848): Apply is refused
    /// on any other, even with the same bytes there.
    pub origin: Origin,
}

/// Where a dialog was opened: the host's tab and the attempt it showed
/// (`None` outside Recast).
pub type Origin = Option<(hexe_core::recast::TabId, hexe_core::recast::HistoryView)>;

impl EditDialog {
    /// The bytes that would replace the selection now, or why not.
    pub fn preview(&self) -> Result<Vec<u8>, String> {
        selection::encode_back(&self.layers, self.depth, self.input.text().as_bytes())
            .map_err(|e| refusal(&e))
    }
}

/// The copy for an encode-back refusal (C.4).
pub fn refusal(e: &selection::EncodeBackError) -> String {
    match e {
        selection::EncodeBackError::Lossy(t) => {
            format!(
                "can't encode back through {} · pick Transmute… instead",
                t.id()
            )
        }
        selection::EncodeBackError::NoLayer => "nothing to decode".to_owned(),
        selection::EncodeBackError::TooLarge => {
            "decoded value is over 4 KiB · use Transmuter".to_owned()
        }
    }
}

/// The Transmute… chain picker (C.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    /// The selection it transforms.
    pub span: Span,
    /// Which message.
    pub side: Side,
    /// The selected bytes.
    pub input: Vec<u8>,
    /// The chain so far.
    pub chain: Vec<Transform>,
    /// The filter text.
    pub filter: LineInput,
    /// The highlighted operation among [`Picker::matches`].
    pub pick: usize,
    /// The preview.
    pub preview: Preview,
    /// The buffer is read-only (Apply becomes Copy result / Open in
    /// Transmuter).
    pub read_only: bool,
    /// The tab and attempt it was opened on (QA-1848).
    pub origin: Origin,
}

/// The Transmute… preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// Nothing picked yet.
    Empty,
    /// Computed: the result or the failing step.
    Ready(Result<Vec<u8>, String>),
    /// On the blocking pool.
    Pending(RequestId),
}

impl Picker {
    /// The operations the filter matches (catalog order, hex dump left
    /// out: it is a display, not bytes to put back).
    pub fn matches(&self) -> Vec<Transform> {
        let f = self.filter.text().trim().to_ascii_lowercase();
        Transform::CATALOG
            .iter()
            .copied()
            .filter(|t| *t != Transform::HexDump)
            .filter(|t| {
                f.is_empty() || t.id().contains(&f) || t.title().to_ascii_lowercase().contains(&f)
            })
            .collect()
    }

    /// The result bytes when the preview is ready and fine.
    pub fn result(&self) -> Option<&[u8]> {
        match &self.preview {
            Preview::Ready(Ok(b)) => Some(b),
            _ => None,
        }
    }
}

/// An open Cast Settings dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    /// Edit decoded.
    Edit(EditDialog),
    /// Transmute….
    Transmute(Picker),
    /// A value edited in its row: no box, the row holds the field.
    Value(ValueEdit),
}

/// What running a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowAct {
    /// Select `span` in the editor of `side`.
    Select(Side, Span),
    /// Mark decode layer `n`.
    Layer(usize),
    /// Run an action.
    Run(Action),
}

/// How a piece of a row is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Plain text.
    Text,
    /// `text_muted`.
    Muted,
    /// A name (`http.query_name`-like role).
    Name,
    /// A value (string role).
    Value,
    /// A plain button.
    Button,
    /// A toggle that is on (bold + underlined).
    On,
    /// Disabled (`text_disabled`).
    Disabled,
    /// A status code in its colour.
    Status(u16),
    /// A warning.
    Warn,
}

/// A piece of a row; with an action it is a button or a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The text (already escaped).
    pub text: String,
    /// How it looks.
    pub tone: Tone,
    /// What a click runs.
    pub action: Option<Action>,
    /// A secret's length: the tree shows that instead of the text.
    secret: Option<usize>,
}

impl Cell {
    fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
            action: None,
            secret: None,
        }
    }

    /// The cell with its text kept out of the tree when `secret` (a value
    /// of that many bytes).
    fn hidden(mut self, secret: Option<usize>) -> Self {
        self.secret = secret;
        self
    }

    /// The text as the semantic tree holds it: a secret is its length.
    pub fn tree_text(&self) -> Cow<'_, str> {
        match self.secret {
            Some(len) => Cow::Owned(crate::apprentice::request_view::masked_len(len)),
            None => Cow::Borrowed(self.text.as_str()),
        }
    }

    fn button(text: impl Into<String>, tone: Tone, action: Action) -> Self {
        Self {
            text: text.into(),
            tone,
            action: Some(action),
            secret: None,
        }
    }
}

/// One row of a view: a muted label column and its cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The label (`Selection`, `as sent`, `url-decode`, `Query 2`).
    pub label: String,
    /// The content.
    pub cells: Vec<Cell>,
    /// What Enter (or a click on the row) runs; rows without one are not
    /// stops for the cursor.
    pub act: Option<RowAct>,
    /// The row is the marked decode layer (`▸`).
    pub marked: bool,
    /// The value the row can edit.
    pub value: Option<ValueAt>,
    /// The field after the cells while that value is edited.
    pub input: Option<LineInput>,
    /// That field holds a secret: the tree shows its length only.
    pub secret: bool,
}

impl Row {
    fn new(label: impl Into<String>, cells: Vec<Cell>) -> Self {
        Self {
            label: label.into(),
            cells,
            act: None,
            marked: false,
            value: None,
            input: None,
            secret: false,
        }
    }

    fn blank() -> Self {
        Self::new("", Vec::new())
    }

    fn with(mut self, act: RowAct) -> Self {
        self.act = Some(act);
        self
    }
}

/// The Cast Settings pane's state.
#[derive(Debug, Clone, Default)]
pub struct Pane {
    /// Open (Recast's `[ Cast Settings ]`).
    pub open: bool,
    /// Has focus.
    pub focused: bool,
    /// A view the user picked; `None` = automatic (C.2).
    pinned: Option<View>,
    /// The cursor among the shown view's selectable rows.
    cursor: usize,
    /// First row drawn.
    pub scroll: usize,
    /// The decode layer the user picked (`None`: the deepest).
    layer: Option<usize>,
    /// The selection's decode.
    pub decode: DecodeSlot,
    /// The overviews, keyed by the message buffer they were read from.
    request_view: Option<((usize, usize), RequestOverview)>,
    response_view: Option<((usize, usize), ResponseOverview)>,
    /// What the selection is, keyed by its identity.
    facts: Option<(Key, SelectionFacts)>,
    /// The open dialog.
    pub dialog: Option<Dialog>,
}

/// [`Decode`] with a default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeSlot(pub Decode);

impl Default for DecodeSlot {
    fn default() -> Self {
        Self(Decode::Idle)
    }
}

impl Pane {
    /// The dialog drawn as a box over the pane (a value is edited in its
    /// row instead).
    pub fn boxed_dialog(&self) -> Option<&Dialog> {
        self.dialog
            .as_ref()
            .filter(|d| !matches!(d, Dialog::Value(_)))
    }

    /// The selection a dialog works on touches a secret: the tree holds
    /// lengths, not text. Also when the selection is gone under it.
    pub fn selection_is_secret(&self) -> bool {
        self.facts.as_ref().is_none_or(|(_, f)| f.secret)
    }

    /// The value being edited in its row.
    pub fn value_edit(&self) -> Option<&ValueEdit> {
        match &self.dialog {
            Some(Dialog::Value(v)) => Some(v),
            _ => None,
        }
    }

    /// Opens or closes the pane; closing drops focus, pin and dialogs.
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            self.focused = false;
            self.pinned = None;
            self.dialog = None;
            self.cursor = 0;
            self.scroll = 0;
        }
    }

    /// The view shown: the pinned one, else automatic (C.2).
    pub fn view(&self, s: &Subject<'_>) -> View {
        if let Some(v) = self.pinned {
            return v;
        }
        match (s.selection.is_some(), s.focus) {
            (true, _) => View::Selection,
            (false, Side::Response) => View::Response,
            (false, Side::Request) => View::Request,
        }
    }

    /// Pins `view` (a click on its label, `1`–`4`, `←` `→`).
    pub fn pin(&mut self, view: View) {
        self.pinned = Some(view);
        self.cursor = 0;
        self.scroll = 0;
    }

    /// Keeps `view` shown (a row of it selected a span, which would flip
    /// the automatic view) without moving the cursor.
    pub fn hold(&mut self, view: View) {
        self.pinned = Some(view);
    }

    /// The decode layer marked (C.3 item 3): the user's pick, else the
    /// deepest.
    pub fn marked_layer(&self) -> Option<usize> {
        let Decode::Ready { layers, .. } = &self.decode.0 else {
            return None;
        };
        let deepest = layers.deepest()?;
        Some(self.layer.map_or(deepest, |l| l.min(deepest)))
    }

    /// The layers, when the decode of the current selection is ready.
    pub fn layers(&self) -> Option<&Layers> {
        match &self.decode.0 {
            Decode::Ready { layers, .. } => Some(layers),
            _ => None,
        }
    }

    /// Re-reads what changed in `s` (overviews, the selection's facts) and
    /// moves the selection's decode on: decodes a small selection now, arms
    /// a debounced worker decode for a large one. Returns a selection to
    /// hand to the worker when its debounce is over (`start_job`).
    pub fn sync(&mut self, s: &Subject<'_>, now: Instant) -> Option<Vec<u8>> {
        if !self.open {
            return None;
        }
        if let Some(req) = s.request {
            let id = buf_id(req);
            if self.request_view.as_ref().map(|(k, _)| *k) != Some(id) {
                self.request_view = Some((id, request_overview(req)));
            }
        } else {
            self.request_view = None;
        }
        if let Some(resp) = s.response.filter(|r| !r.is_empty()) {
            let id = buf_id(resp);
            if self.response_view.as_ref().map(|(k, _)| *k) != Some(id) {
                self.response_view = Some((id, response_overview(resp)));
            }
        } else {
            self.response_view = None;
        }
        let Some(sel) = s.selection else {
            self.decode.0 = Decode::Idle;
            self.facts = None;
            self.layer = None;
            return None;
        };
        let key = Key::of(&sel);
        if self.facts.as_ref().map(|(k, _)| *k) != Some(key) {
            self.facts = Some((key, facts(&sel)));
        }
        if self.decode.0.key() == Some(key) {
            if let Decode::Waiting { due, .. } = self.decode.0 {
                if due <= now {
                    let input = sel.msg.span_bytes(sel.span).to_vec();
                    return Some(input);
                }
            }
            return None;
        }
        self.layer = None;
        let bytes = sel.msg.span_bytes(sel.span);
        self.decode.0 = if bytes.len() > selection::MAX_INPUT {
            Decode::TooLarge {
                key,
                len: bytes.len(),
            }
        } else if let Some(layers) = Layers::quick(bytes, QUICK_DECODE) {
            Decode::Ready { key, layers }
        } else {
            Decode::Waiting {
                key,
                due: now + DEBOUNCE,
            }
        };
        None
    }

    /// The worker decode for the current selection started as `request`.
    pub fn started(&mut self, request: Option<RequestId>, input: Vec<u8>, now: Instant) {
        let Some(key) = self.decode.0.key() else {
            return;
        };
        self.decode.0 = match request {
            Some(request) => Decode::Pending {
                key,
                request,
                shown_at: now + PENDING_SHOWN,
                input,
            },
            None => Decode::Unavailable { key },
        };
    }

    /// A worker result: the decode of `request`, if it is still wanted
    /// (an answer for an older selection is dropped). True if taken.
    pub fn decoded(
        &mut self,
        request: RequestId,
        steps: &[Transform],
        outputs: &[Vec<u8>],
    ) -> bool {
        let Decode::Pending {
            key,
            request: want,
            input,
            ..
        } = &self.decode.0
        else {
            return false;
        };
        if *want != request {
            return false;
        }
        let layers = Layers::from_steps(input, steps, Some(outputs));
        self.decode.0 = Decode::Ready { key: *key, layers };
        true
    }

    /// When the host should tick the pane next (debounce, `decoding…`).
    pub fn deadline(&self) -> Option<Instant> {
        match &self.decode.0 {
            Decode::Waiting { due, .. } => Some(*due),
            _ => None,
        }
    }

    /// True while a worker decode runs long enough to say `decoding…`.
    pub fn shows_decoding(&self, now: Option<Instant>) -> bool {
        match &self.decode.0 {
            Decode::Waiting { .. } => false,
            Decode::Pending { shown_at, .. } => now.is_none_or(|n| n >= *shown_at),
            _ => false,
        }
    }

    /// The rows of `view` for `s` (`points` names the live insertion key;
    /// `now` decides whether `decoding…` shows yet).
    pub fn rows(
        &self,
        view: View,
        s: &Subject<'_>,
        points: Option<&str>,
        now: Option<Instant>,
    ) -> Vec<Row> {
        match view {
            View::Selection => self.selection_rows(s, points, now),
            View::Request => self.request_rows(s, points),
            View::Response => self.response_rows(s),
            View::Options => options_rows(s),
        }
    }

    /// The cursor's row index into `rows` (the n-th selectable row).
    pub fn cursor_row(&self, rows: &[Row]) -> Option<usize> {
        let stops: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.act.is_some())
            .map(|(i, _)| i)
            .collect();
        if stops.is_empty() {
            return None;
        }
        stops.get(self.cursor.min(stops.len() - 1)).copied()
    }

    /// Moves the cursor among the selectable rows of `rows`.
    pub fn move_cursor(&mut self, rows: &[Row], forward: bool) {
        let n = rows.iter().filter(|r| r.act.is_some()).count();
        if n == 0 {
            self.cursor = 0;
            return;
        }
        let cur = self.cursor.min(n - 1);
        self.cursor = if forward {
            (cur + 1).min(n - 1)
        } else {
            cur.saturating_sub(1)
        };
    }

    /// Puts the cursor on row `index` of `rows` (a click).
    pub fn put_cursor(&mut self, rows: &[Row], index: usize) {
        if let Some(n) = rows
            .iter()
            .take(index.saturating_add(1))
            .filter(|r| r.act.is_some())
            .count()
            .checked_sub(1)
        {
            self.cursor = n;
        }
    }

    /// Marks decode layer `n`.
    pub fn pick_layer(&mut self, n: usize) {
        self.layer = Some(n);
    }

    fn selection_rows(
        &self,
        s: &Subject<'_>,
        points: Option<&str>,
        now: Option<Instant>,
    ) -> Vec<Row> {
        let Some(sel) = s.selection else {
            let mut rows = vec![Row::new(
                "",
                vec![Cell::new(
                    "Nothing selected · select bytes in the request or response, or open the request view",
                    Tone::Muted,
                )],
            )];
            rows.push(Row::blank());
            rows.extend(self.request_rows(s, points));
            return rows;
        };
        let mut rows = Vec::new();
        let facts = self
            .facts
            .as_ref()
            .filter(|(k, _)| *k == Key::of(&sel))
            .map(|(_, f)| f.clone())
            .unwrap_or_else(|| facts(&sel));
        rows.push(Row::new(
            "Selection",
            vec![Cell::new(
                format!(
                    "{} B · line {}, col {} · {}",
                    facts.len, facts.line, facts.col, facts.what
                ),
                Tone::Text,
            )],
        ));
        let bytes = sel.msg.span_bytes(sel.span);
        let mut sent = selection::escape_display(bytes, VALUE_CHARS);
        if bytes.len() > VALUE_CHARS {
            sent.push_str(&format!("  ({} B)", bytes.len()));
        }
        let hidden = |len: usize| facts.secret.then_some(len);
        rows.push(Row::new(
            "as sent",
            vec![Cell::new(sent, Tone::Value).hidden(hidden(bytes.len()))],
        ));
        let mut has_layers = false;
        match &self.decode.0 {
            Decode::Ready { layers, .. } => {
                if layers.layers.is_empty() {
                    rows.push(Row::new(
                        "decoded",
                        vec![Cell::new("nothing to decode", Tone::Muted)],
                    ));
                }
                let marked = self.marked_layer();
                let last = layers.layers.len().saturating_sub(1);
                for (i, l) in layers.layers.iter().enumerate() {
                    has_layers = true;
                    let mut cells = vec![
                        Cell::new(selection::escape_display(&l.output, 60), Tone::Value)
                            .hidden(hidden(l.output.len())),
                        Cell::new(format!("   {} B", l.output.len()), Tone::Muted),
                    ];
                    if l.encode.is_none() {
                        cells.push(Cell::new(" · one-way", Tone::Warn));
                    }
                    if i == last {
                        cells.push(Cell::new(" · nothing left to decode", Tone::Muted));
                    }
                    let mut row = Row::new(l.decode.id(), cells).with(RowAct::Layer(i));
                    row.marked = marked == Some(i);
                    rows.push(row);
                }
            }
            Decode::TooLarge { len, .. } => rows.push(Row::new(
                "decoded",
                vec![
                    Cell::new(
                        format!(
                            "Too large to decode here · {} KiB. Select less, or ",
                            len.div_ceil(1024)
                        ),
                        Tone::Muted,
                    ),
                    Cell::button(
                        "[ Send to Transmuter ]",
                        Tone::Button,
                        Action::SendToTransmuter,
                    ),
                ],
            )),
            Decode::Pending { .. } if self.shows_decoding(now) => rows.push(Row::new(
                "decoded",
                vec![Cell::new("decoding…", Tone::Muted)],
            )),
            Decode::Unavailable { .. } => rows.push(Row::new(
                "decoded",
                vec![Cell::new(
                    "decoding needs the engine · try again",
                    Tone::Muted,
                )],
            )),
            Decode::Pending { .. } | Decode::Waiting { .. } | Decode::Idle => {
                rows.push(Row::new("decoded", vec![Cell::new("", Tone::Muted)]))
            }
        }
        rows.push(Row::blank());
        let cmd = |c: CastSettingsCmd| Action::CastSettings(c);
        let mut buttons = Vec::new();
        match sel.side {
            Side::Request if s.request_editable => buttons.push(Cell::button(
                "[ Edit decoded ]",
                if has_layers {
                    Tone::Button
                } else {
                    Tone::Disabled
                },
                cmd(CastSettingsCmd::EditDecoded),
            )),
            Side::Request => buttons.push(Cell::button(
                "[ Send to Recast to edit ]",
                Tone::Button,
                Action::SendToRecast,
            )),
            Side::Response => {}
        }
        if !buttons.is_empty() {
            buttons.push(Cell::new("  ", Tone::Text));
        }
        buttons.push(Cell::button(
            "[ Transmute… ]",
            Tone::Button,
            cmd(CastSettingsCmd::Transmute),
        ));
        buttons.push(Cell::new("  ", Tone::Text));
        buttons.push(Cell::button(
            "[ Copy decoded ]",
            if has_layers {
                Tone::Button
            } else {
                Tone::Disabled
            },
            cmd(CastSettingsCmd::CopyDecoded),
        ));
        rows.push(Row::new("", buttons));
        if sel.side == Side::Response {
            rows.push(Row::new(
                "",
                vec![Cell::new("a response cannot be edited", Tone::Muted)],
            ));
        }
        rows.push(Row::blank());
        match sel.side {
            Side::Request => rows.extend(self.request_rows(s, points)),
            Side::Response => rows.extend(self.response_rows(s)),
        }
        if sel.side == Side::Request && s.request_editable {
            rows.push(Row::blank());
            rows.push(Row::new(
                "",
                vec![Cell::new(
                    "Edit decoded changes the request: HEXE encodes it back the same way.",
                    Tone::Muted,
                )],
            ));
        }
        rows
    }

    fn request_rows(&self, s: &Subject<'_>, points: Option<&str>) -> Vec<Row> {
        if s.request.is_none_or(HttpMessage::is_empty) {
            return vec![Row::new(
                "",
                vec![Cell::new(
                    "No request here yet · Ctrl+N opens an item",
                    Tone::Muted,
                )],
            )];
        }
        let Some((_, o)) = &self.request_view else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let editing = self.value_edit();
        let selected = s
            .selection
            .filter(|sel| sel.side == Side::Request)
            .map(|sel| sel.span);
        let group = |rows: &mut Vec<Row>, title: &str, sep: &str, items: &[Item]| {
            if items.is_empty() {
                return;
            }
            let head = format!("{title} {}", items.len());
            for (i, it) in items.iter().take(GROUP_ROWS).enumerate() {
                let label = if i == 0 { head.clone() } else { String::new() };
                let mut row = Row::new(
                    label,
                    vec![
                        Cell::new(it.name.clone(), Tone::Name),
                        Cell::new(sep, Tone::Muted),
                    ],
                )
                .with(RowAct::Select(Side::Request, it.span));
                row.value = it.edit.clone().filter(|_| s.request_editable);
                let edit = editing.filter(|e| row.value.as_ref() == Some(&e.at));
                if let Some(e) = edit {
                    row.input = Some(e.input.clone());
                    row.secret = it.secret.is_some();
                    rows.push(row);
                    if let Some(why) = &e.error {
                        rows.push(Row::new("", vec![Cell::new(why.clone(), Tone::Warn)]));
                    }
                    continue;
                }
                row.cells
                    .push(Cell::new(it.value.clone(), Tone::Value).hidden(it.secret));
                // The selected row says that a click on it now edits.
                if row.value.is_some() && selected == Some(it.span) {
                    row.cells.push(Cell::new("  ", Tone::Text));
                    row.cells.push(Cell::new("[ Edit value ]", Tone::Button));
                }
                rows.push(row);
            }
            if items.len() > GROUP_ROWS {
                rows.push(Row::new(
                    "",
                    vec![Cell::new(
                        format!("… {} more", items.len() - GROUP_ROWS),
                        Tone::Muted,
                    )],
                ));
            }
        };
        group(&mut rows, "Query", " = ", &o.query);
        group(&mut rows, "Body", " = ", &o.body);
        group(&mut rows, "Cookies", " = ", &o.cookies);
        group(&mut rows, "Headers", ": ", &o.headers);
        let hint = match points {
            Some(k) => format!("{k} reveals them"),
            None => "reveal them".to_owned(),
        };
        rows.push(
            Row::new(
                format!("Points {}", o.points),
                vec![Cell::new(hint, Tone::Muted)],
            )
            .with(RowAct::Run(Action::Insertion(
                crate::action::InsertionCmd::Toggle,
            ))),
        );
        if o.cut {
            rows.push(Row::new(
                "",
                vec![Cell::new("first 1 MiB only", Tone::Muted)],
            ));
        }
        rows
    }

    fn response_rows(&self, s: &Subject<'_>) -> Vec<Row> {
        if s.sending {
            return vec![Row::new(
                "",
                vec![Cell::new("Waiting for the response…", Tone::Muted)],
            )];
        }
        if let Some(e) = s.error {
            let first = e.lines().next().unwrap_or_default();
            return vec![Row::new(
                "",
                vec![Cell::new(
                    format!(
                        "The last cast failed · {}",
                        selection::escape_display(first.as_bytes(), 120)
                    ),
                    Tone::Warn,
                )],
            )];
        }
        let Some((_, o)) = &self.response_view else {
            return vec![Row::new(
                "",
                vec![Cell::new("No response yet · cast the request", Tone::Muted)],
            )];
        };
        let mut rows = Vec::new();
        if let Some((code, reason)) = &o.status {
            rows.push(Row::new(
                "Status",
                vec![
                    Cell::new(code.to_string(), Tone::Status(*code)),
                    Cell::new(format!(" {reason}"), Tone::Text),
                ],
            ));
        }
        if let Some(t) = &o.content_type {
            rows.push(Row::new("Type", vec![Cell::new(t.clone(), Tone::Text)]));
        }
        rows.push(Row::new(
            "Size",
            vec![Cell::new(
                format!("{} B ({} B with headers)", o.body_len, o.total_len),
                Tone::Text,
            )],
        ));
        if let Some(d) = s.elapsed {
            rows.push(Row::new(
                "Time",
                vec![Cell::new(format!("{} ms", d.as_millis()), Tone::Text)],
            ));
        }
        if let Some(enc) = &o.encoding {
            rows.push(Row::new(
                "",
                vec![Cell::new(
                    format!("Content-Encoding: {enc} · open the render view for the decoded body"),
                    Tone::Muted,
                )],
            ));
        }
        for (i, c) in o.set_cookies.iter().enumerate() {
            let label = if i == 0 {
                format!("Set-Cookie {}", o.set_cookies.len())
            } else {
                String::new()
            };
            rows.push(Row::new(label, vec![Cell::new(c.clone(), Tone::Name)]));
        }
        if let Some(loc) = &o.location {
            let mut cells = vec![Cell::new(format!("→ {loc}"), Tone::Text)];
            if s.follow_offered {
                cells.push(Cell::new("  ", Tone::Text));
                cells.push(Cell::button(
                    "[ Follow redirect ]",
                    Tone::Button,
                    Action::RecastFollowRedirect,
                ));
            }
            let mut row = Row::new("Redirect", cells);
            if s.follow_offered {
                row = row.with(RowAct::Run(Action::RecastFollowRedirect));
            }
            rows.push(row);
            if let Some(why) = s.redirect_held {
                // An excluded hop is refused by hand too: nothing asks.
                let then = if why.ends_with(hexe_core::recast::HELD_EXCLUDED) {
                    ""
                } else {
                    " · Follow asks first"
                };
                rows.push(Row::new(
                    "",
                    vec![Cell::new(format!("not followed · {why}{then}"), Tone::Warn)],
                ));
            }
        }
        if let Some(t) = &o.title {
            rows.push(Row::new("Title", vec![Cell::new(t.clone(), Tone::Text)]));
        }
        rows.push(Row::new(format!("Headers {}", o.headers), Vec::new()));
        if o.cut {
            rows.push(Row::new(
                "",
                vec![Cell::new("first 1 MiB only", Tone::Muted)],
            ));
        }
        rows
    }
}

/// The effective HTTP version choice: `true` for HTTP/2.
pub fn wants_h2(options: &TabOptions, request: Option<&HttpMessage>) -> bool {
    match options.protocol {
        ProtocolPreference::Http2 => true,
        ProtocolPreference::Http1 => false,
        ProtocolPreference::AsWritten => {
            request.and_then(HttpMessage::version) == Some(hexe_core::http::HttpVersion::Http2)
        }
    }
}

/// True when redirects are followed directly.
pub fn follows(options: &TabOptions) -> bool {
    options.follow_redirects != RedirectPolicy::Never
}

/// The options view (user decision b): HTTP version and follow redirects.
fn options_rows(s: &Subject<'_>) -> Vec<Row> {
    let Some(o) = s.options else {
        return vec![Row::new(
            "",
            vec![Cell::new(
                "No request here yet · Ctrl+N opens an item",
                Tone::Muted,
            )],
        )];
    };
    let cmd = Action::CastSettings;
    let h2 = wants_h2(o, s.request);
    let chip = |on: bool| if on { Tone::On } else { Tone::Button };
    let mut rows = vec![Row::new(
        "HTTP version",
        vec![
            Cell::button("HTTP/1.1", chip(!h2), cmd(CastSettingsCmd::SetHttp2(false))),
            Cell::new("  ", Tone::Text),
            Cell::button("HTTP/2", chip(h2), cmd(CastSettingsCmd::SetHttp2(true))),
        ],
    )
    .with(RowAct::Run(cmd(CastSettingsCmd::HttpVersion)))];
    let note = match (h2, s.https, o.protocol) {
        (true, false, _) => "HTTP/2 needs https (ALPN h2) · this target is sent HTTP/1.1",
        (true, true, _) => "falls back to HTTP/1.1 when the server does not offer h2",
        (false, _, ProtocolPreference::AsWritten) => "as the request line says",
        (false, _, _) => "sent as HTTP/1.1 text, byte for byte",
    };
    rows.push(Row::new(
        "",
        vec![Cell::new(
            note,
            if h2 && !s.https {
                Tone::Warn
            } else {
                Tone::Muted
            },
        )],
    ));
    rows.push(Row::blank());
    let on = follows(o);
    rows.push(
        Row::new(
            "Follow redirects",
            vec![
                Cell::button("on", chip(on), cmd(CastSettingsCmd::SetFollow(true))),
                Cell::new("  ", Tone::Text),
                Cell::button("off", chip(!on), cmd(CastSettingsCmd::SetFollow(false))),
            ],
        )
        .with(RowAct::Run(cmd(CastSettingsCmd::FollowRedirects))),
    );
    let note = match o.follow_redirects {
        RedirectPolicy::Never => {
            "a 3xx offers [ Follow redirect ] · one hop per click, scope checked".to_owned()
        }
        RedirectPolicy::Always => format!("followed directly · at most {} hops", o.max_redirects),
        RedirectPolicy::SameOrigin => {
            format!(
                "followed directly, same origin only · at most {} hops",
                o.max_redirects
            )
        }
    };
    rows.push(Row::new("", vec![Cell::new(note, Tone::Muted)]));
    rows.push(Row::blank());
    rows.push(Row::new(
        "",
        vec![Cell::new("Saved with this tab.", Tone::Muted)],
    ));
    rows
}

/// What `sel` is: length, position and the insertion taxonomy.
pub fn facts(sel: &Sel<'_>) -> SelectionFacts {
    let bytes = sel.msg.as_bytes();
    let start = sel.span.start.min(bytes.len());
    let before = bytes.get(..start).unwrap_or_default();
    let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
    let line_start = before
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let col = String::from_utf8_lossy(bytes.get(line_start..start).unwrap_or_default())
        .chars()
        .count()
        + 1;
    let what = match sel.side {
        Side::Request => request_what(sel.msg, sel.span),
        Side::Response => response_what(sel.msg, sel.span),
    };
    SelectionFacts {
        len: sel.span.len(),
        line,
        col,
        what,
        secret: touches_secret(sel),
    }
}

/// True when the selection holds a byte of a secret value
/// ([`secret_spans`]).
fn touches_secret(sel: &Sel<'_>) -> bool {
    secret_spans(sel.msg, OVERVIEW_CAP)
        .iter()
        .any(|v| v.start < sel.span.end && sel.span.start < v.end)
}

/// Where `msg` holds secret values: credential headers, cookies, and query
/// and body parameters with a secret's name ([`secret_name`]). The body of
/// a request over `cap` bytes, whose names nobody looks at, counts whole.
pub fn secret_spans(msg: &HttpMessage, cap: usize) -> Vec<Span> {
    let mut out: Vec<Span> = msg
        .headers()
        .iter()
        .filter(|h| secret_name(&msg.span_text(h.name)))
        .map(|h| h.value)
        .collect();
    if msg.kind() == MessageKind::Response {
        return out;
    }
    out.extend(
        msg.query_params()
            .iter()
            .filter(|p| secret_name(&msg.span_text(p.name)))
            .filter_map(|p| p.value),
    );
    if msg.len() > cap {
        out.push(msg.body_span());
        return out;
    }
    let found = discover_with(msg, DiscoverOptions::default());
    out.extend(
        found
            .points
            .iter()
            .filter(|p| secret_name(&p.name))
            .map(|p| p.span),
    );
    out
}

/// `param.value q` / `partly param.value q` / `not an insertion point`.
fn request_what(msg: &HttpMessage, span: Span) -> String {
    if msg.len() > OVERVIEW_CAP {
        return "not looked at (over 1 MiB)".to_owned();
    }
    let found = discover_with(
        msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: false,
        },
    );
    let label = |p: &hexe_core::insertion::InsertionPoint| {
        format!(
            "{} {}",
            p.context.taxonomy(),
            selection::escape_display(p.name.as_bytes(), 40)
        )
    };
    if let Some(p) = found
        .points
        .iter()
        .find(|p| p.span.start <= span.start && span.end <= p.span.end)
    {
        return label(p);
    }
    if let Some(p) = found
        .points
        .iter()
        .find(|p| p.span.start < span.end && span.start < p.span.end)
    {
        return format!("partly {}", label(p));
    }
    "not an insertion point".to_owned()
}

/// `response body` / `response header Set-Cookie`.
fn response_what(msg: &HttpMessage, span: Span) -> String {
    let body = msg.body_span();
    if span.start >= body.start && !body.is_empty() {
        return "response body".to_owned();
    }
    for h in msg.headers() {
        if h.line.start <= span.start && span.start <= h.line.end {
            let name = selection::escape_display(msg.span_bytes(h.name), 40);
            return format!("response header {name}");
        }
    }
    "response head".to_owned()
}

/// The message `m`, or its first [`OVERVIEW_CAP`] bytes.
fn capped(m: &HttpMessage) -> (HttpMessage, bool) {
    if m.len() <= OVERVIEW_CAP {
        return (m.clone(), false);
    }
    let head = m
        .as_bytes()
        .get(..OVERVIEW_CAP)
        .unwrap_or_default()
        .to_vec();
    (HttpMessage::new(m.kind(), head), true)
}

fn esc(b: &[u8]) -> String {
    selection::escape_display(b, 60)
}

/// The request overview of `req` (C.7).
pub fn request_overview(req: &HttpMessage) -> RequestOverview {
    let (msg, cut) = capped(req);
    // A row shows its value as its place reads it, which is what is edited.
    // One that runs into the cap is a part: edited, its rest would stay
    // behind the new text.
    let part = |v: Span| cut && v.end >= msg.len();
    let item = |name: String, pair: Span, value: Option<Span>, place: Place| Item {
        secret: value
            .filter(|_| place == Place::Cookie || secret_name(&name))
            .map(|v| v.len()),
        name,
        value: value
            .map(|v| esc(&place.read(msg.span_bytes(v))))
            .unwrap_or_default(),
        span: value.filter(|v| !v.is_empty()).unwrap_or(pair),
        edit: value
            .filter(|v| !part(*v))
            .map(|span| ValueAt { span, place }),
    };
    let form = || Place::Encoded(Encoding::UrlForm);
    let query = msg
        .query_params()
        .iter()
        .map(|p| item(esc(msg.span_bytes(p.name)), p.span, p.value, form()))
        .collect();
    let found = discover_with(&msg, DiscoverOptions::default());
    let body = found
        .points
        .iter()
        .filter(|p| p.context.taxonomy().starts_with("body."))
        .map(|p| {
            let place = Place::Encoded(p.encoding.clone());
            item(esc(p.name.as_bytes()), p.span, Some(p.span), place)
        })
        .collect();
    let cookies = msg
        .cookies()
        .iter()
        .map(|c| {
            let name = esc(msg.span_bytes(c.pair.name));
            item(name, c.pair.span, c.pair.value, Place::Cookie)
        })
        .collect();
    let headers = msg
        .headers()
        .iter()
        .map(|h| {
            let name = selection::escape_display(msg.span_bytes(h.name), 40);
            // A line without a colon has no value.
            let value = h.separator.map(|_| h.value);
            item(name, h.line, value, Place::Header)
        })
        .collect();
    let points = discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: false,
        },
    )
    .points
    .len();
    RequestOverview {
        query,
        body,
        cookies,
        headers,
        points,
        cut,
    }
}

/// The response overview of `resp` (C.7): never a cookie value.
pub fn response_overview(resp: &HttpMessage) -> ResponseOverview {
    let (msg, cut) = capped(resp);
    let status = msg.status_code().map(|c| {
        let reason = msg
            .status_line()
            .and_then(|s| s.reason)
            .map(|r| selection::escape_display(msg.span_bytes(r), 40))
            .unwrap_or_default();
        (c, reason)
    });
    let header = |n: &str| {
        msg.header_value(n)
            .map(|v| selection::escape_display(v, 80))
    };
    let set_cookies = msg
        .set_cookies()
        .iter()
        .map(|c| {
            let mut s = esc(msg.span_bytes(c.pair.name));
            for a in &c.attributes {
                let name = String::from_utf8_lossy(msg.span_bytes(a.name)).to_ascii_lowercase();
                if matches!(name.trim(), "httponly" | "secure") || name.trim() == "samesite" {
                    s.push_str(" · ");
                    s.push_str(&esc(msg.span_bytes(a.span)));
                }
            }
            s
        })
        .collect();
    ResponseOverview {
        status,
        content_type: header("content-type"),
        encoding: header("content-encoding"),
        body_len: resp.body().len(),
        total_len: resp.len(),
        set_cookies,
        location: header("location"),
        title: html_title(msg.body()),
        headers: msg.headers().len(),
        cut,
    }
}

/// An HTML `<title>` in the first 64 KiB of `body`, escaped and capped at
/// 80 characters.
fn html_title(body: &[u8]) -> Option<String> {
    let head = body.get(..body.len().min(64 * 1024)).unwrap_or(body);
    let lower = head.to_ascii_lowercase();
    let open = lower.windows(6).position(|w| w == b"<title")?;
    let after = open + lower.get(open..)?.iter().position(|&b| b == b'>')? + 1;
    let close = after
        + lower
            .get(after..)?
            .windows(8)
            .position(|w| w == b"</title>")?;
    let text = head.get(after..close)?;
    let shown = selection::escape_display(text.trim_ascii(), 80);
    (!shown.is_empty()).then_some(shown)
}

#[cfg(test)]
mod tests;
