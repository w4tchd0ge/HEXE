//! The scanner's out-of-band hook (checklist H4, roadmap M8).
//!
//! A check opts in by planting an Oracle payload in its payloads with the
//! check variable grammar (`{{name}}`, as `{{payload.raw}}` and captures):
//!
//! | variable          | value (domain server)          | literal-IP server       |
//! |-------------------|--------------------------------|-------------------------|
//! | `{{oast.payload}}`| `<label>.<domain>`             | `<ip>/<label>`          |
//! | `{{oast.host}}`   | `<label>.<domain>`             | `<ip>/<label>`          |
//! | `{{oast.url}}`    | `http://<label>.<domain>/`     | `http://<ip>/<label>`   |
//! | `{{oast.id}}`     | `<label>` (the bare DNS label) | `<label>`               |
//!
//! The runner mints **one fresh payload per payload line**, i.e. per
//! check × insertion point × payload, through an [`OastProbe`] (the engine's
//! Oracle poller in the app). Each mint is recorded in the Oracle store with a
//! note naming the scan, check, point and payload number, so the Oracle tab
//! shows where a hit came from. After the payloads the runner waits up to the
//! check's `oast_wait_secs` for interactions, correlates them back by payload
//! id and hands them to the `callback` matcher as
//! [`OastSignal`](crate::matcher::OastSignal)s. No interaction means
//! **inconclusive**, never "safe". Scope and the request budget are untouched:
//! minting sends nothing to the target.

use std::collections::HashMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tokio_util::sync::CancellationToken;

use crate::oast::{
    BoxFuture, Interaction, InteractionFilter, InteractionKind, OastClient, OastError, Payload,
    PayloadId, PayloadOptions, PollerHandle,
};
use crate::send::Vars;

/// Most interactions one run collects (and an issue carries as evidence).
pub const MAX_RUN_INTERACTIONS: usize = 64;
/// Most interactions one issue lists.
pub const MAX_ISSUE_INTERACTIONS: usize = 8;
/// How often a collecting probe over a bare client looks again.
const COLLECT_STEP: Duration = Duration::from_millis(400);
/// How often the poller probe asks for a poll (gentle on shared servers).
const POLLER_STEP: Duration = Duration::from_secs(1);

/// The variables' common prefix.
const PREFIX: &[u8] = b"{{oast.";

/// True when `bytes` plants an Oracle payload (`{{oast.…}}`).
pub fn references_oast(bytes: &[u8]) -> bool {
    bytes.windows(PREFIX.len()).any(|w| w == PREFIX)
}

/// The `oast.*` variables for `payload` (see the module table).
pub fn vars_for(payload: &Payload) -> Vars {
    let label = payload.label();
    let shown = payload.to_string();
    let url = match payload.server() {
        Some(s) if s.is_literal_ip => format!("http://{shown}"),
        Some(_) => format!("http://{shown}/"),
        None => format!("http://{label}/"),
    };
    let mut vars = Vars::new();
    vars.set("oast.payload", shown.clone().into_bytes());
    vars.set("oast.host", shown.into_bytes());
    vars.set("oast.url", url.into_bytes());
    vars.set("oast.id", label.into_bytes());
    vars
}

/// `raw` with every `{{oast.*}}` variable replaced for `payload` (other
/// placeholders are kept verbatim).
pub fn plant(raw: &[u8], payload: &Payload) -> Vec<u8> {
    vars_for(payload).interpolate(raw)
}

/// One interaction as an issue carries it: typed fields only (no
/// server-controlled text), so it is safe to show and to put in a finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OastEvidence {
    /// DNS, HTTP or SMTP.
    pub kind: InteractionKind,
    /// The payload that was hit (validated `a-z0-9`).
    pub payload_id: PayloadId,
    /// Who made the interaction (often the target or its resolver).
    pub client_ip: IpAddr,
    /// Source port.
    pub client_port: u16,
    /// When the server saw it.
    pub at: SystemTime,
    /// The interaction's id (server-assigned; for looking it up in the
    /// Oracle tab, never interpolated into text).
    pub interaction_id: String,
    /// `Some` when the interaction arrived after the run stopped waiting
    /// (a late hit, SC3): how long after the wait ended it was seen (zero
    /// when its timestamp is not later than the end of the wait).
    pub late_by: Option<Duration>,
}

impl OastEvidence {
    /// The evidence of `i`.
    pub fn of(i: &Interaction) -> Self {
        Self {
            kind: i.kind,
            payload_id: i.payload_id.clone(),
            client_ip: i.client_ip,
            client_port: i.client_port,
            at: i.at,
            interaction_id: i.id.as_str().chars().take(128).collect(),
            late_by: None,
        }
    }

    /// The evidence of `i`, an interaction judged after the run's wait that
    /// ended at `waited_until` (a late hit).
    pub fn late(i: &Interaction, waited_until: SystemTime) -> Self {
        let mut e = Self::of(i);
        e.late_by = Some(i.at.duration_since(waited_until).unwrap_or_default());
        e
    }
}

/// Mints Oracle payloads for a run and collects their interactions.
///
/// Implemented by the engine's [`PollerHandle`] (hits arrive through the
/// poller into the Oracle store, which the probe reads) and by
/// [`ClientProbe`] over a bare client (tests, headless runs).
pub trait OastProbe: Send + Sync + fmt::Debug {
    /// Whether payloads can be minted now; the reason when not.
    fn ready(&self) -> Result<(), OastError>;

    /// A fresh payload, recorded with `note` (synchronous, local: no
    /// round trip).
    fn mint(&self, note: String) -> Result<Payload, OastError>;

    /// The interactions recorded for `ids`, waiting up to `window` (less once
    /// every id has been hit, or when `cancel` fires). At most
    /// [`MAX_RUN_INTERACTIONS`].
    fn collect<'a>(
        &'a self,
        ids: &'a [PayloadId],
        window: Duration,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Vec<Interaction>>;
}

/// Waits `step` or until `cancel` fires; `false` when cancelled.
async fn nap(step: Duration, cancel: &CancellationToken) -> bool {
    tokio::select! {
        () = cancel.cancelled() => false,
        () = tokio::time::sleep(step) => true,
    }
}

/// True once every id in `ids` appears in `seen`.
fn all_hit(ids: &[PayloadId], seen: &HashMap<PayloadId, usize>) -> bool {
    ids.iter().all(|id| seen.contains_key(id))
}

impl OastProbe for PollerHandle {
    fn ready(&self) -> Result<(), OastError> {
        if self.has_client() {
            Ok(())
        } else {
            Err(OastError::Unreachable(
                "the oracle client is not registered yet".into(),
            ))
        }
    }

    fn mint(&self, note: String) -> Result<Payload, OastError> {
        self.generate_payload(None, PayloadOptions::default(), Some(note))
    }

    fn collect<'a>(
        &'a self,
        ids: &'a [PayloadId],
        window: Duration,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Vec<Interaction>> {
        Box::pin(async move {
            let deadline = Instant::now() + window;
            let ids: Vec<PayloadId> = ids
                .iter()
                .take(crate::oast::store::MAX_HIT_IDS)
                .cloned()
                .collect();
            let mut seen: HashMap<PayloadId, usize> = HashMap::new();
            let mut grace = false;
            loop {
                self.poll_now();
                if !nap(POLLER_STEP, cancel).await {
                    break;
                }
                match self.store().hits_for(ids.clone()).await {
                    Ok(hits) => {
                        seen.clear();
                        for (id, _) in &hits {
                            *seen.entry(id.clone()).or_default() += 1;
                        }
                    }
                    Err(e) => tracing::debug!(target: "hexe::scan", error = %e, "oast hits"),
                }
                if grace || Instant::now() >= deadline {
                    break;
                }
                // One more round once everything was hit, for the follow-up
                // interactions (an HTTP fetch after its DNS lookup).
                grace = all_hit(&ids, &seen);
            }
            let hits = self.store().hits_for(ids).await.unwrap_or_default();
            let mut out = Vec::new();
            for (_, hit) in hits.into_iter().take(MAX_RUN_INTERACTIONS) {
                if let Ok(Some(stored)) = self.store().get(hit.seq).await {
                    out.push(stored.interaction);
                }
            }
            out
        })
    }
}

/// An [`OastProbe`] over a bare [`OastClient`] (no poller, no store): polls
/// the client directly. Interactions it drains for other payloads are kept
/// for later calls.
pub struct ClientProbe {
    client: Arc<dyn OastClient>,
    kept: Mutex<Vec<Interaction>>,
    notes: Mutex<Vec<(PayloadId, String)>>,
}

impl fmt::Debug for ClientProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientProbe")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl ClientProbe {
    /// A probe over `client`.
    pub fn new(client: Arc<dyn OastClient>) -> Self {
        Self {
            client,
            kept: Mutex::new(Vec::new()),
            notes: Mutex::new(Vec::new()),
        }
    }

    /// The notes payloads were minted with, in order (tests, logs).
    pub fn notes(&self) -> Vec<(PayloadId, String)> {
        self.notes.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl OastProbe for ClientProbe {
    fn ready(&self) -> Result<(), OastError> {
        Ok(())
    }

    fn mint(&self, note: String) -> Result<Payload, OastError> {
        let p = self
            .client
            .generate_payload(None, PayloadOptions::default())?;
        let mut notes = self.notes.lock().unwrap_or_else(|p| p.into_inner());
        if notes.len() < 4096 {
            notes.push((p.id().clone(), note));
        }
        Ok(p)
    }

    fn collect<'a>(
        &'a self,
        ids: &'a [PayloadId],
        window: Duration,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Vec<Interaction>> {
        Box::pin(async move {
            let deadline = Instant::now() + window;
            let filter = InteractionFilter::Or(
                ids.iter()
                    .cloned()
                    .map(InteractionFilter::by_payload_id)
                    .collect(),
            );
            let mut got: Vec<Interaction> = {
                let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
                let (mine, other): (Vec<_>, Vec<_>) =
                    kept.drain(..).partition(|i| filter.matches(i));
                *kept = other;
                mine
            };
            let mut grace = false;
            loop {
                match self.client.interactions(&filter).await {
                    Ok(batch) => got.extend(batch),
                    Err(e) => tracing::debug!(target: "hexe::scan", error = %e, "oast poll"),
                }
                got.truncate(MAX_RUN_INTERACTIONS);
                let seen: HashMap<PayloadId, usize> =
                    got.iter().map(|i| (i.payload_id.clone(), 1)).collect();
                if grace || Instant::now() >= deadline {
                    break;
                }
                grace = all_hit(ids, &seen);
                if !nap(COLLECT_STEP, cancel).await {
                    break;
                }
            }
            got
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::oast::{MemoryBackend, OastBackend as _, ServerLocation};

    #[test]
    fn variables_plant_every_form() {
        let backend = MemoryBackend::new(Some(ServerLocation::new("oast.example")));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let client = rt.block_on(backend.create_client()).unwrap();
        let p = client
            .generate_payload(None, PayloadOptions::default())
            .unwrap();
        let label = p.label();
        let out = plant(
            b"a={{oast.host}}&b={{oast.url}}&c={{oast.id}}&d={{oast.payload}}&e={{oast.nope}}&f={{payload.raw}}",
            &p,
        );
        let text = String::from_utf8(out).unwrap();
        assert_eq!(
            text,
            format!(
                "a={label}.oast.example&b=http://{label}.oast.example/&c={label}&d={label}.oast.example&e={{{{oast.nope}}}}&f={{{{payload.raw}}}}"
            )
        );
        assert!(references_oast(b"x{{oast.host}}"));
        assert!(!references_oast(b"x{{payload.raw}}"));

        let ip = MemoryBackend::new(Some(ServerLocation::new("127.0.0.1")));
        let client = rt.block_on(ip.create_client()).unwrap();
        let p = client
            .generate_payload(None, PayloadOptions::default())
            .unwrap();
        let text = String::from_utf8(plant(b"{{oast.url}}", &p)).unwrap();
        assert_eq!(text, format!("http://127.0.0.1/{}", p.label()));
    }
}
