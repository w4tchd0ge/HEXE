//! Assets (S1): the engine side of [`EngineHandle::assets`].
//!
//! The project's [`AssetStore`] is opened when the engine starts, on the one
//! engagement DB (`<project>/history.sqlite`) the assets tables share with
//! traffic and findings since F5; a pre-F5 standalone `assets.sqlite` is
//! absorbed once and retired. The UI never touches SQLite or reads scan
//! files. Every
//! call on [`AssetsApi`] returns a [`RequestId`] at once and answers later
//! with one [`EngineNotice::Assets`] carrying an [`AssetsReply`] or the
//! error text (worded for a toast). Imports read, hash and parse on the
//! blocking pool, so a 256 MiB file never stalls the UI.

use std::future::Future;
use std::path::Path;

use hexe_core::actions::{plan_replay, replay, ReplayOptions, ReplayReport};
use hexe_core::assets::{
    AssetOptions, AssetStore, AssetsError, AssetsResult, BatchOutcome, Completion, DiscoveredUrl,
    Host, HostId, ImportRecord, Observation, OriginPolicy, Service, ServiceId, SetOutcome,
    SmbRecord, TlsRecord, UnmatchedOrigin, UrlTally,
};

use super::notice::{EngineNotice, NoticeTx, RequestId};
use super::{scope_file, DataPaths, EngineHandle};

/// What an assets request produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetsReply {
    /// [`AssetsApi::import`]: what each file came to (merged in, the same
    /// bytes as before, skipped or refused), in import order (L8).
    Imported(Box<BatchOutcome>),
    /// [`AssetsApi::import`] with no decision yet: ffuf hits on these
    /// origins match no service; nothing was imported (L8).
    NeedsOrigins(Vec<UnmatchedOrigin>, usize),
    /// [`AssetsApi::complete`]: what Tab completes `typed` to (L8).
    Completed {
        /// The text that was completed.
        typed: String,
        /// The completion.
        completion: Completion,
    },
    /// [`AssetsApi::hosts`].
    Hosts(Vec<Host>),
    /// [`AssetsApi::services`].
    Services(Vec<Service>),
    /// [`AssetsApi::imports`]: the import history, oldest first.
    Imports(Vec<ImportRecord>),
    /// [`AssetsApi::observations`].
    Observations(Vec<Observation>),
    /// [`AssetsApi::results`]: what jobs filed under a service (S5).
    Results {
        /// The service.
        service: ServiceId,
        /// URLs found on it (ffuf), by URL.
        urls: Vec<DiscoveredUrl>,
        /// sslscan results, newest first.
        tls: Vec<TlsRecord>,
        /// nxc SMB results, newest first (S7).
        smb: Vec<SmbRecord>,
        /// What became of the newest ffuf run's hits (L4, QA-176).
        tally: Option<UrlTally>,
    },
    /// [`AssetsApi::replay`]: the ffuf hits were requested again.
    Replayed {
        /// The service.
        service: ServiceId,
        /// What happened.
        report: ReplayReport,
        /// Skipped by the engine's plan (scope, validation, the cap).
        skipped: usize,
        /// Requests that carried a same-origin session template ("Replay
        /// with session", L7).
        session: usize,
    },
}

/// Request-id access to the asset store ([`EngineHandle::assets`]). Every
/// method returns at once.
#[derive(Debug, Clone, Copy)]
pub struct AssetsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> AssetsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    /// Whether a store is open (none only if even memory failed).
    #[allow(dead_code)] // tests; the Services view learns it from the reply
    pub fn available(&self) -> bool {
        self.handle.inner.assets.is_some()
    }

    fn spawn<F, Fut>(&self, f: F) -> RequestId
    where
        F: FnOnce(AssetStore) -> Fut + Send + 'static,
        Fut: Future<Output = AssetsResult<AssetsReply>> + Send + 'static,
    {
        let request = self.handle.next_request();
        let store = self.handle.inner.assets.clone();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => f(s).await.map_err(|e| e.to_string()),
                None => Err("assets are not available".to_owned()),
            };
            ui.deliver(EngineNotice::Assets { request, result }).await;
        });
        request
    }

    /// Imports what `path` names (`~` expanded; L8): an nmap XML,
    /// grepable or ffuf JSON file, a glob in the file name or an `-oA`
    /// basename. `add` is `None` to ask about ffuf origins that match no
    /// service first ([`AssetsReply::NeedsOrigins`]), else the origins to
    /// add as services (the rest are skipped).
    pub fn import(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId {
        self.import_with(path, add, false)
    }

    /// [`Self::import`], but an ffuf report imported before is imported
    /// again under its own Imports row (L8 UX review 4).
    pub fn import_again(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId {
        self.import_with(path, add, true)
    }

    fn import_with(&self, path: String, add: Option<Vec<(String, u16)>>, again: bool) -> RequestId {
        self.spawn(move |s| async move {
            let path = scope_file::expand_home(&path);
            let policy = match add {
                None => OriginPolicy::Ask,
                Some(add) => OriginPolicy::Decided { add },
            };
            let outcome = if again {
                s.import_spec_again(path, policy).await?
            } else {
                s.import_spec(path, policy).await?
            };
            Ok(match outcome {
                SetOutcome::Ask(a) => AssetsReply::NeedsOrigins(a.origins, a.total),
                SetOutcome::Done(b) => AssetsReply::Imported(Box::new(b)),
            })
        })
    }

    /// Completes the typed path `typed` (`~` kept; L8), off the UI thread
    /// and bounded ([`hexe_core::assets::batch::complete`]).
    pub fn complete(&self, typed: String) -> RequestId {
        let request = self.handle.next_request();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let t = typed.clone();
            let result = tokio::task::spawn_blocking(move || {
                let expanded = scope_file::expand_home(&t);
                hexe_core::assets::batch::complete(&t, &expanded)
            })
            .await
            .map(|completion| AssetsReply::Completed { typed, completion })
            .map_err(|e| e.to_string());
            ui.deliver(EngineNotice::Assets { request, result }).await;
        });
        request
    }

    /// Every host.
    pub fn hosts(&self) -> RequestId {
        self.spawn(|s| async move { Ok(AssetsReply::Hosts(s.hosts().await?)) })
    }

    /// The services of `host` (all when `None`).
    pub fn services(&self, host: Option<HostId>) -> RequestId {
        self.spawn(move |s| async move { Ok(AssetsReply::Services(s.services(host).await?)) })
    }

    /// The import history.
    pub fn imports(&self) -> RequestId {
        self.spawn(|s| async move { Ok(AssetsReply::Imports(s.imports().await?)) })
    }

    /// What each import reported for `service`.
    pub fn observations(&self, service: ServiceId) -> RequestId {
        self.spawn(
            move |s| async move { Ok(AssetsReply::Observations(s.observations(service).await?)) },
        )
    }

    /// The URLs, TLS and SMB results jobs filed under `service` (S5, S7).
    pub fn results(&self, service: ServiceId) -> RequestId {
        self.spawn(move |s| async move {
            Ok(AssetsReply::Results {
                service,
                urls: s.discovered_urls(service).await?,
                tls: s.tls_results(service).await?,
                smb: s.smb_results(service).await?,
                tally: s.url_tally(service).await?,
            })
        })
    }

    /// Requests `service`'s ffuf hits again through the engine's client
    /// into history (`tool:ffuf`), one at a time with
    /// [`ReplayOptions::default`]'s pacing (S5). The URLs are read from the
    /// store, planned against the scope as it is now (only in-scope hosts;
    /// no override) and each one checked again right before it is sent.
    /// The UI asks before calling this. `only` narrows the replay to
    /// those URL ids (L6 "Replay selected…"); `None` replays every one.
    /// With `session` ("Replay with session", L7) each origin's requests
    /// carry the headers of its best same-origin, in-scope history request
    /// ([`hexe_core::recast::template`]); without one they stay bare.
    /// [`EngineHandle::stop_replay`] stops it.
    pub fn replay(&self, service: ServiceId, only: Option<Vec<i64>>, session: bool) -> RequestId {
        let handle = self.handle.clone();
        self.spawn(move |s| async move {
            // A replay resolves names itself (Q7, QA-1700).
            handle
                .refuse_in_example("Replay is")
                .map_err(AssetsError::Worker)?;
            let mut urls = s.discovered_urls(service).await?;
            if let Some(ids) = only {
                // A set: up to 10 000 marked ids against 10 000 URLs.
                let ids: std::collections::HashSet<i64> = ids.into_iter().collect();
                urls.retain(|u| ids.contains(&u.id));
            }
            let Some(client) = handle.inner.client.clone() else {
                return Err(AssetsError::Worker(
                    "the HTTP client is not available".to_owned(),
                ));
            };
            // Names connect to the asset host's scanned addresses, never
            // to whatever they resolve to now (see `replay`).
            let pin = match s
                .services(None)
                .await?
                .into_iter()
                .find(|v| v.id == service)
            {
                Some(v) => s
                    .host(v.host_id)
                    .await?
                    .map(|h| h.addresses)
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            let scope = handle.inner.scope.clone();
            let mut plan = plan_replay(&urls, &scope);
            plan.pin_to(&pin);
            let skipped = plan.skipped.len();
            let mut templated = 0;
            if let (true, Some(history)) = (session, handle.inner.history.as_ref()) {
                templated = apply_sessions(history, &mut plan, &scope).await;
            }
            let cancel = handle.service_replay_token(service);
            let report = replay(
                &client,
                handle.inner.history.as_ref(),
                plan,
                &scope,
                ReplayOptions::default(),
                &cancel,
            )
            .await;
            handle.replay_ended(service);
            tracing::info!(
                service = service.0,
                sent = report.sent,
                failed = report.failed,
                skipped,
                "ffuf hits replayed"
            );
            Ok(AssetsReply::Replayed {
                service,
                report,
                skipped,
                session: templated,
            })
        })
    }
}

/// Rewrites `plan`'s requests, origin by origin, from that origin's best
/// same-origin, in-scope history request (L7); returns how many carry one.
/// A history error leaves the requests bare (logged, never fatal).
async fn apply_sessions(
    history: &hexe_core::history::HistoryStore,
    plan: &mut hexe_core::actions::ReplayPlan,
    scope: &hexe_core::scope::SharedScope,
) -> usize {
    use hexe_core::recast::template::{
        best_candidate, load_rows, TemplateMode, TemplatePick, UrlSpot,
    };
    let mut n = 0;
    for origin in plan.origins() {
        let base = hexe_core::net::Target::new(origin.0, origin.1.clone(), origin.2);
        let Ok(spot) = UrlSpot::for_url(&format!("{base}/"), None) else {
            continue;
        };
        let pick = TemplatePick::Auto(TemplateMode::Session);
        match load_rows(history, &spot, pick).await {
            Ok(rows) => {
                if let Some((_, raw)) = best_candidate(&spot, &rows, scope) {
                    n += plan.apply_template(&origin, raw);
                }
            }
            Err(e) => tracing::warn!(error = %e, "no session template for a replay"),
        }
    }
    n
}

/// Opens the project's assets database, falling back to memory (with a
/// warning) when the file is unusable, and to nothing when even that fails.
pub(super) async fn open_assets(paths: Option<&DataPaths>, ui: &NoticeTx) -> Option<AssetStore> {
    let mut why = "no data directory".to_owned();
    let mut short = "no data directory";
    if let Some(p) = paths {
        let ready = match p.history_db.parent().map(Path::to_path_buf) {
            Some(dir) => tokio::task::spawn_blocking(move || super::create_private_dir_all(&dir))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string())),
            None => Ok(()),
        };
        match ready {
            // F5: assets live in the one engagement DB (the history file), not
            // a separate assets.sqlite. Open there, then fold in a pre-F5
            // standalone assets.sqlite once and retire it.
            Ok(()) => match AssetStore::open(&p.history_db, AssetOptions::default()).await {
                Ok(s) => {
                    super::absorb_legacy_assets(&s, &p.assets_db, ui).await;
                    return Some(s);
                }
                Err(e) => {
                    short = if matches!(e, AssetsError::Locked) {
                        "database locked"
                    } else {
                        "database unavailable"
                    };
                    why = e.to_string();
                }
            },
            Err(e) => {
                short = "database unavailable";
                why = e;
            }
        }
    }
    tracing::warn!(reason = %why, "assets database unavailable; keeping assets in memory");
    ui.deliver(EngineNotice::Warning(format!(
        "Assets in memory only ({short}) · see log"
    )))
    .await;
    match AssetStore::open_in_memory(AssetOptions::default()).await {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::error!(error = %e, "in-memory assets failed; assets are off");
            None
        }
    }
}
