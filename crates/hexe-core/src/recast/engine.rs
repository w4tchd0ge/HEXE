//! Sending Recast tabs: request preparation, the exchange (with optional
//! redirect following), history recording and progress events.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::redirect::{self, HopConsent, HopRisk, Location};
use super::set::RecastSet;
use super::tab::{
    HistoryItem, Hop, ProtocolPreference, RedirectPolicy, SendId, SendSpec, TabId, TabOptions,
};
use super::RecastError;
use crate::history::{EntryTimings, HistoryId, HistoryOutcome, HistoryStore, NewEntry, ToolSource};
use crate::http::{HttpMessage, HttpVersion};
use crate::net::{h2conv, Client, Exchange, NetError, Target};
use crate::proxy::WireFacts;
use crate::send::{self, SendEngine, SendParams};

/// Why one exchange of a send failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SendError {
    /// The network layer failed.
    #[error(transparent)]
    Net(NetError),
    /// The tab's timeout elapsed.
    #[error("timed out after {0:?}")]
    Timeout(Duration),
    /// The send was cancelled.
    #[error("cancelled")]
    Cancelled,
}

impl SendError {
    /// True for the tab timeout and network-level timeouts.
    pub fn is_timeout(&self) -> bool {
        match self {
            Self::Timeout(_) => true,
            Self::Net(e) => e.is_timeout(),
            Self::Cancelled => false,
        }
    }

    /// What a history row of the failure says about the wire.
    fn wire_facts(&self) -> WireFacts {
        let mut facts = WireFacts::default();
        if let Self::Net(e) = self {
            facts.note_failure(e);
        }
        facts
    }
}

impl From<NetError> for SendError {
    fn from(e: NetError) -> Self {
        match e {
            NetError::Cancelled => Self::Cancelled,
            e => Self::Net(e),
        }
    }
}

/// Short description of a finished send, for status lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SendSummary {
    /// Final status code, if a response arrived.
    pub status: Option<u16>,
    /// Final response length in bytes.
    pub response_len: usize,
    /// Wall-clock time of the whole send.
    pub elapsed: Duration,
    /// Redirects followed.
    pub redirects: usize,
}

impl SendSummary {
    fn of(item: &HistoryItem) -> Self {
        let resp = item.final_response();
        Self {
            status: resp.and_then(HttpMessage::status_code),
            response_len: resp.map_or(0, HttpMessage::len),
            elapsed: item.elapsed,
            redirects: item.redirects.len(),
        }
    }
}

/// Progress of a Recast send (engine → UI). Apply to the UI's set with
/// [`RecastSet::apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecastEvent {
    /// The send started.
    Started {
        /// The tab.
        tab: TabId,
        /// The send.
        send: SendId,
        /// `METHOD scheme://authority/path`, for the status line.
        summary: String,
    },
    /// A response arrived (after any followed redirects).
    Completed {
        /// The tab.
        tab: TabId,
        /// The send.
        send: SendId,
        /// Status, length, time.
        summary: SendSummary,
        /// The new history entry for the tab.
        item: Box<HistoryItem>,
        /// History rows recorded, one per hop.
        history_ids: Vec<HistoryId>,
    },
    /// The send failed (connect, TLS, timeout, protocol), possibly after
    /// some redirect hops succeeded.
    Failed {
        /// The tab.
        tab: TabId,
        /// The send.
        send: SendId,
        /// The error message.
        error: String,
        /// The failure was a timeout.
        timed_out: bool,
        /// The new history entry for the tab (with `error` set).
        item: Box<HistoryItem>,
        /// History rows recorded, one per hop.
        history_ids: Vec<HistoryId>,
    },
    /// The send was cancelled; nothing is added to the tab's history.
    Cancelled {
        /// The tab.
        tab: TabId,
        /// The send.
        send: SendId,
    },
    /// A group member was never sent (Q3): an earlier member failed, a
    /// captured value was not found, or the cast was cancelled first.
    /// Nothing is added to the tab's history.
    NotSent {
        /// The tab.
        tab: TabId,
        /// The send it was waiting as.
        send: SendId,
        /// Why, for the response pane (`/login failed`, `{{csrf}} not found
        /// in /login's response`, `cancelled`).
        reason: String,
    },
    /// A hand-followed redirect hop was not dialled (QA-1849): its name
    /// resolved to an internal address the confirm did not name. Nothing
    /// was sent and nothing is added to the tab's history; the UI asks
    /// again, naming the address.
    RedirectHeld {
        /// The tab.
        tab: TabId,
        /// The send.
        send: SendId,
        /// What to ask about.
        risk: Box<HopRisk>,
    },
}

impl RecastEvent {
    /// The tab the event belongs to.
    pub fn tab(&self) -> TabId {
        match self {
            Self::Started { tab, .. }
            | Self::Completed { tab, .. }
            | Self::Failed { tab, .. }
            | Self::Cancelled { tab, .. }
            | Self::NotSent { tab, .. }
            | Self::RedirectHeld { tab, .. } => *tab,
        }
    }

    /// The send the event belongs to.
    pub fn send(&self) -> SendId {
        match self {
            Self::Started { send, .. }
            | Self::Completed { send, .. }
            | Self::Failed { send, .. }
            | Self::Cancelled { send, .. }
            | Self::NotSent { send, .. }
            | Self::RedirectHeld { send, .. } => *send,
        }
    }
}

/// How a send ended (also delivered as the matching [`RecastEvent`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    /// A response arrived.
    Completed {
        /// The new history entry.
        item: Box<HistoryItem>,
        /// History rows recorded.
        history_ids: Vec<HistoryId>,
    },
    /// The send failed.
    Failed {
        /// The new history entry (with `error` set).
        item: Box<HistoryItem>,
        /// History rows recorded.
        history_ids: Vec<HistoryId>,
    },
    /// The send was cancelled.
    Cancelled,
    /// A hand-followed hop was held before dialling (QA-1849).
    RedirectHeld(Box<HopRisk>),
}

impl SendOutcome {
    /// The outcome with its item's [`HistoryItem::history_rows`] filled
    /// from the rows the send recorded (QA-2324).
    fn with_rows(mut self) -> Self {
        if let Self::Completed { item, history_ids } | Self::Failed { item, history_ids } =
            &mut self
        {
            item.history_rows = history_ids.iter().map(|h| h.0).collect();
        }
        self
    }

    /// The history item, unless cancelled.
    pub fn item(&self) -> Option<&HistoryItem> {
        match self {
            Self::Completed { item, .. } | Self::Failed { item, .. } => Some(item),
            Self::Cancelled | Self::RedirectHeld(_) => None,
        }
    }

    fn into_event(self, tab: TabId, send: SendId) -> RecastEvent {
        match self.with_rows() {
            Self::Completed { item, history_ids } => RecastEvent::Completed {
                tab,
                send,
                summary: SendSummary::of(&item),
                item,
                history_ids,
            },
            Self::Failed { item, history_ids } => RecastEvent::Failed {
                tab,
                send,
                error: item.error.clone().unwrap_or_default(),
                timed_out: item.timed_out,
                item,
                history_ids,
            },
            Self::Cancelled => RecastEvent::Cancelled { tab, send },
            Self::RedirectHeld(risk) => RecastEvent::RedirectHeld { tab, send, risk },
        }
    }
}

/// A send in progress. Dropping the handle does not cancel the send.
#[derive(Debug)]
pub struct SendHandle {
    tab: TabId,
    send: SendId,
    cancel: CancellationToken,
    join: JoinHandle<SendOutcome>,
}

impl SendHandle {
    /// The tab being sent.
    pub fn tab(&self) -> TabId {
        self.tab
    }

    /// The send id.
    pub fn send_id(&self) -> SendId {
        self.send
    }

    /// Requests cancellation (also possible via
    /// [`RecastTab::cancel_send`](super::RecastTab::cancel_send)).
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// True once the send has finished.
    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }

    /// Waits for the send to finish.
    pub async fn wait(self) -> SendOutcome {
        match self.join.await {
            Ok(outcome) => outcome,
            Err(e) => {
                tracing::warn!(error = %e, "recast send task ended abnormally");
                SendOutcome::Cancelled
            }
        }
    }
}

/// Sends Recast tabs through a shared [`Client`]. Cheap to clone.
#[derive(Clone)]
pub struct RecastEngine {
    pub(super) send: SendEngine,
    history: Option<HistoryStore>,
    events: Option<mpsc::UnboundedSender<RecastEvent>>,
    pub(super) next_send: Arc<AtomicU64>,
    pub(super) next_cast: Arc<AtomicU64>,
    /// This copy dials through a QA-1849 consent guard (a hand-followed,
    /// confirmed hop).
    guarded: bool,
    /// The user's variables (P0.2) with the scope that gates them
    /// (QA-2431), substituted into a request as it is cast.
    vars: Option<crate::vars::UserVars>,
    /// SCOPE-MAN: the scope a single cast is checked against right before
    /// it is sent (on the bytes that go out); `None` checks nothing.
    scope: Option<crate::scope::SharedScope>,
}

/// A group cast's lineage columns for one member's history rows (Q3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RowTag {
    /// `recast/group:<gid>/cast:<n>/member:<tab>`.
    pub(super) origin_ref: String,
    /// `recast-group:<cast uuid>`, shared by the cast's members.
    pub(super) session_id: String,
}

/// The `Completed` (or, `failed`, `Failed`) event for a member's attempt.
pub(super) fn outcome_event(
    tab: TabId,
    send: SendId,
    item: Box<HistoryItem>,
    history_ids: Vec<HistoryId>,
    failed: bool,
) -> RecastEvent {
    let outcome = if failed {
        SendOutcome::Failed { item, history_ids }
    } else {
        SendOutcome::Completed { item, history_ids }
    };
    outcome.into_event(tab, send)
}

impl fmt::Debug for RecastEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecastEngine")
            .field("client", self.send.client())
            .field("history", &self.history.is_some())
            .field("events", &self.events.is_some())
            .finish()
    }
}

impl RecastEngine {
    /// An engine sending through `client`, recording nowhere. A single cast
    /// runs through the shared [`SendEngine`]'s `single` mode (F2).
    pub fn new(client: Client) -> Self {
        Self {
            send: SendEngine::new(client),
            history: None,
            events: None,
            next_send: Arc::new(AtomicU64::new(1)),
            next_cast: Arc::new(AtomicU64::new(1)),
            guarded: false,
            vars: None,
            scope: None,
        }
    }

    /// SCOPE-MAN: checks every single cast against `scope` (the app's
    /// reading: no include rule means everything not excluded) right
    /// before it is sent, on the bytes that go out. A cast out of scope is
    /// sent only when the call carries the operator's acceptance of its
    /// target ([`send_accepting`](Self::send_accepting)); otherwise nothing
    /// is sent ([`RecastError::CastOutOfScope`]). Group casts keep their
    /// own per-member gate.
    #[must_use]
    pub fn with_scope(mut self, scope: crate::scope::SharedScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Substitutes the user's variables (P0.2) into every request cast: a
    /// single cast here, a group's steps through the shared send engine,
    /// each for its own target under the scope rule (QA-2431: untargeted
    /// variables only in scope, a target table only for its origin), and
    /// every redirect hop again for the hop's target. The tab keeps its
    /// `{{name}}` text; the attempt and the history row record the bytes
    /// sent; a placeholder left as typed by the scope is on the attempt.
    #[must_use]
    pub fn with_vars(mut self, vars: crate::vars::UserVars) -> Self {
        self.send = self.send.with_vars(vars.clone());
        self.vars = Some(vars);
        self
    }

    /// Runs the pre-send hooks (P0.3) on every request cast, as `recast`:
    /// a single cast's request (after its variables and framing) and each
    /// followed hop, and a group's steps through the shared send engine.
    /// The tab keeps the request as written; the attempt and the history
    /// row record the bytes sent.
    #[must_use]
    pub fn with_hooks(mut self, hooks: crate::hooks::SharedHooks) -> Self {
        self.send = self.send.with_hooks(hooks, ToolSource::Recast);
        self
    }

    /// Records every hop in `store` as [`ToolSource::Recast`].
    pub fn with_history(mut self, store: HistoryStore) -> Self {
        self.history = Some(store);
        self
    }

    /// Reports progress on `events`. The channel is unbounded: Recast
    /// sends are user-initiated, one per tab at a time.
    pub fn with_events(mut self, events: mpsc::UnboundedSender<RecastEvent>) -> Self {
        self.events = Some(events);
        self
    }

    /// Sends tab `tab`'s shown request (the draft, or a history entry being
    /// re-sent) to its target. Marks the tab in flight, emits
    /// [`RecastEvent::Started`] and returns at once; the exchange runs on
    /// the current tokio runtime. Apply the resulting event (or the
    /// [`SendHandle::wait`] outcome via
    /// [`RecastTab::finish_send`](super::RecastTab::finish_send)) to
    /// record it in the tab.
    pub fn send(&self, set: &mut RecastSet, tab: TabId) -> Result<SendHandle, RecastError> {
        self.send_accepting(set, tab, CastGate::Enforced(None))
    }

    /// [`send`](Self::send) through the operator's scope gate (SCOPE-MAN).
    /// With a scope attached ([`with_scope`](Self::with_scope)) and
    /// [`CastGate::Enforced`], a cast whose bytes as they go out an exclude
    /// rule matches is never sent ([`RecastError::CastExcluded`]), and one
    /// otherwise out of scope is sent only when the accepted target is
    /// exactly its target (scheme, host and port), else
    /// [`RecastError::CastOutOfScope`]. [`CastGate::Unchecked`] (manual
    /// enforcement off) sends as before.
    ///
    /// Enforced, an automatic redirect hop is checked too, on the bytes
    /// that would go out: an excluded one is never sent, and one out of
    /// scope only on the cast's own origin when `accepted` was needed for
    /// the cast. A hop not sent is on
    /// [`HistoryItem::redirect_held`].
    pub fn send_accepting(
        &self,
        set: &mut RecastSet,
        tab: TabId,
        gate: CastGate<'_>,
    ) -> Result<SendHandle, RecastError> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| RecastError::NoRuntime)?;
        let t = set.tab_mut(tab).ok_or(RecastError::NoSuchTab(tab))?;
        if t.is_sending() {
            return Err(RecastError::AlreadySending(tab));
        }
        let send = SendId(self.next_send.fetch_add(1, Ordering::Relaxed));
        let spec = t.begin_send(send)?;
        let mut spec = self.prepare(t, spec)?;
        if let (Some(shared), CastGate::Enforced(_)) = (&self.scope, gate) {
            match check_cast_scope(&shared.get(), &spec.target, &spec.request, gate) {
                Ok(in_scope) => {
                    spec.hops = Some(HopScope {
                        scope: shared.clone(),
                        confirmed: !in_scope,
                    });
                }
                Err(e) => {
                    t.finish_send(send, None);
                    return Err(e);
                }
            }
        }
        Ok(self.launch(rt, spec))
    }

    /// Follows the shown attempt's redirect by hand (Q4, `follow redirect`
    /// with "Follow redirects" off): sends the next hop as a **new attempt**
    /// of the tab — one hop per call, never further — after `allow` (the
    /// caller's scope check) passes for the hop's target and request. A hop
    /// `allow` refuses sends nothing ([`RecastError::OutOfScope`]).
    ///
    /// Then QA-1849: a hop to another host than the shown attempt's, or to
    /// an internal address ([`redirect::hop_risk`]), needs `consent` for
    /// exactly that target, else nothing is sent
    /// ([`RecastError::RedirectNeedsConfirm`], naming the address). A
    /// consented hop is dialled through a guard: a resolved address that is
    /// not public and not the one consented to is never dialled
    /// ([`RecastEvent::RedirectHeld`]).
    pub fn follow_redirect(
        &self,
        set: &mut RecastSet,
        tab: TabId,
        allow: impl FnOnce(&Target, &HttpMessage) -> bool,
        consent: Option<&HopConsent>,
    ) -> Result<SendHandle, RecastError> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| RecastError::NoRuntime)?;
        let t = set.tab_mut(tab).ok_or(RecastError::NoSuchTab(tab))?;
        if t.is_sending() {
            return Err(RecastError::AlreadySending(tab));
        }
        let mut hop = t.next_redirect().ok_or(RecastError::NoRedirect(tab))?;
        // The hop is built from the request before its hooks (QA-2448); an
        // attempt recorded before that kept only the bytes sent, so a
        // `host`-filtered hook's header (a variable's token) must not ride
        // along to a host the hook does not name (QA-2444).
        if let Some(from) = t.shown_item().map(|i| i.final_exchange().0.clone()) {
            hop.request = self
                .send
                .unhooked_for_hop(&from, &hop.target, &hop.request)?;
            if let Some(w) = &hop.written {
                hop.written = Some(self.send.unhooked_for_hop(&from, &hop.target, w)?);
            }
        }
        let hop_written = hop.written.take();
        let cast = t
            .shown_item()
            .map(|i| i.target.clone())
            .or_else(|| t.target().cloned());
        let risk = cast.and_then(|c| redirect::hop_risk(&c, &hop.target));
        let send = SendId(self.next_send.fetch_add(1, Ordering::Relaxed));
        let mut spec = t.begin_send_of(send, hop.target, hop.request)?;
        // One hop per click: this attempt never follows further itself.
        spec.options.follow_redirects = RedirectPolicy::Never;
        // The hooks run here, once: the scope check sees the bytes that
        // would go out (QA-2448), as a group's and the scanner's gates do.
        let mut spec = self.prepare(t, spec)?;
        // QA-2491: a same-origin hop was built from the bytes filled for
        // the request before it. When its own bytes (the redirect's path,
        // a hook) are not in scope, the untargeted values may not ride
        // along: it is built again from the hop as written, target tables
        // only.
        if let (Some(vars), Some(w)) = (&self.vars, &hop_written) {
            if !vars.may_carry(&spec.target, w, &spec.request) {
                match self.build(&spec.target, w, &spec.options, Some(&spec.request)) {
                    Ok(built) => built.into_spec(&mut spec),
                    Err(e) => {
                        t.finish_send(send, None);
                        return Err(e);
                    }
                }
            }
        }
        // QA-2490: a same-origin hop was built from the filled bytes; its
        // attempt records the hop as written, which a later hop to another
        // origin is built from (`HistoryItem::final_written`).
        if spec.written.is_none() {
            spec.written = hop_written;
        }
        if !allow(&spec.target, &spec.request) {
            t.finish_send(send, None);
            return Err(RecastError::OutOfScope(spec.target.to_string()));
        }
        let client = match (&risk, consent) {
            (None, _) => None,
            (Some(_), Some(c)) if c.target == spec.target => {
                let base = self.send.client();
                Some(base.with_connect_policy(redirect::consent_guard(&base.config().connect, c)))
            }
            (Some(r), _) => {
                t.finish_send(send, None);
                return Err(RecastError::RedirectNeedsConfirm(r.clone()));
            }
        };
        Ok(match client {
            // The guarded copy keeps the variables and the hooks.
            Some(c) => Self {
                send: self.send.with_client(c),
                guarded: true,
                ..self.clone()
            }
            .launch(rt, spec),
            None => self.launch(rt, spec),
        })
    }

    /// The bytes `spec` sends: `{{name}}` values, the framing, then the
    /// pre-send hooks (run here, once per request sent). A failure ends the
    /// tab's send.
    fn prepare(
        &self,
        t: &mut super::RecastTab,
        mut spec: SendSpec,
    ) -> Result<SendSpec, RecastError> {
        match self.build_checked(&spec.target, &spec.request, &spec.options) {
            Ok(built) => {
                built.into_spec(&mut spec);
                Ok(spec)
            }
            Err(e) => {
                t.finish_send(spec.send, None);
                Err(e)
            }
        }
    }

    /// [`build`](Self::build), with the scope decision holding for the
    /// bytes that go out (QA-2491): the user's untargeted variables were
    /// filled because the request as written is in scope; when what the
    /// fill, the framing and the hooks made of it is not (a `{{p}}` in the
    /// path, a hook's `replace` on the request line), it is built again
    /// from the request as written with the target tables only, and the
    /// attempt says which names were left.
    fn build_checked(
        &self,
        target: &Target,
        written: &HttpMessage,
        options: &TabOptions,
    ) -> Result<Built, RecastError> {
        let built = self.build(target, written, options, None)?;
        match &self.vars {
            Some(vars) if !vars.may_carry(target, written, &built.request) => {
                self.build(target, written, options, Some(&built.request))
            }
            _ => Ok(built),
        }
    }

    /// One pass from the request as `written` to the bytes sent to
    /// `target`. `left_scope`: the bytes an earlier pass made, which are
    /// not in scope, so only the target tables fill this one.
    fn build(
        &self,
        target: &Target,
        written: &HttpMessage,
        options: &TabOptions,
        left_scope: Option<&HttpMessage>,
    ) -> Result<Built, RecastError> {
        let mut built = Built {
            request: written.clone(),
            written: None,
            unhooked: None,
            hooks: Vec::new(),
            withheld: Vec::new(),
            withheld_why: None,
        };
        // P0.2: `{{name}}` from the variable store, before the framing is
        // prepared (so an updated Content-Length counts the real body).
        if let Some(vars) = &self.vars {
            let filled = match left_scope {
                Some(_) => vars.fill_targeted(target, written, false),
                None => vars.fill(target, written, false),
            }
            .map_err(|e| RecastError::Variable(e.to_string()))?;
            built.withheld = filled.withheld;
            built.withheld_why = filled.withheld_why;
            // The tab's request keeps its placeholders (QA-2439): the
            // attempt records both what was written and what was sent.
            if !filled.used.is_empty() {
                built.written = Some(std::mem::replace(&mut built.request, filled.request));
            }
        }
        // UX-01-04 (F-KC-09): a `{{name}}` nothing defines is sent as typed,
        // and the attempt says so (as for a defined one left out).
        let undefined = crate::vars::undefined_in_request(&built.request, &built.withheld);
        if !undefined.is_empty() {
            if built.withheld.is_empty() {
                built.withheld_why = Some(crate::vars::WithheldWhy::Undefined);
            }
            built.withheld.extend(undefined);
        }
        // The protocol first, then the pre-send hooks, then the tab's
        // `Content-Length` fix, so the length counts a body a hook changed
        // (QA-2450; a group cast and the docs have this order).
        built.request = apply_protocol(&built.request, options)?;
        // P0.3: the pre-send hooks; the pane keeps the request as written
        // (a hook's header never lands in the draft).
        let (hooked, applied) = self.send.hooked(target, &built.request);
        let unhooked = (!applied.is_empty()).then(|| std::mem::replace(&mut built.request, hooked));
        built.request = apply_length_fix(&built.request, options)?;
        if let Some(u) = unhooked {
            built.unhooked = Some(apply_length_fix(&u, options)?);
            built.hooks = applied;
        }
        Ok(built)
    }

    /// A redirect hop built from the request as written: the user's
    /// variables filled for `target` (QA-2431), then the tab's protocol and
    /// length fix, as a cast does (the hooks run after, as for every hop).
    /// With the names left as typed and why. `left_scope`: the hop's bytes
    /// are not in scope, so only the target tables fill it (QA-2491).
    fn refill(
        &self,
        target: &Target,
        written: &HttpMessage,
        left_scope: Option<&HttpMessage>,
        options: &TabOptions,
    ) -> Result<(HttpMessage, Left), RecastError> {
        let (filled, left) = match &self.vars {
            Some(vars) => {
                let f = match left_scope {
                    Some(_) => vars.fill_targeted(target, written, false),
                    None => vars.fill(target, written, false),
                }
                .map_err(|e| RecastError::Variable(e.to_string()))?;
                (f.request, (f.withheld, f.withheld_why))
            }
            None => (written.clone(), (Vec::new(), None)),
        };
        Ok((prepare_request(&filled, options)?, left))
    }

    /// Emits `Started` and runs the prepared `spec` on `rt`.
    fn launch(&self, rt: tokio::runtime::Handle, spec: SendSpec) -> SendHandle {
        let (tab, send) = (spec.tab, spec.send);
        self.emit(RecastEvent::Started {
            tab,
            send,
            summary: describe(&spec.target, &spec.request),
        });
        let cancel = spec.cancel.clone();
        let engine = self.clone();
        let join = rt.spawn(async move {
            let (tab, send) = (spec.tab, spec.send);
            let outcome = engine.run(spec).await;
            engine.emit(outcome.clone().into_event(tab, send));
            outcome
        });
        SendHandle {
            tab,
            send,
            cancel,
            join,
        }
    }

    pub(super) fn emit(&self, event: RecastEvent) {
        if let Some(tx) = &self.events {
            // A closed channel only means nobody is listening any more.
            let _ = tx.send(event);
        }
    }

    async fn run(&self, spec: SendSpec) -> SendOutcome {
        let start = Instant::now();
        let mut item = HistoryItem::new(SystemTime::now(), spec.target.clone(), spec.request);
        item.written = spec.written;
        item.withheld = spec.withheld;
        item.withheld_why = spec.withheld_why;
        // P0.3: the hooks ran in `prepare`; a failed send still records the
        // bytes it tried. Without variables the request before the hooks is
        // the one written, kept once.
        if !spec.hooks.is_empty() {
            item.hooks = spec.hooks;
            if item.written.is_none() {
                item.written = spec.unhooked;
            } else {
                item.unhooked = spec.unhooked;
            }
        }
        // What the next automatic hop is built from (QA-2448): to the same
        // origin the request before its hooks; to another origin the
        // request as written, filled again for that origin (QA-2431).
        let mut base = item.final_unhooked().clone();
        let mut written = item.final_written().clone();
        // The version the request carried before the wire framed it (QA-197):
        // an `HTTP/2` request sent over HTTP/1.1 is recorded as the
        // downgraded bytes, which the request pane must annotate.
        let wrote_h2 = matches!(item.request.version(), Some(HttpVersion::Http2));
        let mut ids = Vec::new();
        let first = self
            .exchange(&spec.target, &item.request, &spec.options, &spec.cancel)
            .await;
        let mut last = match first {
            Err(SendError::Cancelled) => return SendOutcome::Cancelled,
            // A consent guard refused every resolved address: nothing was
            // dialled, so nothing is recorded (QA-1849).
            Err(SendError::Net(NetError::Refused(msg)))
                if self.guarded && redirect::refused_risk(&spec.target, &msg).is_some() =>
            {
                return redirect::refused_risk(&spec.target, &msg)
                    .map_or(SendOutcome::Cancelled, |r| {
                        SendOutcome::RedirectHeld(Box::new(r))
                    });
            }
            Err(e) => {
                self.record_failure(&item.target, &item.request, item.at, &e, &mut ids)
                    .await;
                item.error = Some(e.to_string());
                item.timed_out = e.is_timeout();
                item.elapsed = start.elapsed();
                return SendOutcome::Failed {
                    item: Box::new(item),
                    history_ids: ids,
                }
                .with_rows();
            }
            Ok(x) => {
                self.record(&spec.target, &x, item.at, &mut ids).await;
                item.request = x.request.clone();
                item.response = Some(x.response.clone());
                item.timings = x.timings.into();
                item.protocol = Some(x.protocol);
                item.downgraded_h2 = wrote_h2 && x.protocol == crate::net::Protocol::Http1;
                item.response_truncated = x.response_truncated;
                (spec.target.clone(), x.request, x.response)
            }
        };
        while let Some(loc) =
            self.next_hop(&spec.target, &last, &spec.options, item.redirects.len())
        {
            // Never silently to another host or an internal address
            // (QA-1849): the attempt keeps this `3xx` and says why.
            if let Some(risk) = redirect::hop_risk(&spec.target, &loc.target) {
                item.redirect_held = Some(risk.to_string());
                break;
            }
            let from = last.0.clone();
            // Built from the last request before its hooks, then hooked
            // once for this hop (QA-2448).
            let code = status(&last.2);
            // Outer error: the hop cannot be built (ends quietly, as
            // before); inner: its variables refused it (ends the attempt).
            let built = redirect::next_request(&written, code, &from, &loc).and_then(|w| {
                let same = redirect::same_origin(&from, &loc.target);
                let (r, left) = if same {
                    (
                        redirect::next_request(&base, code, &from, &loc)?,
                        (Vec::new(), None),
                    )
                } else {
                    // QA-2431: nothing filled for `from` goes to another
                    // origin; this one's own variables are filled instead.
                    match self.refill(&loc.target, &w, None, &spec.options) {
                        Ok(r) => r,
                        Err(e) => return Ok(Err(e)),
                    }
                };
                let hooked = self.send.hooked(&loc.target, &r);
                // QA-2491: the untargeted values ride along only while the
                // bytes that go out are in scope. A redirect to another
                // path, or a hook, may have left it: the hop is then built
                // from the request as written, target tables only.
                let carried = self
                    .vars
                    .as_ref()
                    .is_none_or(|v| v.may_carry(&loc.target, &w, &hooked.0));
                if carried {
                    return Ok(Ok(HopBuilt { w, r, hooked, left }));
                }
                Ok(self
                    .refill(&loc.target, &w, Some(&hooked.0), &spec.options)
                    .map(|(r, left)| {
                        let hooked = self.send.hooked(&loc.target, &r);
                        HopBuilt { w, r, hooked, left }
                    }))
            });
            let hop = match built {
                Ok(Ok(hop)) => hop,
                Ok(Err(e)) => {
                    item.error = Some(format!("following redirect to {}: {e}", loc.target));
                    break;
                }
                Err(e) => {
                    tracing::debug!(error = %e, "cannot build redirect request");
                    break;
                }
            };
            let HopBuilt {
                w: hop_written,
                r: request,
                hooked: (hooked, applied),
                left,
            } = hop;
            // The scope reads the bytes that would go out, as for the cast
            // itself: a hook may have changed the path.
            if let Some(why) = spec
                .hops
                .as_ref()
                .and_then(|h| h.hold(&spec.target, &loc.target, &hooked))
            {
                item.redirect_held = Some(why);
                break;
            }
            // QA-2492: a hop's own names left as typed are on the attempt.
            item.add_withheld(left.0, left.1);
            let at = SystemTime::now();
            let unhooked = (!applied.is_empty()).then(|| request.clone());
            let hop_kept =
                (hop_written.as_bytes() != request.as_bytes()).then(|| hop_written.clone());
            written = hop_written;
            base = request;
            let request = hooked;
            match self
                .exchange(&loc.target, &request, &spec.options, &spec.cancel)
                .await
            {
                Ok(x) => {
                    self.record(&loc.target, &x, at, &mut ids).await;
                    item.redirects.push(Hop {
                        target: loc.target.clone(),
                        request: x.request.clone(),
                        response: x.response.clone(),
                        timings: x.timings.into(),
                        protocol: Some(x.protocol),
                        response_truncated: x.response_truncated,
                        response_not_kept: None,
                        unhooked,
                        written: hop_kept,
                    });
                    last = (loc.target, x.request, x.response);
                }
                Err(e) => {
                    if !matches!(e, SendError::Cancelled) {
                        self.record_failure(&loc.target, &request, at, &e, &mut ids)
                            .await;
                    }
                    item.error = Some(format!("following redirect to {}: {e}", loc.target));
                    item.timed_out = e.is_timeout();
                    break;
                }
            }
        }
        item.elapsed = start.elapsed();
        if item.error.is_some() {
            SendOutcome::Failed {
                item: Box::new(item),
                history_ids: ids,
            }
            .with_rows()
        } else {
            SendOutcome::Completed {
                item: Box::new(item),
                history_ids: ids,
            }
            .with_rows()
        }
    }

    /// The next redirect hop, if the policy allows following `last`.
    fn next_hop(
        &self,
        origin: &Target,
        last: &(Target, HttpMessage, HttpMessage),
        options: &TabOptions,
        followed: usize,
    ) -> Option<Location> {
        let (target, request, response) = last;
        if options.follow_redirects == RedirectPolicy::Never
            || followed >= usize::try_from(options.max_redirects).unwrap_or(usize::MAX)
            || !redirect::is_redirect(status(response))
        {
            return None;
        }
        let loc = redirect::resolve(target, request, response.header_value("location")?)?;
        (options.follow_redirects == RedirectPolicy::Always
            || redirect::same_origin(&loc.target, origin))
        .then_some(loc)
    }

    async fn exchange(
        &self,
        target: &Target,
        request: &HttpMessage,
        options: &TabOptions,
        cancel: &CancellationToken,
    ) -> Result<Exchange, SendError> {
        // Recast's single cast consumes the shared send-plan primitive's
        // `single` mode (F2): one step, one exchange over `net::Client`.
        // The caller ran the pre-send hooks (P0.3) already.
        let params = SendParams {
            timeout: options.timeout,
            max_response_body: None,
        };
        self.send
            .send_as_is(target, request, &params, cancel)
            .await
            .map_err(map_send_error)
    }

    async fn record(
        &self,
        target: &Target,
        x: &Exchange,
        at: SystemTime,
        ids: &mut Vec<HistoryId>,
    ) {
        self.record_tagged(target, x, at, None, ids).await;
    }

    /// [`Self::record`], with a group cast's lineage columns when `tag` is
    /// set (Q3: `origin_ref` names the producer, `session_id` the cast).
    pub(super) async fn record_tagged(
        &self,
        target: &Target,
        x: &Exchange,
        at: SystemTime,
        tag: Option<&RowTag>,
        ids: &mut Vec<HistoryId>,
    ) {
        let mut entry = NewEntry::new(
            ToolSource::Recast,
            target.clone(),
            x.request.clone(),
            Some(x.response.clone()),
        );
        entry.started = at;
        entry.completed = at.checked_add(x.timings.total);
        entry.timings = EntryTimings {
            connect: x.timings.connect,
            tls: x.timings.tls,
            ttfb: x.timings.ttfb,
            total: Some(x.timings.total),
        };
        entry.response_truncated = x.response_truncated;
        entry.wire.via.clone_from(&x.via);
        if let Some(tag) = tag {
            entry.origin_ref = Some(tag.origin_ref.clone());
            entry.session_id = Some(tag.session_id.clone());
        }
        self.insert(entry, ids).await;
    }

    async fn record_failure(
        &self,
        target: &Target,
        request: &HttpMessage,
        at: SystemTime,
        e: &SendError,
        ids: &mut Vec<HistoryId>,
    ) {
        let failure = (e.to_string(), e.wire_facts());
        self.record_failure_tagged(target, request, at, failure, None, ids)
            .await;
    }

    /// `failure`: the message, and what the wire has to tell of it.
    pub(super) async fn record_failure_tagged(
        &self,
        target: &Target,
        request: &HttpMessage,
        at: SystemTime,
        failure: (String, WireFacts),
        tag: Option<&RowTag>,
        ids: &mut Vec<HistoryId>,
    ) {
        let mut entry = NewEntry::new(ToolSource::Recast, target.clone(), request.clone(), None);
        entry.started = at;
        entry.completed = Some(SystemTime::now());
        entry.outcome = HistoryOutcome::Failed;
        entry.error = Some(failure.0);
        entry.wire = failure.1;
        if let Some(tag) = tag {
            entry.origin_ref = Some(tag.origin_ref.clone());
            entry.session_id = Some(tag.session_id.clone());
        }
        self.insert(entry, ids).await;
    }

    async fn insert(&self, entry: NewEntry, ids: &mut Vec<HistoryId>) {
        let Some(store) = &self.history else {
            return;
        };
        match store.insert(vec![entry]).await {
            Ok(rows) => ids.extend(rows.iter().map(|r| r.id)),
            Err(e) => tracing::warn!(error = %e, "could not record Recast send in history"),
        }
    }
}

/// How a single cast meets the operator's scope gate (SCOPE-MAN,
/// [`RecastEngine::send_accepting`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastGate<'a> {
    /// `[scope] manual_enforcement` off: not checked.
    Unchecked,
    /// On: excluded never sends; out of scope sends only to the accepted
    /// target (`None`: nothing accepted).
    Enforced(Option<&'a Target>),
}

/// The operator's scope gate on one request as it goes out (SCOPE-MAN):
/// whether it is in scope, or why it is not sent. A single cast and every
/// request of a replay ([`crate::replay`]) pass this one check.
pub(crate) fn check_cast_scope(
    scope: &crate::scope::Scope,
    target: &Target,
    request: &HttpMessage,
    gate: CastGate<'_>,
) -> Result<bool, RecastError> {
    let CastGate::Enforced(accepted) = gate else {
        return Ok(scope.request_in_scope_or_everything(target, request));
    };
    if scope.excluding_rule(target, request).is_some() {
        return Err(RecastError::CastExcluded(target.host.clone()));
    }
    let in_scope = scope.request_in_scope_or_everything(target, request);
    if !in_scope && !accepted.is_some_and(|a| same_target(a, target)) {
        return Err(RecastError::CastOutOfScope(target.host.clone()));
    }
    Ok(in_scope)
}

/// How [`HistoryItem::redirect_held`] ends for a hop an exclude rule
/// matches: following it by hand is refused as well.
pub const HELD_EXCLUDED: &str = "is excluded from the scope";

/// The scope an enforced cast's automatic redirect hops are held to.
#[derive(Debug, Clone)]
pub(crate) struct HopScope {
    /// Read again for every hop: the scope may change during the send.
    scope: crate::scope::SharedScope,
    /// The cast itself was out of scope and its target was accepted.
    confirmed: bool,
}

impl HopScope {
    /// Why `request` to `hop` is not sent for a cast to `cast`; `None`: it
    /// may go out.
    fn hold(&self, cast: &Target, hop: &Target, request: &HttpMessage) -> Option<String> {
        let scope = self.scope.get();
        if scope.excluding_rule(hop, request).is_some() {
            return Some(format!("the URL on {hop} {HELD_EXCLUDED}"));
        }
        let allowed = scope.request_in_scope_or_everything(hop, request)
            || (self.confirmed && redirect::same_origin(cast, hop));
        (!allowed).then(|| format!("the URL on {hop} is out of scope"))
    }
}

/// The same service: scheme, host (case-insensitive) and port. The SNI
/// override is not part of what the operator accepted.
fn same_target(a: &Target, b: &Target) -> bool {
    a.scheme == b.scheme && a.port == b.port && a.host.eq_ignore_ascii_case(&b.host)
}

fn status(msg: &HttpMessage) -> u16 {
    msg.status_code().unwrap_or(0)
}

/// Maps the shared send engine's error onto Recast's. `single_exchange` runs
/// no plan or steps, so only `Net`/`Timeout`/`Cancelled` can arise; the
/// plan/step arms are impossible here and are reported as a cancellation
/// rather than panicking on an unreachable path.
fn map_send_error(e: send::SendError) -> SendError {
    match e {
        send::SendError::Net(n) => SendError::Net(n),
        send::SendError::Timeout(d) => SendError::Timeout(d),
        send::SendError::Cancelled => SendError::Cancelled,
        other => {
            tracing::error!(error = %other, "unexpected send-plan error on a single cast");
            SendError::Cancelled
        }
    }
}

/// Applies the tab's protocol preference and opt-in `Content-Length` update.
pub(crate) fn prepare_request(
    request: &HttpMessage,
    options: &TabOptions,
) -> Result<HttpMessage, crate::http::HttpError> {
    apply_length_fix(&apply_protocol(request, options)?, options)
}

/// The `{{name}}`s a request leaves as typed, and why.
type Left = (Vec<String>, Option<crate::vars::WithheldWhy>);

/// What one cast sends ([`RecastEngine::build`]).
struct Built {
    /// The bytes sent.
    request: HttpMessage,
    /// The request as written, when variables were filled into it.
    written: Option<HttpMessage>,
    /// The request before the pre-send hooks, when they changed it.
    unhooked: Option<HttpMessage>,
    /// The ids of the hooks that changed it.
    hooks: Vec<String>,
    /// The `{{name}}`s left as typed.
    withheld: Vec<String>,
    /// Why they were left.
    withheld_why: Option<crate::vars::WithheldWhy>,
}

impl Built {
    /// Puts the built request into `spec` (replacing what an earlier pass
    /// put there).
    fn into_spec(self, spec: &mut SendSpec) {
        spec.request = self.request;
        spec.written = self.written;
        spec.unhooked = self.unhooked;
        spec.hooks = self.hooks;
        spec.withheld = self.withheld;
        spec.withheld_why = self.withheld_why;
    }
}

/// One automatic redirect hop, built.
struct HopBuilt {
    /// The hop as written.
    w: HttpMessage,
    /// The hop before its hooks.
    r: HttpMessage,
    /// The hop as sent, with the hooks that changed it.
    hooked: (HttpMessage, Vec<String>),
    /// The names it left as typed.
    left: Left,
}

/// The tab's protocol preference alone (a single cast runs the pre-send
/// hooks between this and [`apply_length_fix`], QA-2450).
fn apply_protocol(
    request: &HttpMessage,
    options: &TabOptions,
) -> Result<HttpMessage, crate::http::HttpError> {
    Ok(match options.protocol {
        ProtocolPreference::AsWritten => request.clone(),
        ProtocolPreference::Http1 => h2conv::downgrade_request(request),
        ProtocolPreference::Http2 => match (request.version(), request.version_span()) {
            (Some(HttpVersion::Http10 | HttpVersion::Http11), Some(span)) => {
                request.with_replaced_span(span, b"HTTP/2")?
            }
            _ => request.clone(),
        },
    })
}

/// `request` with its `Content-Length` as a cast with `options` writes it:
/// what a file of the request holds (Save to file). Unchanged when the tab
/// switched the update off, or when it cannot be made.
pub fn with_length_fix(request: &HttpMessage, options: &TabOptions) -> HttpMessage {
    apply_length_fix(request, options).unwrap_or_else(|_| request.clone())
}

/// The tab's `Content-Length` update alone (on unless the tab switched it
/// off).
fn apply_length_fix(
    request: &HttpMessage,
    options: &TabOptions,
) -> Result<HttpMessage, crate::http::HttpError> {
    let mut req = request.clone();
    // QA-197: HTTP/2 and HTTP/3 frame the body themselves, so a
    // `Content-Length` is neither required nor shown (see
    // `shown_mismatch`). Adding one on cast would change the request with no
    // warning first; leave a framed request's length alone, so the switch
    // only ever acts on what the editor also flags.
    let framed = matches!(req.version(), Some(HttpVersion::Http2 | HttpVersion::Http3));
    if options.update_content_length && !framed {
        req = req.with_updated_content_length()?;
    }
    Ok(req)
}

/// `METHOD scheme://authority/target`, lossy.
pub(super) fn describe(target: &Target, request: &HttpMessage) -> String {
    let method = request.method().unwrap_or_default();
    let path = request
        .request_line()
        .and_then(|l| l.target)
        .map(|t| request.span_bytes(t))
        .unwrap_or_default();
    if path.starts_with(b"/") || path.is_empty() {
        format!(
            "{} {target}{}",
            String::from_utf8_lossy(method),
            String::from_utf8_lossy(path)
        )
    } else {
        format!(
            "{} {}",
            String::from_utf8_lossy(method),
            String::from_utf8_lossy(path)
        )
    }
}
