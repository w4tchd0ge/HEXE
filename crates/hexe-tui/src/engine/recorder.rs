//! The engine's live-recorder factory (L11b).
//!
//! The job manager owns a live ffuf run's lifecycle, so it starts the
//! private recorder and tears it down when the job ends. It cannot reach
//! the CA, history or the live scope on its own, so the engine installs
//! this factory ([`hexe_core::jobs::JobManager::set_recorder_factory`]):
//! it holds those, loads the CA once, and builds a
//! [`hexe_core::recorder::Recorder`] confined to the job's origin.

use std::sync::Arc;

use hexe_core::cert::CertAuthority;
use hexe_core::history::HistoryStore;
use hexe_core::jobs::{BoxFuture, JobId, JobRecorder, LiveRecorder, RecorderFactory};
use hexe_core::recorder::{Recorder, RecorderOrigin};
use hexe_core::scope::SharedScope;
use hexe_core::tools::TargetPolicy;
use tokio::sync::Mutex;

use super::DataPaths;

/// Starts a private recorder for a live ffuf run.
pub struct EngineRecorderFactory {
    paths: Option<DataPaths>,
    history: Option<HistoryStore>,
    scope: SharedScope,
    /// The recorder forwards the hits as every client does.
    upstream: hexe_core::net::Upstream,
    /// The CA, loaded on the first live run and cached.
    ca: Arc<Mutex<Option<Arc<CertAuthority>>>>,
}

impl EngineRecorderFactory {
    /// A factory that records into `history`, scope-checked against
    /// `scope`, decrypting with the CA under `paths`.
    pub fn new(
        paths: Option<DataPaths>,
        history: Option<HistoryStore>,
        scope: SharedScope,
        upstream: hexe_core::net::Upstream,
    ) -> Self {
        Self {
            paths,
            history,
            scope,
            upstream,
            ca: Arc::new(Mutex::new(None)),
        }
    }
}

impl RecorderFactory for EngineRecorderFactory {
    fn start(
        &self,
        recorder: &JobRecorder,
        job: JobId,
    ) -> BoxFuture<'static, Result<Box<dyn LiveRecorder>, String>> {
        let paths = self.paths.clone();
        let history = self.history.clone();
        let scope = self.scope.clone();
        let upstream = self.upstream.clone();
        let ca_slot = Arc::clone(&self.ca);
        let origin = RecorderOrigin::new(recorder.scheme, recorder.host.clone(), recorder.port);
        let job_id = job.0;
        Box::pin(async move {
            let Some(history) = history else {
                return Err("history is unavailable · cannot record ffuf hits".to_owned());
            };
            // Load the CA once; live recording needs it to see the hits.
            let ca = {
                let mut slot = ca_slot.lock().await;
                match slot.as_ref() {
                    Some(ca) => Arc::clone(ca),
                    None => {
                        let ca = super::load_ca(paths.as_ref()).await?;
                        *slot = Some(Arc::clone(&ca));
                        ca
                    }
                }
            };
            let policy: Arc<dyn TargetPolicy> = Arc::new(scope);
            let rec = Recorder::start(ca, history, policy, origin, job_id, upstream)
                .await
                .map_err(|e| format!("could not start the ffuf recorder: {e}"))?;
            Ok(Box::new(rec) as Box<dyn LiveRecorder>)
        })
    }
}
