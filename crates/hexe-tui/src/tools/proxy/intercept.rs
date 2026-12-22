//! Proxy › Intercept (B3): the intercept queue view.
//!
//! The Proxy tool shows one of two views, picked on the sub-tab strip at the
//! top of its area: **Intercept** (this module) or **HTTP history** (B7).
//! The intercept view has a toolbar of buttons and two panes in reading
//! order:
//!
//! ```text
//!  Intercept 2   HTTP history                                  (sub-tabs)
//!  [ Forward ] [ Drop ] [ Forward all ]  [ Intercept is on ] [ Responses off ]
//! ┏ ▸ Intercept · request 1 of 2 · edited ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
//! ┃ → GET http://example.com/login · from 127.0.0.1:51234 · 12:01:33     ┃
//! ┃ POST /login HTTP/1.1                                   (editable C3)   ┃
//! ┗ Ln 1, Col 1 · 0/120 B ━━ ! Content-Length 12 ≠ body 15 · connection… ┛
//! ┌ Pending · 2 ───────────────────────────────────────────────────────────┐
//! │▸ 1 → GET  http://example.com/login                          12:01:33 │
//! └────────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! The **current** item is the one in the editor: the head of the queue
//! unless the user picked another in Pending (out-of-order forwarding).
//! When it leaves the queue the view moves on to the item after it. Every
//! edited item keeps its own editor, so switching between items keeps
//! edits (unedited ones are reloaded when viewed again, which bounds
//! memory); an unmodified item is forwarded as `None`, an edited one with
//! its exact bytes.
//!
//! The queue mirror follows the engine's notices (`InterceptQueued`,
//! `InterceptResolved`, `InterceptToggled`) and is reconciled with the
//! engine on attach and on `Resync` (notices are droppable). Engine calls go
//! through [`InterceptApi`] so state tests can use a fake.
//!
//! Nothing here moves focus to another tool: a queued message only updates
//! the badge on the sub-tab strip, the status bar count, and (from other
//! tools) a toast the app shows.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::intercept::{
    forward_length_update, InterceptAction, InterceptError, InterceptHandle, InterceptId,
    InterceptKind, InterceptSummary, LengthUpdate,
};
use hexe_core::net::h1::{self, FrameError, Framing};
use hexe_core::net::{h2conv, parse_authority, Scheme, Target};
use hexe_core::websocket::WsDirection;

use super::actions::InterceptCmd;
use super::columns;
use crate::action::Action;
use crate::editor::{Editor, EditorOptions, EditorOutcome, EditorView, ViewMode};
use crate::engine::EngineNotice;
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
/// The pending-items list.
pub const QUEUE: usize = 1;

/// Layout-note slot of the message editor (distinct from the history
/// view's slots, so a stale note can never reach the wrong editor).
pub const SLOT_EDITOR: usize = 10;
/// Layout-note slot of the Pending list's row area.
pub const SLOT_QUEUE: usize = 11;

/// Messages larger than this are not edited in place: the editor would
/// index and highlight every byte on the UI thread. They are shown cut to
/// [`super::VIEW_LIMIT`], read-only, and forwarded unmodified.
pub const EDIT_LIMIT: usize = 1024 * 1024;

/// How long to wait before re-checking a deferred re-highlight.
const RESTYLE_POLL: Duration = Duration::from_millis(320);
/// Shortest wait before polling a background highlight again.
const MIN_POLL: Duration = Duration::from_millis(16);

/// How long an edited item that left the queue during Forward all or
/// intercept off is remembered, so its late "client gone" or "timed out"
/// notice still says the edits were lost.
const DEPARTED_TTL: Duration = Duration::from_secs(30);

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
        title: "Intercept",
        context: Context::Editor,
        empty: OFF_COPY,
        hints: HINTS_EMPTY,
    },
    PaneSpec {
        title: "Pending",
        context: Context::List,
        empty: &["Nothing pending"],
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
            HttpMessage::new(msg.kind(), msg.raw().slice(..super::VIEW_LIMIT))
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
            method: summary.method.clone(),
            ws,
        };
        l.refresh_warning();
        l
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

/// Why an edited item vanished, as a toast (≤ 44 cells).
fn discard_reason(action: InterceptAction) -> Option<&'static str> {
    Some(match action {
        InterceptAction::ClientGone => "Edits discarded · the client disconnected",
        InterceptAction::TimedOut => "Edits discarded · timed out, sent unmodified",
        InterceptAction::Forwarded => "Edits discarded · sent unmodified",
        InterceptAction::Dropped => "Edits discarded · the message was dropped",
        InterceptAction::ForwardedEdited => return None,
        _ => "Edits discarded · the message left the queue",
    })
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

/// `Forwarded 7 messages` (Forward all).
fn forwarded_all_text(n: usize) -> String {
    format!("Forwarded {}", messages(n))
}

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
/// Discard toast when the reason was in a dropped notice.
const LEFT_QUEUE: &str = "Edits discarded · the message left the queue";

/// Every fixed toast text this view shows (the variable ones at their
/// longest), for the width test.
#[cfg(test)]
pub fn fixed_toasts() -> Vec<String> {
    let mut v: Vec<String> = [
        InterceptAction::ClientGone,
        InterceptAction::TimedOut,
        InterceptAction::Forwarded,
        InterceptAction::Dropped,
    ]
    .into_iter()
    .filter_map(discard_reason)
    .map(str::to_owned)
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
            NOTHING,
            STARTING,
            GONE,
            EMPTY_EDIT,
            TOO_LARGE,
            LOADING,
            RESPONSE_NOT_REQUEST,
            RESPONSES_ON,
            RESPONSES_OFF,
            LEFT_QUEUE,
        ]
        .map(str::to_owned),
    );
    v
}

/// The intercept view's state.
#[derive(Debug)]
pub struct InterceptView {
    panes: PaneSet,
    /// Mirror of the engine queue, oldest first.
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
    /// Edited items that left the mirror during Forward all or intercept
    /// off without being sent (already gone in the engine), and when: their
    /// late notice still says the edits were lost ([`DEPARTED_TTL`]).
    departed: Vec<(InterceptId, Instant)>,
    /// Bumped whenever the queue mirror changes. The Forward all button
    /// carries the generation it was drawn at.
    generation: u64,
    /// `[proxy] intercept_update_content_length`: the engine updates an
    /// edit's `Content-Length` on forward, so the framing caveat says so.
    auto_length: bool,
}

impl Default for InterceptView {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Rows(&[75, 25])),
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
            restyle_at: None,
            scroll_lines: 3,
            departed: Vec::new(),
            generation: 0,
        }
    }
}

/// The Held queue through the shared list navigation (roles-tables
/// §2.2). The api rides along because selecting a row syncs it, and
/// tests hand the api in as a parameter, not through cx; Home/End are
/// the plain edge rows (the default nav_edge).
struct QueueNav<'a> {
    view: &'a mut InterceptView,
    api: Option<&'a dyn InterceptApi>,
}

impl crate::tools::list_nav::ListNav for QueueNav<'_> {
    fn nav_len(&self) -> usize {
        self.view.queue.len()
    }

    fn nav_selected(&self) -> Option<usize> {
        self.view.current_index()
    }

    fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
        self.view.select(i, self.api);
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

    /// Focus chain of `pane`: the editor only while it shows a message
    /// (so `?` and the list keys work over an empty state).
    pub fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = match pane {
            // A find field of the bottom bar has the keys.
            MESSAGE if self.find_typing() => vec![Context::TextInput],
            MESSAGE if self.current_loaded().is_some() => vec![Context::Editor],
            QUEUE => vec![Context::List],
            _ => Vec::new(),
        };
        chain.push(Context::Proxy);
        chain
    }

    /// The queue generation (changes whenever the mirror does).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Status-bar hints for the focused pane in the current state
    /// (intercept spec section 8, shell spec section 4 rule 6).
    pub fn hints(&self) -> &'static [Hint] {
        let Some(summary) = self.current_summary() else {
            return HINTS_EMPTY;
        };
        if self.panes.focus() == QUEUE {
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
        self.sync(Some(api));
    }

    /// Applies an engine notice.
    pub fn on_notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        match notice {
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
                    self.generation = self.generation.wrapping_add(1);
                }
            }
            EngineNotice::InterceptResolved { id, action, .. } => {
                let edited = self.is_edited(*id);
                let departed = self.take_departed(*id, cx.now());
                if (self.remove(*id) && edited) || departed {
                    if let Some(why) = discard_reason(*action) {
                        cx.toast(why, ToastLevel::Warn);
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
    }

    /// Makes the mirror equal to the engine's queue. Edited items that are
    /// gone get a generic discard toast (their reason was in a dropped
    /// notice).
    fn reconcile(&mut self, pending: Vec<InterceptSummary>, cx: &mut ToolCx) {
        let gone: Vec<InterceptId> = self
            .queue
            .iter()
            .map(|s| s.id)
            .filter(|id| !pending.iter().any(|p| p.id == *id))
            .collect();
        let mut discarded = false;
        for id in gone {
            discarded |= self.is_edited(id);
            self.remove(id);
        }
        if discarded {
            cx.toast(LEFT_QUEUE, ToastLevel::Warn);
        }
        // Whatever survived is still in `pending`, so the current item (if
        // any) stays; new items join in the engine's order.
        if self.queue != pending {
            self.generation = self.generation.wrapping_add(1);
        }
        self.queue = pending;
        let queue = &self.queue;
        self.items.retain(|id, _| queue.iter().any(|s| s.id == *id));
        self.ensure_visible();
    }

    /// Removes `id` from the mirror; the current item moves on to the one
    /// after it (or before, at the end). True if it was there.
    fn remove(&mut self, id: InterceptId) -> bool {
        self.items.remove(&id);
        let Some(i) = self.queue.iter().position(|s| s.id == id) else {
            return false;
        };
        self.queue.remove(i);
        self.generation = self.generation.wrapping_add(1);
        if self.current == Some(id) {
            self.current = self
                .queue
                .get(i)
                .or_else(|| i.checked_sub(1).and_then(|j| self.queue.get(j)))
                .map(|s| s.id);
            self.restyle_at = None;
        }
        self.ensure_visible();
        true
    }

    /// Forgets everything queued (intercept went off).
    fn clear(&mut self) {
        if !self.queue.is_empty() {
            self.generation = self.generation.wrapping_add(1);
        }
        self.queue.clear();
        self.items.clear();
        self.current = None;
        self.queue_top = 0;
        self.restyle_at = None;
    }

    /// Remembers that edited item `id` left the mirror unsent at `now`.
    fn depart(&mut self, id: InterceptId, now: Instant) {
        self.departed
            .retain(|(d, at)| *d != id && now.saturating_duration_since(*at) < DEPARTED_TTL);
        self.departed.push((id, now));
    }

    /// True (and forgotten) if `id` departed edited within the TTL.
    fn take_departed(&mut self, id: InterceptId, now: Instant) -> bool {
        let fresh = |at: &Instant| now.saturating_duration_since(*at) < DEPARTED_TTL;
        let found = self.departed.iter().any(|(d, at)| *d == id && fresh(at));
        self.departed.retain(|(d, at)| *d != id && fresh(at));
        found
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
        let current = self.current;
        self.items
            .retain(|id, l| Some(*id) == current || l.is_edited());
        let Some(id) = self.current else { return };
        if !self.items.contains_key(&id) {
            let (Some(api), Some(summary)) = (api, self.current_summary().cloned()) else {
                return;
            };
            if let Some(msg) = api.get(id) {
                let loaded = Loaded::new(msg, &summary, self.scroll_lines);
                self.items.insert(id, loaded);
            }
        }
        // A large body opens with region-only colours and is highlighted
        // in the background: the timer must deliver it without a keystroke
        // (polled at the job's pace, see `restyle_deadline`).
        if self.restyle_at.is_none() {
            if let Some(l) = self.items.get(&id) {
                self.restyle_at = restyle_deadline(&l.editor, Instant::now());
            }
        }
    }

    // ---- commands -------------------------------------------------------

    /// Forwards the current item (`Ctrl+F`).
    pub fn forward_current(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        match self.current {
            Some(id) => self.forward(id, api, cx),
            None => cx.toast(NOTHING, ToastLevel::Info),
        }
    }

    /// Drops the current item (`Ctrl+D`).
    pub fn drop_current(&mut self, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        match self.current {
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
        let edits = self.items.get(&id).and_then(Loaded::edits);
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
        match api.forward(id, edits) {
            Ok(update) => {
                self.remove(id);
                cx.toast(with_length_note(text, update), ToastLevel::Info);
            }
            Err(InterceptError::EmptyEdit(_)) => cx.toast(EMPTY_EDIT, ToastLevel::Warn),
            Err(_) => {
                self.remove(id);
                cx.toast(GONE, ToastLevel::Info);
            }
        }
        self.sync(Some(api));
    }

    /// Drops `id`: nothing is forwarded, the client connection closes.
    pub fn drop_item(&mut self, id: InterceptId, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let text = self.left_toast("Dropped", id);
        match api.drop(id) {
            Ok(()) => cx.toast(text, ToastLevel::Info),
            Err(_) => cx.toast(GONE, ToastLevel::Info),
        }
        self.remove(id);
        self.sync(Some(api));
    }

    /// Forwards every edited item with its edits. Returns how many went
    /// and how many were emptied (the engine refuses those, so they are
    /// released unmodified with the rest).
    fn forward_edited(&mut self, api: &dyn InterceptApi, now: Instant) -> (usize, usize) {
        let edited: Vec<(InterceptId, HttpMessage)> = self
            .items
            .iter()
            .filter_map(|(id, l)| l.edits().map(|m| (*id, m)))
            .collect();
        let (mut sent, mut emptied) = (0, 0);
        for (id, msg) in edited {
            match api.forward(id, Some(msg)) {
                Ok(_) => {
                    sent += 1;
                    self.remove(id);
                }
                Err(InterceptError::EmptyEdit(_)) => emptied += 1,
                // Already gone (client left, timed out): its notice, which
                // may come after the mirror is cleared, says so.
                Err(_) => {
                    self.remove(id);
                    self.depart(id, now);
                }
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
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        let now = cx.now();
        let ids: Vec<InterceptId> = self.queue.iter().map(|s| s.id).collect();
        let (mut sent, mut emptied) = (0, 0);
        for id in ids {
            let edits = self.items.get(&id).and_then(Loaded::edits);
            let edited = edits.is_some();
            let result = match api.forward(id, edits) {
                // The engine refuses an empty message: release it as parked.
                Err(InterceptError::EmptyEdit(_)) => {
                    emptied += 1;
                    api.forward(id, None)
                }
                other => other,
            };
            if result.is_ok() {
                sent += 1;
            } else if edited {
                // Already gone: its late notice still names the lost edits.
                self.depart(id, now);
            }
            self.remove(id);
        }
        if emptied > 0 {
            cx.toast(emptied_text(emptied), ToastLevel::Warn);
        } else if sent == 0 {
            cx.toast(NOTHING, ToastLevel::Info);
        } else {
            cx.toast(forwarded_all_text(sent), ToastLevel::Info);
        }
        self.sync(Some(api));
    }

    /// Forward all from the toolbar button drawn at queue generation `gen`:
    /// nothing happens if the queue changed since (shown at release time,
    /// the user would be releasing a set they did not see).
    pub fn forward_all_at(&mut self, gen: u64, api: Option<&dyn InterceptApi>, cx: &mut ToolCx) {
        if gen == self.generation {
            self.forward_all(api, cx);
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
            (held, self.forward_edited(api, cx.now()))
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
        self.sync(Some(api));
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

    /// Selects queue row `i` as the current item.
    fn select(&mut self, i: usize, api: Option<&dyn InterceptApi>) {
        if let Some(s) = self.queue.get(i) {
            self.current = Some(s.id);
            self.restyle_at = None;
            self.ensure_visible();
            self.sync(api);
        }
    }

    /// Scrolls Pending so the current row is visible.
    fn ensure_visible(&mut self) {
        let rows = self.queue_rows.max(1);
        let max_top = self.queue.len().saturating_sub(rows);
        if let Some(i) = self.current_index() {
            if i < self.queue_top {
                self.queue_top = i;
            } else if i >= self.queue_top + rows {
                self.queue_top = i + 1 - rows;
            }
        }
        self.queue_top = self.queue_top.min(max_top);
    }

    /// Wheel over Pending: scrolls without changing the current item (what
    /// `Ctrl+F` acts on never changes under the pointer).
    pub fn scroll_queue(&mut self, delta: i32) {
        let max_top = self.queue.len().saturating_sub(self.queue_rows.max(1));
        let top = i64::try_from(self.queue_top).unwrap_or(i64::MAX) + i64::from(delta);
        self.queue_top = usize::try_from(top.max(0)).unwrap_or(0).min(max_top);
    }

    /// A right press over the message editor at cell (`col`, `row`): moves
    /// the caret there unless it lies in the selection (E3).
    pub fn point_at_editor(&mut self, col: u16, row: u16) -> bool {
        let Some(id) = self.current else { return false };
        self.items
            .get_mut(&id)
            .is_some_and(|l| l.editor.point_at(col, row))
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
        if self.find_action(action, cx) {
            return true;
        }
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let double = !matches!(action, Action::Click(_));
                return match at.target {
                    Some(HitTarget::Row {
                        pane: QUEUE, row, ..
                    }) => {
                        self.panes.set_focus(QUEUE);
                        if let Ok(i) = usize::try_from(row) {
                            self.select(i, api);
                        }
                        if double {
                            self.panes.set_focus(MESSAGE);
                        }
                        true
                    }
                    Some(HitTarget::Pane { pane: QUEUE, .. }) => {
                        self.panes.set_focus(QUEUE);
                        true
                    }
                    Some(HitTarget::Pane { pane: MESSAGE, .. }) => {
                        self.panes.set_focus(MESSAGE);
                        self.editor_action(action, cx);
                        true
                    }
                    _ => false,
                };
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                return match from.target {
                    Some(HitTarget::Pane { pane: MESSAGE, .. }) => {
                        self.editor_action(action, cx);
                        true
                    }
                    _ => false,
                };
            }
            Action::FocusNext => {
                self.panes.focus_next();
                return true;
            }
            Action::FocusPrev => {
                self.panes.focus_prev();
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
        match self.panes.focus() {
            QUEUE => {
                let page = i32::try_from(self.queue_rows.max(1)).unwrap_or(i32::MAX);
                match action {
                    Action::ScrollUp
                    | Action::ScrollDown
                    | Action::PageUp
                    | Action::PageDown
                    | Action::ScrollTop
                    | Action::ScrollBottom => {
                        // Home/End/page through the shared list navigation
                        // (roles-tables §2.2); the sync rides in QueueNav.
                        return crate::tools::list_nav::handle_list_nav(
                            &mut QueueNav { view: self, api },
                            action,
                            page,
                            cx,
                        ) == crate::tools::Handled::Yes;
                    }
                    Action::Confirm if self.current.is_some() => {
                        self.panes.set_focus(MESSAGE);
                    }
                    _ => return false,
                }
                true
            }
            _ => self.editor_action(action, cx),
        }
    }

    // ---- timers and layout ----------------------------------------------

    /// When the current editor wants a deferred re-highlight.
    pub fn deadline(&self) -> Option<Instant> {
        self.restyle_at
    }

    /// Runs the deferred re-highlight once it is due.
    pub fn on_tick(&mut self, now: Instant) {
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
            l.editor.set_view(view);
            // The bar's hits follow whatever changed the bytes since.
            let (find, mut subject) = l.find_parts();
            find.sync(&mut subject);
        }
    }

    /// Pending rows visible in the last frame (the tree's window, ST5).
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
/// typing pause waits), never sooner than [`MIN_POLL`] after `now`. Stored
/// rather than asked for each time, because the editor computes its
/// deadline from the clock and would never come due.
fn restyle_deadline(editor: &Editor, now: Instant) -> Option<Instant> {
    if !editor.highlight_pending() {
        return None;
    }
    let at = editor.next_deadline().unwrap_or(now + RESTYLE_POLL);
    Some(at.max(now + MIN_POLL))
}
