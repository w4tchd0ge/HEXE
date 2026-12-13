//! SC8.c — the stored-input tracer (`docs/design/scanner-sc8.md` §1).
//!
//! The tracer plants a unique benign marker — a scan-owned
//! [`Canary`](crate::canary::Canary) token wrapped in verdict-bearing context
//! bytes — during a scan; if that marker later **surfaces** in any recorded
//! transaction (a second-order / stored-input reflection, e.g. a proxy row on
//! a different URL), an [`Issue`] is raised naming both the plant and the
//! surfacing as evidence, marked late (as SC3's
//! [`LateWatch`](super::late::LateWatch)). Because a `cnry_` token is base62
//! (byte-identical raw and entity-encoded), the verdict comes from the bytes
//! planted *around* the token: the check's `reflect` member runs over the
//! surfacing response with the **full** planted payload.
//!
//! **How it runs.** The runner fills `{{canary}}` with a fresh token per
//! probe, does not judge the plant's own response, and leaves a
//! [`StoredInputTracer`] in the [`TracerBook`] it was given
//! ([`ScanRunner::with_tracer`](super::ScanRunner::with_tracer)). The
//! tokens go into the project's [`CanaryEngine`] as scan-owned canaries (raw
//! form only; never saved, never in the Canary tab). The book keeps the
//! watches of a project: on the history insert chain, after the canary
//! engine has looked at a row, [`TracerBook::observe`] judges a row whose
//! **response** holds a scan-owned token. Plants persist in the task-book
//! entry ([`ScanTask::plants`](super::ScanTask)); [`TracerBook::rebuild`]
//! restores the watches and the canaries when the project opens. The window
//! is the project's lifetime; the engine's cap
//! ([`MAX_SCAN_OWNED_CANARIES`](crate::canary::MAX_SCAN_OWNED_CANARIES))
//! bounds it — an evicted canary no longer reaches its watch.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use bytes::Bytes;

use crate::canary::{Canary, CanaryEngine, CanaryId};
use crate::findings::{Severity, Side};
use crate::history::{HistoryId, ToolSource};
use crate::http::{HttpMessage, MessageKind};
use crate::insertion::Context;
use crate::matcher::{
    EvidenceSpan, HitRecord, MatchCtx, MatcherExpr, MatcherId, MatcherKind, Mode, Observation,
    PayloadView, TransactionId,
};
use crate::net::{Target, Timings};
use crate::scope::Scope;

use super::check::{Check, CheckInfo};
use super::outcome::Issue;
use super::task::{ScanId, ScanTask};

/// The `matcher_id` on a stored-input issue's evidence: the tracer produced
/// it (the canary token located the surfacing, the check's `reflect` member
/// graded it). An issue carrying it is late by construction
/// ([`Issue::is_late`]).
pub const TRACER_MATCHER_ID: &str = "builtin.stored-input-tracer";

/// The confidence of a surfacing whose token came through but whose
/// verdict-bearing context did not (encoded on output): a lead to look at.
pub const ENCODED_CONFIDENCE: f64 = 0.5;

/// Most plants one watch keeps (a run plants one per payload).
pub const MAX_PLANTS: usize = 64;

/// The longest planted payload (raw or as sent) the task book keeps.
pub const MAX_PLANT_BYTES: usize = 4096;

/// One planted marker a scan left behind for the tracer to watch.
#[derive(Debug, Clone)]
pub struct TracerPlant {
    /// The scan-owned canary token (the correlation anchor).
    pub canary: CanaryId,
    /// The full planted payload (the token wrapped in verdict-bearing bytes),
    /// in its raw and transformed forms.
    pub payload: PayloadView,
    /// Where the marker was planted.
    pub insertion: Context,
    /// The transaction the plant request/response was recorded as.
    pub txn: TransactionId,
    /// When the marker went out (the test clock's plant time).
    pub planted_at: SystemTime,
}

/// A later recorded transaction the tracer inspects for a surfacing marker.
#[derive(Debug)]
pub struct Surfacing<'a> {
    /// The transaction's store row.
    pub txn: TransactionId,
    /// Which surface recorded it.
    pub source: ToolSource,
    /// Request or response side the marker surfaced on.
    pub side: Side,
    /// The raw request bytes.
    pub request: &'a [u8],
    /// The raw response bytes.
    pub response: &'a [u8],
    /// When the transaction was recorded (the test clock's "later").
    pub at: SystemTime,
    /// Whether the transaction's target is in the project scope: only
    /// in-scope rows are judged.
    pub in_scope: bool,
}

/// A persisted plant: plants live in the task-book entry, so the watch is
/// rebuilt losslessly when the project reopens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedPlant {
    /// The scan-owned canary token.
    pub canary: String,
    /// The planted payload, raw form.
    pub raw: Vec<u8>,
    /// The planted payload, transformed form.
    pub transformed: Vec<u8>,
    /// The plant transaction id.
    pub txn: i64,
    /// Plant time, Unix milliseconds.
    pub planted_unix_ms: u64,
}

impl PersistedPlant {
    /// True when the plant is small enough to keep in the task book (a
    /// planted payload over [`MAX_PLANT_BYTES`] is not persisted) and its
    /// token reads as one.
    pub fn fits(&self) -> bool {
        self.raw.len() <= MAX_PLANT_BYTES
            && self.transformed.len() <= MAX_PLANT_BYTES
            && CanaryId::parse(&self.canary).is_ok()
    }
}

/// A `late.rs`-style watch over one scan's planted markers, listening for the
/// project's lifetime.
#[derive(Debug)]
pub struct StoredInputTracer {
    scan_id: ScanId,
    check_id: String,
    name: String,
    severity: Severity,
    tags: Vec<String>,
    info: Arc<CheckInfo>,
    origin_ref: String,
    /// The check's `reflect` members only (they grade a surfacing).
    detect: MatcherExpr,
    canary: CanaryId,
    plants: Vec<TracerPlant>,
    /// A response stand-in for the matcher context's baseline (`reflect`
    /// skips a form the baseline already holds; this one holds none).
    placeholder: HttpMessage,
}

/// A surfacing a [`TracerBook`] judged: the late issue, the scan it belongs
/// to and how long after the plant the marker surfaced.
#[derive(Debug, Clone)]
pub struct Traced {
    /// The scan that planted the marker.
    pub scan: ScanId,
    /// The late issue (both transactions as evidence).
    pub issue: Issue,
    /// How long after the plant the surfacing was recorded.
    pub late_by: Duration,
}

impl StoredInputTracer {
    /// Builds a watch for `check`'s run, or `None` when the check has no
    /// `reflect` member (nothing can judge a surfacing).
    pub fn from_check(
        check: &Check,
        scan_id: ScanId,
        canary: CanaryId,
        plant: TracerPlant,
    ) -> Option<Self> {
        let reflects: Vec<_> = check
            .detect()
            .of
            .iter()
            .filter(|m| m.matcher.meta().kind == MatcherKind::Reflect && !m.negate)
            .cloned()
            .collect();
        if reflects.is_empty() {
            return None;
        }
        let step = check
            .steps()
            .get(check.detect_on_index())
            .map(|s| s.id.clone())
            .unwrap_or_default();
        Some(Self {
            origin_ref: format!("scan:{}/check:{}/step:{step}", scan_id.as_str(), check.id()),
            scan_id,
            check_id: check.id().to_owned(),
            name: check.name().to_owned(),
            severity: check.severity(),
            tags: check.tags().to_vec(),
            info: check.info_arc(),
            detect: MatcherExpr::new(Mode::Any, reflects),
            canary,
            plants: vec![plant],
            placeholder: HttpMessage::new(
                MessageKind::Response,
                Bytes::from_static(b"HTTP/1.1 204 No Content\r\n\r\n"),
            ),
        })
    }

    /// Rebuilds a watch from persisted plants on project open.
    pub fn rebuilt(
        check: &Check,
        scan_id: ScanId,
        insertion: &Context,
        plants: Vec<PersistedPlant>,
    ) -> Option<Self> {
        let mut it = plants.into_iter();
        let first = it.next()?;
        let canary = CanaryId::parse(&first.canary).ok()?;
        let plant = persisted_to_plant(&first, &canary, insertion);
        let mut watch = Self::from_check(check, scan_id, canary, plant)?;
        for p in it {
            if let Ok(c) = CanaryId::parse(&p.canary) {
                watch.add_plant(persisted_to_plant(&p, &c, insertion));
            }
        }
        Some(watch)
    }

    /// Adds another planted marker (a scan plants one per probe; at most
    /// [`MAX_PLANTS`] are kept).
    pub fn add_plant(&mut self, plant: TracerPlant) {
        if self.plants.len() < MAX_PLANTS {
            self.plants.push(plant);
        }
    }

    /// The scan-owned canaries of the watch's plants, for the
    /// [`CanaryEngine`] (raw form only, never saved or shown in the tab).
    pub fn canaries(&self) -> Vec<Canary> {
        self.plants
            .iter()
            .map(|p| Canary::scan_owned(p.canary.clone(), self.scan_id.clone()))
            .collect()
    }

    /// The owning scan.
    pub fn scan_id(&self) -> &ScanId {
        &self.scan_id
    }

    /// The check that planted.
    pub fn check_id(&self) -> &str {
        &self.check_id
    }

    /// The check's display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The check's severity (a raw surfacing grades at this; a safe twin,
    /// where only the token and not its verdict-bearing context came through,
    /// grades at info).
    pub fn severity(&self) -> Severity {
        self.severity
    }

    /// The detect expression (its `reflect` member judges a surfacing).
    pub fn detect(&self) -> &MatcherExpr {
        &self.detect
    }

    /// The scan-owned canary token.
    pub fn canary(&self) -> &CanaryId {
        &self.canary
    }

    /// The planted markers.
    pub fn plants(&self) -> &[TracerPlant] {
        &self.plants
    }

    /// The plants as persisted rows (round-tripped through the task book on
    /// project reload).
    pub fn persisted(&self) -> Vec<PersistedPlant> {
        self.plants
            .iter()
            .map(|p| PersistedPlant {
                canary: p.canary.to_string(),
                raw: p.payload.raw.clone(),
                transformed: p.payload.transformed.clone(),
                txn: p.txn.0,
                planted_unix_ms: p
                    .planted_at
                    .duration_since(UNIX_EPOCH)
                    .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
                    .unwrap_or(0),
            })
            .collect()
    }

    /// Judges a later recorded transaction: an [`Issue`] marked late when a
    /// planted marker surfaces raw in an in-scope response (graded down to the
    /// check's info level when only the token, not its verdict-bearing
    /// context, came through), `None` otherwise (an echo in the plant's own
    /// response, a surfacing only in a later request, an out-of-scope row, or
    /// no marker at all).
    pub fn judge(&self, surfacing: &Surfacing<'_>) -> Option<Issue> {
        self.judge_late(surfacing).map(|(issue, _)| issue)
    }

    /// [`Self::judge`], with how long after the plant the marker surfaced.
    pub fn judge_late(&self, surfacing: &Surfacing<'_>) -> Option<(Issue, Duration)> {
        // A stored finding is about output, and only in-scope rows are read.
        if !surfacing.in_scope || surfacing.side != Side::Response {
            return None;
        }
        let mut response: Option<HttpMessage> = None;
        let mut lead: Option<(&TracerPlant, std::ops::Range<u32>)> = None;
        for plant in &self.plants {
            // The plant's own response echoing the marker is an in-band
            // reflection, not a stored one.
            if plant.txn == surfacing.txn {
                continue;
            }
            let token = plant.canary.as_bytes();
            let Some(at) = memchr::memmem::find(surfacing.response, token) else {
                continue;
            };
            // Parsed once, and only for a response that holds a token.
            let msg = response.get_or_insert_with(|| {
                HttpMessage::new(
                    MessageKind::Response,
                    Bytes::copy_from_slice(surfacing.response),
                )
            });
            let ctx = MatchCtx {
                baseline: Observation::new(&self.placeholder, Timings::default(), plant.txn),
                controls: Vec::new(),
                test: vec![Observation::new(msg, Timings::default(), surfacing.txn)],
                payload: plant.payload.clone(),
                insertion: plant.insertion.clone(),
                callback_token: None,
                oast: Vec::new(),
            };
            let outcome = self.detect.evaluate(&ctx);
            if outcome.matched {
                // The whole planted payload came through: the sink does not
                // encode. Graded as the check says.
                return Some(self.issue(
                    plant,
                    surfacing,
                    self.severity,
                    outcome.confidence,
                    &outcome.evidence,
                ));
            }
            if lead.is_none() {
                let start = u32::try_from(at).unwrap_or(u32::MAX);
                let end = u32::try_from(at.saturating_add(token.len())).unwrap_or(u32::MAX);
                lead = Some((plant, start..end));
            }
        }
        // Only the token came through (its context was encoded or cut): the
        // value is stored and shown, the output is encoded. Info only.
        let (plant, range) = lead?;
        let mut evidence = HitRecord::empty(MatcherId::new(TRACER_MATCHER_ID), ENCODED_CONFIDENCE);
        evidence.add_span(EvidenceSpan::response(surfacing.txn, range));
        Some(self.issue(
            plant,
            surfacing,
            Severity::Info,
            ENCODED_CONFIDENCE,
            &evidence,
        ))
    }

    /// The late issue of `plant` surfacing in `surfacing`: the plant first,
    /// then the surfacing, as evidence.
    fn issue(
        &self,
        plant: &TracerPlant,
        surfacing: &Surfacing<'_>,
        severity: Severity,
        confidence: f64,
        evidence: &HitRecord,
    ) -> (Issue, Duration) {
        let mut hit = HitRecord::empty(MatcherId::new(TRACER_MATCHER_ID), confidence);
        hit.touch_txn(plant.txn);
        hit.absorb(evidence);
        hit.touch_txn(surfacing.txn);
        let late_by = surfacing
            .at
            .duration_since(plant.planted_at)
            .unwrap_or_default();
        let issue = Issue {
            check_id: self.check_id.clone(),
            name: self.name.clone(),
            severity,
            tags: self.tags.clone(),
            confidence: hit.confidence,
            insertion: plant.insertion.clone(),
            payload: plant.payload.clone(),
            hit,
            origin_ref: self.origin_ref.clone(),
            info: self.info.clone(),
            oast: Vec::new(),
        };
        (issue, late_by)
    }
}

/// The stored-input watches of one project (one per scan that planted).
/// Cheap to share behind an `Arc`; every method locks internally and none
/// holds the lock across a matcher run on another thread's behalf for long
/// (a judge is one linear pass over one response).
#[derive(Debug, Default)]
pub struct TracerBook {
    watches: Mutex<Vec<StoredInputTracer>>,
}

impl TracerBook {
    /// An empty book.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<StoredInputTracer>> {
        self.watches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Registers `watch` (replacing an earlier watch of the same scan) and
    /// puts its scan-owned canaries into `canaries` (one automaton rebuild).
    pub fn register(&self, watch: StoredInputTracer, canaries: &CanaryEngine) {
        let owned = watch.canaries();
        {
            let mut watches = self.lock();
            watches.retain(|w| w.scan_id != watch.scan_id);
            watches.push(watch);
        }
        canaries.add_canaries(owned);
    }

    /// Drops the watch of `scan` (its task was deleted) and its canaries.
    /// `false` when the scan left no watch.
    pub fn remove(&self, scan: &ScanId, canaries: &CanaryEngine) -> bool {
        let gone: Vec<StoredInputTracer> = {
            let mut watches = self.lock();
            let (gone, kept) = std::mem::take(&mut *watches)
                .into_iter()
                .partition(|w| &w.scan_id == scan);
            *watches = kept;
            gone
        };
        // One batch: a watch holds up to 64 plants and this may run on the
        // insert path, so the automaton is rebuilt once, not per plant.
        let ids: Vec<CanaryId> = gone
            .iter()
            .flat_map(|w| &w.plants)
            .map(|p| p.canary.clone())
            .collect();
        canaries.remove_canaries(&ids);
        !gone.is_empty()
    }

    /// The plants of `scan`'s watch as the task book keeps them (empty when
    /// the scan left no watch).
    pub fn plants_of(&self, scan: &ScanId) -> Vec<PersistedPlant> {
        self.lock()
            .iter()
            .find(|w| &w.scan_id == scan)
            .map(StoredInputTracer::persisted)
            .unwrap_or_default()
    }

    /// The scans that are watched, oldest watch first (so the caller can
    /// drop the watch of a task that is gone).
    pub fn scans(&self) -> Vec<ScanId> {
        self.lock().iter().map(|w| w.scan_id.clone()).collect()
    }

    /// How many scans are watched.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// True when no scan is watched.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Judges `surfacing` against every watch: at most one issue per scan.
    pub fn judge(&self, surfacing: &Surfacing<'_>) -> Vec<Traced> {
        self.lock()
            .iter()
            .filter_map(|w| {
                let (issue, late_by) = w.judge_late(surfacing)?;
                Some(Traced {
                    scan: w.scan_id.clone(),
                    issue,
                    late_by,
                })
            })
            .collect()
    }

    /// The insert-time path: judges history row `id` when `canaries` (which
    /// must have seen the row already) found a scan-owned token in its
    /// **response**. The row is read only when `scope` holds its request
    /// (strictly: nothing is in scope without an include rule). A row with
    /// no token costs one index lookup.
    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        &self,
        canaries: &CanaryEngine,
        scope: &Scope,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        at: SystemTime,
        request: &[u8],
        response: Option<&[u8]>,
    ) -> Vec<Traced> {
        let Some(response) = response else {
            return Vec::new();
        };
        let txn = TransactionId::from(id);
        if !canaries.scan_owned_response_hit(txn) {
            return Vec::new();
        }
        // The request head names the path the scope reads; the body is not
        // needed (and may be large).
        let head_end = memchr::memmem::find(request, b"\r\n\r\n").map_or(request.len(), |i| i + 4);
        let head = request.get(..head_end).unwrap_or(request);
        let msg = HttpMessage::new(MessageKind::Request, Bytes::copy_from_slice(head));
        let in_scope = scope.request_in_scope(target, &msg);
        self.judge(&Surfacing {
            txn,
            source: source.clone(),
            side: Side::Response,
            request,
            response,
            at,
            in_scope,
        })
    }

    /// Rebuilds the watches of `tasks` (the project's task book, on open)
    /// from their persisted plants and puts the scan-owned canaries back
    /// into `canaries` in one batch, oldest task first. A task whose check
    /// was not kept, or has no `reflect` member any more, leaves no watch.
    /// Returns how many watches were rebuilt.
    pub fn rebuild<'a>(
        &self,
        tasks: impl IntoIterator<Item = &'a ScanTask>,
        canaries: &CanaryEngine,
    ) -> usize {
        let mut tasks: Vec<&ScanTask> =
            tasks.into_iter().filter(|t| !t.plants.is_empty()).collect();
        tasks.sort_by_key(|t| t.created_ms);
        let mut rebuilt = Vec::new();
        for task in tasks {
            let Some(check) = task.spec.check.as_ref() else {
                continue;
            };
            if let Some(watch) = StoredInputTracer::rebuilt(
                check,
                task.id.clone(),
                &task.spec.point.context,
                task.plants.clone(),
            ) {
                rebuilt.push(watch);
            }
        }
        let owned: Vec<Canary> = rebuilt
            .iter()
            .flat_map(StoredInputTracer::canaries)
            .collect();
        let count = rebuilt.len();
        {
            let mut watches = self.lock();
            for watch in rebuilt {
                watches.retain(|w| w.scan_id != watch.scan_id);
                watches.push(watch);
            }
        }
        if !owned.is_empty() {
            canaries.add_canaries(owned);
        }
        count
    }
}

fn persisted_to_plant(p: &PersistedPlant, canary: &CanaryId, insertion: &Context) -> TracerPlant {
    TracerPlant {
        canary: canary.clone(),
        payload: PayloadView::transformed(p.raw.clone(), p.transformed.clone()),
        insertion: insertion.clone(),
        txn: TransactionId(p.txn),
        planted_at: UNIX_EPOCH + Duration::from_millis(p.planted_unix_ms),
    }
}
