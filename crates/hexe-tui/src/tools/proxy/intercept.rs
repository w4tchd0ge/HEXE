//! Held (B3): the messages that wait for the user, the layout "Kinds"
//! (`docs/ux/intercept.md`).
//!
//! ```text
//!  ← Places          Held │  Forward these 44   Let this kind pass   Drop 44
//!  Stopped         oldest │ ─ GET /api/poll · 44 ──│  ▶ Forward   [ ] stop …
//! ▸ GET  /api/poll 44 12s │ ▸ GET /api/poll?t=1 12s│ ━ ▸ Request ━━━━━━━━━━
//!  •POST /api/cart     9s │   GET /api/poll?t=2 11s│ GET /api/poll?t=1 HTTP…
//! ```
//!
//! Held messages are listed by kind ([`super::held`]). The **current** one
//! is the one in the editor: the oldest unless the user picked another.
//! When it leaves, the view moves on to the next of its kind, else to the
//! message after it. Every edited message keeps its own editor, so
//! switching between them keeps edits (unedited ones are loaded again when
//! they are shown again, which bounds memory); an unmodified message is
//! forwarded as `None`, an edited one with its exact bytes.
//!
//! The queue mirror follows the engine's notices (`InterceptQueued`,
//! `InterceptResolved`, `InterceptToggled`) and is reconciled with the
//! engine on attach and on `Resync` (notices are droppable). Engine calls go
//! through [`InterceptApi`] so state tests can use a fake.
//!
//! Nothing here moves focus to another tool: a queued message only updates
//! the counts and (from other tools) a toast the app shows.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::intercept::{
    forward_length_update, update_forward_length, InterceptAction, InterceptError, InterceptHandle,
    InterceptId, InterceptKind, InterceptSummary, LengthUpdate, Pass, PassId, PassRule,
    RequestKind, SeenKind,
};
use hexe_core::net::h1::{self, FrameError, Framing};
use hexe_core::net::{h2conv, parse_authority, Scheme, Target};
use hexe_core::proxy::ExchangeId;
use hexe_core::websocket::WsDirection;

use super::actions::InterceptCmd;
use super::columns;
use super::held::{self, Change, Group, Groups, Line, Passing};
use crate::action::Action;
use crate::editor::{Editor, EditorOptions, EditorOutcome, EditorView, ViewMode};
use crate::engine::{EngineNotice, ListenerState};
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::toast::ToastLevel;
use crate::tools::{
    AppRequest, Hint, PaneSet, PaneSpec, Split, ToolCx, HINT_INTERCEPT, HINT_TO_RECAST,
};
use crate::ui::ellipsize;
use crate::ui::roles::message::find::Subject as FindSubject;
use crate::ui::roles::message::Find;

/// Pane indices of the intercept view.
pub const MESSAGE: usize = 0;
/// The kinds list (on the left bar, or under the message).
pub const QUEUE: usize = 1;
/// The messages of the shown one's kind, when they have a table.
pub const MEMBERS: usize = 2;
/// The request a held response answers.
pub const ANSWERS: usize = 3;

/// Layout-note slot of the message editor (distinct from the history
/// view's slots, so a stale note can never reach the wrong editor).
pub const SLOT_EDITOR: usize = 10;
/// Layout-note slot of the kinds list's row area.
pub const SLOT_QUEUE: usize = 11;
/// Layout-note slot of the left-bar page (its presence says it is drawn).
pub const SLOT_PAGE: usize = 12;
/// Layout-note slot of the members table's row area.
pub const SLOT_MEMBERS: usize = 13;
/// Layout-note slot of the answered request's editor.
pub const SLOT_ANSWERS: usize = 14;
/// Layout-note slot of the view's whole area.
pub const SLOT_VIEW: usize = 15;
/// Layout-note slot of the chooser's row area.
pub const SLOT_SEEN: usize = 16;

/// Messages larger than this are not edited in place: the editor would
/// index and highlight every byte on the UI thread. They are shown cut to
/// [`super::VIEW_LIMIT`], read-only, and forwarded unmodified.
pub const EDIT_LIMIT: usize = 1024 * 1024;

/// How long to wait before re-checking a deferred re-highlight.
const RESTYLE_POLL: Duration = Duration::from_millis(320);
/// Shortest wait before polling a background highlight again.
const MIN_POLL: Duration = Duration::from_millis(16);

/// How long a verb is held back after what it acts on changed (QA-3124):
/// the button stays under the pointer while the message behind it is
/// another, so the second half of a double click would send something
/// nobody has read. [`Hold`] says which verbs.
pub const SETTLE: Duration = Duration::from_millis(400);

/// What is held back for [`SETTLE`] after a change, each with the ones
/// before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Hold {
    /// Clicks: the user's own command brought the next message up.
    Clicks,
    /// Also the keys that send or drop a set: they just did.
    Bulk,
    /// Every key that sends, drops or lets pass: the message was replaced
    /// by itself, and the key may have been meant for the one before.
    Keys,
}

/// Most edits kept after their message left the queue without them
/// (QA-3125). Past this the oldest goes, and a toast says so.
pub const MAX_KEPT: usize = 20;

/// How often the waits on screen move on while something is held.
const SECOND: Duration = Duration::from_secs(1);
/// How long after traffic the counts of what passes are read again.
const RECOUNT: Duration = Duration::from_millis(300);
/// Requests whose changed lines are remembered for their response.
const MAX_SENT: usize = 64;

/// Toast budget in cells, measured with the longest key labels (shell spec
/// section 5).
pub const TOAST_CELLS: u16 = 44;

const HINT_FORWARD: Hint = Hint::new(Action::Forward, "forward");
const HINT_DROP: Hint = Hint::new(Action::Drop, "drop");

/// Status-bar hints, chosen by state ([`InterceptView::hints`], intercept
/// spec section 8): Forward and Drop only while something is pending.
/// Message pane, a request loaded.
const HINTS_REQUEST: &[Hint] = &[HINT_FORWARD, HINT_DROP, HINT_TO_RECAST, HINT_INTERCEPT];
/// Message pane, a request loaded with a selection (editor spec §9 #8).
const HINTS_REQUEST_SELECTION: &[Hint] = &[
    Hint::new(Action::ExpandSelection, "expand"),
    HINT_FORWARD,
    HINT_DROP,
    HINT_TO_RECAST,
    HINT_INTERCEPT,
];
/// Message pane, a response (Send to Recast would only toast).
const HINTS_RESPONSE: &[Hint] = &[HINT_FORWARD, HINT_DROP, HINT_INTERCEPT];
const HINT_FIX_LENGTH: Hint = Hint::new(Action::FixContentLength, "fix length");
/// The message pane while Fix Content-Length would cure the framing
/// warning (C5).
pub(crate) const HINTS_FIXABLE: &[Hint] =
    &[HINT_FORWARD, HINT_FIX_LENGTH, HINT_DROP, HINT_INTERCEPT];
/// Message pane, a response with a selection.
const HINTS_RESPONSE_SELECTION: &[Hint] = &[
    Hint::new(Action::ExpandSelection, "expand"),
    HINT_FORWARD,
    HINT_DROP,
    HINT_INTERCEPT,
];
/// Pending pane with items.
const HINTS_QUEUE: &[Hint] = &[
    HINT_FORWARD,
    HINT_DROP,
    Hint::new(Action::Confirm, "edit"),
    HINT_INTERCEPT,
];
/// Either pane with nothing pending.
const HINTS_EMPTY: &[Hint] = &[HINT_INTERCEPT];

/// The panes. Empty-state copy depends on the intercept state, so it is
/// chosen at render time ([`InterceptView::empty_lines`]); `empty` here is
/// the "off" copy. Hints follow state too ([`InterceptView::hints`]).
pub const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Message",
        context: Context::Editor,
        empty: OFF_COPY,
        hints: HINTS_EMPTY,
    },
    PaneSpec {
        title: "Kinds",
        context: Context::List,
        empty: &["Nothing held"],
        hints: HINTS_EMPTY,
    },
    PaneSpec {
        title: "Messages",
        context: Context::List,
        empty: &["Nothing held"],
        hints: HINTS_EMPTY,
    },
    PaneSpec {
        title: "Its request",
        context: Context::Editor,
        empty: &["Nothing held"],
        hints: HINTS_EMPTY,
    },
];

/// Intercept off, nothing queued.
const OFF_COPY: &[&str] = &[
    "Intercept is off",
    "{proxy.intercept_toggle} turns it on",
    "Requests then wait here to be edited",
];
/// Intercept on, nothing queued.
const WAITING_COPY: &[&str] = &[
    "Intercept is on",
    "Waiting for requests to {proxy.listener}",
    "{proxy.intercept_toggle} turns it off",
];
/// Intercept on (responses too), nothing queued.
const WAITING_RESPONSES_COPY: &[&str] = &[
    "Intercept is on",
    "Waiting for requests and responses",
    "{proxy.intercept_toggle} turns it off",
];

/// What the view needs from the engine's intercept queue
/// ([`InterceptHandle`] is the real one). Every call is a short lock.
pub trait InterceptApi {
    /// Whether intercept is on.
    fn is_enabled(&self) -> bool;
    /// Flips intercept; returns the new state. Off releases everything.
    fn toggle(&self) -> bool;
    /// Whether responses are intercepted.
    fn intercepts_responses(&self) -> bool;
    /// Turns response interception on or off.
    fn set_intercept_responses(&self, on: bool);
    /// The queue, oldest first.
    fn pending(&self) -> Vec<InterceptSummary>;
    /// The parked message, if still queued.
    fn get(&self, id: InterceptId) -> Option<HttpMessage>;
    /// Forwards `id`, unmodified (`None`) or as `edited`, and says how the
    /// engine updated its `Content-Length`, if it did.
    fn forward(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
    ) -> Result<Option<LengthUpdate>, InterceptError>;
    /// Drops `id` (the client connection is closed).
    fn drop(&self, id: InterceptId) -> Result<(), InterceptError>;
    /// Whether WebSocket messages going `dir` are intercepted (B5).
    fn intercepts_ws(&self, _dir: WsDirection) -> bool {
        false
    }
    /// Turns WebSocket interception for `dir` on or off.
    fn set_intercept_ws(&self, _dir: WsDirection, _on: bool) {}
    /// [`Self::forward`]; with `stop_response` the response to it stops.
    fn forward_with(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
        _stop_response: bool,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        self.forward(id, edited)
    }
    /// The request the held response `id` answers, as it was sent.
    fn request_of(&self, _id: InterceptId) -> Option<HttpMessage> {
        None
    }
    /// Lets what `rule` matches pass from now on.
    fn add_pass(&self, _rule: PassRule) -> Result<PassId, InterceptError> {
        Err(InterceptError::TooManyPasses(0))
    }
    /// Takes a pass rule back.
    fn remove_pass(&self, _id: PassId) -> bool {
        false
    }
    /// The pass rules in force.
    fn passes(&self) -> Vec<Pass> {
        Vec::new()
    }
    /// The kinds of request seen lately, the most recent first.
    fn seen_kinds(&self) -> Vec<SeenKind> {
        Vec::new()
    }
    /// Makes a kind stop although new ones pass.
    fn stop_kind(&self, _kind: RequestKind) {}
    /// Whether kinds nobody chose yet stop.
    fn stops_new(&self) -> bool {
        true
    }
    /// Lets kinds nobody chose yet pass, or not.
    fn set_stops_new(&self, _on: bool) {}
    /// Requests that passed because their kind was new.
    fn passed_new(&self) -> u64 {
        0
    }
    /// Requests the rules let pass.
    fn passed_by_rules(&self) -> u64 {
        0
    }
    /// Whether requests for static files pass.
    fn static_files_pass(&self) -> bool {
        true
    }
    /// Lets requests for static files pass, or not; false if that failed.
    fn set_static_files_pass(&self, _pass: bool) -> bool {
        false
    }
}

impl InterceptApi for InterceptHandle {
    fn is_enabled(&self) -> bool {
        InterceptHandle::is_enabled(self)
    }
    fn toggle(&self) -> bool {
        InterceptHandle::toggle(self)
    }
    fn intercepts_responses(&self) -> bool {
        InterceptHandle::intercepts_responses(self)
    }
    fn set_intercept_responses(&self, on: bool) {
        InterceptHandle::set_intercept_responses(self, on);
    }
    fn pending(&self) -> Vec<InterceptSummary> {
        InterceptHandle::pending(self)
    }
    fn get(&self, id: InterceptId) -> Option<HttpMessage> {
        InterceptHandle::get(self, id)
    }
    fn forward(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        InterceptHandle::forward_reporting(self, id, edited)
    }
    fn drop(&self, id: InterceptId) -> Result<(), InterceptError> {
        InterceptHandle::drop(self, id)
    }
    fn intercepts_ws(&self, dir: WsDirection) -> bool {
        InterceptHandle::intercepts_ws(self, dir)
    }
    fn set_intercept_ws(&self, dir: WsDirection, on: bool) {
        InterceptHandle::set_intercept_ws(self, dir, on);
    }
    fn forward_with(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
        stop_response: bool,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        InterceptHandle::forward_with(self, id, edited, stop_response)
    }
    fn request_of(&self, id: InterceptId) -> Option<HttpMessage> {
        InterceptHandle::request_of(self, id)
    }
    fn add_pass(&self, rule: PassRule) -> Result<PassId, InterceptError> {
        InterceptHandle::add_pass(self, rule)
    }
    fn remove_pass(&self, id: PassId) -> bool {
        InterceptHandle::remove_pass(self, id)
    }
    fn passes(&self) -> Vec<Pass> {
        InterceptHandle::passes(self)
    }
    fn seen_kinds(&self) -> Vec<SeenKind> {
        InterceptHandle::seen_kinds(self)
    }
    fn stop_kind(&self, kind: RequestKind) {
        InterceptHandle::stop_kind(self, kind);
    }
    fn stops_new(&self) -> bool {
        InterceptHandle::stops_new(self)
    }
    fn set_stops_new(&self, on: bool) {
        InterceptHandle::set_stops_new(self, on);
    }
    fn passed_new(&self) -> u64 {
        InterceptHandle::passed_new(self)
    }
    fn passed_by_rules(&self) -> u64 {
        InterceptHandle::passed_by_rules(self)
    }
    fn static_files_pass(&self) -> bool {
        InterceptHandle::static_files_pass(self)
    }
    fn set_static_files_pass(&self, pass: bool) -> bool {
        match InterceptHandle::set_static_files_pass(self, pass) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "the static file rule was not changed");
                false
            }
        }
    }
}

/// One viewed queue item: the parked bytes and the editor over them.
pub struct Loaded {
    /// The message as parked (all of it).
    pub original: HttpMessage,
    /// The editor (over a cut, read-only copy when `too_large`).
    pub editor: Editor,
    /// Larger than [`EDIT_LIMIT`]: shown cut, forwarded unmodified.
    pub too_large: bool,
    /// The framing warning for the editor's bytes, if they mismatch.
    pub warning: Option<String>,
    /// Fix Content-Length would cure the warning (C5): the border names
    /// its key.
    pub fixable: bool,
    /// What the engine's `Content-Length` update on forward would change
    /// in the edit (user request 2026-12-15), whether or not it is on.
    pub length_update: Option<LengthUpdate>,
    /// Request method, for response framing (`HEAD` has no body).
    method: String,
    /// A WebSocket message: plain bytes, no HTTP framing.
    ws: bool,
    /// The bottom bar's find state (the message role's; F5).
    pub find: Find,
    /// What the edit changed.
    pub change: Option<Change>,
    /// The message as it came, read-only, while that is what is shown.
    pub before: Option<Editor>,
    /// For a response, the request it answers, as it was sent (read-only).
    pub answers: Option<Editor>,
}

impl Loaded {
    /// The bottom bar's find state and what it acts on: the editor, the
    /// bytes searched (all of the parked message, also where the editor
    /// shows a cut of it) and whether a replace is allowed.
    pub fn find_parts(&mut self) -> (&mut Find, FindSubject<'_>) {
        let hay = if self.too_large {
            self.original.raw().clone()
        } else {
            self.editor.message().raw().clone()
        };
        (
            &mut self.find,
            FindSubject {
                editor: &mut self.editor,
                hay,
                editable: !self.too_large,
            },
        )
    }

    /// What the bottom bar says of the message: its size as it stands.
    pub fn bar_meta(&self) -> crate::ui::roles::message::find::Meta {
        let size = if self.too_large {
            self.original.len()
        } else {
            self.editor.message().len()
        };
        crate::ui::roles::message::find::Meta { size, time: None }
    }
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("len", &self.original.len())
            .field("too_large", &self.too_large)
            .field("edited", &self.is_edited())
            .finish_non_exhaustive()
    }
}

impl Loaded {
    fn new(msg: HttpMessage, summary: &InterceptSummary, scroll_lines: u16) -> Self {
        let too_large = msg.len() > EDIT_LIMIT;
        let ws = summary.kind.is_ws();
        let shown = if too_large {
            msg.first_bytes(super::VIEW_LIMIT)
        } else {
            msg.clone()
        };
        // Editable message panes show line numbers (intercept spec
        // section 5); wrap stays on so a long Cookie keeps its tail visible.
        let editor = Editor::new(shown).with_options(EditorOptions {
            read_only: too_large,
            wrap: true,
            line_numbers: true,
            // The position row is drawn in the pane's bottom border
            // (UX editor review request 8).
            show_status: false,
            scroll_lines,
            // A WebSocket payload is not an HTTP message: plain bytes
            // (non-UTF-8 as `\xNN`, still editable).
            mode: if ws { ViewMode::Text } else { ViewMode::Http },
            ..EditorOptions::default()
        });
        let mut l = Self {
            original: msg,
            editor,
            too_large,
            warning: None,
            fixable: false,
            length_update: None,
            find: Find::default(),
            change: None,
            before: None,
            answers: None,
            method: summary.method.clone(),
            ws,
        };
        l.refresh_warning();
        l
    }

    /// A read-only view of `msg`, cut like a message too large to edit.
    fn read_only(msg: &HttpMessage, scroll_lines: u16, ws: bool) -> Editor {
        let shown = if msg.len() > EDIT_LIMIT {
            HttpMessage::new(msg.kind(), msg.raw().slice(..super::VIEW_LIMIT))
        } else {
            msg.clone()
        };
        Editor::new(shown).with_options(EditorOptions {
            read_only: true,
            wrap: true,
            line_numbers: true,
            show_status: false,
            scroll_lines,
            mode: if ws { ViewMode::Text } else { ViewMode::Http },
            ..EditorOptions::default()
        })
    }

    /// Shows the message before the edit, or as it is now again.
    fn toggle_before(&mut self) {
        self.before = match self.before {
            Some(_) => None,
            None => {
                let lines = self.editor.options().scroll_lines;
                Some(Self::read_only(&self.original, lines, self.ws))
            }
        };
    }

    /// The editor on screen: the edit, or the message before it.
    pub fn shown(&self) -> &Editor {
        self.before.as_ref().unwrap_or(&self.editor)
    }

    /// True if the editor's bytes differ from the parked message.
    pub fn is_edited(&self) -> bool {
        !self.too_large && self.editor.message().as_bytes() != self.original.as_bytes()
    }

    /// The bytes to forward: `Some` only when edited.
    fn edits(&self) -> Option<HttpMessage> {
        self.is_edited().then(|| self.editor.message().clone())
    }

    /// The message as it would be forwarded now.
    pub fn current(&self) -> &HttpMessage {
        if self.too_large {
            &self.original
        } else {
            self.editor.message()
        }
    }

    /// Only edits can misframe: an unedited message is relayed as the
    /// proxy framed it when reading it (lenient upstream chunking, HTTP/2
    /// bodies without `Content-Length`), so it never gets a warning.
    fn refresh_warning(&mut self) {
        let (change, marks) = match self.is_edited() {
            true => Change::between(&self.original, self.editor.message()).unzip(),
            false => (None, None),
        };
        self.change = change;
        self.editor.set_line_marks(marks.flatten());
        if self.change.is_none() {
            self.before = None;
        }
        self.warning = if self.is_edited() && !self.ws {
            framing_warning(self.current(), &self.method)
        } else {
            None
        };
        self.fixable = self.warning.is_some()
            && !self.bodiless_response()
            && self.current().content_length_mismatch().is_some();
        self.length_update = if self.is_edited() && !self.ws {
            forward_length_update(self.current(), &self.method)
        } else {
            None
        };
    }

    /// A response that never carries a body (HEAD, 1xx, 204, 304): its
    /// `Content-Length` is not about these bytes, so it is never "fixed".
    fn bodiless_response(&self) -> bool {
        let msg = self.current();
        msg.kind() == MessageKind::Response && !response_may_have_body(msg, &self.method)
    }
}

/// Why Fix Content-Length leaves a bodiless response alone (C5).
const NO_BODY_TO_FIX: &str = "This response has no body · Content-Length unchanged";

/// The warning shown when `msg`'s body does not match what its head
/// declares (`method` is the request method, for responses). Such edits
/// are allowed (this is a testing tool); the proxy relays the bytes as they
/// are and closes the connection afterwards.
///
/// HTTP/2 messages never warn: DATA frames delimit the body, so there is
/// no body end to disagree about and no connection to close.
pub fn framing_warning(msg: &HttpMessage, method: &str) -> Option<String> {
    if h2conv::is_h2(msg) {
        return None;
    }
    let response = msg.kind() == MessageKind::Response;
    let matches = if response {
        h1::response_body_matches_framing(msg, method.as_bytes())
    } else {
        h1::request_body_matches_framing(msg)
    };
    if matches {
        return None;
    }
    let framing = if response {
        h1::response_framing(msg, method.as_bytes())
    } else {
        h1::request_framing(msg)
    };
    let body = msg.body().len();
    let what = match framing {
        // Read-until-close responses never "match"; that is normal.
        Ok(Framing::UntilClose) => return None,
        Ok(Framing::Length(n)) => format!("Content-Length {n} ≠ body {body}"),
        // HEAD, 1xx, 204 and 304 responses have no body whatever their
        // Content-Length says.
        Ok(Framing::Empty) if response && !response_may_have_body(msg, method) => {
            format!("Body of {body} B where none is allowed")
        }
        Ok(Framing::Empty) if msg.headers_named("content-length").next().is_some() => {
            format!("Content-Length 0 ≠ body {body}")
        }
        Ok(Framing::Empty) => format!("Body of {body} B without Content-Length"),
        Ok(Framing::Chunked) => "Chunked body is malformed".to_owned(),
        Err(FrameError::InvalidContentLength) => "Content-Length is invalid".to_owned(),
        Err(FrameError::UnsupportedTransferEncoding) => {
            "Transfer-Encoding is unsupported".to_owned()
        }
        Err(_) => "Body framing is invalid".to_owned(),
    };
    Some(format!("{what}{WILL_CLOSE}"))
}

/// The consequence every framing warning ends with.
pub const WILL_CLOSE: &str = " · connection will close";

/// False for responses that never carry a body (RFC 9112 §6.3).
fn response_may_have_body(msg: &HttpMessage, method: &str) -> bool {
    let status = msg.status_code().unwrap_or(0);
    !(method.eq_ignore_ascii_case("HEAD")
        || (100..200).contains(&status)
        || status == 204
        || status == 304)
}

/// Where a queued request goes: the proxy's own target for the exchange
/// (the CONNECT host with its SNI override inside a tunnel). Not parsed
/// from the URL, which for an absolute-form request inside a tunnel names
/// whatever host the client wrote.
pub fn target_of(s: &InterceptSummary) -> Target {
    s.target.clone()
}

/// `scheme://host:port` of where `s` really goes, when that differs from
/// the URL the client wrote (an absolute-form request inside a tunnel, or a
/// URL that does not parse). `None` when they agree.
pub fn target_note(s: &InterceptSummary) -> Option<String> {
    let t = &s.target;
    let written = s.url.split_once("://").and_then(|(scheme, rest)| {
        // WebSocket items carry a `ws://` / `wss://` URL over an
        // `http` / `https` target: the same place, no note.
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "ws" => Scheme::Http,
            "wss" => Scheme::Https,
            other => Scheme::from_bytes(other.as_bytes())?,
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        let (host, port) = parse_authority(authority.as_bytes(), scheme.default_port())?;
        Some((scheme, host, port))
    });
    let same = written.is_some_and(|(scheme, host, port)| {
        scheme == t.scheme && port == t.port && host.eq_ignore_ascii_case(&t.host)
    });
    (!same).then(|| columns::clean(&t.to_string()))
}

/// What a toast names: `GET example.com/login` or `302 for GET
/// example.com/login` (method, host and path; the scheme is left out).
fn describe(s: &InterceptSummary) -> String {
    let url = s.url.split_once("://").map_or_else(
        || format!("{}{}", s.host, s.url),
        |(_, rest)| rest.to_owned(),
    );
    let method = columns::clean(&s.method);
    let url = columns::clean(&url);
    match (s.kind, s.status) {
        (InterceptKind::Request, _) => format!("{method} {url}"),
        (InterceptKind::Response, Some(code)) => format!("{code} for {method} {url}"),
        (InterceptKind::Response, None) => format!("response for {method} {url}"),
        (InterceptKind::WsToServer, _) => format!("{method} message to {url}"),
        (InterceptKind::WsToClient, _) => format!("{method} message from {url}"),
    }
}

/// `text` cut to the toast budget with `…`.
pub fn fit_toast(text: &str) -> String {
    ellipsize(text, TOAST_CELLS)
}

/// `Forwarded GET example.com/login`, `Forwarded edited …`, `Dropped …`.
pub fn left_text(verb: &str, s: &InterceptSummary) -> String {
    fit_toast(&format!("{verb} {}", describe(s)))
}

/// `Forwarded edited POST example.com/new`: an edited request named by the
/// request line that was sent, not the one that was held (CQ-5). A first
/// line that is no request line is quoted as typed (`Forwarded edited
/// "lol" to example.com`).
pub fn sent_text(s: &InterceptSummary, sent: &HttpMessage) -> String {
    let bytes = sent.as_bytes();
    let line = bytes
        .split(|b| matches!(b, b'\r' | b'\n'))
        .next()
        .unwrap_or_default();
    let line = columns::clean(&String::from_utf8_lossy(line));
    let authority = s
        .url
        .split_once("://")
        .map_or(s.host.as_str(), |(_, rest)| {
            rest.split(['/', '?', '#']).next().unwrap_or(rest)
        });
    let authority = columns::clean(authority);
    let mut words = line.split_ascii_whitespace();
    let what = match (words.next(), words.next()) {
        (Some(method), Some(path)) if path.starts_with('/') => {
            format!("{method} {authority}{path}")
        }
        (Some(method), Some(url)) if url.contains("://") => {
            let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
            format!("{method} {rest}")
        }
        _ => format!("\"{line}\" to {authority}"),
    };
    fit_toast(&format!("Forwarded edited {what}"))
}

/// The forward toast, or, when the engine updated the edit's
/// `Content-Length` on the way out (user request 2026-12-15), what it
/// changed (`Forwarded edited · Content-Length 5 → 30`): the toast is too
/// narrow for both, and the length is the news.
pub fn with_length_note(text: String, update: Option<LengthUpdate>) -> String {
    match update {
        Some(u) => fit_toast(&format!("Forwarded edited · {}", u.note())),
        None => text,
    }
}

/// The answer to Forward / Drop where the intercepted message is not shown
/// (another tool, or Proxy's HTTP history): where to go, or that nothing is
/// pending. `go` is the full label of Go to Proxy intercept, if bound.
pub fn elsewhere_text(action: &Action, pending: usize, go: Option<&str>) -> String {
    if pending == 0 {
        return NOTHING.to_owned();
    }
    let what = if *action == Action::Drop {
        "Drop"
    } else {
        "Forward"
    };
    let text = match go {
        Some(go) => format!("{what} is in Proxy · {go} goes there"),
        None => format!("{what} is in Proxy › Intercept"),
    };
    fit_toast(&text)
}

/// The toast for intercepted messages that arrived while another tool is
/// shown: `Request intercepted · Alt+Shift+I to view`, then, coalesced,
/// `3 requests intercepted · …` (`messages` when mixed). `go` is the full
/// label of Go to Proxy intercept, if bound. The key part is shortened
/// before anything is cut, so the count and the key stay readable.
#[cfg(test)]
pub fn intercepted_text(requests: usize, responses: usize, go: Option<&str>) -> String {
    intercepted_text_ws(requests, responses, 0, go)
}

/// The intercepted-message toast, counting WebSocket messages too: `WebSocket
/// message intercepted`, `3 WebSocket messages intercepted`, or
/// `N messages intercepted` when mixed with HTTP.
pub fn intercepted_text_ws(
    requests: usize,
    responses: usize,
    ws: usize,
    go: Option<&str>,
) -> String {
    let n = requests.saturating_add(responses).saturating_add(ws);
    let what = match (requests, responses, ws) {
        (1, 0, 0) => "Request intercepted".to_owned(),
        (0, 1, 0) => "Response intercepted".to_owned(),
        (0, 0, 1) => "WebSocket message intercepted".to_owned(),
        (_, 0, 0) => format!("{n} requests intercepted"),
        (0, _, 0) => format!("{n} responses intercepted"),
        (0, 0, _) => format!("{n} WebSocket messages intercepted"),
        _ => format!("{n} messages intercepted"),
    };
    let (long, short) = match go {
        Some(go) => (format!("{what} · {go} to view"), format!("{what} · {go}")),
        None => (
            format!("{what} · see Proxy › Intercept"),
            format!("{what} · see Proxy"),
        ),
    };
    let fits = |t: &str| columns::cells(t) <= usize::from(TOAST_CELLS);
    if fits(&long) {
        long
    } else {
        fit_toast(&short)
    }
}

/// Why an edited message left the queue without its edit; the edit stays in
/// the view (QA-3125).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptWhy {
    /// The browser (or whatever sent it) stopped waiting: nothing was sent.
    GaveUp,
    /// The auto-forward timeout sent it as it came.
    TimedOut,
    /// Something else forwarded it as it came.
    SentUnedited,
    /// Something else dropped it.
    Dropped,
    /// It left; the notice that says why is late or was lost.
    Unknown,
}

impl KeptWhy {
    /// The reason `action` gives, or `None` when the edit was sent.
    fn of(action: InterceptAction) -> Option<Self> {
        Some(match action {
            InterceptAction::ClientGone => Self::GaveUp,
            InterceptAction::TimedOut => Self::TimedOut,
            InterceptAction::Forwarded => Self::SentUnedited,
            InterceptAction::Dropped => Self::Dropped,
            InterceptAction::ForwardedEdited => return None,
            _ => Self::Unknown,
        })
    }

    /// In a row, where the wait stands otherwise.
    pub fn word(self) -> &'static str {
        match self {
            Self::GaveUp => "gave up",
            Self::TimedOut => "timed out",
            Self::SentUnedited => "sent as is",
            Self::Dropped => "dropped",
            Self::Unknown => "left",
        }
    }

    /// On the message's bar, where Forward would be.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::GaveUp => "the browser gave up waiting",
            Self::TimedOut => "timed out, sent without the edit",
            Self::SentUnedited => "it was sent without the edit",
            Self::Dropped => "it was dropped",
            Self::Unknown => "it left the queue without the edit",
        }
    }

    /// The toast (≤ 44 cells).
    fn toast(self) -> &'static str {
        match self {
            Self::GaveUp => "Edit kept · the browser gave up waiting",
            Self::TimedOut => "Edit kept · timed out, sent unmodified",
            Self::SentUnedited => "Edit kept · it was sent unmodified",
            Self::Dropped => "Edit kept · the message was dropped",
            Self::Unknown => "Edit kept · the message left the queue",
        }
    }
}

/// Toast for emptied editors released unmodified by forward-all or
/// intercept off (≤ 44 cells).
fn emptied_text(n: usize) -> String {
    let what = if n == 1 {
        "An emptied message was"
    } else {
        "Emptied messages were"
    };
    format!("{what} sent unmodified")
}

/// `n message` / `n messages`.
fn messages(n: usize) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} message{s}")
}

/// `Sent 2 edited messages · intercept is off` (≤ 44 cells).
fn sent_edited_text(n: usize) -> String {
    let s = if n == 1 { "" } else { "s" };
    fit_toast(&format!("Sent {n} edited message{s} · intercept is off"))
}

/// UX-03-03 #4: `Intercept off · 1 held request forwarded · {lens.traffic}
/// shows it` (`… 3 held forwarded, 1 edited` with edits): turning
/// intercept off sends what was held, and says so with a link to Traffic.
pub(crate) fn off_forwarded_text(held: usize, edited: usize) -> String {
    let s = if held == 1 { "" } else { "s" };
    let what = if edited > 0 {
        format!("{held} held forwarded, {edited} edited")
    } else {
        format!("{held} held request{s} forwarded")
    };
    format!("Intercept off · {what} · {{lens.traffic}} shows it")
}

/// `Forwarded 44 · GET /api/poll` (a kind at once).
fn kind_text(verb: &str, n: usize, kind: &RequestKind) -> String {
    fit_toast(&format!(
        "{verb} {n} · {}",
        columns::clean(&kind.to_string())
    ))
}

/// `Forwarded 7 messages` (Forward all).
fn forwarded_all_text(n: usize) -> String {
    format!("Forwarded {}", messages(n))
}

/// A verb held back ([`Hold`]).
pub(super) const CHANGED: &str = "That just changed · nothing was done";
/// The switches of what passes.
const NEW_PASS: &str = "New kinds pass from now on";
/// See [`NEW_PASS`].
const NEW_STOP: &str = "New kinds stop too";
/// See [`NEW_PASS`].
const STATIC_PASS: &str = "Static files pass from now on";
/// See [`NEW_PASS`].
const STATIC_STOP: &str = "Static files stop too";
/// See [`NEW_PASS`].
const WS_PASS: &str = "Socket messages pass from now on";
/// See [`NEW_PASS`].
const WS_STOP: &str = "Socket messages stop too";
/// Forward / Drop with nothing pending.
const NOTHING: &str = "Nothing intercepted";
/// No engine yet.
const STARTING: &str = "The proxy is still starting";
/// The item left before the command reached the engine.
const GONE: &str = "That message already left the queue";
/// Forwarding an emptied editor.
const EMPTY_EDIT: &str = "The message is empty · nothing was sent";
/// Typing into a message too large to edit.
const TOO_LARGE: &str = "Too large to edit · it is sent unmodified";
/// Send-to before the editor is loaded.
const LOADING: &str = "Message still loading · try again";
/// Send to Recast / Ritual / curl on a response (B3+ will send the
/// originating request instead).
const RESPONSE_NOT_REQUEST: &str = "A response · send its request from history";
/// Send-to on a WebSocket message (WebSocket Recast is a later item).
const WS_NOT_REQUEST: &str = "A WebSocket message · not an HTTP request";
/// WebSocket toggle copy (≤ 44 cells).
const WS_TO_SERVER_ON: &str = "WebSocket messages to servers: intercepted";
/// WebSocket toggle copy.
const WS_TO_SERVER_OFF: &str = "WebSocket messages to servers pass through";
/// WebSocket toggle copy.
const WS_TO_CLIENT_ON: &str = "WebSocket messages to clients: intercepted";
/// WebSocket toggle copy.
const WS_TO_CLIENT_OFF: &str = "WebSocket messages to clients pass through";
/// WebSocket toggle copy while intercept is off (the key suffix is added).
const WS_TO_SERVER_ARMED: &str = "WS messages to servers armed";
/// WebSocket toggle copy while intercept is off (the key suffix is added).
const WS_TO_CLIENT_ARMED: &str = "WS messages to clients armed";
/// Responses toggle copy.
const RESPONSES_ON: &str = "Responses will be intercepted too";
/// Responses toggle copy.
const RESPONSES_OFF: &str = "Responses pass through now";
/// Forward or Drop on a kept edit: nobody waits for that message any more.
const NOBODY_WAITS: &str = "Nobody waits for it now · Recast can send it";
/// The oldest kept edit went ([`MAX_KEPT`]).
const KEPT_FULL: &str = "The oldest kept edit was discarded";
/// A kept edit was discarded by the user.
const EDIT_DISCARDED: &str = "Edit discarded";
/// Discard edit on a message that still waits (or none).
const NO_KEPT_EDIT: &str = "No kept edit here";

/// Nothing of this kind left to forward or drop.
const KIND_GONE: &str = "Nothing of this kind is held now";
/// The engine has no room for another pass rule.
const TOO_MANY_PASSES: &str = "Too many rules · take one back first";
/// Taking a pass rule back that is gone.
const NO_RULE: &str = "That rule was already taken back";
/// Unticking a kind that a wider rule lets pass.
const WIDER_RULE: &str = "A wider rule lets it pass · take that back";
/// Undo with no edit.
const NOT_EDITED: &str = "This message is not edited";
/// Stop its response on a message that has none.
const NO_RESPONSE: &str = "Only a request has a response to stop";
/// The static file switch could not be set.
const STATIC_FAILED: &str = "The static file rule was not changed";

/// Every fixed toast text this view shows (the variable ones at their
/// longest), for the width test.
#[cfg(test)]
pub fn fixed_toasts() -> Vec<String> {
    let mut v: Vec<String> = [
        KeptWhy::GaveUp,
        KeptWhy::TimedOut,
        KeptWhy::SentUnedited,
        KeptWhy::Dropped,
        KeptWhy::Unknown,
    ]
    .into_iter()
    .map(|w| w.toast().to_owned())
    .collect();
    v.extend([
        emptied_text(1),
        emptied_text(2),
        sent_edited_text(1),
        sent_edited_text(usize::MAX),
        forwarded_all_text(1),
        forwarded_all_text(usize::MAX),
    ]);
    v.extend(
        [
            CHANGED,
            NEW_PASS,
            NEW_STOP,
            STATIC_PASS,
            STATIC_STOP,
            WS_PASS,
            WS_STOP,
            NOTHING,
            STARTING,
            GONE,
            EMPTY_EDIT,
            TOO_LARGE,
            LOADING,
            RESPONSE_NOT_REQUEST,
            RESPONSES_ON,
            RESPONSES_OFF,
            NOBODY_WAITS,
            KEPT_FULL,
            EDIT_DISCARDED,
            NO_KEPT_EDIT,
            KIND_GONE,
            TOO_MANY_PASSES,
            NO_RULE,
            WIDER_RULE,
            NOT_EDITED,
            NO_RESPONSE,
            STATIC_FAILED,
        ]
        .map(str::to_owned),
    );
    v
}

/// The intercept view's state.
#[derive(Debug)]
pub struct InterceptView {
    panes: PaneSet,
    /// Mirror of the engine queue, oldest first, with the messages in
    /// [`Self::kept`] in their old places.
    queue: Vec<InterceptSummary>,
    /// The item in the editor.
    current: Option<InterceptId>,
    /// Editors of the current item and of edited items (dropped when the
    /// item leaves the queue).
    items: BTreeMap<InterceptId, Loaded>,
    /// Whether intercept is on (mirrored from the engine).
    enabled: bool,
    /// Whether responses are intercepted (mirrored).
    responses: bool,
    /// Whether WebSocket messages to servers are intercepted (mirrored).
    ws_to_server: bool,
    /// Whether WebSocket messages to clients are intercepted (mirrored).
    ws_to_client: bool,
    /// First Pending row shown.
    queue_top: usize,
    /// Pending rows visible in the last frame.
    queue_rows: usize,
    /// When to re-check a deferred re-highlight of the current editor.
    restyle_at: Option<Instant>,
    /// Wheel step of new editors (the editor default until A5 passes
    /// `[mouse] scroll_lines` through).
    scroll_lines: u16,
    /// Edited messages the engine no longer holds, and why they left
    /// (QA-3125): their rows and editors stay until the user discards the
    /// edit. At most [`MAX_KEPT`].
    kept: BTreeMap<InterceptId, KeptWhy>,
    /// The message the lists last scrolled to.
    follows: Option<InterceptId>,
    /// The queue by kind.
    groups: Groups,
    /// The left-bar page.
    page: Page,
    /// First row of the members table shown, and how many it has.
    members: (usize, usize),
    /// Held requests whose response is to stop when they are forwarded.
    stop: BTreeSet<InterceptId>,
    /// The changed lines of requests sent with an edit, for the response
    /// that may stop. At most [`MAX_SENT`].
    sent: BTreeMap<ExchangeId, Arc<Vec<usize>>>,
    /// What passes without stopping (mirrored).
    passing: Passing,
    /// The chooser's row, first row shown, and rows it has.
    seen_at: (usize, usize, usize),
    /// Where only one of a request and its response fits: the request.
    show_request: bool,
    /// The view's area in the last frame.
    area: ratatui::layout::Rect,
    /// The time the waits are counted to.
    clock: SystemTime,
    /// When the waits on screen move on (while something is held).
    clock_due: Option<Instant>,
    /// When what passes is read again (after traffic).
    recount_at: Option<Instant>,
    /// The keys were in the chooser when a message arrived: until this
    /// time they do not reach it (an Enter meant for a tick would edit it).
    keys_wait: Option<Instant>,
    /// The message [`Self::settle`] last saw on screen.
    seen: Option<InterceptId>,
    /// When what the verbs act on last changed without the user picking
    /// it, and what that holds back, until [`SETTLE`] has passed
    /// ([`Self::settling`]).
    guard: Option<(Instant, Hold)>,
    /// When a pass rule last came or went: the rules' rows moved.
    rules_at: Option<Instant>,
    /// When a click last turned intercept on or off: its button flipped
    /// under the pointer.
    switched_at: Option<Instant>,
    /// Why the proxy does not listen, if it does not (mirrored from its
    /// notices): what the dispatcher's tree says, as the screen does.
    down: Option<String>,
    /// `[proxy] intercept_update_content_length`: the engine updates an
    /// edit's `Content-Length` on forward, so the framing caveat says so.
    auto_length: bool,
    /// The message pane's pretty view (P-DE-8; every held HTTP message).
    pretty: bool,
}

/// The left-bar page of the held kinds.
#[derive(Debug, Default)]
pub struct Page {
    /// `← Places` was pressed: the bar shows the places until
    /// `proxy.held_kinds`.
    pub places: bool,
    /// The page was drawn in the last frame.
    pub drawn: bool,
}

impl Default for InterceptView {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Rows(&[55, 15, 15, 15])),
            queue: Vec::new(),
            current: None,
            items: BTreeMap::new(),
            enabled: false,
            responses: false,
            ws_to_server: false,
            ws_to_client: false,
            queue_top: 0,
            queue_rows: 1,
            auto_length: true,
            pretty: false,
            restyle_at: None,
            scroll_lines: 3,
            kept: BTreeMap::new(),
            follows: None,
            groups: Groups::default(),
            page: Page::default(),
            members: (0, 1),
            stop: BTreeSet::new(),
            sent: BTreeMap::new(),
            passing: Passing::default(),
            seen_at: (0, 0, 1),
            show_request: false,
            area: ratatui::layout::Rect::default(),
            clock: crate::tools::wall_now(),
            clock_due: None,
            recount_at: None,
            keys_wait: None,
            seen: None,
            down: None,
            guard: None,
            rules_at: None,
            switched_at: None,
        }
    }
}

/// The kinds list or the members table through the shared list navigation
/// (roles-tables §2.2): a list of stops, each a message to show. The api
/// rides along because selecting a row syncs it, and tests hand the api in
/// as a parameter, not through cx; Home/End are the plain edge rows (the
/// default nav_edge).
struct QueueNav<'a> {
    stops: Vec<InterceptId>,
    view: &'a mut InterceptView,
    api: Option<&'a dyn InterceptApi>,
}

impl crate::tools::list_nav::ListNav for QueueNav<'_> {
    fn nav_len(&self) -> usize {
        self.stops.len()
    }

    fn nav_selected(&self) -> Option<usize> {
        let current = self.view.current?;
        self.stops.iter().position(|id| *id == current)
    }

    fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
        if let Some(id) = self.stops.get(i) {
            self.view.show(*id, self.api);
        }
    }
}

/// The chooser's rows through the shared list navigation.
struct SeenNav<'a>(&'a mut InterceptView);

impl crate::tools::list_nav::ListNav for SeenNav<'_> {
    fn nav_len(&self) -> usize {
        self.0.passing.seen.len()
    }

    fn nav_selected(&self) -> Option<usize> {
        Some(self.0.seen_at.0)
    }

    fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
        self.0.seen_at.0 = i;
        self.0.seen_visible();
    }
}

impl InterceptView {
    /// The panes (focus and specs).
    pub fn panes(&self) -> &PaneSet {
        &self.panes
    }

    /// The panes, mutably.
    pub fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    /// Whether intercept is on, as last reported.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Whether responses are intercepted, as last known.
    pub fn responses(&self) -> bool {
        self.responses
    }

    /// The queue mirror, oldest first.
    pub fn queue(&self) -> &[InterceptSummary] {
        &self.queue
    }

    /// The item in the editor.
    pub fn current(&self) -> Option<InterceptId> {
        self.current
    }

    /// Position of the current item in the queue.
    pub fn current_index(&self) -> Option<usize> {
        let id = self.current?;
        self.queue.iter().position(|s| s.id == id)
    }

    /// The current item's summary.
    pub fn current_summary(&self) -> Option<&InterceptSummary> {
        let i = self.current_index()?;
        self.queue.get(i)
    }

    /// The current item's editor, once loaded.
    pub fn current_loaded(&self) -> Option<&Loaded> {
        self.items.get(&self.current?)
    }

    /// The held kinds.
    pub fn groups(&self) -> &Groups {
        &self.groups
    }

    /// Position of the current message's group.
    pub fn current_group(&self) -> Option<usize> {
        self.groups.position(&self.current_summary()?.request_kind)
    }

    /// The current message's group.
    pub fn group(&self) -> Option<&Group> {
        self.groups.list().get(self.current_group()?)
    }

    /// The summary of message `id`.
    pub fn summary(&self, id: InterceptId) -> Option<&InterceptSummary> {
        let i = self.queue.binary_search_by_key(&id, |s| s.id).ok()?;
        self.queue.get(i)
    }

    /// The messages somebody still waits for among `ids`.
    pub fn waiting<'a>(&'a self, ids: &'a [InterceptId]) -> impl Iterator<Item = InterceptId> + 'a {
        ids.iter().copied().filter(|id| !self.kept.contains_key(id))
    }

    /// How many messages somebody still waits for.
    pub fn waiting_count(&self) -> usize {
        self.queue.len().saturating_sub(self.kept.len())
    }

    /// The left-bar page is offered: always, unless the places were asked
    /// for.
    pub fn page_offered(&self) -> bool {
        !self.page.places
    }

    /// The kinds list stood under the message in the last frame, not on the
    /// left bar.
    pub fn flat(&self) -> bool {
        !self.page.drawn
    }

    /// The lines of the kinds list: one a group and, where it stands over
    /// the message (`flat`), the messages of the shown group under it.
    pub fn lines(&self, flat: bool) -> Vec<Line> {
        let open = self.current_group().filter(|_| flat);
        let mut out = Vec::new();
        for (i, g) in self.groups.list().iter().enumerate() {
            out.push(Line {
                group: i,
                member: None,
            });
            if open == Some(i) && g.ids.len() > 1 {
                out.extend(g.ids.iter().map(|id| Line {
                    group: i,
                    member: Some(*id),
                }));
            }
        }
        out
    }

    /// The line the current message is on.
    pub fn current_line(&self, lines: &[Line]) -> Option<usize> {
        let id = self.current?;
        lines.iter().position(|l| l.member == Some(id)).or_else(|| {
            let g = self.current_group()?;
            lines.iter().position(|l| l.group == g)
        })
    }

    /// The messages the arrow keys step through in the kinds list: one a
    /// kind, and each of the shown kind's where they are listed.
    fn stops(&self) -> Vec<InterceptId> {
        let open = self.current_group();
        let mut out = Vec::new();
        for (i, g) in self.groups.list().iter().enumerate() {
            match (open == Some(i), self.flat()) {
                (true, true) => out.extend(&g.ids),
                (true, false) => out.extend(self.current),
                _ => out.extend(g.ids.first()),
            }
        }
        out
    }

    /// First row of the members table shown.
    pub fn members_top(&self) -> usize {
        self.members.0
    }

    /// Rows the members table has.
    pub fn members_rows(&self) -> usize {
        self.members.1.max(1)
    }

    /// Whether the response to held request `id` will stop.
    pub fn stops_response(&self, id: InterceptId) -> bool {
        self.stop.contains(&id)
    }

    /// What passes without stopping, as last read.
    pub fn passing(&self) -> &Passing {
        &self.passing
    }

    /// The view's area in the last frame (empty before the first).
    pub fn area(&self) -> ratatui::layout::Rect {
        self.area
    }

    /// The time the waits are counted to.
    pub fn clock(&self) -> SystemTime {
        self.clock
    }

    /// The chooser's selected row and the first one shown.
    pub fn seen_at(&self) -> (usize, usize) {
        (self.seen_at.0, self.seen_at.1)
    }

    /// Rows the chooser has.
    pub fn seen_rows(&self) -> usize {
        self.seen_at.2.max(1)
    }

    /// Where only one of a request and its response fits, the request is
    /// shown.
    pub fn shows_request(&self) -> bool {
        self.show_request
    }

    /// How many items hold an editor (the current one plus edited ones).
    #[cfg(test)]
    pub fn loaded_count(&self) -> usize {
        self.items.len()
    }

    /// Whether item `id` has unsent edits.
    pub fn is_edited(&self, id: InterceptId) -> bool {
        self.items.get(&id).is_some_and(Loaded::is_edited)
    }

    /// First Pending row shown.
    pub fn queue_top(&self) -> usize {
        self.queue_top
    }

    /// The find field with the keys.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        if !self.find_typing() {
            return None;
        }
        self.items.get_mut(&self.current?)?.find.text_field()
    }

    /// Focus chain of `pane`: the editor only while it shows a message
    /// (so `?` and the list keys work over an empty state).
    pub fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = match pane {
            // A find field of the bottom bar has the keys.
            MESSAGE if self.find_typing() => vec![Context::TextInput],
            MESSAGE if self.current_loaded().is_some_and(|l| l.before.is_none()) => self
                .current_loaded()
                .map(|l| crate::ui::roles::message::vim::contexts(&l.editor).to_vec())
                .unwrap_or_default(),
            MESSAGE | ANSWERS if self.current_loaded().is_some() => vec![Context::Editor],
            // Nothing held: the chooser's rows.
            MESSAGE if self.current.is_none() && !self.passing.seen.is_empty() => {
                vec![Context::List]
            }
            QUEUE | MEMBERS => vec![Context::List],
            _ => Vec::new(),
        };
        chain.push(Context::Proxy);
        chain
    }

    /// Status-bar hints for the focused pane in the current state
    /// (intercept spec section 8, shell spec section 4 rule 6).
    pub fn hints(&self) -> &'static [Hint] {
        let Some(summary) = self.current_summary() else {
            return HINTS_EMPTY;
        };
        if matches!(self.panes.focus(), QUEUE | MEMBERS) {
            return HINTS_QUEUE;
        }
        let selection = self
            .current_loaded()
            .is_some_and(|l| l.editor.selection().is_some());
        if !selection && self.current_loaded().is_some_and(|l| l.fixable) {
            return HINTS_FIXABLE;
        }
        match (summary.kind, selection) {
            (InterceptKind::Request, false) => HINTS_REQUEST,
            (InterceptKind::Request, true) => HINTS_REQUEST_SELECTION,
            (_, false) => HINTS_RESPONSE,
            (_, true) => HINTS_RESPONSE_SELECTION,
        }
    }

    /// Whether an edit's `Content-Length` is updated on forward (the
    /// config's `[proxy] intercept_update_content_length`).
    pub fn auto_length(&self) -> bool {
        self.auto_length
    }

    /// Mirrors `[proxy] intercept_update_content_length` (config applied).
    pub fn set_auto_length(&mut self, on: bool) {
        self.auto_length = on;
    }

    /// Empty-state copy for the message pane in the current state.
    pub fn empty_lines(&self) -> &'static [&'static str] {
        match (self.enabled, self.responses) {
            (false, _) => OFF_COPY,
            (true, false) => WAITING_COPY,
            (true, true) => WAITING_RESPONSES_COPY,
        }
    }

    // ---- engine ---------------------------------------------------------

    /// The engine just attached: take its queue and switches.
    pub fn attach(&mut self, api: &dyn InterceptApi, cx: &mut ToolCx) {
        self.enabled = api.is_enabled();
        self.responses = api.intercepts_responses();
        self.ws_to_server = api.intercepts_ws(WsDirection::ToServer);
        self.ws_to_client = api.intercepts_ws(WsDirection::ToClient);
        self.reconcile(api.pending(), cx);
        self.recount(api);
        self.sync(Some(api));
        self.settle(cx.now(), Hold::Keys);
    }

    /// Reads what passes without stopping from the engine again.
    pub fn recount(&mut self, api: &dyn InterceptApi) {
        let mut seen = api.seen_kinds();
        // The first seen first, so a row keeps its place while others come.
        seen.reverse();
        let mut seen: Vec<(u32, SeenKind)> = seen
            .into_iter()
            .map(|s| (self.groups.number(&s.kind), s))
            .collect();
        seen.sort_by_key(|(n, _)| *n);
        self.passing = Passing {
            statics: api.static_files_pass(),
            by_rules: api.passed_by_rules(),
            new_kinds: !api.stops_new(),
            passed_new: api.passed_new(),
            rules: api.passes(),
            seen,
        };
        self.recount_at = None;
        self.seen_visible();
    }

    /// Keeps the chooser's row on the list and on screen.
    fn seen_visible(&mut self) {
        let len = self.passing.seen.len();
        let (sel, top, rows) = &mut self.seen_at;
        *sel = (*sel).min(len.saturating_sub(1));
        let shown = (*rows).max(1);
        if *sel < *top {
            *top = *sel;
        } else if *sel >= *top + shown {
            *top = *sel + 1 - shown;
        }
        *top = (*top).min(len.saturating_sub(shown));
    }

    /// Applies an engine notice.
    pub fn on_notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        // Traffic moves the counts of what passes: read once a burst.
        if self.recount_at.is_none() && api.is_some() {
            self.recount_at = Some(cx.now() + RECOUNT);
        }
        match notice {
            EngineNotice::Listener(state) => {
                self.down = match state {
                    ListenerState::Stopped { reason, .. } => Some(reason.clone()),
                    // As `AppState::down_reason` words it.
                    ListenerState::Starting(_) => {
                        self.down.take().map(|_| "starting again".to_owned())
                    }
                    ListenerState::Running(_) => None,
                };
                return;
            }
            // What a held message's bottom bar asked for (a find, a replace).
            EngineNotice::Find { .. } => {
                for l in self.items.values_mut() {
                    let before = l.editor.revision();
                    let (find, mut subject) = l.find_parts();
                    find.on_engine(notice, &mut subject);
                    if l.editor.revision() != before {
                        l.refresh_warning();
                    }
                }
            }
            EngineNotice::InterceptQueued { summary, .. } => {
                // A notice for an item that already left (Forward all ran
                // before the notice arrived) must not bring back a row.
                let gone = api.is_some_and(|a| a.get(summary.id).is_none());
                if !gone && !self.queue.iter().any(|s| s.id == summary.id) {
                    // Ids grow monotonically: keep the queue oldest first
                    // even if a resync already brought newer items in.
                    let at = self.queue.partition_point(|s| s.id < summary.id);
                    self.queue.insert(at, (**summary).clone());
                    self.groups.add(summary);
                }
            }
            EngineNotice::InterceptResolved { id, action, .. } => {
                let kept = self.kept.contains_key(id);
                match KeptWhy::of(*action) {
                    // Kept already (a command found it gone first): now
                    // the reason is known.
                    Some(why) if kept => {
                        self.kept.insert(*id, why);
                    }
                    Some(why) if self.is_edited(*id) => self.keep(*id, why, cx),
                    _ => {
                        self.remove(*id);
                    }
                }
            }
            EngineNotice::InterceptToggled { enabled, .. } => {
                self.enabled = api.map_or(*enabled, |a| a.is_enabled());
            }
            EngineNotice::Resync(snap) => match api {
                Some(a) => {
                    self.enabled = a.is_enabled();
                    self.reconcile(a.pending(), cx);
                }
                None => self.enabled = snap.intercept,
            },
            _ => return,
        }
        self.sync(api);
        self.settle(cx.now(), Hold::Keys);
    }

    /// Notes at `now` whether another message is shown since the last call
    /// (it left, or one arrived in an empty view), and holds `hold` back
    /// then: [`Hold::Clicks`] after the user's own command.
    fn settle(&mut self, now: Instant, hold: Hold) {
        if self.seen != self.current {
            let from_chooser = self.seen.is_none() && self.keys_wait.is_some();
            self.keys_wait = from_chooser.then(|| now + SETTLE);
            self.seen = self.current;
            self.guard = Some((now, hold));
        }
    }

    /// True while what the verbs act on changed too recently for a click to
    /// be about it: the buttons are drawn dimmed.
    pub fn settling(&self) -> bool {
        self.guard.is_some()
    }

    /// True, with a toast, when a verb comes too soon after a change that
    /// holds `by` back ([`SETTLE`]).
    fn held_back(&self, by: Hold, cx: &mut ToolCx) -> bool {
        let held = self
            .guard
            .is_some_and(|(at, hold)| hold >= by && is_fresh(Some(at), cx.now()));
        if held {
            cx.toast(CHANGED, ToastLevel::Info);
        }
        held
    }

    /// [`Self::held_back`] for what the chooser offers: it takes the place
    /// of the message's buttons the moment the last message goes.
    fn chooser_is_new(&self, cx: &mut ToolCx) -> bool {
        self.current.is_none() && self.held_back(Hold::Clicks, cx)
    }

    /// Why the proxy does not listen, if it does not.
    pub fn down(&self) -> Option<&str> {
        self.down.as_deref()
    }

    /// How many edits are kept without a message to go with (QA-3125).
    pub fn kept_count(&self) -> usize {
        self.kept.len()
    }

    /// A click on Forward (`forward`) or Drop, drawn for item `id`. Any
    /// change holds it back, also when it is about the message before: the
    /// user hears that it is another one now.
    pub fn click_item(
        &mut self,
        id: InterceptId,
        forward: bool,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        if self.held_back(Hold::Clicks, cx) {
            return;
        }
        if forward {
            self.forward(id, api, cx);
        } else {
            self.drop_item(id, api, cx);
        }
    }

    /// Makes the mirror equal to the engine's queue. Edited items that are
    /// gone keep their edit (their reason was in a dropped notice).
    fn reconcile(&mut self, pending: Vec<InterceptSummary>, cx: &mut ToolCx) {
        let gone: Vec<InterceptId> = self
            .queue
            .iter()
            .map(|s| s.id)
            .filter(|id| !self.kept.contains_key(id) && !pending.iter().any(|p| p.id == *id))
            .collect();
        for id in gone {
            if self.is_edited(id) {
                self.keep(id, KeptWhy::Unknown, cx);
            } else {
                self.remove(id);
            }
        }
        // Whatever survived is still in `pending` or kept, so the current
        // item (if any) stays; new items join in the engine's order.
        let mut next = pending;
        next.extend(
            self.queue
                .iter()
                .filter(|s| self.kept.contains_key(&s.id))
                .cloned(),
        );
        next.sort_by_key(|s| s.id);
        if self.queue != next {
            self.groups.rebuild(&next);
        }
        self.queue = next;
        let queue = &self.queue;
        self.items.retain(|id, _| queue.iter().any(|s| s.id == *id));
        self.stop.retain(|id| queue.iter().any(|s| s.id == *id));
    }

    /// Keeps the edit of `id`, which left the engine's queue without it:
    /// the row stays, marked with `why`.
    fn keep(&mut self, id: InterceptId, why: KeptWhy, cx: &mut ToolCx) {
        self.kept.insert(id, why);
        cx.toast(why.toast(), ToastLevel::Warn);
        if self.kept.len() > MAX_KEPT {
            // The oldest one the user is not looking at.
            let oldest = self.kept.keys().copied().find(|k| Some(*k) != self.current);
            if let Some(old) = oldest {
                self.remove(old);
                cx.toast(KEPT_FULL, ToastLevel::Warn);
            }
        }
    }

    /// Why `id` is a kept edit, if it is one (nothing waits for it).
    pub fn kept(&self, id: InterceptId) -> Option<KeptWhy> {
        self.kept.get(&id).copied()
    }

    /// Discards the kept edit `id` (`None`: the one shown). Never right
    /// after another message took the screen: an edit cannot be brought
    /// back.
    pub fn discard_edit(
        &mut self,
        id: Option<InterceptId>,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        match id.or(self.current).filter(|id| self.kept.contains_key(id)) {
            Some(_) if self.held_back(Hold::Clicks, cx) => return,
            Some(id) => {
                self.remove(id);
                cx.toast(EDIT_DISCARDED, ToastLevel::Info);
            }
            None => cx.toast(NO_KEPT_EDIT, ToastLevel::Info),
        }
        self.sync(api);
        self.settle(cx.now(), Hold::Clicks);
    }

    /// Removes `id` from the mirror; the current item moves on to the next
    /// of its kind (else the one before it), without one to the message
    /// after it (or before, at the end). True if it was there.
    fn remove(&mut self, id: InterceptId) -> bool {
        self.items.remove(&id);
        self.kept.remove(&id);
        self.stop.remove(&id);
        let Some(i) = self.queue.iter().position(|s| s.id == id) else {
            return false;
        };
        let gone = self.queue.remove(i);
        self.groups.remove(&gone);
        if self.current == Some(id) {
            let kin = self
                .groups
                .position(&gone.request_kind)
                .and_then(|g| self.groups.list().get(g))
                .and_then(|g| {
                    let next = g.ids.iter().find(|k| **k > id);
                    next.or_else(|| g.ids.last()).copied()
                });
            self.current = kin.or_else(|| {
                self.queue
                    .get(i)
                    .or_else(|| i.checked_sub(1).and_then(|j| self.queue.get(j)))
                    .map(|s| s.id)
            });
            self.restyle_at = None;
            self.show_request = false;
        }
        true
    }

    /// Forgets everything queued (intercept went off); kept edits stay.
    fn clear(&mut self) {
        let ids: Vec<InterceptId> = self
            .queue
            .iter()
            .map(|s| s.id)
            .filter(|id| !self.kept.contains_key(id))
            .collect();
        for id in ids {
            self.remove(id);
        }
    }

    /// Picks a current item if there is none and loads its editor.
    ///
    /// Only the current item and edited ones keep an editor: an editor over
    /// a message near [`EDIT_LIMIT`] costs several times its size (line
    /// index, highlight spans, undo), so paging through a long queue must
    /// not keep one per item viewed.
    pub fn sync(&mut self, api: Option<&dyn InterceptApi>) {
        if self.current_index().is_none() {
            self.current = self.queue.first().map(|s| s.id);
        }
        self.clock = crate::tools::wall_now();
        self.keep_focus();
        // Follow the message that took the screen; a list the user
        // scrolled stays where it is while others come and go.
        self.scroll_lists(self.follows != self.current);
        self.follows = self.current;
        let current = self.current;
        let kept = &self.kept;
        self.items
            .retain(|id, l| Some(*id) == current || l.is_edited() || kept.contains_key(id));
        let Some(id) = self.current else { return };
        if !self.items.contains_key(&id) {
            let (Some(api), Some(summary)) = (api, self.current_summary().cloned()) else {
                return;
            };
            if let Some(msg) = api.get(id) {
                let mut loaded = Loaded::new(msg, &summary, self.scroll_lines);
                if let Some(request) = api.request_of(id) {
                    let mut ed = Loaded::read_only(&request, self.scroll_lines, false);
                    ed.set_line_marks(self.sent.get(&summary.exchange_id).cloned());
                    loaded.answers = Some(ed);
                }
                self.items.insert(id, loaded);
            }
        }
        self.apply_view();
        // A large body opens with region-only colours and is highlighted
        // in the background: the timer must deliver it without a keystroke
        // (polled at the job's pace, see `restyle_deadline`).
        if self.restyle_at.is_none() {
            if let Some(l) = self.items.get(&id) {
                self.restyle_at = restyle_deadline(&l.editor, Instant::now());
            }
        }
    }

    /// The views a held message has: (label, node action id, the action a
    /// press runs, lit). None for a WebSocket payload, nor while the message
    /// before its edit is shown (that one is only read, raw).
    pub fn switch(&self) -> Vec<(&'static str, &'static str, Action, bool)> {
        use crate::action::ViewCmd;
        let Some(l) = self
            .current_loaded()
            .filter(|l| !l.ws && l.before.is_none())
        else {
            return Vec::new();
        };
        let response = l.editor.message().kind() == hexe_core::http::MessageKind::Response;
        let item = |view| Action::MessageView { response, view };
        vec![
            ("raw", "view.raw", item(ViewCmd::Raw), !self.pretty),
            (
                crate::tools::peek::PRETTY,
                "view.pretty",
                item(ViewCmd::Pretty),
                self.pretty,
            ),
        ]
    }

    /// What Save to file takes: the held message as Forward would relay it
    /// (P-DE-9): whole, as edited, an edit's `Content-Length` updated when
    /// Forward updates it. None for a WebSocket payload.
    pub(crate) fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        let l = self.current_loaded().filter(|l| !l.ws)?;
        let mut message = l.current().clone();
        if self.auto_length && l.is_edited() {
            if let Ok((fixed, _)) = update_forward_length(message.clone(), &l.method) {
                message = fixed;
            }
        }
        let response = message.kind() == hexe_core::http::MessageKind::Response;
        let (request, response) = if response {
            (None, Some(message))
        } else {
            (Some(message), None)
        };
        Some(crate::app::save_file::SaveSource {
            request,
            response,
            url: self.current_summary().map(|s| s.url.clone()),
            https: self
                .current_summary()
                .is_some_and(|s| s.target.scheme == hexe_core::net::Scheme::Https),
        })
    }

    /// Puts the current editor in the view chosen (the bytes stay).
    fn apply_view(&mut self) {
        let view = if self.pretty {
            crate::tools::peek::MsgView::Pretty
        } else {
            crate::tools::peek::MsgView::Raw
        };
        if let Some(l) = self.current.and_then(|id| self.items.get_mut(&id)) {
            if !l.ws {
                crate::tools::peek::apply_view(&mut l.editor, view);
            }
        }
    }

    /// `view.raw` and `view.pretty` on the held message (pretty again is
    /// raw); false for the views it has not.
    fn view_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        use crate::action::ViewCmd;
        let (Action::View(view) | Action::MessageView { view, .. }) = action else {
            return false;
        };
        let on = match view {
            ViewCmd::Raw => false,
            ViewCmd::Pretty => !self.pretty,
            _ => return false,
        };
        let Some(l) = self.current_loaded() else {
            cx.toast(NOTHING, ToastLevel::Info);
            return true;
        };
        if l.ws {
            cx.toast("Pretty is for HTTP messages", ToastLevel::Info);
            return true;
        }
        self.pretty = on;
        // The view is the edit's: it is what is shown then.
        if let Some(l) = self.current.and_then(|id| self.items.get_mut(&id)) {
            l.before = None;
        }
        self.show_request = false;
        self.apply_view();
        self.panes.set_focus(MESSAGE);
        if *view == ViewCmd::Pretty {
            let text = crate::tools::peek::pretty_toast(self.current_loaded().map(|l| &l.editor));
            cx.toast(text, ToastLevel::Info);
        }
        true
    }

    // ---- commands -------------------------------------------------------

    /// Forwards the current item (`Ctrl+F`).
    pub fn forward_current(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        match self.current {
            Some(_) if self.held_back(Hold::Keys, cx) => {}
            Some(id) => self.forward(id, api, cx),
            None => cx.toast(NOTHING, ToastLevel::Info),
        }
    }

    /// Drops the current item (`Ctrl+D`).
    pub fn drop_current(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        match self.current {
            Some(_) if self.held_back(Hold::Keys, cx) => {}
            Some(id) => self.drop_item(id, api, cx),
            None => cx.toast(NOTHING, ToastLevel::Info),
        }
    }

    /// `verb` and what item `id` is, for a toast (`Forwarded GET
    /// example.com/a`).
    fn left_toast(&self, verb: &str, id: InterceptId) -> String {
        match self.queue.iter().find(|s| s.id == id) {
            Some(s) => left_text(verb, s),
            None => format!("{verb} a message"),
        }
    }

    /// Forwards `id`: its edits if it has any, else unmodified (`None`).
    pub fn forward(&mut self, id: InterceptId, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        if self.kept.contains_key(&id) {
            cx.toast(NOBODY_WAITS, ToastLevel::Info);
            return;
        }
        let edits = self.items.get(&id).and_then(Loaded::edits);
        let edited = edits.is_some();
        let verb = if edits.is_some() {
            "Forwarded edited"
        } else {
            "Forwarded"
        };
        let held = self.queue.iter().find(|s| s.id == id);
        let text = match (held, &edits) {
            // What was sent, not what was held (CQ-5).
            (Some(s), Some(sent)) if s.kind == InterceptKind::Request => sent_text(s, sent),
            _ => self.left_toast(verb, id),
        };
        // Gone already: whatever comes up next did so by itself.
        let mut hold = Hold::Keys;
        match self.release(id, edits, api) {
            Ok(update) => {
                hold = Hold::Clicks;
                self.remove(id);
                cx.toast(with_length_note(text, update), ToastLevel::Info);
            }
            Err(InterceptError::EmptyEdit(_)) => cx.toast(EMPTY_EDIT, ToastLevel::Warn),
            // It left before its notice came: the edit stays (QA-3125).
            Err(_) if edited => self.keep(id, KeptWhy::Unknown, cx),
            Err(_) => {
                self.remove(id);
                cx.toast(GONE, ToastLevel::Info);
            }
        }
        self.sync(Some(api));
        self.settle(cx.now(), hold);
    }

    /// Hands `id` to the engine, with its edit and the user's wish for its
    /// response; an edit's changed lines are kept for that response.
    fn release(
        &mut self,
        id: InterceptId,
        edits: Option<HttpMessage>,
        api: &dyn InterceptApi,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        let marks = edits.is_some().then(|| {
            let ed = &self.items.get(&id)?.editor;
            Some(Arc::new(ed.line_marks()?.to_vec()))
        });
        let exchange = self
            .summary(id)
            .filter(|s| s.kind == InterceptKind::Request)
            .map(|s| s.exchange_id);
        let done = if self.stop.contains(&id) {
            api.forward_with(id, edits, true)
        } else {
            api.forward(id, edits)
        };
        if let (Ok(_), Some(exchange), Some(marks)) = (&done, exchange, marks.flatten()) {
            self.sent.insert(exchange, marks);
            while self.sent.len() > MAX_SENT {
                self.sent.pop_first();
            }
        }
        done
    }

    /// Drops `id`: nothing is forwarded, the client connection closes.
    pub fn drop_item(&mut self, id: InterceptId, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        if self.kept.contains_key(&id) {
            cx.toast(NOBODY_WAITS, ToastLevel::Info);
            return;
        }
        let text = self.left_toast("Dropped", id);
        let hold = match api.drop(id) {
            Ok(()) => {
                cx.toast(text, ToastLevel::Info);
                Hold::Clicks
            }
            Err(_) => {
                cx.toast(GONE, ToastLevel::Info);
                Hold::Keys
            }
        };
        self.remove(id);
        self.sync(Some(api));
        self.settle(cx.now(), hold);
    }

    /// Forwards every edited item with its edits. Returns how many went
    /// and how many were emptied (the engine refuses those, so they are
    /// released unmodified with the rest).
    fn forward_edited(&mut self, api: &dyn InterceptApi, cx: &mut ToolCx) -> (usize, usize) {
        let edited: Vec<(InterceptId, HttpMessage)> = self
            .items
            .iter()
            .filter(|(id, _)| !self.kept.contains_key(id))
            .filter_map(|(id, l)| l.edits().map(|m| (*id, m)))
            .collect();
        let (mut sent, mut emptied) = (0, 0);
        for (id, msg) in edited {
            match self.release(id, Some(msg), api) {
                Ok(_) => {
                    sent += 1;
                    self.remove(id);
                }
                Err(InterceptError::EmptyEdit(_)) => emptied += 1,
                // Already gone (client left, timed out): the edit stays, its
                // notice says why.
                Err(_) => self.keep(id, KeptWhy::Unknown, cx),
            }
        }
        (sent, emptied)
    }

    /// Forward all: every message in the queue now goes, edited ones with
    /// their edits, the rest unmodified. Intercept stays on (that is what
    /// the toggle is for), so a burst of noise can be cleared while
    /// intercepting. Only listed items go: one the engine queued after the
    /// mirror was drawn is not something the user chose to release.
    pub fn forward_all(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        if !self.queue.is_empty() && self.held_back(Hold::Bulk, cx) {
            return;
        }
        self.forward_all_upto(None, api, cx);
    }

    /// A click on `Forward all`, drawn when `upto` was the last one held.
    pub fn click_forward_all(
        &mut self,
        upto: InterceptId,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        if !self.held_back(Hold::Clicks, cx) {
            self.forward_all_upto(Some(upto), api, cx);
        }
    }

    /// A set was sent or dropped at `now`: until [`SETTLE`] has passed, what
    /// arrives does not follow it, also where the shown message stayed.
    fn settle_bulk(&mut self, now: Instant) {
        self.settle(now, Hold::Bulk);
        self.guard = Some((now, Hold::Bulk));
    }

    /// [`Self::forward_all`] up to message `upto`, the last one held when
    /// the button was drawn.
    fn forward_all_upto(
        &mut self,
        upto: Option<InterceptId>,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let all: Vec<InterceptId> = self.queue.iter().map(|s| s.id).collect();
        let ids: Vec<InterceptId> = self
            .waiting(&all)
            .filter(|id| upto.is_none_or(|u| *id <= u))
            .collect();
        let (sent, emptied) = self.forward_these(&ids, api, cx);
        if emptied > 0 {
            cx.toast(emptied_text(emptied), ToastLevel::Warn);
        } else if sent == 0 {
            cx.toast(NOTHING, ToastLevel::Info);
        } else {
            cx.toast(forwarded_all_text(sent), ToastLevel::Info);
        }
        self.sync(Some(api));
        if !ids.is_empty() {
            self.settle_bulk(cx.now());
        }
    }

    /// Forwards `ids`, each with its edit if it has one. Returns how many
    /// went and how many of those were emptied (sent as they came).
    fn forward_these(
        &mut self,
        ids: &[InterceptId],
        api: &dyn InterceptApi,
        cx: &mut ToolCx,
    ) -> (usize, usize) {
        let (mut sent, mut emptied) = (0, 0);
        for id in ids.iter().copied() {
            let edits = self.items.get(&id).and_then(Loaded::edits);
            let edited = edits.is_some();
            let result = match self.release(id, edits, api) {
                // The engine refuses an empty message: release it as parked.
                Err(InterceptError::EmptyEdit(_)) => {
                    emptied += 1;
                    self.release(id, None, api)
                }
                other => other,
            };
            if result.is_ok() {
                sent += 1;
            } else if edited {
                // Already gone: the edit stays, its late notice says why.
                self.keep(id, KeptWhy::Unknown, cx);
                continue;
            }
            self.remove(id);
        }
        (sent, emptied)
    }

    /// Forward or Drop for the shown kind, by key: what is in it now.
    pub fn kind_key(&mut self, forward: bool, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        match self.kind_now() {
            Some(_) if self.held_back(Hold::Bulk, cx) => {}
            Some(of) => self.kind_verb(forward, of, api, cx),
            None => cx.toast(NOTHING, ToastLevel::Info),
        }
    }

    /// The last message of the shown kind now, with the kind's number: what
    /// a key acts on.
    pub fn kind_now(&self) -> Option<(u32, InterceptId)> {
        let g = self.group()?;
        Some((g.id, *g.ids.last()?))
    }

    /// Forwards (`forward`) or drops the messages of group `group` that
    /// were in it when `upto` was its last one. Those that came since stay.
    fn kind_verb(
        &mut self,
        forward: bool,
        (group, upto): (u32, InterceptId),
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let Some(g) = self.groups.get(group) else {
            cx.toast(KIND_GONE, ToastLevel::Info);
            return;
        };
        let kind = g.kind.clone();
        let ids: Vec<InterceptId> = self.waiting(&g.ids).filter(|id| *id <= upto).collect();
        let any = !ids.is_empty();
        let (n, emptied) = if forward {
            self.forward_these(&ids, api, cx)
        } else {
            let mut n = 0;
            for id in ids {
                n += usize::from(api.drop(id).is_ok());
                self.remove(id);
            }
            (n, 0)
        };
        if emptied > 0 {
            cx.toast(emptied_text(emptied), ToastLevel::Warn);
        } else if n == 0 {
            cx.toast(KIND_GONE, ToastLevel::Info);
        } else {
            let verb = if forward { "Forwarded" } else { "Dropped" };
            cx.toast(kind_text(verb, n, &kind), ToastLevel::Info);
        }
        self.sync(Some(api));
        if any {
            self.settle_bulk(cx.now());
        }
    }

    /// A click on a button for a whole kind, drawn when `of` was in it.
    pub fn click_kind(
        &mut self,
        forward: bool,
        of: (u32, InterceptId),
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        if !self.held_back(Hold::Clicks, cx) {
            self.kind_verb(forward, of, api, cx);
        }
    }

    // ---- what passes ------------------------------------------------------

    /// Lets the shown message's kind pass from now on, or stops it again.
    /// Nothing is sent: the messages of it that wait stay.
    pub fn let_pass(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        let Some(kind) = self.current_summary().map(|s| s.request_kind.clone()) else {
            cx.toast(NOTHING, ToastLevel::Info);
            return;
        };
        if self.held_back(Hold::Keys, cx) {
            return;
        }
        let pass = self.passing.rule_for(&kind).is_none();
        self.set_pass(kind, pass, api, cx);
    }

    /// A click on `Let this kind pass` (`pass`) or `Stop this kind again`,
    /// drawn for group `group`.
    pub fn click_let_pass(
        &mut self,
        group: u32,
        pass: bool,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        if self.held_back(Hold::Clicks, cx) {
            return;
        }
        match self.groups.get(group).map(|g| g.kind.clone()) {
            Some(kind) => self.set_pass(kind, pass, api, cx),
            None => cx.toast(KIND_GONE, ToastLevel::Info),
        }
    }

    /// Lets `kind` pass, or takes back the rule that does: the one for
    /// exactly this kind first.
    fn set_pass(
        &mut self,
        kind: RequestKind,
        pass: bool,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        let rule = self.passing.rule_for(&kind).map(|p| p.id);
        match self.passing.exact(&kind).or(rule) {
            Some(id) if !pass => self.untick(id, Some(kind), api, cx),
            _ if pass => self.add_pass(PassRule::Kind(kind), api, cx),
            _ => cx.toast(NO_RULE, ToastLevel::Info),
        }
        // The button's label flipped: the second click of a double click
        // is not about what it says now.
        let now = cx.now();
        if self.guard.is_none_or(|(at, _)| !is_fresh(Some(at), now)) {
            self.guard = Some((now, Hold::Clicks));
        }
    }

    /// The choices of [`InterceptCmd::LetPassWider`] for the shown message:
    /// each rule and how many held messages are of it.
    pub fn widths(&self) -> Option<(u32, Vec<(PassRule, usize)>)> {
        let g = self.group()?;
        let widths = g.kind.widths().into_iter().map(|rule| {
            let n = self
                .groups
                .list()
                .iter()
                .filter(|g| rule.matches(&g.kind))
                .map(|g| self.waiting(&g.ids).count())
                .sum();
            (rule, n)
        });
        Some((g.id, widths.collect()))
    }

    /// Lets kind number `kind` pass, as wide as its `width`th choice.
    pub fn let_pass_width(
        &mut self,
        kind: u32,
        width: u8,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        let rule = self
            .groups
            .get(kind)
            .and_then(|g| g.kind.widths().into_iter().nth(usize::from(width)));
        match rule {
            Some(rule) => self.add_pass(rule, api, cx),
            None => cx.toast(KIND_GONE, ToastLevel::Info),
        }
    }

    fn add_pass(&mut self, rule: PassRule, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let text = held::rule_text(&rule);
        match api.add_pass(rule) {
            Ok(_) => cx.toast(fit_toast(&format!("Passes now · {text}")), ToastLevel::Info),
            Err(_) => cx.toast(TOO_MANY_PASSES, ToastLevel::Warn),
        }
        self.rules_at = Some(cx.now());
        self.recount(api);
    }

    /// A click on the row of pass rule `id`: takes it back. Not while the
    /// rows just moved because a rule came or went.
    pub fn take_back(&mut self, id: PassId, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        if is_fresh(self.rules_at, cx.now()) {
            cx.toast(CHANGED, ToastLevel::Info);
            return;
        }
        self.untick(id, None, api, cx);
    }

    /// Takes pass rule `id` back; `about`: the kind the user wants to stop.
    /// A kind named so stops also while new ones pass.
    fn untick(
        &mut self,
        id: PassId,
        about: Option<RequestKind>,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let rules = &self.passing.rules;
        let rule = rules.iter().find(|p| p.id == id).map(|p| p.rule.clone());
        let kind = about.or_else(|| match &rule {
            Some(PassRule::Kind(k)) => Some(k.clone()),
            _ => None,
        });
        let removed = api.remove_pass(id);
        if let Some(kind) = kind.as_ref().filter(|k| !k.ws) {
            api.stop_kind(kind.clone());
        }
        let wider = kind.is_some_and(|k| api.passes().iter().any(|p| p.rule.matches(&k)));
        match rule.filter(|_| removed) {
            Some(_) if wider => cx.toast(WIDER_RULE, ToastLevel::Info),
            Some(rule) => {
                let text = format!("Stops again · {}", held::rule_text(&rule));
                cx.toast(fit_toast(&text), ToastLevel::Info);
            }
            None => cx.toast(NO_RULE, ToastLevel::Info),
        }
        self.rules_at = Some(cx.now());
        self.recount(api);
    }

    /// A click on a row of the chooser: [`Self::toggle_seen`].
    pub fn click_seen(&mut self, n: u32, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        if !self.chooser_is_new(cx) {
            self.toggle_seen(n, api, cx);
        }
    }

    /// The chooser: stops kind number `n`, or lets it pass.
    pub fn toggle_seen(&mut self, n: u32, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let Some((_, seen)) = self.passing.seen.iter().find(|(k, _)| *k == n).cloned() else {
            return;
        };
        if seen.stops {
            if api.add_pass(PassRule::Kind(seen.kind)).is_err() {
                cx.toast(TOO_MANY_PASSES, ToastLevel::Warn);
            }
        } else {
            if let Some(id) = self.passing.exact(&seen.kind) {
                api.remove_pass(id);
            }
            api.stop_kind(seen.kind.clone());
            if api.passes().iter().any(|p| p.rule.matches(&seen.kind)) {
                cx.toast(WIDER_RULE, ToastLevel::Info);
            }
        }
        self.recount(api);
    }

    /// The switches of what passes: new kinds, static files, WebSocket
    /// messages. False if `cmd` is none of them.
    pub fn pass_switch(
        &mut self,
        cmd: InterceptCmd,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if !matches!(
            cmd,
            InterceptCmd::StopNew | InterceptCmd::StopStatic | InterceptCmd::ToggleWs
        ) {
            return false;
        }
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return true;
        };
        if self.chooser_is_new(cx) {
            return true;
        }
        match cmd {
            InterceptCmd::StopNew => {
                let on = !api.stops_new();
                api.set_stops_new(on);
                cx.toast(if on { NEW_STOP } else { NEW_PASS }, ToastLevel::Info);
            }
            InterceptCmd::StopStatic => {
                let pass = !api.static_files_pass();
                if api.set_static_files_pass(pass) {
                    let text = if pass { STATIC_PASS } else { STATIC_STOP };
                    cx.toast(text, ToastLevel::Info);
                } else {
                    cx.toast(STATIC_FAILED, ToastLevel::Warn);
                }
            }
            _ => {
                let on = !(self.ws_to_server && self.ws_to_client);
                for dir in [WsDirection::ToServer, WsDirection::ToClient] {
                    api.set_intercept_ws(dir, on);
                }
                self.ws_to_server = api.intercepts_ws(WsDirection::ToServer);
                self.ws_to_client = api.intercepts_ws(WsDirection::ToClient);
                cx.toast(if on { WS_STOP } else { WS_PASS }, ToastLevel::Info);
            }
        }
        self.recount(api);
        true
    }

    // ---- the shown message --------------------------------------------------

    /// Marks the shown request so that its response stops, or not after all.
    pub fn stop_response(&mut self, cx: &mut ToolCx) {
        match self.current {
            Some(_) if self.held_back(Hold::Keys, cx) => {}
            Some(id) => self.mark_response(id, !self.stop.contains(&id), cx),
            None => cx.toast(NOTHING, ToastLevel::Info),
        }
    }

    /// A click on the tick `stop its response`, drawn for request `id`.
    pub fn click_stop_response(&mut self, id: InterceptId, on: bool, cx: &mut ToolCx) {
        if !self.held_back(Hold::Clicks, cx) {
            self.mark_response(id, on, cx);
        }
    }

    fn mark_response(&mut self, id: InterceptId, on: bool, cx: &mut ToolCx) {
        match self.summary(id).map(|s| s.kind) {
            Some(InterceptKind::Request) if !self.kept.contains_key(&id) => {
                if on {
                    self.stop.insert(id);
                } else {
                    self.stop.remove(&id);
                }
            }
            Some(_) => cx.toast(NO_RESPONSE, ToastLevel::Info),
            None => cx.toast(GONE, ToastLevel::Info),
        }
    }

    /// Puts the shown message back as it came (one undoable edit), or
    /// shows it as it came (`show`) without touching the edit.
    pub fn before(&mut self, show: bool, cx: &mut ToolCx) {
        let loaded = self.current.and_then(|id| self.items.get_mut(&id));
        let Some(l) = loaded.filter(|l| l.is_edited()) else {
            cx.toast(NOT_EDITED, ToastLevel::Info);
            return;
        };
        // An undo of the edit before would hit this one.
        let by_itself = self
            .guard
            .is_some_and(|(at, hold)| hold == Hold::Keys && is_fresh(Some(at), cx.now()));
        if by_itself && !show {
            cx.toast(CHANGED, ToastLevel::Info);
            return;
        }
        if show {
            l.toggle_before();
        } else {
            let original = l.original.clone();
            if let EditorOutcome::Rejected(r) = l
                .editor
                .replace_all_as(original.as_bytes(), hexe_core::http::EditSource::Received)
            {
                cx.toast(r.message(), ToastLevel::Info);
            }
            l.refresh_warning();
        }
        self.panes.set_focus(MESSAGE);
    }

    /// The `Request  Response` switch, where one of them fits.
    pub fn switch_message(&mut self, cmd: crate::action::MessageCmd) -> bool {
        use crate::action::MessageCmd;
        if self.current_loaded().is_none_or(|l| l.answers.is_none()) {
            return false;
        }
        self.show_request = match cmd {
            MessageCmd::Request => true,
            MessageCmd::Response => false,
            _ => !self.show_request,
        };
        self.panes
            .set_focus(if self.show_request { ANSWERS } else { MESSAGE });
        true
    }

    /// `← Places` and back to the kinds.
    pub fn show_places(&mut self, places: bool) {
        self.page.places = places;
        if !places && !self.queue.is_empty() {
            self.panes.set_focus(QUEUE);
        }
    }

    /// Toggles intercept. Turning it off forwards edited items with their
    /// edits first (the engine releases the rest unmodified). False when
    /// there is no engine yet (the app remembers the wish).
    pub fn toggle(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) -> bool {
        let Some(api) = api else { return false };
        // UX-03-03 #4: what turning it off forwards is named, counted.
        let (held, (sent, emptied)) = if api.is_enabled() {
            let held = api.pending().len();
            (held, self.forward_edited(api, cx))
        } else {
            (0, (0, 0))
        };
        self.enabled = api.toggle();
        if !self.enabled {
            self.clear();
        }
        if emptied > 0 {
            cx.toast(emptied_text(emptied), ToastLevel::Warn);
        } else if held > 0 && !self.enabled {
            cx.request(crate::tools::AppRequest::ToastWithKeys(
                off_forwarded_text(held, sent),
                ToastLevel::Info,
            ));
        } else if sent > 0 {
            cx.toast(sent_edited_text(sent), ToastLevel::Info);
        }
        self.recount(api);
        self.sync(Some(api));
        self.settle(cx.now(), Hold::Clicks);
        true
    }

    /// Sets intercept to `on` from the toolbar button drawn in the other
    /// state. Nothing happens if it is already `on` (it changed between
    /// press and release). False when there is no engine yet and the state
    /// should change (the app then toggles its remembered wish).
    pub fn set_enabled(
        &mut self,
        on: bool,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let current = api.map_or(self.enabled, |a| a.is_enabled());
        if current == on {
            return true;
        }
        // The button flips under the pointer (`Stop these`, `Turn off`): a
        // double click is one click.
        if is_fresh(self.switched_at, cx.now()) {
            cx.toast(CHANGED, ToastLevel::Info);
            return true;
        }
        if self.chooser_is_new(cx) {
            return true;
        }
        self.switched_at = Some(cx.now());
        match api {
            Some(_) => self.toggle(api, cx),
            None => {
                self.enabled = on;
                false
            }
        }
    }

    /// Turns response interception on or off.
    pub fn toggle_responses(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        if self.chooser_is_new(cx) {
            return;
        }
        let on = !api.intercepts_responses();
        api.set_intercept_responses(on);
        self.responses = on;
        let text = if on { RESPONSES_ON } else { RESPONSES_OFF };
        cx.toast(text, ToastLevel::Info);
    }

    /// Turns WebSocket interception for one direction on or off
    /// ([`InterceptCmd::ToggleWsToServer`] / [`InterceptCmd::ToggleWsToClient`]).
    pub fn toggle_ws(
        &mut self,
        cmd: InterceptCmd,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let dir = match cmd {
            InterceptCmd::ToggleWsToClient => WsDirection::ToClient,
            _ => WsDirection::ToServer,
        };
        let on = !api.intercepts_ws(dir);
        api.set_intercept_ws(dir, on);
        let text = match (dir, on) {
            (WsDirection::ToServer, true) => {
                self.ws_to_server = true;
                WS_TO_SERVER_ON
            }
            (WsDirection::ToServer, false) => {
                self.ws_to_server = false;
                WS_TO_SERVER_OFF
            }
            (WsDirection::ToClient, true) => {
                self.ws_to_client = true;
                WS_TO_CLIENT_ON
            }
            (WsDirection::ToClient, false) => {
                self.ws_to_client = false;
                WS_TO_CLIENT_OFF
            }
        };
        if on && !api.is_enabled() {
            // Armed but not running: say what starts it (websockets.md §7 #2).
            let text = match dir {
                WsDirection::ToServer => WS_TO_SERVER_ARMED,
                WsDirection::ToClient => WS_TO_CLIENT_ARMED,
            };
            cx.request(AppRequest::ToastWithKey {
                text: text.to_owned(),
                level: ToastLevel::Info,
                action: Box::new(Action::ToggleIntercept),
                verb: "starts",
            });
            return;
        }
        cx.toast(text, ToastLevel::Info);
    }

    /// Whether WebSocket messages to servers are intercepted (mirrored).
    pub fn ws_to_server(&self) -> bool {
        self.ws_to_server
    }

    /// Whether WebSocket messages to clients are intercepted (mirrored).
    pub fn ws_to_client(&self) -> bool {
        self.ws_to_client
    }

    /// Send to Recast / Ritual, Copy URL, Copy as curl, Copy as HTTP
    /// request on the current item. False if `action` is none of these.
    pub fn message_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if !matches!(
            action,
            Action::SendToRecast
                | Action::SendToRitual
                | Action::CopyUrl
                | Action::CopyAsCurl
                | Action::CopyAsHttp
        ) {
            return false;
        }
        let Some(summary) = self.current_summary().cloned() else {
            cx.toast(NOTHING, ToastLevel::Info);
            return true;
        };
        if *action == Action::CopyUrl {
            cx.request(AppRequest::Copy {
                text: summary.url.clone(),
                what: "URL",
            });
            return true;
        }
        if summary.kind == InterceptKind::Response {
            cx.toast(RESPONSE_NOT_REQUEST, ToastLevel::Info);
            return true;
        }
        if summary.kind.is_ws() {
            cx.toast(WS_NOT_REQUEST, ToastLevel::Info);
            return true;
        }
        let Some(loaded) = self.current_loaded() else {
            cx.toast(LOADING, ToastLevel::Info);
            return true;
        };
        let target = target_of(&summary);
        let request = loaded.current().clone();
        match action {
            Action::SendToRecast => cx.request(AppRequest::SendToRecast { request, target }),
            Action::SendToRitual => {
                let positions = if self.panes.focus() == MESSAGE && !loaded.too_large {
                    loaded
                        .editor
                        .selection()
                        .map(|s| std::iter::once(s.start..s.end).collect())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                cx.request(AppRequest::SendToRitual {
                    request,
                    target,
                    positions,
                });
            }
            Action::CopyAsHttp => cx.request(AppRequest::Copy {
                text: String::from_utf8_lossy(request.as_bytes()).into_owned(),
                what: "HTTP request",
            }),
            _ => cx.request(AppRequest::Copy {
                text: hexe_core::recast::to_curl(&request, &target),
                what: "curl command",
            }),
        }
        true
    }

    // ---- input ------------------------------------------------------------

    /// Shows message `id` because the user picked it.
    pub fn show(&mut self, id: InterceptId, api: Option<&dyn InterceptApi>) {
        if self.summary(id).is_none() {
            return;
        }
        if self.current != Some(id) {
            self.show_request = false;
        }
        self.current = Some(id);
        // The user's own pick: the buttons are about it at once.
        self.seen = self.current;
        self.guard = None;
        self.restyle_at = None;
        self.sync(api);
    }

    /// Shows group `id`: its first message, unless one of it is shown.
    pub fn show_kind(&mut self, id: u32, api: Option<&dyn InterceptApi>) {
        let Some(first) = self.groups.get(id).and_then(|g| g.ids.first().copied()) else {
            return;
        };
        if self.group().is_none_or(|g| g.id != id) {
            self.show(first, api);
        }
    }

    /// Shows what line `i` of the kinds list is about.
    fn show_line(&mut self, i: usize, api: Option<&dyn InterceptApi>) {
        let line = self.lines(self.flat()).get(i).copied();
        match line {
            Some(Line {
                member: Some(id), ..
            }) => self.show(id, api),
            Some(Line { group, .. }) => {
                if let Some(id) = self.groups.list().get(group).map(|g| g.id) {
                    self.show_kind(id, api);
                }
            }
            None => {}
        }
    }

    /// Scrolls the kinds list and the members table so the current message
    /// is visible.
    fn ensure_visible(&mut self) {
        self.scroll_lists(true);
    }

    /// Keeps both lists inside their rows, and with `follow` on the current
    /// message.
    fn scroll_lists(&mut self, follow: bool) {
        let scroll = |at: Option<usize>, len: usize, top: usize, rows: usize| {
            let rows = rows.max(1);
            let top = match at.filter(|_| follow) {
                Some(i) if i < top => i,
                Some(i) if i >= top + rows => i + 1 - rows,
                _ => top,
            };
            top.min(len.saturating_sub(rows))
        };
        let lines = self.lines(self.flat());
        self.queue_top = scroll(
            self.current_line(&lines),
            lines.len(),
            self.queue_top,
            self.queue_rows,
        );
        let (at, len) = match (self.group(), self.current) {
            (Some(g), Some(id)) => (g.ids.binary_search(&id).ok(), g.ids.len()),
            _ => (None, 0),
        };
        self.members.0 = scroll(at, len, self.members.0, self.members.1);
    }

    /// Wheel over the kinds or the members: scrolls without changing the
    /// current item (what Forward acts on never changes under the pointer).
    pub fn scroll_list(&mut self, pane: usize, delta: i32) {
        let (len, rows) = if pane == MEMBERS {
            (self.group().map_or(0, |g| g.ids.len()), self.members.1)
        } else {
            (self.lines(self.flat()).len(), self.queue_rows)
        };
        let top = if pane == MEMBERS {
            &mut self.members.0
        } else {
            &mut self.queue_top
        };
        let to = i64::try_from(*top).unwrap_or(i64::MAX) + i64::from(delta);
        *top = usize::try_from(to.max(0))
            .unwrap_or(0)
            .min(len.saturating_sub(rows.max(1)));
    }

    /// Scrolls the chooser by `delta` rows; its row stays on screen.
    pub fn scroll_seen(&mut self, delta: i32) {
        let (sel, top, rows) = self.seen_at;
        let rows = rows.max(1);
        let to = i64::try_from(top).unwrap_or(i64::MAX) + i64::from(delta);
        let top = usize::try_from(to.max(0))
            .unwrap_or(0)
            .min(self.passing.seen.len().saturating_sub(rows));
        self.seen_at = (sel.clamp(top, top + rows - 1), top, rows);
    }

    /// The panes that take the focus now, in reading order.
    pub fn focus_stops(&self) -> Vec<usize> {
        if self.queue.is_empty() {
            return vec![MESSAGE];
        }
        let shape = super::intercept_render::rects(self, self.area, self.flat());
        let members = !self.flat() && self.group().is_some_and(|g| g.ids.len() > 1);
        let beside = shape.divider.height > 0;
        let mut out = Vec::with_capacity(4);
        if !self.flat() {
            out.push(QUEUE);
        }
        if members && beside {
            out.push(MEMBERS);
        }
        if shape.answers.height > 0 {
            out.push(ANSWERS);
        }
        if shape.message.height > 0 || shape.answers.height == 0 {
            out.push(MESSAGE);
        }
        if members && !beside {
            out.push(MEMBERS);
        }
        if self.flat() {
            out.push(QUEUE);
        }
        out
    }

    /// Focus on something that is there: a pane that went leaves it to the
    /// message.
    fn keep_focus(&mut self) {
        let stops = self.focus_stops();
        if !stops.contains(&self.panes.focus()) {
            let shown = [MESSAGE, ANSWERS].into_iter().find(|p| stops.contains(p));
            self.panes.set_focus(shown.unwrap_or(MESSAGE));
        }
    }

    /// Tab: the next of [`Self::focus_stops`].
    fn focus_step(&mut self, forward: bool) {
        let stops = self.focus_stops();
        let n = stops.len().max(1);
        let at = stops
            .iter()
            .position(|p| *p == self.panes.focus())
            .unwrap_or(0);
        let to = if forward { at + 1 } else { at + n - 1 } % n;
        if let Some(p) = stops.get(to) {
            self.panes.set_focus(*p);
        }
    }

    /// A right press over the message editor at cell (`col`, `row`): moves
    /// the caret there unless it lies in the selection (E3).
    pub fn point_at_editor(&mut self, pane: usize, col: u16, row: u16) -> bool {
        self.editor_of(pane).is_some_and(|ed| ed.point_at(col, row))
    }

    /// The editor pane `pane` shows: the answered request, the message
    /// before its edit, else the message.
    fn editor_of(&mut self, pane: usize) -> Option<&mut Editor> {
        let l = self.items.get_mut(&self.current?)?;
        match (pane, l.before.is_some()) {
            (ANSWERS, _) => l.answers.as_mut(),
            (_, true) => l.before.as_mut(),
            _ => Some(&mut l.editor),
        }
    }

    /// The editor pane `pane` shows, to read.
    pub fn shown_editor(&self, pane: usize) -> Option<&Editor> {
        let l = self.current_loaded()?;
        match pane {
            ANSWERS => l.answers.as_ref(),
            _ => Some(l.shown()),
        }
    }

    /// True while a find field of the message's bottom bar has the keys.
    pub fn find_typing(&self) -> bool {
        self.panes.focus() == MESSAGE && self.current_loaded().is_some_and(|l| l.find.typing())
    }

    /// The bottom bar (the message role's find and replace, F5): a press
    /// on it and a `find.*` command go to the held message and take the
    /// focus there, and while a field of the bar has the keys so does
    /// typing. False when the action is not the bar's. A replace is an
    /// edit of the held message like any other (nothing is forwarded).
    pub fn find_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let mine = match action {
            Action::PaneFind { .. } | Action::Find(_) | Action::FindPick(_) => true,
            _ => self.find_typing(),
        };
        let Some(l) = self.current.and_then(|id| self.items.get_mut(&id)) else {
            return false;
        };
        if !mine {
            return false;
        }
        // The bar works on the edit: it is what is shown then.
        l.before = None;
        let before = l.editor.revision();
        let (find, mut subject) = l.find_parts();
        let took = find.handle(action, &mut subject, cx);
        if l.editor.revision() != before {
            l.refresh_warning();
            if l.editor.highlight_pending() {
                self.restyle_at = Some(cx.now() + RESTYLE_POLL);
            }
        }
        if took && !matches!(action, Action::Click(_)) {
            self.panes.set_focus(MESSAGE);
        }
        took
    }

    /// Hands `action` to the current editor; false if it ignored it.
    pub fn editor_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        self.editor_action_in(MESSAGE, action, cx)
    }

    /// Hands `action` to the editor pane `pane` shows; false if it ignored
    /// it. The answered request and the message before its edit are only
    /// read.
    pub fn editor_action_in(&mut self, pane: usize, action: &Action, cx: &mut ToolCx) -> bool {
        let reads = pane == ANSWERS || self.current_loaded().is_some_and(|l| l.before.is_some());
        if reads {
            return match self.editor_of(pane).map(|ed| ed.handle(action)) {
                None | Some(EditorOutcome::Ignored) => false,
                Some(EditorOutcome::Rejected(r)) => {
                    cx.toast(r.message(), ToastLevel::Info);
                    true
                }
                Some(_) => true,
            };
        }
        let Some(id) = self.current else { return false };
        let Some(l) = self.items.get_mut(&id) else {
            return false;
        };
        match l.editor.handle(action) {
            EditorOutcome::Ignored => false,
            EditorOutcome::Handled => true,
            EditorOutcome::Edited => {
                l.refresh_warning();
                if l.editor.highlight_pending() {
                    self.restyle_at = Some(cx.now() + RESTYLE_POLL);
                }
                true
            }
            EditorOutcome::Rejected(r) => {
                let text = if l.too_large { TOO_LARGE } else { r.message() };
                cx.toast(text, ToastLevel::Info);
                // Typing in the pretty view goes where it can be typed;
                // the key is not applied.
                if r == crate::editor::Rejection::PrettyView {
                    self.pretty = false;
                    self.apply_view();
                }
                true
            }
        }
    }

    /// Everything the intercept view does while it is shown, except the
    /// commands the Proxy tool routes itself (Forward, Drop, toggles).
    pub fn handle(
        &mut self,
        action: &Action,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.keys_wait.is_some_and(|until| cx.now() < until) && edits_or_confirms(action) {
            return true;
        }
        if self.find_action(action, cx) || self.view_action(action, cx) {
            return true;
        }
        if let Action::Message(cmd) = action {
            return self.switch_message(*cmd);
        }
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let double = !matches!(action, Action::Click(_));
                return match at.target {
                    Some(HitTarget::Row {
                        pane: pane @ (QUEUE | MEMBERS),
                        row,
                        ..
                    }) => {
                        self.panes.set_focus(pane);
                        match usize::try_from(row) {
                            // A line of the kinds list.
                            Ok(i) if pane == QUEUE => self.show_line(i, api),
                            // A message, by its place in its group.
                            Ok(i) => {
                                let id = self.group().and_then(|g| g.ids.get(i).copied());
                                if let Some(id) = id {
                                    self.show(id, api);
                                }
                            }
                            Err(_) => {}
                        }
                        if double {
                            self.panes.set_focus(MESSAGE);
                        }
                        true
                    }
                    Some(HitTarget::Pane {
                        pane: pane @ (QUEUE | MEMBERS),
                        ..
                    }) => {
                        self.panes.set_focus(pane);
                        true
                    }
                    Some(HitTarget::Pane {
                        pane: pane @ (MESSAGE | ANSWERS),
                        ..
                    }) => {
                        self.panes.set_focus(pane);
                        self.editor_action_in(pane, action, cx);
                        true
                    }
                    _ => false,
                };
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                return match from.target {
                    Some(HitTarget::Pane {
                        pane: pane @ (MESSAGE | ANSWERS),
                        ..
                    }) => {
                        self.editor_action_in(pane, action, cx);
                        true
                    }
                    _ => false,
                };
            }
            Action::FocusNext => {
                self.focus_step(true);
                return true;
            }
            Action::FocusPrev => {
                self.focus_step(false);
                return true;
            }
            _ => {}
        }
        if self.message_action(action, cx) {
            return true;
        }
        // The message is the only thing it can fix, whichever pane has focus.
        if *action == Action::FixContentLength {
            if self
                .current_loaded()
                .is_some_and(|l| !l.ws && l.bodiless_response())
            {
                cx.toast(NO_BODY_TO_FIX, ToastLevel::Info);
                return true;
            }
            return self.editor_action(action, cx);
        }
        let focus = self.panes.focus();
        if self.current.is_none() {
            return self.chooser_action(action, api, cx);
        }
        match focus {
            QUEUE | MEMBERS => {
                let (stops, rows) = if focus == QUEUE {
                    (self.stops(), self.queue_rows)
                } else {
                    let ids = self.group().map(|g| g.ids.clone()).unwrap_or_default();
                    (ids, self.members.1)
                };
                match action {
                    // Home/End/page through the shared list navigation
                    // (roles-tables §2.2); the sync rides in QueueNav.
                    a if list_step(a) => {
                        let page = i32::try_from(rows.max(1)).unwrap_or(i32::MAX);
                        let mut nav = QueueNav {
                            stops,
                            view: self,
                            api,
                        };
                        crate::tools::list_nav::handle_list_nav(&mut nav, action, page, cx)
                            == crate::tools::Handled::Yes
                    }
                    Action::Confirm => {
                        self.panes.set_focus(MESSAGE);
                        true
                    }
                    _ => false,
                }
            }
            pane => self.editor_action_in(pane, action, cx),
        }
    }

    /// The keys with nothing held: the arrows walk the chooser, `Confirm`
    /// ticks its row.
    fn chooser_action(
        &mut self,
        action: &Action,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.passing.seen.is_empty() {
            return false;
        }
        let took = match action {
            a if list_step(a) => {
                let page = i32::try_from(self.seen_rows()).unwrap_or(i32::MAX);
                crate::tools::list_nav::handle_list_nav(&mut SeenNav(self), action, page, cx)
                    == crate::tools::Handled::Yes
            }
            Action::Confirm => {
                if let Some(n) = self.passing.seen.get(self.seen_at.0).map(|(n, _)| *n) {
                    self.click_seen(n, api, cx);
                }
                true
            }
            _ => false,
        };
        if took {
            // Armed: should a message arrive now, the next key press was
            // meant for this list ([`Self::settle`] starts the clock).
            self.keys_wait = Some(cx.now());
        }
        took
    }

    // ---- timers and layout ----------------------------------------------

    /// When the current editor wants a deferred re-highlight, the verbs
    /// take clicks again, a wait on screen moves on, or what passes is
    /// to be read again.
    pub fn deadline(&self) -> Option<Instant> {
        let settled = self.guard.map(|(at, _)| at + SETTLE);
        [self.restyle_at, settled, self.clock_due, self.recount_at]
            .into_iter()
            .flatten()
            .min()
    }

    /// Runs what is due.
    pub fn on_tick(&mut self, now: Instant, api: Option<&dyn InterceptApi>) {
        if self.guard.is_some_and(|(at, _)| now >= at + SETTLE) {
            self.guard = None;
        }
        if self.recount_at.is_some_and(|at| now >= at) {
            self.recount_at = None;
            if let Some(api) = api {
                self.recount(api);
            }
        }
        // The waits move on once a second, only while somebody waits.
        if self.waiting_count() == 0 {
            self.clock_due = None;
        } else if self.clock_due.is_none_or(|at| now >= at) {
            self.clock = crate::tools::wall_now();
            self.clock_due = Some(now + SECOND);
        }
        let Some(at) = self.restyle_at else { return };
        if now < at {
            return;
        }
        self.restyle_at = None;
        let Some(l) = self.current.and_then(|id| self.items.get_mut(&id)) else {
            return;
        };
        l.editor.tick();
        self.restyle_at = restyle_deadline(&l.editor, now);
    }

    /// The editor's geometry from the last frame.
    pub fn set_editor_view(&mut self, view: EditorView) {
        if let Some(l) = self.current.and_then(|id| self.items.get_mut(&id)) {
            if let Some(before) = l.before.as_mut() {
                before.set_view(view);
                return;
            }
            l.editor.set_view(view);
            // The bar's hits follow whatever changed the bytes since.
            let (find, mut subject) = l.find_parts();
            find.sync(&mut subject);
        }
    }

    /// The answered request's geometry from the last frame.
    pub fn set_answers_view(&mut self, view: EditorView) {
        if let Some(ed) = self.editor_of(ANSWERS) {
            ed.set_view(view);
        }
    }

    /// What the last frame drew: the view's `area`, whether the kinds were
    /// on the left bar (`page`), and the rows of the members table and the
    /// chooser, where they were drawn. True if that changes what is drawn.
    pub fn laid_out(
        &mut self,
        area: ratatui::layout::Rect,
        page: bool,
        members: Option<u16>,
        seen: Option<u16>,
    ) -> bool {
        let before = (self.queue_top, self.members, self.seen_at, self.page.drawn);
        let focus = self.panes.focus();
        self.area = area;
        self.page.drawn = page;
        if let Some(rows) = members {
            self.members.1 = usize::from(rows).max(1);
        }
        if let Some(rows) = seen {
            self.seen_at.2 = usize::from(rows).max(1);
            self.seen_visible();
        }
        self.keep_focus();
        // Only a change of place scrolls back to the current row: the wheel
        // may have scrolled away from it.
        if before.3 != page || before.1 .1 != self.members.1 {
            self.ensure_visible();
        }
        before != (self.queue_top, self.members, self.seen_at, self.page.drawn)
            || focus != self.panes.focus()
    }

    /// Kinds rows visible in the last frame (the tree's window, ST5).
    pub fn queue_rows(&self) -> usize {
        self.queue_rows.max(1)
    }

    /// Pending rows visible in the last frame; true if that changed what
    /// is drawn.
    pub fn set_queue_rows(&mut self, rows: u16) -> bool {
        let rows = usize::from(rows).max(1);
        if rows == self.queue_rows {
            return false;
        }
        self.queue_rows = rows;
        let before = self.queue_top;
        self.ensure_visible();
        before != self.queue_top
    }
}

/// When to look at `editor`'s highlighting again, if it is still an
/// approximation: its own deadline (a background job is polled often, a
/// typing pause waits), never sooner than [`MIN_POLL`] after `now`. Stored,
/// so the pause between two looks is counted from the tick.
fn restyle_deadline(editor: &Editor, now: Instant) -> Option<Instant> {
    if !editor.highlight_pending() {
        return None;
    }
    let at = editor.next_deadline().unwrap_or(now + RESTYLE_POLL);
    Some(at.max(now + MIN_POLL))
}

/// The actions that step through a list.
fn list_step(action: &Action) -> bool {
    matches!(
        action,
        Action::ScrollUp
            | Action::ScrollDown
            | Action::PageUp
            | Action::PageDown
            | Action::ScrollTop
            | Action::ScrollBottom
    )
}

/// Whether `at` is less than [`SETTLE`] before `now`.
fn is_fresh(at: Option<Instant>, now: Instant) -> bool {
    at.is_some_and(|at| now.saturating_duration_since(at) < SETTLE)
}

/// The actions that would edit a message where they tick a row in a list.
fn edits_or_confirms(action: &Action) -> bool {
    matches!(
        action,
        Action::Confirm | Action::Key(_) | Action::InsertText(_)
    )
}
