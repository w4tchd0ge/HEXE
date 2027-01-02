//! [`Replayer`]: builds the exact requests, then sends them.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio_util::sync::CancellationToken;

use super::apply::{apply, Change, Item};
use super::compare::{compare, mentions, Compared};
use super::identity::Identity;
use crate::history::{EntryTimings, HistoryId, HistoryOutcome, HistoryStore, NewEntry, ToolSource};
use crate::http::{HttpError, HttpMessage, HttpVersion};
use crate::net::Target;
use crate::recast::{check_cast_scope, CastGate, RecastError};
use crate::scope::SharedScope;
use crate::send::{Pace, SendEngine, SendError, SendParams, Throttle};

/// Why a replay was not built, or a request of it not sent.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReplayError {
    /// No request.
    #[error("the request is empty")]
    EmptyRequest,
    /// No identity chosen.
    #[error("no identity chosen")]
    NoIdentity,
    /// The identity was made for another origin: its credentials do not go
    /// to this one.
    #[error("`{identity}` was not made for {target}")]
    WrongOrigin {
        /// The identity.
        identity: String,
        /// Where the request goes.
        target: String,
    },
    /// Its head is not plain HTTP, which servers read in different ways, or
    /// a credential stands where it cannot be taken out.
    #[error("clean the request in Recast first · {0}")]
    Malformed(String),
    /// The scope refuses it, as it would a cast.
    #[error(transparent)]
    Scope(RecastError),
    /// A variable could not be filled.
    #[error("{0}")]
    Variable(String),
    /// The request could not be edited.
    #[error(transparent)]
    Http(#[from] HttpError),
}

/// True unless `request`'s method only reads (RFC 9110 §9.2.1): GET, HEAD,
/// OPTIONS or TRACE, as written. Anything else may change data.
pub fn can_change_data(request: &HttpMessage) -> bool {
    !crate::proxy::safe_to_repeat(request.method().unwrap_or_default())
}

/// One request of a plan.
#[derive(Debug, Clone)]
pub struct PlannedRow {
    /// Who it is sent as.
    pub identity: Identity,
    /// The bytes, as they will be sent.
    pub request: HttpMessage,
    /// What differs from the request it was made from.
    pub changes: Vec<Change>,
    /// What of the original stayed and may tell who is asking.
    pub kept: Vec<Item>,
    /// Why this identity is not sent this request: its credentials belong
    /// elsewhere. `request` is then the request without them.
    pub refused: Option<String>,
}

/// Everything a replay will send: what the user confirms is what goes out.
#[derive(Debug, Clone)]
pub struct ReplayPlan {
    /// Where every request goes.
    pub target: Target,
    /// The original answer, if there is one.
    pub original: Option<HttpMessage>,
    /// The original answer was cut short when it was recorded.
    pub original_cut: bool,
    /// The history row the request came from.
    pub parent: Option<HistoryId>,
    /// Body bytes the caller holds already, of answers it keeps: they count
    /// towards the cap of this run.
    pub held: usize,
    /// One request per identity, in the order they are sent.
    pub rows: Vec<PlannedRow>,
}

/// Why one row has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowError {
    /// Sending it failed.
    Failed(String),
    /// It was never sent: the reason.
    NotSent(String),
}

/// One finished row.
#[derive(Debug, Clone)]
pub struct ReplayRow {
    /// Its index in [`ReplayPlan::rows`].
    pub index: usize,
    /// When it was sent.
    pub at: SystemTime,
    /// The answer, or why there is none. Without its body when
    /// [`too_large`](Self::too_large).
    pub answer: Result<HttpMessage, RowError>,
    /// How the answer compares with the original.
    pub compared: Option<Compared>,
    /// What else is not as in the original ([`mentions`]).
    pub mentions: Vec<String>,
    /// Bytes of the answer's body, held or not.
    pub body_len: usize,
    /// The run had enough bodies in memory: this one is only in history.
    pub too_large: bool,
    /// How long it took.
    pub elapsed: Duration,
    /// Its history row.
    pub history: Option<HistoryId>,
}

/// Sends one request as several identities. Cheap to clone.
#[derive(Clone)]
#[allow(missing_debug_implementations)] // holds the client; nothing prints it
pub struct Replayer {
    send: SendEngine,
    history: Option<HistoryStore>,
    scope: Option<SharedScope>,
    throttle: Throttle,
    timeout: Duration,
    max_held: usize,
}

/// Most body bytes the answers of one view keep in memory together.
const MAX_HELD: usize = 128 * 1024 * 1024;

impl Replayer {
    /// A replayer over `send`: its variables and pre-send hooks make the
    /// request, then the identity is put on, so the identity always wins.
    pub fn new(send: SendEngine) -> Self {
        Self {
            send,
            history: None,
            scope: None,
            throttle: Throttle::off(),
            timeout: Duration::from_secs(30),
            max_held: MAX_HELD,
        }
    }

    /// Records every request in `store`.
    #[must_use]
    pub fn with_history(mut self, store: HistoryStore) -> Self {
        self.history = Some(store);
        self
    }

    /// Checks every request against `scope`, as a single cast is checked.
    #[must_use]
    pub fn with_scope(mut self, scope: SharedScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Spaces the requests by `throttle`, the pacing Ritual and the Scanner
    /// use.
    #[must_use]
    pub fn with_throttle(mut self, throttle: Throttle) -> Self {
        self.throttle = throttle;
        self
    }

    /// Most time one request may take.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Most body bytes the answers of one run hand on together; the bodies
    /// past it are compared and recorded, then dropped.
    #[must_use]
    pub fn with_max_held(mut self, bytes: usize) -> Self {
        self.max_held = bytes;
        self
    }

    /// Builds the requests; sends nothing. `known` are the identities of
    /// the origin, chosen or not. An identity made for another `Host` or TLS
    /// name of this origin gets a row that says so and is never sent.
    pub fn plan(
        &self,
        target: &Target,
        request: &HttpMessage,
        chosen: &[Identity],
        known: &[Identity],
    ) -> Result<ReplayPlan, ReplayError> {
        if request.is_empty() {
            return Err(ReplayError::EmptyRequest);
        }
        if chosen.is_empty() {
            return Err(ReplayError::NoIdentity);
        }
        let base = self.base(target, request)?;
        super::head::lines(&base)?;
        super::head::host(&base, target)?;
        let mut rows = Vec::with_capacity(chosen.len());
        for identity in chosen {
            allowed(identity, target)?;
            let refused = identity.refusal(target, &base);
            let who = match refused {
                Some(_) => &Identity::logged_out(),
                None => identity,
            };
            let applied = apply(&base, who, known)?;
            rows.push(PlannedRow {
                identity: identity.clone(),
                request: applied.request,
                changes: applied.changes,
                kept: applied.kept,
                refused,
            });
        }
        Ok(ReplayPlan {
            target: target.clone(),
            original: None,
            original_cut: false,
            parent: None,
            held: 0,
            rows,
        })
    }

    /// The request before any identity: the user's variables and pre-send
    /// hooks, under the rules a cast follows, then the length fix when one
    /// of them changed it.
    fn base(&self, target: &Target, request: &HttpMessage) -> Result<HttpMessage, ReplayError> {
        let fill = |targeted: bool| -> Result<HttpMessage, ReplayError> {
            let filled = match self.send.vars() {
                Some(v) if targeted => v.fill_targeted(target, request, false),
                Some(v) => v.fill(target, request, false),
                None => return Ok(request.clone()),
            };
            filled
                .map(|f| f.request)
                .map_err(|e| ReplayError::Variable(e.to_string()))
        };
        let build = |targeted: bool| -> Result<HttpMessage, ReplayError> {
            let filled = fill(targeted)?;
            let (hooked, _) = self.send.hooked(target, &filled);
            let framed = matches!(
                hooked.version(),
                Some(HttpVersion::Http2 | HttpVersion::Http3)
            );
            if hooked.as_bytes() == request.as_bytes() || framed {
                return Ok(hooked);
            }
            Ok(hooked.with_updated_content_length()?)
        };
        let out = build(false)?;
        match self.send.vars() {
            Some(v) if !v.may_carry(target, request, &out) => build(true),
            _ => Ok(out),
        }
    }

    /// Checks every request of `plan` against the scope, sending nothing.
    pub fn check(&self, plan: &ReplayPlan, gate: CastGate<'_>) -> Result<(), ReplayError> {
        for row in plan.rows.iter().filter(|r| r.refused.is_none()) {
            self.gate(&plan.target, &row.request, gate)?;
        }
        Ok(())
    }

    fn gate(
        &self,
        target: &Target,
        request: &HttpMessage,
        gate: CastGate<'_>,
    ) -> Result<(), ReplayError> {
        let Some(scope) = &self.scope else {
            return Ok(());
        };
        check_cast_scope(&scope.get(), target, request, gate)
            .map(|_| ())
            .map_err(ReplayError::Scope)
    }

    /// Sends the requests of `plan` one after the other, in order, and
    /// hands each finished row to `on_row`. The caller has the user's yes.
    ///
    /// Right before each send its origin and the scope are checked again;
    /// a request refused there is a row that was not sent; `gate` is asked
    /// each time, so scope switched on while it runs holds. A redirect is
    /// the answer of its row and is never followed, so no credential goes
    /// anywhere but `plan.target`.
    pub async fn run<'a>(
        &self,
        plan: &ReplayPlan,
        gate: &(dyn Fn() -> CastGate<'a> + Send + Sync),
        cancel: &CancellationToken,
        on_row: &mut (dyn FnMut(ReplayRow) + Send),
    ) {
        let pace = Arc::new(Pace::new(self.throttle));
        let session = run_id();
        let mut held = plan.held;
        for (index, row) in plan.rows.iter().enumerate() {
            let not_sent = |why: String| ReplayRow {
                index,
                at: SystemTime::now(),
                answer: Err(RowError::NotSent(why)),
                compared: None,
                mentions: Vec::new(),
                body_len: 0,
                too_large: false,
                elapsed: Duration::ZERO,
                history: None,
            };
            if !pace.wait(cancel).await {
                on_row(not_sent("cancelled".to_owned()));
                continue;
            }
            let refused = row.refused.clone();
            let refused = refused.or_else(|| row.identity.refusal(&plan.target, &row.request));
            let refused = refused.or_else(|| {
                let head = super::head::lines(&row.request)
                    .and_then(|()| super::head::host(&row.request, &plan.target));
                head.err().map(|e| e.to_string())
            });
            if let Some(why) = refused {
                on_row(not_sent(why));
                continue;
            }
            if let Err(e) = self.gate(&plan.target, &row.request, gate()) {
                on_row(not_sent(e.to_string()));
                continue;
            }
            let mut done = self.one(plan, index, row, &session, cancel).await;
            if let Ok(a) = &mut done.answer {
                done.body_len = a.body().len();
                if held.saturating_add(done.body_len) > self.max_held {
                    // A new buffer: a slice would keep the whole one.
                    let head = a.as_bytes().get(..a.body_span().start);
                    *a = HttpMessage::response(head.unwrap_or_default().to_vec());
                    done.too_large = true;
                } else {
                    held += done.body_len;
                }
            }
            on_row(done);
        }
    }

    async fn one(
        &self,
        plan: &ReplayPlan,
        index: usize,
        row: &PlannedRow,
        session: &str,
        cancel: &CancellationToken,
    ) -> ReplayRow {
        let params = SendParams {
            timeout: Some(self.timeout),
            max_response_body: None,
        };
        let at = SystemTime::now();
        let started = std::time::Instant::now();
        let sent = self
            .send
            .send_as_is(&plan.target, &row.request, &params, cancel)
            .await;
        let mut entry = NewEntry::new(
            ToolSource::Recast,
            plan.target.clone(),
            row.request.clone(),
            None,
        );
        entry.started = at;
        entry.completed = Some(SystemTime::now());
        entry.parent_id = plan.parent;
        entry.session_id = Some(format!("replay:{session}"));
        entry.origin_ref = Some(format!("replay:{session}/as:{}", row.identity.name));
        let mut out = ReplayRow {
            index,
            at,
            answer: Err(RowError::NotSent("cancelled".to_owned())),
            compared: None,
            mentions: Vec::new(),
            body_len: 0,
            too_large: false,
            elapsed: started.elapsed(),
            history: None,
        };
        match sent {
            Ok(x) => {
                entry.request = x.request.clone();
                entry.response = Some(x.response.clone());
                entry.completed = at.checked_add(x.timings.total);
                entry.timings = EntryTimings {
                    connect: x.timings.connect,
                    tls: x.timings.tls,
                    ttfb: x.timings.ttfb,
                    total: Some(x.timings.total),
                };
                entry.response_truncated = x.response_truncated;
                entry.wire.via.clone_from(&x.via);
                out.elapsed = x.timings.total;
                let (original, answer) = (plan.original.clone(), x.response.clone());
                let (original_cut, cut) = (plan.original_cut, x.response_truncated);
                // Decoding and comparing large bodies is CPU work.
                let compared = tokio::task::spawn_blocking(move || {
                    let original = original.as_ref();
                    let told = original.map(|o| mentions(o, &answer));
                    let compared = compare(original.map(|o| (o, original_cut)), &answer, cut);
                    (compared, told.unwrap_or_default())
                });
                if let Ok((compared, told)) = compared.await {
                    (out.compared, out.mentions) = (Some(compared), told);
                }
                out.answer = Ok(x.response);
            }
            Err(SendError::Cancelled) => {
                // It may have reached the server: the row says so, and
                // nothing is recorded, as for a cancelled cast.
                out.answer = Err(RowError::Failed("cancelled while sending".to_owned()));
                return out;
            }
            Err(e) => {
                entry.outcome = HistoryOutcome::Failed;
                entry.error = Some(e.to_string());
                entry.wire = e.wire_facts();
                out.answer = Err(RowError::Failed(e.to_string()));
            }
        }
        if let Some(store) = &self.history {
            match store.insert(vec![entry]).await {
                Ok(rows) => out.history = rows.first().map(|r| r.id),
                Err(e) => tracing::warn!(error = %e, "could not record a replay in history"),
            }
        }
        out
    }
}

fn allowed(identity: &Identity, target: &Target) -> Result<(), ReplayError> {
    if identity.allows(target) {
        return Ok(());
    }
    Err(ReplayError::WrongOrigin {
        identity: identity.name.clone(),
        target: target.to_string(),
    })
}

/// A random id shared by the rows of one run.
fn run_id() -> String {
    use ring::rand::SecureRandom as _;
    let mut b = [0u8; 8];
    // Without randomness the clock still tells two runs apart.
    if ring::rand::SystemRandom::new().fill(&mut b).is_err() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        b = now.to_be_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}
