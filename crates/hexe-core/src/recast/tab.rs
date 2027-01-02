//! One Recast tab: draft request, target, options and send history.

use std::fmt;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::persist;
use super::RecastError;
use crate::http::HttpMessage;
use crate::net::{Protocol, Target, Timings};

/// Longest auto-generated tab title, in characters.
const TITLE_MAX_CHARS: usize = 40;

/// Default cap on followed redirects.
pub const DEFAULT_MAX_REDIRECTS: u32 = 10;

/// Id of a tab within a [`RecastSet`](super::RecastSet). Never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(pub u64);

impl fmt::Display for TabId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Who set a tab's title (AP6 §17): the operator's always wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleBy {
    /// Nobody: the automatic `METHOD /path` title. The Apprentice may name it.
    #[default]
    Auto,
    /// The operator (or HEXE on the operator's behalf, such as `Oracle #N`),
    /// including a rename back to the automatic title and a restore: the
    /// Apprentice never touches this tab's title again.
    Operator,
    /// The Apprentice's namer (opt-in): shown with a marker, revertible.
    Apprentice,
}

/// Why the Apprentice may not name a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRefused {
    /// The operator named (or un-named) this tab.
    OperatorNamed,
    /// The tab is gone.
    NoTab,
    /// The title was empty.
    Empty,
}

impl fmt::Display for NameRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OperatorNamed => "you named this tab",
            Self::NoTab => "tab gone",
            Self::Empty => "empty title",
        })
    }
}

/// Id of one send (unique per [`RecastEngine`](super::RecastEngine)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SendId(pub u64);

impl fmt::Display for SendId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "send {}", self.0)
    }
}

/// Which redirects a send follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RedirectPolicy {
    /// Show the `3xx` response as is (the default).
    #[default]
    Never,
    /// Follow only to the same scheme, host and port.
    SameOrigin,
    /// Follow anywhere.
    Always,
}

/// Which HTTP version a send uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtocolPreference {
    /// Whatever the request's start-line says (`HTTP/2` → offer h2).
    #[default]
    AsWritten,
    /// Downgrade `HTTP/2` text to HTTP/1.1 before sending.
    Http1,
    /// Rewrite an HTTP/1 start-line to `HTTP/2` (falls back to HTTP/1.1 when
    /// the server does not negotiate h2, or over plain HTTP).
    Http2,
}

/// Per-tab send options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabOptions {
    /// Redirect following (off by default).
    pub follow_redirects: RedirectPolicy,
    /// Most redirects followed per send when following is on.
    pub max_redirects: u32,
    /// Rewrite `Content-Length` to the body length before sending (checklist
    /// C5; on by default since the 2026-12 playtest, B7, and switched off
    /// per tab). A request with neither a body nor a `Content-Length`, or
    /// with a `Transfer-Encoding`, is left alone. The rewritten bytes are
    /// what history records. A saved tab keeps the value it was saved with;
    /// a tab from a file that never stored the field (written before the
    /// switch existed) loads with it **off**: loading a project never
    /// changes what a stored tab sends.
    #[serde(default)]
    pub update_content_length: bool,
    /// HTTP/1.1 vs HTTP/2.
    pub protocol: ProtocolPreference,
    /// Bound on each hop of a send; `None` uses the client's timeouts.
    pub timeout: Option<Duration>,
}

impl TabOptions {
    /// The options of a stored tab whose file has no `options` at all:
    /// the defaults, with the `Content-Length` fix off (see
    /// [`Self::update_content_length`]).
    pub(crate) fn stored() -> Self {
        Self {
            update_content_length: false,
            ..Self::default()
        }
    }
}

impl Default for TabOptions {
    fn default() -> Self {
        Self {
            follow_redirects: RedirectPolicy::Never,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            update_content_length: true,
            protocol: ProtocolPreference::AsWritten,
            timeout: None,
        }
    }
}

/// Timing breakdown of one exchange (serialisable mirror of [`Timings`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SendTimings {
    /// DNS + TCP connect.
    pub connect: Option<Duration>,
    /// TLS handshake.
    pub tls: Option<Duration>,
    /// Request written → first response byte.
    pub ttfb: Option<Duration>,
    /// The whole exchange.
    pub total: Duration,
}

impl From<Timings> for SendTimings {
    fn from(t: Timings) -> Self {
        Self {
            connect: t.connect,
            tls: t.tls,
            ttfb: t.ttfb,
            total: t.total,
        }
    }
}

/// A response body `recast.json` did not keep (playtest #10, QA-2324):
/// only its head is in the file; the whole response is in the history
/// store at [`Self::row`] when there is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotKept {
    /// The whole response's size in bytes, as it was in memory.
    pub len: u64,
    /// The history row holding the whole response, when it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<i64>,
}

/// A followed redirect hop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hop {
    /// Where this hop went.
    #[serde(with = "persist::target")]
    pub target: Target,
    /// The request as sent.
    #[serde(with = "persist::request")]
    pub request: HttpMessage,
    /// The response received.
    #[serde(with = "persist::response")]
    pub response: HttpMessage,
    /// Timing breakdown.
    pub timings: SendTimings,
    /// Wire protocol used.
    #[serde(with = "persist::protocol_opt", default)]
    pub protocol: Option<Protocol>,
    /// The response body hit the size limit.
    #[serde(default)]
    pub response_truncated: bool,
    /// Only the response's head was kept in `recast.json` (QA-2324).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_not_kept: Option<NotKept>,
    /// The request before the pre-send hooks (P0.3), when they changed it:
    /// what the next hop is built from, so a hook runs once per request
    /// sent (QA-2448).
    #[serde(
        with = "persist::request_opt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub unhooked: Option<HttpMessage>,
    /// The hop's request before the user's variables and the hooks, when
    /// they changed it: what a hop onward to another origin is built from,
    /// so it never carries a value filled for this one (QA-2431).
    #[serde(
        with = "persist::request_opt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub written: Option<HttpMessage>,
}

/// A redirect hop the user may follow by hand ([`RecastTab::next_redirect`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectHop {
    /// Where the `Location` points.
    pub target: Target,
    /// The request for that hop.
    pub request: HttpMessage,
    /// The hop's request as written (before the user's variables), when
    /// it differs from `request`: a same-origin hop is built from the
    /// filled bytes, and its attempt records this so a later hop to
    /// another origin never carries them (QA-2490).
    pub written: Option<HttpMessage>,
}

/// One entry in a tab's send history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItem {
    /// When the send started.
    pub at: SystemTime,
    /// The service the request was sent to.
    #[serde(with = "persist::target")]
    pub target: Target,
    /// The request bytes actually sent (after any opt-in `Content-Length`
    /// update or protocol change).
    #[serde(with = "persist::request")]
    pub request: HttpMessage,
    /// The response to `request`, if one arrived. With redirects followed,
    /// see [`final_response`](Self::final_response).
    #[serde(with = "persist::response_opt", default)]
    pub response: Option<HttpMessage>,
    /// Timings of the first exchange.
    #[serde(default)]
    pub timings: SendTimings,
    /// Wire protocol of the first exchange.
    #[serde(with = "persist::protocol_opt", default)]
    pub protocol: Option<Protocol>,
    /// The first response body hit the size limit.
    #[serde(default)]
    pub response_truncated: bool,
    /// The request was written as `HTTP/2` but went on the wire as HTTP/1.1
    /// (the server did not negotiate h2). The sent bytes [`Self::request`]
    /// are the downgraded HTTP/1.1 text, so the request pane annotates this
    /// rather than letting the version change look silent (QA-197).
    #[serde(default)]
    pub downgraded_h2: bool,
    /// Followed redirects, in order.
    #[serde(default, deserialize_with = "persist::bounded::vec")]
    pub redirects: Vec<Hop>,
    /// Why the send (or a later hop) failed.
    #[serde(default)]
    pub error: Option<String>,
    /// The failure was a timeout.
    #[serde(default)]
    pub timed_out: bool,
    /// Wall-clock time of the whole send, all hops included.
    #[serde(default)]
    pub elapsed: Duration,
    /// Why "follow redirects" stopped at this attempt's last `3xx` instead
    /// of following it (QA-1849: another host, or an internal address; or a
    /// URL the scope does not allow); the `follow redirect` control then
    /// asks first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_held: Option<String>,
    /// The request as written, when a group cast rendered it into other
    /// bytes (`{{name}}` values, the cookie jar, the length fix): what a
    /// later group cast of this attempt casts again, so a value captured
    /// in an earlier cast is never sent as if it were typed (QA-1920).
    #[serde(
        with = "persist::request_opt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub template: Option<HttpMessage>,
    /// The request as written, when the variable store substituted
    /// `{{name}}` values into it before a single cast (P0.2, QA-2439): what
    /// the request pane shows and edits (so a placeholder never turns into
    /// its value in the draft) and what a re-send casts again. `None` when
    /// nothing was substituted. [`Self::request`] always stays the bytes
    /// sent (rule 2).
    #[serde(
        with = "persist::request_opt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub written: Option<HttpMessage>,
    /// The pre-send hooks (P0.3) that changed the first request of a single
    /// cast, in order; [`Self::written`] then holds it as written before
    /// them (the pane never gains a hook's header) and [`Self::request`] the
    /// bytes sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<String>,
    /// The first request before the pre-send hooks, when they changed it
    /// and it is not [`Self::written`] (variables were substituted too, or a
    /// group cast rendered it): what a hop is built from (QA-2448).
    #[serde(
        with = "persist::request_opt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub unhooked: Option<HttpMessage>,
    /// The history rows this attempt recorded, one per exchange (the
    /// first, then each followed hop), when the store was open (QA-2324):
    /// where a response `recast.json` did not keep is read back from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history_rows: Vec<i64>,
    /// Only the first response's head was kept in `recast.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_not_kept: Option<NotKept>,
    /// The `{{name}}`s the attempt left as typed although the user defined
    /// them (QA-2431): untargeted variables fill in-scope requests only, a
    /// target table only its origin. The first request's, then those of
    /// every hop the attempt followed itself (QA-2492). Said on the request
    /// border.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withheld: Vec<String>,
    /// Why they were left, as it was when the attempt was cast (the border
    /// never reads today's scope for it). `None` on an attempt recorded
    /// before the reason was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld_why: Option<crate::vars::WithheldWhy>,
}

impl HistoryItem {
    /// Adds the names a followed hop left as typed (each name once; the
    /// first reason is kept).
    pub(crate) fn add_withheld(
        &mut self,
        names: Vec<String>,
        why: Option<crate::vars::WithheldWhy>,
    ) {
        for name in names {
            if !self.withheld.contains(&name) {
                self.withheld.push(name);
            }
        }
        if !self.withheld.is_empty() && self.withheld_why.is_none() {
            self.withheld_why = why;
        }
    }
}

impl HistoryItem {
    /// An item for `request` to `target` with no response yet.
    pub fn new(at: SystemTime, target: Target, request: HttpMessage) -> Self {
        Self {
            at,
            target,
            request,
            response: None,
            timings: SendTimings::default(),
            protocol: None,
            response_truncated: false,
            downgraded_h2: false,
            redirects: Vec::new(),
            error: None,
            timed_out: false,
            elapsed: Duration::ZERO,
            redirect_held: None,
            template: None,
            written: None,
            hooks: Vec::new(),
            unhooked: None,
            history_rows: Vec::new(),
            response_not_kept: None,
            withheld: Vec::new(),
            withheld_why: None,
        }
    }

    /// The final request as written, before the user's variables and the
    /// pre-send hooks (as far as the attempt kept it): what a hop to
    /// another origin is built from, so a value filled for this origin
    /// never rides along (QA-2431). An attempt recorded before that keeps
    /// only the bytes sent.
    pub fn final_written(&self) -> &HttpMessage {
        match self.redirects.last() {
            Some(h) => h
                .written
                .as_ref()
                .or(h.unhooked.as_ref())
                .unwrap_or(&h.request),
            None => self
                .written
                .as_ref()
                .or(self.template.as_ref())
                .unwrap_or(&self.request),
        }
    }

    /// The shown (final) response's body was not kept in `recast.json`.
    pub fn final_not_kept(&self) -> Option<NotKept> {
        match self.redirects.last() {
            Some(h) => h.response_not_kept,
            None => self.response_not_kept,
        }
    }

    /// The history row of the final exchange, when recorded.
    pub fn final_row(&self) -> Option<i64> {
        self.history_rows.get(self.redirects.len()).copied()
    }

    /// Puts the whole response read back from history row `row` in the
    /// slot that only kept its head; true when one did.
    pub fn restore_response(&mut self, row: i64, response: HttpMessage) -> bool {
        if self.response_not_kept.is_some_and(|n| n.row == Some(row)) {
            self.response = Some(response);
            self.response_not_kept = None;
            return true;
        }
        for hop in &mut self.redirects {
            if hop.response_not_kept.is_some_and(|n| n.row == Some(row)) {
                hop.response = response;
                hop.response_not_kept = None;
                return true;
            }
        }
        false
    }

    /// The request as written: [`Self::written`] when variables were
    /// substituted into it or hooks changed it, else the bytes sent.
    pub fn written_request(&self) -> &HttpMessage {
        self.written.as_ref().unwrap_or(&self.request)
    }

    /// `{{name}}` values from the variable store were filled into the first
    /// request of this single cast (P0.2), with or without hooks.
    pub fn variables_filled(&self) -> bool {
        if self.hooks.is_empty() {
            self.written.is_some()
        } else {
            // With hooks, `written` is set either way; the request between
            // the two is kept only when the variables changed it.
            self.unhooked.is_some()
        }
    }

    /// The final exchange's request before the pre-send hooks: what the
    /// next hop is built from, so a hop is hooked once, by its own send
    /// (QA-2448). An attempt whose hooks changed its first request without
    /// [`Self::unhooked`] keeps it in [`Self::written`].
    pub fn final_unhooked(&self) -> &HttpMessage {
        match self.redirects.last() {
            Some(h) => h.unhooked.as_ref().unwrap_or(&h.request),
            None => self
                .unhooked
                .as_ref()
                .or(self.written.as_ref().filter(|_| !self.hooks.is_empty()))
                .unwrap_or(&self.request),
        }
    }

    /// The response to show: the last hop's, else the first.
    pub fn final_response(&self) -> Option<&HttpMessage> {
        self.redirects
            .last()
            .map(|h| &h.response)
            .or(self.response.as_ref())
    }

    /// The target of the final hop.
    pub fn final_target(&self) -> &Target {
        self.redirects.last().map_or(&self.target, |h| &h.target)
    }

    /// The final exchange as it happened: the last hop's target, request
    /// and response when redirects were followed, else the first's. This
    /// is the pair the response pane shows (Findings evidence, V3).
    pub fn final_exchange(&self) -> (&Target, &HttpMessage, Option<&HttpMessage>) {
        match self.redirects.last() {
            Some(h) => (&h.target, &h.request, Some(&h.response)),
            None => (&self.target, &self.request, self.response.as_ref()),
        }
    }
}

/// What a tab is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HistoryView {
    /// The editable draft and its response.
    Draft,
    /// History entry `n` (0 = oldest).
    Entry(usize),
}

/// Result of a history step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HistoryNav {
    /// The view changed to this.
    Moved(HistoryView),
    /// Already at the oldest entry (or there is no history).
    AtOldest,
    /// Already at the newest entry / the draft.
    AtNewest,
}

/// Result of [`RecastTab::set_request`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditOutcome {
    /// The draft was edited in place.
    Edited,
    /// An older history entry was shown; the edit forked a new draft from it.
    Forked {
        /// The entry the draft was forked from.
        from: usize,
    },
}

/// Bookkeeping for the send in flight.
#[derive(Debug, Clone)]
pub(crate) struct InFlight {
    pub(crate) send: SendId,
    pub(crate) cancel: CancellationToken,
    view: HistoryView,
    rev: u64,
}

/// What [`RecastTab::begin_send`] snapshots for the engine.
#[derive(Debug, Clone)]
pub(crate) struct SendSpec {
    pub(crate) tab: TabId,
    pub(crate) send: SendId,
    pub(crate) target: Target,
    pub(crate) request: HttpMessage,
    pub(crate) options: TabOptions,
    pub(crate) cancel: CancellationToken,
    /// The request as written, set when variables were substituted into
    /// `request` (P0.2); recorded as [`HistoryItem::written`].
    pub(crate) written: Option<HttpMessage>,
    /// `request` before the pre-send hooks, when they changed it (P0.3).
    pub(crate) unhooked: Option<HttpMessage>,
    /// The ids of the pre-send hooks that changed `request`.
    pub(crate) hooks: Vec<String>,
    /// The `{{name}}`s left as typed: the target is out of scope (QA-2431).
    pub(crate) withheld: Vec<String>,
    /// Why they were left as typed.
    pub(crate) withheld_why: Option<crate::vars::WithheldWhy>,
    /// What an automatic redirect hop is checked against; `None` while
    /// manual enforcement is off.
    pub(crate) hops: Option<super::engine::HopScope>,
}

/// One Recast tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "TabRepr", into = "TabRepr")]
pub struct RecastTab {
    pub(crate) id: TabId,
    title: Option<String>,
    /// Who set `title` (AP6 §17).
    title_by: TitleBy,
    /// The request fingerprint the Apprentice last named this tab for
    /// (`namer::TabDigest::fingerprint`): a new name only after a change.
    named_for: Option<u64>,
    target: Option<Target>,
    draft: HttpMessage,
    draft_response: Option<HttpMessage>,
    /// Only `draft_response`'s head was kept in `recast.json` (QA-2324).
    draft_not_kept: Option<NotKept>,
    /// The history entry `draft_response` came from (a fork or a sent
    /// draft); `None` when it came from nowhere recorded (a duplicate).
    draft_from: Option<usize>,
    has_draft: bool,
    history: Vec<HistoryItem>,
    view: HistoryView,
    options: TabOptions,
    in_flight: Option<InFlight>,
    draft_rev: u64,
    /// The bytes the tab was created from (a captured or pasted request),
    /// for the editor's change marks; `None` for a blank tab and for tabs
    /// saved before it existed (no marks then).
    original: Option<HttpMessage>,
    /// The tags of the exchange the tab was opened from (TAGS): its casts
    /// carry them in history, so a lead and what was tried on it are found
    /// together.
    tags: Vec<String>,
}

impl RecastTab {
    /// A tab preloaded with `request` for `target` (Send to Recast). Never
    /// sends anything (rule 9). The id is assigned when the tab is added to a
    /// [`RecastSet`](super::RecastSet).
    pub fn from_message(request: HttpMessage, target: Target) -> Self {
        let mut tab = Self::new(request, Some(target));
        tab.original = Some(tab.draft.clone());
        tab
    }

    /// This tab with `response` as the answer to its request, as if it had
    /// been cast here: an exchange another tool made, opened to go on from
    /// (replay-as). Sends nothing.
    pub fn with_answer(
        mut self,
        at: SystemTime,
        response: HttpMessage,
        elapsed: Duration,
        row: Option<crate::history::HistoryId>,
    ) -> Self {
        let Some(target) = self.target.clone() else {
            return self;
        };
        self.history.push(HistoryItem {
            at,
            target,
            request: self.draft.clone(),
            response: Some(response),
            timings: SendTimings::default(),
            protocol: None,
            response_truncated: false,
            downgraded_h2: false,
            redirects: Vec::new(),
            error: None,
            timed_out: false,
            elapsed,
            redirect_held: None,
            template: None,
            written: None,
            hooks: Vec::new(),
            unhooked: None,
            history_rows: row.map(|r| r.0).into_iter().collect(),
            response_not_kept: None,
            withheld: Vec::new(),
            withheld_why: None,
        });
        self.view = HistoryView::Entry(0);
        self.has_draft = false;
        self
    }

    /// A tab with an optional target (a blank tab has none).
    pub fn new(request: HttpMessage, target: Option<Target>) -> Self {
        let draft = if request.kind() == crate::http::MessageKind::Request {
            request
        } else {
            HttpMessage::request(request.into_bytes())
        };
        Self {
            id: TabId(0),
            title: None,
            title_by: TitleBy::Auto,
            named_for: None,
            target,
            draft,
            draft_response: None,
            draft_not_kept: None,
            draft_from: None,
            has_draft: true,
            history: Vec::new(),
            view: HistoryView::Draft,
            options: TabOptions::default(),
            in_flight: None,
            draft_rev: 0,
            original: None,
            tags: Vec::new(),
        }
    }

    /// An empty tab with no target.
    pub fn blank() -> Self {
        Self::new(HttpMessage::request(Vec::new()), None)
    }

    /// The tab id (`TabId(0)` until added to a set).
    pub fn id(&self) -> TabId {
        self.id
    }

    /// The caption: the custom title, else method and path.
    pub fn title(&self) -> String {
        self.title.clone().unwrap_or_else(|| self.auto_title())
    }

    /// The caption for the request shown now: the custom title, else method
    /// and path of [`Self::request`] (a followed redirect's attempt names
    /// its own `GET /account`, not the draft's `POST /login`).
    pub fn shown_title(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| auto_title(self.request()))
    }

    /// True if the tab has been renamed.
    pub fn has_custom_title(&self) -> bool {
        self.title.is_some()
    }

    /// `METHOD /path` of the draft, without the query, truncated.
    pub fn auto_title(&self) -> String {
        auto_title(&self.draft)
    }

    /// Renames the tab; `None` or a blank name restores the automatic title.
    /// Either way the title is now the operator's: the Apprentice never
    /// renames this tab again (AP6 §17).
    pub fn rename(&mut self, title: Option<String>) {
        self.title = title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        self.title_by = TitleBy::Operator;
    }

    /// Who set the title.
    pub fn title_by(&self) -> TitleBy {
        self.title_by
    }

    /// The fingerprint the Apprentice last named this tab for.
    pub fn named_for(&self) -> Option<u64> {
        self.named_for
    }

    /// The Apprentice's namer sets `title` (already sanitised by
    /// `apprentice::namer::sanitize_title`) for the request `fingerprint`.
    /// Refused on a tab the operator named: the operator always wins.
    /// Changes nothing but the title (never the request, target or history).
    pub fn rename_by_apprentice(
        &mut self,
        title: &str,
        fingerprint: u64,
    ) -> Result<(), NameRefused> {
        if self.title_by == TitleBy::Operator {
            return Err(NameRefused::OperatorNamed);
        }
        let title = title.trim();
        if title.is_empty() {
            return Err(NameRefused::Empty);
        }
        self.title = Some(title.to_owned());
        self.title_by = TitleBy::Apprentice;
        self.named_for = Some(fingerprint);
        Ok(())
    }

    /// Undoes an Apprentice title: back to the automatic title, which is
    /// then the operator's choice (the namer leaves the tab alone). False
    /// when the title was not the Apprentice's.
    pub fn restore_title(&mut self) -> bool {
        if self.title_by != TitleBy::Apprentice {
            return false;
        }
        self.title = None;
        self.title_by = TitleBy::Operator;
        true
    }

    /// The target service, if set.
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    /// Sets the target service (independent of the `Host` header).
    pub fn set_target(&mut self, target: Option<Target>) {
        self.target = target;
    }

    /// Send options.
    pub fn options(&self) -> &TabOptions {
        &self.options
    }

    /// Mutable send options.
    pub fn options_mut(&mut self) -> &mut TabOptions {
        &mut self.options
    }

    /// The bytes the tab was created from (change marks), if it keeps them.
    pub fn original(&self) -> Option<&HttpMessage> {
        self.original.as_ref()
    }

    /// Sets (or clears) the bytes change marks compare against: a captured
    /// or pasted request.
    pub fn set_original(&mut self, original: Option<HttpMessage>) {
        self.original = original.map(|m| {
            if m.kind() == crate::http::MessageKind::Request {
                m
            } else {
                HttpMessage::request(m.into_bytes())
            }
        });
    }

    /// The editable draft (even while a history entry is shown).
    pub fn draft(&self) -> &HttpMessage {
        &self.draft
    }

    /// The request currently shown: the draft, or a history entry's request
    /// as written ([`HistoryItem::written_request`]: its sent bytes, unless
    /// the variable store substituted `{{name}}` values into them, QA-2439).
    pub fn request(&self) -> &HttpMessage {
        match self.view {
            HistoryView::Entry(i) => self
                .history
                .get(i)
                .map_or(&self.draft, HistoryItem::written_request),
            HistoryView::Draft => &self.draft,
        }
    }

    /// What a group cast sends for this tab: the shown request as written.
    /// That is [`Self::request`], except on an attempt a group cast
    /// rendered: there it is the attempt's [`HistoryItem::template`] (with
    /// its `{{name}}` placeholders), never the bytes with an earlier cast's
    /// captured values in them (QA-1920).
    pub fn cast_template(&self) -> &HttpMessage {
        match self.view {
            HistoryView::Entry(i) => self.history.get(i).map_or(&self.draft, |h| {
                h.template.as_ref().unwrap_or_else(|| h.written_request())
            }),
            HistoryView::Draft => &self.draft,
        }
    }

    /// The response currently shown (the final hop's when redirects were
    /// followed).
    pub fn response(&self) -> Option<&HttpMessage> {
        match self.view {
            HistoryView::Entry(i) => self.history.get(i).and_then(HistoryItem::final_response),
            HistoryView::Draft => self.draft_response.as_ref(),
        }
    }

    /// The shown response's body was not kept in `recast.json` (QA-2324):
    /// its size and the history row it can be read back from.
    pub fn shown_not_kept(&self) -> Option<NotKept> {
        match self.view {
            HistoryView::Entry(i) => self.history.get(i).and_then(HistoryItem::final_not_kept),
            HistoryView::Draft => self.draft_not_kept,
        }
    }

    /// Puts the whole response read back from history row `row` where
    /// only its head was kept (the shown entry, the draft or any entry);
    /// true when one did.
    pub fn restore_response(&mut self, row: i64, response: HttpMessage) -> bool {
        let mut done = false;
        if self.draft_not_kept.is_some_and(|n| n.row == Some(row)) {
            self.draft_response = Some(response.clone());
            self.draft_not_kept = None;
            done = true;
        }
        for item in &mut self.history {
            done |= item.restore_response(row, response.clone());
        }
        done
    }

    /// Appends a history entry (tests).
    #[cfg(test)]
    pub(crate) fn push_item(&mut self, item: HistoryItem) {
        self.history.push(item);
    }

    /// Mutable access for `recast.json`'s compaction (QA-2324).
    pub(crate) fn compact_parts(
        &mut self,
    ) -> (
        &mut [HistoryItem],
        &mut Option<HttpMessage>,
        &mut Option<NotKept>,
        Option<usize>,
    ) {
        (
            &mut self.history,
            &mut self.draft_response,
            &mut self.draft_not_kept,
            self.draft_from,
        )
    }

    /// The history entry currently shown, if any.
    pub fn shown_item(&self) -> Option<&HistoryItem> {
        match self.view {
            HistoryView::Entry(i) => self.history.get(i),
            HistoryView::Draft => None,
        }
    }

    /// The history entry behind the shown response: the shown entry, or
    /// the one the draft was forked from (or sent as). `None` while
    /// nothing shown came from a send.
    pub fn response_item(&self) -> Option<&HistoryItem> {
        match self.view {
            HistoryView::Entry(i) => self.history.get(i),
            HistoryView::Draft => self.draft_from.and_then(|i| self.history.get(i)),
        }
    }

    /// The most recent history entry.
    pub fn last_item(&self) -> Option<&HistoryItem> {
        self.history.last()
    }

    /// What is shown.
    pub fn view(&self) -> HistoryView {
        self.view
    }

    /// Send history, oldest first.
    pub fn history(&self) -> &[HistoryItem] {
        &self.history
    }

    /// True if there is an unsent draft distinct from the history (so
    /// stepping forward past the newest entry reaches it).
    pub fn has_draft(&self) -> bool {
        self.has_draft
    }

    /// Replaces the shown request with an edited version. If a history
    /// entry is shown, the edit forks a new draft from it (the entry stays
    /// unchanged and its response is kept alongside the new draft) and any
    /// previous unsent draft is discarded.
    pub fn set_request(&mut self, request: HttpMessage) -> EditOutcome {
        let request = if request.kind() == crate::http::MessageKind::Request {
            request
        } else {
            HttpMessage::request(request.into_bytes())
        };
        let outcome = match self.view {
            HistoryView::Entry(i) => {
                self.draft_response = self
                    .history
                    .get(i)
                    .and_then(HistoryItem::final_response)
                    .cloned();
                self.draft_not_kept = self.history.get(i).and_then(HistoryItem::final_not_kept);
                self.draft_from = Some(i);
                self.view = HistoryView::Draft;
                EditOutcome::Forked { from: i }
            }
            HistoryView::Draft => EditOutcome::Edited,
        };
        self.draft = request;
        self.has_draft = true;
        self.draft_rev = self.draft_rev.wrapping_add(1);
        outcome
    }

    /// Steps to the previous (older) history entry.
    pub fn history_prev(&mut self) -> HistoryNav {
        let next = match self.view {
            HistoryView::Draft => self.history.len().checked_sub(1),
            HistoryView::Entry(i) => i.checked_sub(1),
        };
        match next {
            Some(i) => {
                self.view = HistoryView::Entry(i);
                HistoryNav::Moved(self.view)
            }
            None => HistoryNav::AtOldest,
        }
    }

    /// Steps to the next (newer) history entry, then to the draft if there
    /// is one.
    pub fn history_next(&mut self) -> HistoryNav {
        match self.view {
            HistoryView::Draft => HistoryNav::AtNewest,
            HistoryView::Entry(i) if i + 1 < self.history.len() => {
                self.view = HistoryView::Entry(i + 1);
                HistoryNav::Moved(self.view)
            }
            HistoryView::Entry(_) if self.has_draft => {
                self.view = HistoryView::Draft;
                HistoryNav::Moved(self.view)
            }
            HistoryView::Entry(_) => HistoryNav::AtNewest,
        }
    }

    /// Shows history entry `index`, or the draft for `None`. Returns false
    /// (and changes nothing) if there is no such entry.
    pub fn show(&mut self, index: Option<usize>) -> bool {
        match index {
            Some(i) if i < self.history.len() => self.view = HistoryView::Entry(i),
            Some(_) => return false,
            None => self.view = HistoryView::Draft,
        }
        true
    }

    /// The next hop of the shown attempt's redirect (Q4 `follow redirect`):
    /// where the `3xx` response's `Location` points and the request for it
    /// (built like the automatic follow: method/body rules per status,
    /// credentials stripped across origins). `None` when the shown attempt
    /// is not a redirect, the location is unusable, or nothing is shown.
    pub fn next_redirect(&self) -> Option<RedirectHop> {
        let item = self.shown_item()?;
        let (from, request, response) = item.final_exchange();
        let response = response?;
        let status = response.status_code()?;
        if !super::redirect::is_redirect(status) {
            return None;
        }
        // Resolved against the request the server answered; built from it
        // before the hooks, which the hop's own send runs (QA-2448).
        let loc = super::redirect::resolve(from, request, response.header_value("location")?)?;
        // QA-2431: to another origin, from the request as written (before
        // the variables filled for this one); the hop's own send fills it
        // again for its own target.
        let same = super::redirect::same_origin(from, &loc.target);
        let base = if same {
            item.final_unhooked()
        } else {
            item.final_written()
        };
        let next = super::redirect::next_request(base, status, from, &loc).ok()?;
        // QA-2490: a same-origin hop carries this origin's values, but its
        // attempt must still know the request as written, or a later hop
        // from it to another origin would be built from the filled bytes.
        let written = if same {
            super::redirect::next_request(item.final_written(), status, from, &loc)
                .ok()
                .filter(|w| w.as_bytes() != next.as_bytes())
        } else {
            None
        };
        Some(RedirectHop {
            target: loc.target,
            request: next,
            written,
        })
    }

    /// True while a send is in flight.
    pub fn is_sending(&self) -> bool {
        self.in_flight.is_some()
    }

    /// The send in flight, if any.
    pub fn sending(&self) -> Option<SendId> {
        self.in_flight.as_ref().map(|f| f.send)
    }

    /// Cancels the send in flight. The tab stays "sending" until the
    /// engine's `Cancelled` event is applied. Returns false if idle.
    pub fn cancel_send(&self) -> bool {
        match &self.in_flight {
            Some(f) => {
                f.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Snapshots the shown request for sending and marks the tab in flight.
    pub(crate) fn begin_send(&mut self, send: SendId) -> Result<SendSpec, RecastError> {
        let target = self.target.clone().ok_or(RecastError::NoTarget(self.id))?;
        let request = self.request().clone();
        self.begin_send_of(send, target, request)
    }

    /// Marks the tab in flight sending `request` to `target` (the draft or a
    /// shown entry, or a redirect hop the user asked to follow).
    pub(crate) fn begin_send_of(
        &mut self,
        send: SendId,
        target: Target,
        request: HttpMessage,
    ) -> Result<SendSpec, RecastError> {
        self.begin_send_with(send, target, request, CancellationToken::new())
    }

    /// [`Self::begin_send_of`] with a given cancel token (a group cast
    /// shares one token across its members, Q3).
    pub(crate) fn begin_send_with(
        &mut self,
        send: SendId,
        target: Target,
        request: HttpMessage,
        cancel: CancellationToken,
    ) -> Result<SendSpec, RecastError> {
        if self.in_flight.is_some() {
            return Err(RecastError::AlreadySending(self.id));
        }
        if request.as_bytes().iter().all(u8::is_ascii_whitespace) {
            return Err(RecastError::EmptyRequest(self.id));
        }
        self.in_flight = Some(InFlight {
            send,
            cancel: cancel.clone(),
            view: self.view,
            rev: self.draft_rev,
        });
        Ok(SendSpec {
            tab: self.id,
            send,
            target,
            request,
            options: self.options.clone(),
            cancel,
            written: None,
            unhooked: None,
            hooks: Vec::new(),
            withheld: Vec::new(),
            withheld_why: None,
            hops: None,
        })
    }

    /// Applies the result of send `send`. A stale id (not the send in
    /// flight) is ignored and returns false.
    ///
    /// A completed or failed send is appended to history. If the user has
    /// neither navigated nor edited since the send started, the view moves
    /// to the new entry (the draft was sent, so it is no longer separate);
    /// otherwise the view is left alone.
    pub fn finish_send(&mut self, send: SendId, item: Option<HistoryItem>) -> bool {
        let Some(flight) = self.in_flight.take_if(|f| f.send == send) else {
            return false;
        };
        let Some(item) = item else {
            return true;
        };
        self.history.push(item);
        let last = self.history.len() - 1;
        if self.view == flight.view && self.draft_rev == flight.rev {
            self.view = HistoryView::Entry(last);
            // Only a sent draft takes the new response; re-sending a history
            // entry must not overwrite the response of an unsent draft.
            if flight.view == HistoryView::Draft {
                self.has_draft = false;
                self.draft_response = self
                    .history
                    .get(last)
                    .and_then(|h| h.final_response().cloned());
                self.draft_not_kept = None;
                self.draft_from = Some(last);
            }
        }
        true
    }

    /// The tags its casts carry in history ([`crate::history::tags`]).
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// Sets the tags its casts carry (a name that is no tag is dropped).
    pub fn set_tags(&mut self, tags: Vec<String>) {
        self.tags = tags;
        self.tags.retain(|t| crate::tag::is_valid(t));
        self.tags.sort_unstable();
        self.tags.dedup();
        self.tags.truncate(crate::history::tags::MAX_PER_ENTRY);
    }

    /// A copy with the shown request and response, target, options and
    /// title, but no history (the "duplicate tab" action).
    pub(crate) fn duplicate(&self) -> Self {
        let mut tab = Self::new(self.request().clone(), self.target.clone());
        tab.draft_response = self.response().cloned();
        tab.draft_not_kept = self.shown_not_kept();
        tab.options = self.options.clone();
        tab.title = self.title.clone();
        tab.title_by = self.title_by;
        tab.named_for = self.named_for;
        tab.original = self.original.clone();
        tab.tags = self.tags.clone();
        tab
    }

    /// Clamps a deserialised view to the history and re-establishes
    /// invariants.
    fn sanitize(&mut self) {
        if let HistoryView::Entry(i) = self.view {
            if i >= self.history.len() {
                self.view = HistoryView::Draft;
            }
        }
        if self.history.is_empty() {
            self.has_draft = true;
        }
        if self.draft_from.is_some_and(|i| i >= self.history.len()) {
            self.draft_from = None;
        }
    }
}

/// `METHOD /path` (query dropped), control characters replaced, truncated.
fn auto_title(msg: &HttpMessage) -> String {
    let Some(line) = msg.request_line() else {
        return "New request".to_owned();
    };
    let method = msg.span_text(line.method);
    let target = line.target.map(|t| msg.span_bytes(t)).unwrap_or_default();
    let path = target
        .iter()
        .position(|&b| b == b'?' || b == b'#')
        .map_or(target, |q| target.get(..q).unwrap_or(target));
    let raw = if method.is_empty() {
        return "New request".to_owned();
    } else if path.is_empty() {
        method.into_owned()
    } else {
        format!("{method} {}", String::from_utf8_lossy(path))
    };
    let clean: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.chars().count() > TITLE_MAX_CHARS {
        let mut s: String = clean.chars().take(TITLE_MAX_CHARS - 1).collect();
        s.push('…');
        s
    } else {
        clean
    }
}

/// Serialisable form of a tab (in-flight state is not persisted).
#[derive(Serialize, Deserialize)]
struct TabRepr {
    id: TabId,
    #[serde(default)]
    title: Option<String>,
    /// AP6 §17: who set `title`; absent means the automatic title, or (with
    /// a title, as every older file has) the operator's: the safe reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title_by: Option<TitleBy>,
    /// AP6 §17: the fingerprint the Apprentice named the tab for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    named_for: Option<u64>,
    #[serde(with = "persist::target_opt", default)]
    target: Option<Target>,
    #[serde(with = "persist::request")]
    request: HttpMessage,
    #[serde(with = "persist::response_opt", default)]
    response: Option<HttpMessage>,
    /// QA-2324: only `response`'s head is in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response_not_kept: Option<NotKept>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response_from: Option<usize>,
    #[serde(default = "yes")]
    has_draft: bool,
    #[serde(default, deserialize_with = "persist::bounded::vec")]
    history: Vec<HistoryItem>,
    #[serde(default = "draft_view")]
    view: HistoryView,
    #[serde(default = "TabOptions::stored")]
    options: TabOptions,
    /// Q3: the bytes the tab was created from (absent in older files).
    #[serde(
        with = "persist::request_opt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    original: Option<HttpMessage>,
    /// TAGS: the tags its casts carry (absent in older files).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
}

fn yes() -> bool {
    true
}

fn draft_view() -> HistoryView {
    HistoryView::Draft
}

impl From<RecastTab> for TabRepr {
    fn from(t: RecastTab) -> Self {
        Self {
            id: t.id,
            title: t.title,
            title_by: (t.title_by != TitleBy::Auto).then_some(t.title_by),
            named_for: t.named_for,
            target: t.target,
            request: t.draft,
            response: t.draft_response,
            response_not_kept: t.draft_not_kept,
            response_from: t.draft_from,
            has_draft: t.has_draft,
            history: t.history,
            view: t.view,
            options: t.options,
            original: t.original,
            tags: t.tags,
        }
    }
}

impl From<TabRepr> for RecastTab {
    fn from(r: TabRepr) -> Self {
        let title_by = match (r.title_by, r.title.is_some()) {
            // An Apprentice origin without a title is not a thing: auto.
            (Some(TitleBy::Apprentice), false) => TitleBy::Auto,
            // QA-2160: "automatic" with a title is not a thing either (a
            // hand-edited or foreign file): the title is the operator's,
            // so the namer never replaces it.
            (Some(TitleBy::Auto), true) => TitleBy::Operator,
            (Some(by), _) => by,
            (None, true) => TitleBy::Operator,
            (None, false) => TitleBy::Auto,
        };
        let mut tab = Self {
            id: r.id,
            title: r.title,
            title_by,
            named_for: r.named_for,
            target: r.target,
            draft: r.request,
            draft_response: r.response,
            draft_not_kept: r.response_not_kept,
            draft_from: r.response_from,
            has_draft: r.has_draft,
            history: r.history,
            view: r.view,
            options: r.options,
            in_flight: None,
            draft_rev: 0,
            original: r.original,
            tags: Vec::new(),
        };
        tab.set_tags(r.tags);
        tab.sanitize();
        tab
    }
}
