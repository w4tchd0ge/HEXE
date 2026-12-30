//! What the Target tool needs from the engine, as a trait so state tests
//! can answer with a fake ([`EngineHandle`] is the real one).

use std::sync::Arc;

use hexe_core::actions::{ApprovedAction, PreparedAction, RunOptions};
use hexe_core::assets::{Host, Service, ServiceId};
use hexe_core::creds::{CredentialDraft, CredentialId, Secret};
use hexe_core::jobs::JobRequest;
use hexe_core::scope::Scope;
use hexe_core::sitemap::{ScopeView, SiteMap};
use hexe_core::surface::SurfaceExtras;

use super::surface::{Built, SurfaceJob};

use crate::engine::actions::SavedArgs;
use crate::engine::{EngineHandle, RequestId};
use crate::tools::proxy::HistoryApi;

/// Scope, site map and asset operations, on top of the history ones the
/// Contents table uses. Query-like calls return at once with a
/// [`RequestId`]; the answer arrives as an engine notice carrying it
/// (`Sitemap`, `ScopeImported`, `ScopeExported`, `Assets`).
pub trait TargetApi: HistoryApi {
    /// The scope now, as the app reads it (empty means everything).
    fn scope_view(&self) -> ScopeView;
    /// Replaces the scope (applies at once, saved in the background, every
    /// tool is told with `ScopeChanged`).
    fn set_scope(&self, scope: Scope);
    /// Builds the site map from the history.
    fn rebuild(&self) -> RequestId;
    /// Recomputes a copy of `map`'s scope marks.
    fn rescope(&self, map: Arc<SiteMap>) -> RequestId;
    /// Reads the Map's surface extras (U8: discovered endpoints, finding
    /// owners; `Surface` notice).
    fn surface_extras(&self) -> RequestId;
    /// Builds the Map's rows off the UI thread (U8, QA-2201; a
    /// `SurfaceRows` notice). `Err` hands the job back to run inline (no
    /// engine: tests).
    fn surface_rows(&self, job: Box<SurfaceJob>) -> Result<RequestId, Box<SurfaceJob>> {
        Err(job)
    }
    /// Drops a replaced Map picture off the UI thread (here without an
    /// engine).
    fn retire(&self, old: Arc<Built>) {
        drop(old);
    }
    /// Puts the Map's discovered endpoints into a copy of `map` off the UI
    /// thread (a `Sitemap` notice); `None` without an engine.
    fn discover(&self, map: Arc<SiteMap>, found: Arc<SurfaceExtras>) -> Option<RequestId> {
        let _ = (map, found);
        None
    }
    /// Puts `rows` into a copy of `map` off the UI thread (QA-2255: rows
    /// that waited too long for a map someone holds; a `Sitemap` notice);
    /// `None` without an engine (the copy is made inline then).
    fn replay_into(
        &self,
        map: Arc<SiteMap>,
        rows: Vec<hexe_core::history::HistorySummary>,
        view: hexe_core::sitemap::ScopeView,
    ) -> Option<RequestId> {
        let _ = (map, rows, view);
        None
    }
    /// Asks the world read API for an entity's card (U9, EG5; an `Entity`
    /// notice with `EntityReply::Card`); a newer card request aborts the
    /// one in flight. `None` without an engine (tests).
    fn graph_entity_card(&self, entity: hexe_core::graph::view::EntityRef) -> Option<RequestId> {
        let _ = entity;
        None
    }
    /// A canary's label by its id, from the Canary tab's snapshot (a cheap
    /// synchronous read; the world keeps only the id). `None` when unknown.
    fn canary_label(&self, id: &str) -> Option<String> {
        let _ = id;
        None
    }
    /// MAP-SRC: a call on the remote tree ([`crate::engine::rtree`]):
    /// reads answer from the store, `Prepare` checks one browse run and
    /// sends nothing, `Submit` queues a prepared one. `None` without an
    /// engine.
    fn rtree(&self, call: super::shares::Call) -> Option<RequestId> {
        let _ = call;
        None
    }
    /// MAP-SRC: the Map shows `host` now (`None`: it was left): browse
    /// grants for other hosts are dropped.
    fn rtree_leave(&self, host: Option<hexe_core::assets::HostId>) {
        let _ = host;
    }
    /// MAP-SRC: the stored credentials a share can be browsed with
    /// (passwords and NTLM hashes that have a secret).
    fn browse_accounts(&self) -> Vec<hexe_core::creds::CredentialRef> {
        Vec::new()
    }
    /// MAP-SRC2: the logins the source of `kind` roots takes. The view
    /// builds its account picker from this and knows no protocol.
    fn browse_logins(
        &self,
        kind: hexe_core::rtree::RootKind,
    ) -> Option<hexe_core::rtree::source::Logins> {
        hexe_core::rtree::source::SourceRegistry::default().logins(kind)
    }
    /// Reads rules to import from `path`.
    fn import(&self, path: String) -> RequestId;
    /// Writes `scope` to a new file at `path`.
    fn export(&self, path: String, scope: Scope) -> RequestId;
    /// Where the scope is saved, for display.
    fn scope_path(&self) -> Option<String>;
    /// Imports what `path` names (`~` expanded) into the project's assets
    /// (S2; L8: nmap XML, grepable or ffuf JSON, a glob or an `-oA` set).
    /// `add` is `None` to ask about ffuf origins that match no service
    /// first, else the origins to add as services.
    fn assets_import(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId;
    /// [`Self::assets_import`], but an ffuf report imported before is
    /// imported again under its own Imports row (L8 UX review 4).
    fn assets_import_again(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId;
    /// Completes a typed path (Tab in `Import scan…`, L8), off the UI
    /// thread.
    fn assets_complete(&self, typed: String) -> RequestId;
    /// Every scanned host.
    fn assets_hosts(&self) -> RequestId;
    /// Reads the API description in the file at `path` (OPENAPI).
    fn assets_read_api(&self, path: String) -> RequestId;
    /// Reads the API description in the response of history row `id`.
    fn assets_read_api_response(&self, id: hexe_core::history::HistoryId) -> RequestId;
    /// Files an API description's operations.
    fn assets_import_api(&self, ask: hexe_core::assets::ApiImport) -> RequestId;
    /// Every service of every host.
    fn assets_services(&self) -> RequestId;
    /// The import history, oldest first.
    fn assets_imports(&self) -> RequestId;
    /// What each import reported for `service`.
    fn assets_observations(&self, service: ServiceId) -> RequestId;
    /// The URLs, TLS and SMB results jobs filed under `service` (S5, S7).
    fn assets_results(&self, service: ServiceId) -> RequestId;
    /// Removes `targets` from the Map (playtest J1, J2; an `Assets`
    /// notice with `Removed`). Captured traffic stays in history.
    fn assets_remove(&self, targets: Vec<hexe_core::assets::RemoveTarget>) -> RequestId;
    /// Puts back what the last removal of this session took (`Restored`).
    fn assets_restore(&self) -> RequestId;
    /// The stored removals, newest first (`Removals`).
    fn assets_removals(&self) -> RequestId;
    /// Lifts one stored removal, or all with `None` (`Lifted`).
    fn assets_lift_removals(&self, removed_us: Option<i64>) -> RequestId;
    /// Counts what a "Remove…" rule would take (playtest J2;
    /// `RemoveCount`), off the UI thread.
    fn assets_remove_count(&self, spec: hexe_core::surface::entries::EntrySpec) -> RequestId;
    /// Removes what a "Remove…" rule names (`Removed`).
    fn assets_remove_matching(&self, spec: hexe_core::surface::entries::EntrySpec) -> RequestId;
    /// Requests `service`'s ffuf hits again through hexe into history,
    /// in-scope hosts only, paced (S5; asked first by the UI).
    fn assets_replay(&self, service: ServiceId, only: Option<Vec<i64>>, session: bool)
        -> RequestId;
    /// Stops `service`'s running replay (L7); false if none runs.
    fn assets_stop_replay(&self, service: ServiceId) -> bool;
    /// The `Run ▸` rows of `service` on `host` (S3; `Actions` notice).
    fn actions_for(&self, host: Host, service: Service) -> RequestId;
    /// Prepares action `id` on `service` of `host` (with credential
    /// `cred` when it needs one, S6) and the user's choices for this run
    /// (L3: another wordlist; L5: edited arguments, with what to do with
    /// the project's remembered edit first): the vetted command or why it
    /// is blocked, every check as for the definition's own command.
    /// Nothing is run.
    fn actions_prepare_with(
        &self,
        id: String,
        host: Host,
        service: Service,
        cred: Option<CredentialId>,
        options: RunOptions,
        saved: SavedArgs,
    ) -> RequestId;
    /// Expands `~` in `path` and checks it can be a wordlist (absolute,
    /// an existing regular file), off the UI thread (L3; `Actions` notice
    /// with `WordlistChecked`).
    fn actions_check_wordlist(&self, path: String) -> RequestId;
    /// "Don't ask again for this action in this project".
    fn actions_trust(&self, prepared: &PreparedAction) -> RequestId;
    /// Queues an approved action as a job (S4; `Jobs` notice), after
    /// re-checking its targets against the live scope.
    fn actions_submit(&self, approved: ApprovedAction) -> RequestId;
    /// Whether tool `id` is installed (L9; `Actions` notice with
    /// `Presence`).
    fn actions_presence(&self, id: String) -> RequestId;
    /// The actions that match at least one of `services` (L10; `Actions`
    /// notice with `BatchChoices`).
    fn actions_batch_choices(&self, services: Vec<(Host, Service)>) -> RequestId;
    /// Prepares action `id` on every one of `services` it matches, each
    /// with every check of a single run (L10; `Actions` notice with
    /// `BatchPrepared`). Nothing is run.
    fn actions_prepare_batch(&self, id: String, services: Vec<(Host, Service)>) -> RequestId;
    /// Cancels job `id` (L10 Stop); false if it had already ended.
    fn jobs_cancel(&self, id: hexe_core::jobs::JobId) -> Result<bool, String>;
    /// The stored jobs, newest first (`Jobs` notice with `List`): a
    /// running batch re-reads its jobs after missed notices (QA-471).
    fn jobs_list(&self) -> RequestId;
    /// Queues a confirmed nmap scan (L9; `Jobs` notice), after checking its
    /// targets against the live scope (`JobManager::submit_vetted`).
    fn jobs_submit(&self, request: JobRequest) -> RequestId;
    /// The project's credentials and the keychain's status (S6; `Creds`
    /// notice).
    fn creds_list(&self) -> RequestId;
    /// Adds a credential; the secret goes to the keychain.
    fn creds_add(&self, draft: CredentialDraft, secret: Secret) -> RequestId;
    /// Edits a credential; `secret` (if any) replaces the stored one.
    fn creds_update(
        &self,
        id: CredentialId,
        draft: CredentialDraft,
        secret: Option<Secret>,
    ) -> RequestId;
    /// Deletes a credential and its keychain entry.
    fn creds_delete(&self, id: CredentialId) -> RequestId;
    /// Reads a credential's secret from the keychain and drops it.
    fn creds_test(&self, id: CredentialId) -> RequestId;
}

impl TargetApi for EngineHandle {
    fn scope_view(&self) -> ScopeView {
        EngineHandle::scope_view(self)
    }

    fn set_scope(&self, scope: Scope) {
        EngineHandle::set_scope(self, scope);
    }

    fn rebuild(&self) -> RequestId {
        self.rebuild_sitemap()
    }

    fn rescope(&self, map: Arc<SiteMap>) -> RequestId {
        self.rescope_sitemap(map)
    }

    fn surface_extras(&self) -> RequestId {
        EngineHandle::surface_extras(self)
    }

    fn surface_rows(&self, job: Box<SurfaceJob>) -> Result<RequestId, Box<SurfaceJob>> {
        Ok(EngineHandle::surface_rows(self, job))
    }

    fn retire(&self, old: Arc<Built>) {
        EngineHandle::retire(self, old);
    }

    fn discover(&self, map: Arc<SiteMap>, found: Arc<SurfaceExtras>) -> Option<RequestId> {
        Some(self.discover_sitemap(map, found))
    }

    fn graph_entity_card(&self, entity: hexe_core::graph::view::EntityRef) -> Option<RequestId> {
        self.graph()
            .available()
            .then(|| self.graph().entity_card(entity))
    }

    fn rtree(&self, call: super::shares::Call) -> Option<RequestId> {
        use super::shares::Call;
        let api = EngineHandle::rtree(self);
        Some(match call {
            Call::Roots(service) => api.roots(Some(service)),
            Call::Open(root, path) => api.open(root, path, super::shares::WINDOW),
            Call::Flat(filter) => api.flat(filter, super::shares::FLAT),
            Call::Prepare(ask) => api.prepare(*ask),
            Call::Submit(prepared, confirmed) => api.submit(*prepared, confirmed),
        })
    }

    fn rtree_leave(&self, host: Option<hexe_core::assets::HostId>) {
        EngineHandle::rtree(self).leave(host);
    }

    fn browse_accounts(&self) -> Vec<hexe_core::creds::CredentialRef> {
        EngineHandle::rtree(self).accounts()
    }

    fn browse_logins(
        &self,
        kind: hexe_core::rtree::RootKind,
    ) -> Option<hexe_core::rtree::source::Logins> {
        EngineHandle::rtree(self).logins(kind)
    }

    fn canary_label(&self, id: &str) -> Option<String> {
        let id = hexe_core::canary::CanaryId::parse(id).ok()?;
        self.canary().canary(&id).map(|c| c.label)
    }

    fn replay_into(
        &self,
        map: Arc<SiteMap>,
        rows: Vec<hexe_core::history::HistorySummary>,
        view: hexe_core::sitemap::ScopeView,
    ) -> Option<RequestId> {
        Some(self.replay_into_sitemap(map, rows, view))
    }

    fn import(&self, path: String) -> RequestId {
        self.import_scope(path)
    }

    fn export(&self, path: String, scope: Scope) -> RequestId {
        self.export_scope(path, scope)
    }

    fn scope_path(&self) -> Option<String> {
        EngineHandle::scope_path(self).map(|p| p.display().to_string())
    }

    fn assets_import(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId {
        self.assets().import(path, add)
    }

    fn assets_import_again(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId {
        self.assets().import_again(path, add)
    }

    fn assets_complete(&self, typed: String) -> RequestId {
        self.assets().complete(typed)
    }

    fn assets_read_api(&self, path: String) -> RequestId {
        self.assets().read_api(path)
    }

    fn assets_read_api_response(&self, id: hexe_core::history::HistoryId) -> RequestId {
        self.assets().read_api_response(id)
    }

    fn assets_import_api(&self, ask: hexe_core::assets::ApiImport) -> RequestId {
        self.assets().import_api(ask)
    }

    fn assets_hosts(&self) -> RequestId {
        self.assets().hosts()
    }

    fn assets_services(&self) -> RequestId {
        self.assets().services(None)
    }

    fn assets_imports(&self) -> RequestId {
        self.assets().imports()
    }

    fn assets_observations(&self, service: ServiceId) -> RequestId {
        self.assets().observations(service)
    }

    fn assets_results(&self, service: ServiceId) -> RequestId {
        self.assets().results(service)
    }

    fn assets_replay(
        &self,
        service: ServiceId,
        only: Option<Vec<i64>>,
        session: bool,
    ) -> RequestId {
        self.assets().replay(service, only, session)
    }

    fn assets_remove(&self, targets: Vec<hexe_core::assets::RemoveTarget>) -> RequestId {
        self.assets().remove(targets)
    }

    fn assets_restore(&self) -> RequestId {
        self.assets().restore_removed()
    }

    fn assets_removals(&self) -> RequestId {
        self.assets().removals()
    }

    fn assets_lift_removals(&self, removed_us: Option<i64>) -> RequestId {
        self.assets().lift_removals(removed_us)
    }

    fn assets_remove_count(&self, spec: hexe_core::surface::entries::EntrySpec) -> RequestId {
        self.assets().remove_count(spec)
    }

    fn assets_remove_matching(&self, spec: hexe_core::surface::entries::EntrySpec) -> RequestId {
        self.assets().remove_matching(spec)
    }

    fn assets_stop_replay(&self, service: ServiceId) -> bool {
        self.stop_replay(service)
    }

    fn actions_for(&self, host: Host, service: Service) -> RequestId {
        self.actions().actions_for(host, service)
    }

    fn actions_prepare_with(
        &self,
        id: String,
        host: Host,
        service: Service,
        cred: Option<CredentialId>,
        options: RunOptions,
        saved: SavedArgs,
    ) -> RequestId {
        self.actions()
            .prepare_with(id, host, service, cred, options, saved)
    }

    fn actions_check_wordlist(&self, path: String) -> RequestId {
        self.actions().check_wordlist(path)
    }

    fn actions_trust(&self, prepared: &PreparedAction) -> RequestId {
        self.actions().trust(prepared)
    }

    fn actions_submit(&self, approved: ApprovedAction) -> RequestId {
        self.actions().submit(approved)
    }

    fn actions_presence(&self, id: String) -> RequestId {
        self.actions().presence(id)
    }

    fn jobs_submit(&self, request: JobRequest) -> RequestId {
        self.jobs().submit(request)
    }

    fn actions_batch_choices(&self, services: Vec<(Host, Service)>) -> RequestId {
        self.actions().batch_choices(services)
    }

    fn actions_prepare_batch(&self, id: String, services: Vec<(Host, Service)>) -> RequestId {
        self.actions().prepare_batch(id, services)
    }

    fn jobs_cancel(&self, id: hexe_core::jobs::JobId) -> Result<bool, String> {
        self.jobs().cancel(id)
    }

    fn jobs_list(&self) -> RequestId {
        self.jobs().list()
    }

    fn creds_list(&self) -> RequestId {
        self.creds().list()
    }

    fn creds_add(&self, draft: CredentialDraft, secret: Secret) -> RequestId {
        self.creds().add(draft, secret)
    }

    fn creds_update(
        &self,
        id: CredentialId,
        draft: CredentialDraft,
        secret: Option<Secret>,
    ) -> RequestId {
        self.creds().update(id, draft, secret)
    }

    fn creds_delete(&self, id: CredentialId) -> RequestId {
        self.creds().delete(id)
    }

    fn creds_test(&self, id: CredentialId) -> RequestId {
        self.creds().test_unlock(id)
    }
}
