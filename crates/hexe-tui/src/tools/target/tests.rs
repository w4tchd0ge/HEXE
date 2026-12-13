//! Target tests: tree navigation, filters, scope edits from the tree and
//! the rule list (against a fake engine), the live map, snapshots at
//! 80×24 and 120×40, hostile labels, and the real engine end to end
//! (scope reaching `SharedScope`, the project file, restarts, import and
//! export).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tools::Sources as _;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use hexe_core::history::{
    EntryTimings, Highlight, HistoryCursor, HistoryId, HistoryOutcome, HistoryQuery, HistoryRecord,
    HistorySummary, HistoryTally, MimeKind, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;
use hexe_core::scope::{Protocol, Scope, ScopeRule};
use hexe_core::sitemap::{ScopeMark, ScopeView, SiteMap};

use super::actions::{TargetCmd, TreeToggle};
use super::tree::INLINE_RESCOPE;
use super::*;
use crate::engine::EngineNotice;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::testkit::{assert_screen, App, RealEngine};
use crate::tools::proxy::table::NodeFilter;
use crate::tools::tab::TabId;
use crate::tools::Modal as _;
use crate::tools::{AppRequest, Handled, Lifecycle, ToolCx, ToolId};

// ---- fixtures ---------------------------------------------------------------

fn row(id: i64, scheme: Scheme, host: &str, port: u16, url: &str) -> HistorySummary {
    HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Proxy,
        exchange_id: None,
        started: UNIX_EPOCH + Duration::from_secs(1_793_404_800 + id as u64),
        completed: None,
        timings: EntryTimings {
            total: Some(Duration::from_millis(30)),
            ..EntryTimings::default()
        },
        client_addr: None,
        scheme,
        host: host.to_owned(),
        port,
        method: "GET".to_owned(),
        url: url.to_owned(),
        http_version: Some("HTTP/1.1".to_owned()),
        status: Some(200),
        request_len: 80,
        response_len: Some(512),
        mime: Some(MimeKind::Html),
        media_type: None,
        title: None,
        has_params: url.contains('?'),
        tls: scheme == Scheme::Https,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
    }
}

fn shop(id: i64, url: &str, status: u16, mime: MimeKind) -> HistorySummary {
    let mut r = row(id, Scheme::Https, "shop.test", 443, url);
    r.status = Some(status);
    r.mime = Some(mime);
    r
}

fn fixture() -> Vec<HistorySummary> {
    let mut cdn = row(6, Scheme::Https, "cdn.test", 443, "/lib.js");
    cdn.mime = Some(MimeKind::Script);
    vec![
        shop(1, "/", 200, MimeKind::Html),
        shop(2, "/api/users?id=1&page=2", 200, MimeKind::Json),
        shop(3, "/api/login", 302, MimeKind::Html),
        shop(4, "/static/app.css", 200, MimeKind::Css),
        shop(5, "/missing", 404, MimeKind::Html),
        cdn,
        row(7, Scheme::Http, "shop.test", 8080, "/admin"),
    ]
}

fn everything() -> ScopeView {
    ScopeView::default()
}

fn map_of(rows: &[HistorySummary], view: &ScopeView) -> SiteMap {
    let mut m = SiteMap::new();
    for r in rows {
        m.insert(r, view);
    }
    m
}

fn loaded() -> Target {
    let mut t = Target::default();
    t.tree.set_map(map_of(&fixture(), &everything()));
    t
}

/// The visible rows: indent, `+`/`-` for collapsed/expanded, the label.
fn outline(t: &Target) -> Vec<String> {
    t.tree
        .rows()
        .iter()
        .map(|r| {
            let n = t.tree.map().node(r.id).unwrap();
            let arrow = match (r.has_children, r.expanded) {
                (true, true) => "- ",
                (true, false) => "+ ",
                _ => "  ",
            };
            format!("{}{arrow}{}", "  ".repeat(usize::from(r.depth)), n.label())
        })
        .collect()
}

fn selected_label(t: &Target) -> String {
    let id = t.tree.selected_id().unwrap();
    t.tree.map().node(id).unwrap().label().to_owned()
}

// ---- fake engine ------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Call {
    /// EG5: an entity's card asked of the world read API.
    EntityCard(hexe_core::graph::view::EntityRef),
    Query(HistoryQuery),
    Count(HistoryQuery),
    Load(HistoryId),
    Rebuild,
    Rescope,
    /// QA-2255: rows put into a copy of the map off the UI thread.
    ReplayInto(usize),
    SetScope(Scope),
    Import(String),
    Export(String, Scope),
    AssetsImport(String),
    /// The import again, with the origins to add (L8).
    AssetsImportAdd(String, Vec<(String, u16)>),
    AssetsComplete(String),
    /// "Import again" (L8 UX review 4).
    AssetsImportAgain(String, Option<Vec<(String, u16)>>),
    AssetsHosts,
    AssetsServices,
    AssetsImports,
    AssetsObservations(hexe_core::assets::ServiceId),
    AssetsResults(hexe_core::assets::ServiceId),
    AssetsReplay(hexe_core::assets::ServiceId),
    /// "Replay with session" was ticked (L7).
    AssetsReplaySession(hexe_core::assets::ServiceId),
    AssetsStopReplay(hexe_core::assets::ServiceId),
    AssetsReplaySome(hexe_core::assets::ServiceId, Vec<i64>),
    ActionsFor(hexe_core::assets::ServiceId),
    ActionsPrepare(String),
    ActionsPrepareWith(String, hexe_core::creds::CredentialId),
    ActionsPrepareOpts(String, hexe_core::actions::RunOptions),
    ActionsPrepareSaved(
        String,
        hexe_core::actions::RunOptions,
        crate::engine::actions::SavedArgs,
    ),
    CheckWordlist(String),
    CredsList,
    CredsAdd(hexe_core::creds::CredentialDraft, usize),
    CredsUpdate(
        hexe_core::creds::CredentialId,
        hexe_core::creds::CredentialDraft,
        Option<usize>,
    ),
    CredsDelete(hexe_core::creds::CredentialId),
    CredsTest(hexe_core::creds::CredentialId),
    ActionsTrust(String),
    JobsSubmit(String, String),
    /// L9: a tool's presence was asked.
    Presence(String),
    /// L9: a confirmed scan was queued (action id, command, override).
    ScanSubmit(String, String, bool),
    /// L10: the batch choices for these services.
    BatchChoices(Vec<hexe_core::assets::ServiceId>),
    /// L10: a batch prepared for these services.
    BatchPrepare(String, Vec<hexe_core::assets::ServiceId>),
    /// L10: Stop cancelled this job.
    JobCancel(hexe_core::jobs::JobId),
    /// L10 (QA-471): the job list was asked for.
    JobsList,
    /// U8: the surface extras were asked for.
    SurfaceExtras,
}

#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) next: Cell<u64>,
    calls: RefCell<Vec<Call>>,
    scope: RefCell<Scope>,
    /// U8 (QA-2201): the Map's row builds are queued, as the engine runs
    /// them off the UI thread, instead of run inline.
    pub(crate) queue_surface: Cell<bool>,
    /// The queued builds, oldest first.
    pub(crate) surface_jobs: RefCell<Vec<(RequestId, Box<super::surface::SurfaceJob>)>>,
    /// Pictures handed back to drop (not dropped on the measured thread).
    pub(crate) retired: RefCell<Vec<Arc<super::surface::Built>>>,
    /// The Canary tab's labels by id (EG5 P4: the card reads them).
    pub(crate) canary_labels: RefCell<Vec<(String, String)>>,
}

impl Fake {
    fn id(&self) -> RequestId {
        self.next.set(self.next.get() + 1);
        self.next.get()
    }

    fn push(&self, c: Call) -> RequestId {
        self.calls.borrow_mut().push(c);
        self.id()
    }

    pub(crate) fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    fn last_scope(&self) -> Scope {
        self.scope.borrow().clone()
    }

    pub(crate) fn clear(&self) {
        self.calls.borrow_mut().clear();
    }
}

impl HistoryApi for Fake {
    fn query(&self, q: HistoryQuery, _at: Option<HistoryCursor>) -> RequestId {
        self.push(Call::Query(q))
    }
    fn count(&self, q: HistoryQuery, _at: Option<HistoryCursor>) -> RequestId {
        self.push(Call::Count(q))
    }
    fn load(&self, id: HistoryId) -> RequestId {
        self.push(Call::Load(id))
    }
    fn set_highlight(&self, _id: HistoryId, _h: Option<Highlight>) {}
    fn set_comment(&self, _id: HistoryId, _c: Option<String>) {}
    fn delete(&self, _ids: Vec<HistoryId>) {}
    fn every_row_in_scope(&self) -> bool {
        self.scope_view().is_unconstrained()
    }
}

impl TargetApi for Fake {
    fn scope_view(&self) -> ScopeView {
        ScopeView::new(Arc::new(self.scope.borrow().clone()), true)
    }
    fn set_scope(&self, scope: Scope) {
        *self.scope.borrow_mut() = scope.clone();
        self.calls.borrow_mut().push(Call::SetScope(scope));
    }
    fn rebuild(&self) -> RequestId {
        self.push(Call::Rebuild)
    }
    fn rescope(&self, _map: Arc<SiteMap>) -> RequestId {
        self.push(Call::Rescope)
    }
    fn replay_into(
        &self,
        _map: Arc<SiteMap>,
        rows: Vec<HistorySummary>,
        _view: ScopeView,
    ) -> Option<RequestId> {
        Some(self.push(Call::ReplayInto(rows.len())))
    }
    fn surface_extras(&self) -> RequestId {
        self.push(Call::SurfaceExtras)
    }
    fn graph_entity_card(&self, entity: hexe_core::graph::view::EntityRef) -> Option<RequestId> {
        Some(self.push(Call::EntityCard(entity)))
    }
    fn canary_label(&self, id: &str) -> Option<String> {
        self.canary_labels
            .borrow()
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, v)| v.clone())
    }
    fn surface_rows(
        &self,
        job: Box<super::surface::SurfaceJob>,
    ) -> Result<RequestId, Box<super::surface::SurfaceJob>> {
        if !self.queue_surface.get() {
            return Err(job);
        }
        let id = self.id();
        self.surface_jobs.borrow_mut().push((id, job));
        Ok(id)
    }
    fn retire(&self, old: Arc<super::surface::Built>) {
        self.retired.borrow_mut().push(old);
    }
    fn import(&self, path: String) -> RequestId {
        self.push(Call::Import(path))
    }
    fn export(&self, path: String, scope: Scope) -> RequestId {
        self.push(Call::Export(path, scope))
    }
    fn scope_path(&self) -> Option<String> {
        Some("/data/projects/default/scope.toml".to_owned())
    }
    fn assets_import(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId {
        match add {
            None => self.push(Call::AssetsImport(path)),
            Some(add) => self.push(Call::AssetsImportAdd(path, add)),
        }
    }
    fn assets_import_again(&self, path: String, add: Option<Vec<(String, u16)>>) -> RequestId {
        self.push(Call::AssetsImportAgain(path, add))
    }
    fn assets_complete(&self, typed: String) -> RequestId {
        self.push(Call::AssetsComplete(typed))
    }
    fn assets_hosts(&self) -> RequestId {
        self.push(Call::AssetsHosts)
    }
    fn assets_services(&self) -> RequestId {
        self.push(Call::AssetsServices)
    }
    fn assets_imports(&self) -> RequestId {
        self.push(Call::AssetsImports)
    }
    fn assets_observations(&self, service: hexe_core::assets::ServiceId) -> RequestId {
        self.push(Call::AssetsObservations(service))
    }
    fn assets_results(&self, service: hexe_core::assets::ServiceId) -> RequestId {
        self.push(Call::AssetsResults(service))
    }
    fn assets_replay(
        &self,
        service: hexe_core::assets::ServiceId,
        only: Option<Vec<i64>>,
        session: bool,
    ) -> RequestId {
        match (session, only) {
            (true, _) => self.push(Call::AssetsReplaySession(service)),
            (false, Some(ids)) => self.push(Call::AssetsReplaySome(service, ids)),
            (false, None) => self.push(Call::AssetsReplay(service)),
        }
    }
    fn assets_stop_replay(&self, service: hexe_core::assets::ServiceId) -> bool {
        self.push(Call::AssetsStopReplay(service));
        true
    }
    fn actions_for(
        &self,
        _host: hexe_core::assets::Host,
        service: hexe_core::assets::Service,
    ) -> RequestId {
        self.push(Call::ActionsFor(service.id))
    }
    fn actions_prepare_with(
        &self,
        id: String,
        _host: hexe_core::assets::Host,
        _service: hexe_core::assets::Service,
        cred: Option<hexe_core::creds::CredentialId>,
        options: hexe_core::actions::RunOptions,
        saved: crate::engine::actions::SavedArgs,
    ) -> RequestId {
        if saved != crate::engine::actions::SavedArgs::UseSaved
            && saved != crate::engine::actions::SavedArgs::Keep
        {
            return self.push(Call::ActionsPrepareSaved(id, options, saved));
        }
        if options != hexe_core::actions::RunOptions::default() {
            return self.push(Call::ActionsPrepareOpts(id, options));
        }
        match cred {
            Some(c) => self.push(Call::ActionsPrepareWith(id, c)),
            None => self.push(Call::ActionsPrepare(id)),
        }
    }
    fn actions_check_wordlist(&self, path: String) -> RequestId {
        self.push(Call::CheckWordlist(path))
    }
    // The fake records only the secret's length: tests assert it got
    // through, and no assertion message can print it.
    fn creds_list(&self) -> RequestId {
        self.push(Call::CredsList)
    }
    fn creds_add(
        &self,
        draft: hexe_core::creds::CredentialDraft,
        secret: hexe_core::creds::Secret,
    ) -> RequestId {
        self.push(Call::CredsAdd(draft, secret.len()))
    }
    fn creds_update(
        &self,
        id: hexe_core::creds::CredentialId,
        draft: hexe_core::creds::CredentialDraft,
        secret: Option<hexe_core::creds::Secret>,
    ) -> RequestId {
        self.push(Call::CredsUpdate(id, draft, secret.map(|s| s.len())))
    }
    fn creds_delete(&self, id: hexe_core::creds::CredentialId) -> RequestId {
        self.push(Call::CredsDelete(id))
    }
    fn creds_test(&self, id: hexe_core::creds::CredentialId) -> RequestId {
        self.push(Call::CredsTest(id))
    }
    fn actions_trust(&self, prepared: &hexe_core::actions::PreparedAction) -> RequestId {
        self.push(Call::ActionsTrust(prepared.action_id().to_owned()))
    }
    fn actions_presence(&self, id: String) -> RequestId {
        self.push(Call::Presence(id))
    }
    fn jobs_submit(&self, request: hexe_core::jobs::JobRequest) -> RequestId {
        self.push(Call::ScanSubmit(
            request.meta.action_id.clone(),
            request.display_command(),
            request.meta.scope.overridden.is_some(),
        ))
    }
    fn actions_batch_choices(
        &self,
        services: Vec<(hexe_core::assets::Host, hexe_core::assets::Service)>,
    ) -> RequestId {
        self.push(Call::BatchChoices(
            services.iter().map(|(_, s)| s.id).collect(),
        ))
    }
    fn actions_prepare_batch(
        &self,
        id: String,
        services: Vec<(hexe_core::assets::Host, hexe_core::assets::Service)>,
    ) -> RequestId {
        self.push(Call::BatchPrepare(
            id,
            services.iter().map(|(_, s)| s.id).collect(),
        ))
    }
    fn jobs_cancel(&self, id: hexe_core::jobs::JobId) -> Result<bool, String> {
        self.push(Call::JobCancel(id));
        Ok(true)
    }
    fn jobs_list(&self) -> RequestId {
        self.push(Call::JobsList)
    }
    fn actions_submit(&self, approved: hexe_core::actions::ApprovedAction) -> RequestId {
        let request = approved.job_request();
        self.push(Call::JobsSubmit(
            request.meta.action_id.clone(),
            request.display_command(),
        ))
    }
}

fn cx_at(now: Instant) -> ToolCx {
    ToolCx::at(None, now)
}

/// Runs `a` with the fake; returns what the tool asked the app for.
fn act(t: &mut Target, api: &Fake, a: Action) -> Vec<AppRequest> {
    let mut cx = cx_at(Instant::now());
    let handled = t.handle_with(&a, Some(api), &mut cx);
    assert_ne!(handled, Handled::No, "{a:?} not handled");
    cx.take_requests()
}

/// Title of the first-include confirm (T2).
const START: &str = "Start the target scope?";

/// Runs `c`; a first-include confirm (T2) is answered yes and the requests
/// after it are returned (tests of the confirm itself use [`act`]).
fn cmd(t: &mut Target, api: &Fake, c: TargetCmd) -> Vec<AppRequest> {
    let reqs = act(t, api, Action::Target(c));
    match reqs.as_slice() {
        [AppRequest::Confirm(d)] if d.title == START => {
            let id = d.id;
            let mut cx = cx_at(Instant::now());
            t.on_dialog_with(id, true, Some(api), &mut cx);
            cx.take_requests()
        }
        _ => reqs,
    }
}

fn key(c: char) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(c)))
}

fn type_in(t: &mut Target, api: &Fake, s: &str) {
    for c in s.chars() {
        act(t, api, key(c));
    }
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            // As the app shows it with the default `u`.
            AppRequest::ToastWithKey {
                text, level, verb, ..
            } => Some(crate::toast::with_key(text, *level, Some("u"), verb)),
            AppRequest::ToastFit {
                texts, level, verb, ..
            } => Some(crate::toast::first_fit(texts, *level, Some("u"), verb)),
            // Placeholders unresolved (no keymap here).
            AppRequest::ToastWithKeys(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn notice(t: &mut Target, api: &Fake, n: EngineNotice) -> Vec<AppRequest> {
    let mut cx = cx_at(Instant::now());
    t.on_notice(&n, Some(api), &mut cx);
    cx.take_requests()
}

/// Selects the row whose label is `label`.
fn select(t: &mut Target, label: &str) {
    let i = t
        .tree
        .rows()
        .iter()
        .position(|r| t.tree.map().node(r.id).unwrap().label() == label)
        .unwrap_or_else(|| panic!("{label} not shown: {:?}", outline(t)));
    t.tree.select(i);
}

// ---- tree -------------------------------------------------------------------

#[test]
fn keys_expand_collapse_and_walk_the_tree() {
    let api = Fake::default();
    let mut t = loaded();
    assert_eq!(
        outline(&t),
        [
            "+ https://cdn.test",
            "+ https://shop.test",
            "+ http://shop.test:8080"
        ]
    );
    act(&mut t, &api, Action::ScrollDown);
    act(&mut t, &api, Action::ScrollDown);
    assert_eq!(selected_label(&t), "https://shop.test");
    cmd(&mut t, &api, TargetCmd::Expand);
    assert_eq!(
        outline(&t),
        [
            "+ https://cdn.test",
            "- https://shop.test",
            "  + api",
            "    missing",
            "  + static",
            "+ http://shop.test:8080"
        ]
    );
    // Right again goes to the first child, then opens it.
    cmd(&mut t, &api, TargetCmd::Expand);
    assert_eq!(selected_label(&t), "api");
    cmd(&mut t, &api, TargetCmd::Expand);
    assert!(outline(&t).contains(&"      users".to_owned()));
    // Left collapses, then goes to the parent.
    cmd(&mut t, &api, TargetCmd::Collapse);
    assert!(!outline(&t).contains(&"      users".to_owned()));
    cmd(&mut t, &api, TargetCmd::Collapse);
    assert_eq!(selected_label(&t), "https://shop.test");
    // Enter toggles.
    act(&mut t, &api, Action::Confirm);
    assert_eq!(outline(&t).len(), 3);
    act(&mut t, &api, Action::Confirm);
    assert_eq!(outline(&t).len(), 6);
    // Everything below; then collapse it all (selection to the origin).
    cmd(&mut t, &api, TargetCmd::ExpandAll);
    assert_eq!(outline(&t).len(), 9);
    act(&mut t, &api, Action::ScrollBottom);
    assert_eq!(selected_label(&t), "http://shop.test:8080");
    act(&mut t, &api, Action::ScrollUp);
    assert_eq!(selected_label(&t), "app.css");
    cmd(&mut t, &api, TargetCmd::CollapseAll);
    assert_eq!(outline(&t).len(), 3);
    assert_eq!(selected_label(&t), "https://shop.test");
    act(&mut t, &api, Action::ScrollTop);
    assert_eq!(selected_label(&t), "https://cdn.test");
}

#[test]
fn contents_follow_the_selected_item_and_send_its_rows() {
    let api = Fake::default();
    let mut t = loaded();
    let t0 = Instant::now();
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::Expand);
    select(&mut t, "api");
    t.sync(Some(&api), t0);
    assert_eq!(
        t.contents.node(),
        Some(&NodeFilter {
            scheme: Scheme::Https,
            host: "shop.test".into(),
            port: 443,
            path: Some("/api".into()),
        })
    );
    // Debounced: the query runs on the tick.
    let mut cx = cx_at(t0 + Duration::from_secs(1));
    let now = cx.now();
    t.tree.tick(now);
    t.contents.on_tick(now, Some(&api));
    let _ = cx.take_requests();
    let count = api
        .calls()
        .into_iter()
        .find_map(|c| match c {
            Call::Count(q) => Some(q),
            _ => None,
        })
        .expect("counted");
    assert_eq!(count.host.as_deref(), Some("shop.test"));
    assert_eq!(count.path_prefix.as_deref(), Some("/api"));
    assert_eq!((count.scheme, count.port), (Some(Scheme::Https), Some(443)));
    // Answer the count and the page; select and load the first row.
    let rows = vec![
        shop(2, "/api/users?id=1&page=2", 200, MimeKind::Json),
        shop(3, "/api/login", 302, MimeKind::Html),
    ];
    let tally = HistoryTally {
        matched: 2,
        total: 7,
        last_id: Some(HistoryId(7)),
        position: None,
    };
    let id = api.next.get();
    notice(
        &mut t,
        &api,
        EngineNotice::HistoryCount {
            request: id,
            result: Ok(tally),
        },
    );
    let page = api.next.get();
    assert!(page > id, "a page was asked for");
    notice(
        &mut t,
        &api,
        EngineNotice::HistoryPage {
            request: page,
            result: Ok(rows.clone()),
            tally: Some(tally),
        },
    );
    t.map_panes.set_focus(CONTENTS);
    act(&mut t, &api, Action::ScrollDown);
    let load = api.next.get();
    assert_eq!(api.calls().last(), Some(&Call::Load(HistoryId(2))));
    let rec = HistoryRecord {
        summary: rows[0].clone(),
        request: HttpMessage::request(
            b"GET /api/users?id=1&page=2 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
        ),
        response: Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{}".to_vec(),
        )),
    };
    notice(
        &mut t,
        &api,
        EngineNotice::HistoryRecord {
            request: load,
            result: Ok(Some(Box::new(rec))),
        },
    );
    let reqs = act(&mut t, &api, Action::SendToRecast);
    assert!(
        matches!(&reqs[..], [AppRequest::SendToRecast { target, .. }] if target.host == "shop.test"),
        "{reqs:?}"
    );
    // H3 UX #6: the loaded row goes to Scry (request or response).
    {
        use crate::tools::ComparePart;
        let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
        for a in [Action::SendToScry, Action::SendResponseToScry] {
            assert!(m.item(&a).is_some_and(|i| i.disabled.is_none()), "{a:?}");
        }
        let req = t.compare_source(ComparePart::Request).unwrap();
        assert!(req.label.starts_with("Target ") && req.label.ends_with(" · request"));
        assert!(req.bytes.as_bytes().starts_with(b"GET /api/users"));
        let resp = t.compare_source(ComparePart::Response).unwrap();
        assert!(resp.bytes.as_bytes().starts_with(b"HTTP/1.1 200 OK"));
    }
    // Enter opens the request; Copy URL in the tree copies the item URL.
    act(&mut t, &api, Action::Confirm);
    assert_eq!(t.map_panes.focus(), REQUEST);
    t.map_panes.set_focus(TREE);
    let reqs = act(&mut t, &api, Action::CopyUrl);
    assert!(
        matches!(&reqs[..], [AppRequest::Copy { text, .. }] if text == "https://shop.test/api"),
        "{reqs:?}"
    );
}

#[test]
fn filter_text_and_chips() {
    let api = Fake::default();
    let mut t = loaded();
    act(&mut t, &api, Action::Search);
    assert_eq!(
        t.focus_chain(),
        [
            Context::TextInput,
            Context::List,
            Context::Sitemap,
            Context::Target
        ]
    );
    type_in(&mut t, &api, "LOG");
    // Matches show with what is above them, expanded.
    assert_eq!(
        outline(&t),
        ["- https://shop.test", "  - api", "      login"]
    );
    // Esc restores the text the field opened with.
    act(&mut t, &api, Action::Cancel);
    assert_eq!(outline(&t).len(), 3);
    assert!(t.filter.is_none());
    act(&mut t, &api, Action::Search);
    type_in(&mut t, &api, "shop");
    act(&mut t, &api, Action::Confirm);
    assert_eq!(t.tree.filter.text, "shop", "Enter keeps it");
    assert_eq!(outline(&t).len(), 2);
    cmd(&mut t, &api, TargetCmd::Filter(TreeToggle::Clear));
    assert_eq!(outline(&t).len(), 3);
    // Hide 404 and static.
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::Expand);
    cmd(&mut t, &api, TargetCmd::Filter(TreeToggle::Hide404));
    assert!(!outline(&t).iter().any(|l| l.ends_with("missing")));
    cmd(&mut t, &api, TargetCmd::Filter(TreeToggle::HideStatic));
    let o = outline(&t);
    assert!(!o.iter().any(|l| l.ends_with("static")), "{o:?}");
    assert!(
        !o.iter().any(|l| l.ends_with("cdn.test")),
        "only a script: {o:?}"
    );
    // With no scope rules the scope chip hides nothing.
    cmd(&mut t, &api, TargetCmd::Filter(TreeToggle::Clear));
    cmd(&mut t, &api, TargetCmd::Filter(TreeToggle::InScope));
    assert_eq!(outline(&t).len(), 6);
    // With a rule, only in-scope items and those above them.
    let rule = ScopeRule::host("shop.test")
        .unwrap()
        .with_path("/api")
        .unwrap();
    api.set_scope(Scope::new().include(rule));
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    assert_eq!(outline(&t), ["- https://shop.test", "  + api"]);
}

#[test]
fn hostile_labels_never_reach_the_terminal() {
    let rows = [
        row(
            1,
            Scheme::Https,
            "evil.test",
            443,
            "/a\u{1b}[2J\u{1b}]52;c;aGk=\u{7}/x",
        ),
        row(
            2,
            Scheme::Https,
            "evil.test",
            443,
            "/\u{202e}gpj.exe\u{200b}?n\u{1b}=1",
        ),
        row(
            3,
            Scheme::Https,
            "evil.test",
            443,
            &format!("/{}", "w".repeat(300)),
        ),
    ];
    let mut t = Target::default();
    t.tree.set_map(map_of(&rows, &everything()));
    select(&mut t, "https://evil.test");
    let api = Fake::default();
    cmd(&mut t, &api, TargetCmd::ExpandAll);
    select(&mut t, "\u{202e}gpj.exe\u{200b}");
    let mut app = App::sized(80, 24);
    app.install(Box::new(t));
    app.act(Action::SelectTab(TabId(4)));
    let screen = app.screen();
    for bad in ['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}'] {
        assert!(!screen.contains(bad), "{bad:?} on screen:\n{screen}");
    }
    assert!(screen.contains("a·[2J·]52;c;aGk=·"), "{screen}");
    assert!(screen.contains("?n·"), "params escaped: {screen}");
    assert_screen!(app, "target_hostile");
}

// ---- scope from the tree ------------------------------------------------------

#[test]
fn add_and_exclude_from_the_tree_update_scope_and_marks() {
    let api = Fake::default();
    let mut t = loaded();
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::Expand);
    select(&mut t, "api");
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["In scope · shop.test/api · u undoes"]);
    let s = api.last_scope();
    assert_eq!(s.include.len(), 1);
    let r = &s.include[0];
    assert_eq!(r.protocol, Protocol::Https);
    assert_eq!(r.host.to_string(), "shop.test");
    assert_eq!(r.port.to_string(), "443");
    assert_eq!(r.path.to_string(), "re:/api(/.*)?", "the item, not /apis");
    // Marks follow: api in, its origin partial, the other origins out.
    let mark = |t: &Target, l: &str| {
        let id = t
            .tree
            .rows()
            .iter()
            .find(|r| t.tree.map().node(r.id).unwrap().label() == l)
            .unwrap()
            .id;
        t.tree.map().node(id).unwrap().scope
    };
    assert_eq!(mark(&t, "api"), ScopeMark::In);
    assert_eq!(mark(&t, "https://shop.test"), ScopeMark::Partial);
    assert_eq!(mark(&t, "https://cdn.test"), ScopeMark::Out);
    // Twice: nothing new.
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["Already in scope · shop.test/api"]);
    assert_eq!(api.last_scope().include.len(), 1);
    // A host rule, and an exclude.
    select(&mut t, "https://cdn.test");
    cmd(&mut t, &api, TargetCmd::IncludeHost);
    select(&mut t, "missing");
    cmd(&mut t, &api, TargetCmd::Exclude);
    let s = api.last_scope();
    assert_eq!(
        s.include[1].to_owned(),
        ScopeRule::host("cdn.test").unwrap()
    );
    assert_eq!(s.exclude.len(), 1);
    assert_eq!(mark(&t, "https://cdn.test"), ScopeMark::In);
    // Remove from scope asks, then removes the rule Add to scope made.
    select(&mut t, "api");
    let reqs = cmd(&mut t, &api, TargetCmd::RemoveFromScope);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "Remove 1 scope rule?");
    assert!(d.destructive);
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["Removed 1 scope rule · u undoes"]
    );
    assert_eq!(api.last_scope().include.len(), 1, "cdn.test stays");
    assert_eq!(mark(&t, "api"), ScopeMark::Out);
    // Nothing to remove: it says why.
    let reqs = cmd(&mut t, &api, TargetCmd::RemoveFromScope);
    assert_eq!(toasts(&reqs), ["No rule adds this item"]);
    select(&mut t, "https://cdn.test");
    cmd(&mut t, &api, TargetCmd::Expand);
    select(&mut t, "lib.js");
    let reqs = cmd(&mut t, &api, TargetCmd::RemoveFromScope);
    assert_eq!(toasts(&reqs), ["Included by a broader rule · exclude it"]);
}

#[test]
fn scope_edits_without_an_engine_change_nothing() {
    let mut t = loaded();
    select(&mut t, "https://cdn.test");
    let mut cx = cx_at(Instant::now());
    t.handle_with(&Action::Target(TargetCmd::Include), None, &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["The engine is still starting · try again"]
    );
    assert!(t.scope().include.is_empty());
}

#[test]
fn the_item_menu_lists_scope_actions() {
    let mut t = loaded();
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert!(
        !m.item(&Action::Target(TargetCmd::Include))
            .unwrap()
            .disabled
            .is_none(),
        "nothing selected"
    );
    select(&mut t, "https://cdn.test");
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    for a in [
        Action::Target(TargetCmd::Include),
        Action::Target(TargetCmd::IncludeHost),
        Action::Target(TargetCmd::Exclude),
        Action::Target(TargetCmd::ExcludeHost),
        Action::CopyUrl,
    ] {
        assert!(m.item(&a).is_some_and(|i| i.disabled.is_none()), "{a:?}");
    }
    // T16: rows that would only toast are disabled with the reason.
    let disabled = |m: &Menu, c: TargetCmd| m.item(&Action::Target(c)).unwrap().disabled;
    assert_eq!(disabled(&m, TargetCmd::RemoveFromScope), Some("no rule"));
    assert_eq!(disabled(&m, TargetCmd::UndoScope), Some("nothing to undo"));
    let api = Fake::default();
    cmd(&mut t, &api, TargetCmd::IncludeHost);
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert_eq!(disabled(&m, TargetCmd::RemoveFromScope), None);
    assert_eq!(disabled(&m, TargetCmd::UndoScope), None);
    cmd(&mut t, &api, TargetCmd::Expand);
    select(&mut t, "lib.js");
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert_eq!(
        disabled(&m, TargetCmd::RemoveFromScope),
        Some("broader rule")
    );
    select(&mut t, "https://cdn.test");
    // Contents rows get send and copy-as; the scope view its rule menu.
    t.map_panes.set_focus(CONTENTS);
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert!(m.item(&Action::SendToRecast).is_some());
    t.view = View::Scope;
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert!(m.item(&Action::Target(TargetCmd::Import)).is_some());
    // T10: the first rule is selected once rules exist.
    assert_eq!(t.rules.selected, Some(0));
    assert_eq!(disabled(&m, TargetCmd::RuleRemove), None);
    assert_eq!(disabled(&m, TargetCmd::UndoScope), None);
    let empty = Target {
        view: View::Scope,
        ..Target::default()
    };
    let m = empty.context_menu(&MenuTarget::Keyboard).unwrap();
    assert_eq!(disabled(&m, TargetCmd::RuleRemove), Some(NO_RULE));
}

// ---- the rule list ---------------------------------------------------------------

#[test]
fn rule_form_adds_edits_toggles_and_removes() {
    let api = Fake::default();
    let mut t = Target::default();
    cmd(&mut t, &api, TargetCmd::RuleAddInclude);
    assert_eq!(t.view, View::Scope);
    assert!(t.modal_open());
    assert_eq!(t.focus_chain(), [Context::TextInput, Context::Target]);
    type_in(&mut t, &api, "*.shop.test");
    act(&mut t, &api, Action::FocusNext);
    type_in(&mut t, &api, "443");
    act(&mut t, &api, Action::FocusNext);
    type_in(&mut t, &api, "/api");
    let reqs = act(&mut t, &api, Action::Confirm);
    assert_eq!(toasts(&reqs), ["Include rule saved · u undoes"]);
    assert!(!t.modal_open());
    let s = api.last_scope();
    assert_eq!(s.include.len(), 1);
    assert_eq!(scope::rule_text(&s.include[0]), "*.shop.test port 443 /api");
    assert_eq!(t.rules.selected, Some(0));
    // An exclude, with a bad port first: the form stays and says why.
    cmd(&mut t, &api, TargetCmd::RuleAddExclude);
    act(&mut t, &api, Action::FocusNext);
    type_in(&mut t, &api, "http");
    act(&mut t, &api, Action::Confirm);
    let Some(Modal::Rule(f)) = &t.modal else {
        panic!("form closed")
    };
    assert_eq!(f.error.as_ref().map(|e| e.0), Some(scope::Field::Port));
    for _ in 0..4 {
        act(
            &mut t,
            &api,
            Action::Key(KeyChord::new(Mods::NONE, Key::Backspace)),
        );
    }
    act(&mut t, &api, Action::FocusNext);
    type_in(&mut t, &api, "/logout");
    act(&mut t, &api, Action::Confirm);
    assert_eq!(api.last_scope().exclude.len(), 1);
    assert_eq!(t.rules.selected, Some(1));
    // Edit the include: Enter on it, change the path.
    act(&mut t, &api, Action::ScrollUp);
    act(&mut t, &api, Action::Confirm);
    let Some(Modal::Rule(f)) = &t.modal else {
        panic!("no form")
    };
    assert_eq!(f.title(), "Edit include rule");
    act(&mut t, &api, Action::FocusNext);
    act(&mut t, &api, Action::FocusNext);
    act(&mut t, &api, key('2'));
    act(&mut t, &api, Action::Confirm);
    assert_eq!(api.last_scope().include[0].path.to_string(), "/api2");
    assert_eq!(api.last_scope().include.len(), 1, "edited in place");
    // Toggle, then remove (asks first; Cancel keeps it).
    let reqs = cmd(&mut t, &api, TargetCmd::RuleToggle);
    assert_eq!(toasts(&reqs), ["Scope rule disabled · u undoes"]);
    assert!(!api.last_scope().include[0].enabled);
    let reqs = cmd(&mut t, &api, TargetCmd::RuleRemove);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    // T15: the consequence names the effect.
    assert_eq!(d.message[1], "Its URLs leave scope at once");
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, false, Some(&api), &mut cx);
    assert_eq!(api.last_scope().include.len(), 1);
    let reqs = cmd(&mut t, &api, TargetCmd::RuleRemove);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert!(api.last_scope().include.is_empty());
    assert_eq!(api.last_scope().exclude.len(), 1);
    act(&mut t, &api, Action::ScrollDown);
    let reqs = cmd(&mut t, &api, TargetCmd::RuleRemove);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}")
    };
    assert_eq!(d.message[1], "Its URLs come back into scope at once");
    t.on_dialog_with(d.id, false, Some(&api), &mut cx);
    // Esc closes a form without saving.
    cmd(&mut t, &api, TargetCmd::RuleAddInclude);
    type_in(&mut t, &api, "x.test");
    act(&mut t, &api, Action::Cancel);
    assert!(!t.modal_open());
    assert!(api.last_scope().include.is_empty());
}

#[test]
fn the_rule_list_scrolls_to_the_selection() {
    let api = Fake::default();
    let mut t = Target::default();
    let mut s = Scope::new();
    for i in 0..30 {
        s.include
            .push(ScopeRule::host(&format!("h{i}.test")).unwrap());
    }
    *api.scope.borrow_mut() = s;
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    cmd(&mut t, &api, TargetCmd::ShowScope);
    t.rules.view_rows = 10;
    act(&mut t, &api, Action::ScrollBottom);
    assert_eq!(t.rules.selected, Some(29));
    // Rule 29 is on line 30 (after the header): the last of 10 shown.
    assert_eq!(t.rules.offset, 21);
    act(&mut t, &api, Action::ScrollTop);
    assert_eq!(t.rules.offset, 0, "the header shows with the first rule");
}

#[test]
fn import_and_export_go_through_the_engine() {
    let api = Fake::default();
    let mut t = Target::default();
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("a.test").unwrap());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    cmd(&mut t, &api, TargetCmd::Export);
    // Prefilled (T7): Enter alone would export to ~/hexe-scope.toml.
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("no prompt")
    };
    assert_eq!(p.input.text(), "~/hexe-scope.toml");
    // Selected, so typing replaces it.
    type_in(&mut t, &api, "~/out.json");
    act(&mut t, &api, Action::Confirm);
    let id = api.next.get();
    assert_eq!(
        api.calls().last(),
        Some(&Call::Export("~/out.json".into(), api.last_scope()))
    );
    // An error keeps the prompt open with the reason.
    notice(
        &mut t,
        &api,
        EngineNotice::ScopeExported {
            request: id,
            result: Err(crate::engine::scope_file::FileError::Exists),
        },
    );
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("closed")
    };
    assert_eq!(
        p.error.as_deref(),
        Some("out.json exists · choose another name")
    );
    act(&mut t, &api, Action::Confirm);
    let id = api.next.get();
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::ScopeExported {
            request: id,
            result: Ok("/home/u/out.json".into()),
        },
    );
    assert_eq!(toasts(&reqs), ["Exported to out.json"]);
    assert!(!t.modal_open());
    // Import merges what is new.
    cmd(&mut t, &api, TargetCmd::Import);
    type_in(&mut t, &api, "scope.toml");
    act(&mut t, &api, Action::Confirm);
    let id = api.next.get();
    let incoming = Scope::new()
        .include(ScopeRule::host("a.test").unwrap())
        .include(ScopeRule::host("b.test").unwrap())
        .exclude(ScopeRule::default().with_path("/logout").unwrap());
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::ScopeImported {
            request: id,
            result: Ok(Box::new(incoming)),
        },
    );
    assert_eq!(toasts(&reqs), ["Imported 2 scope rules · u undoes"]);
    let s = api.last_scope();
    assert_eq!((s.include.len(), s.exclude.len()), (2, 1));
    // Answers to other requests are ignored; an empty path is refused.
    cmd(&mut t, &api, TargetCmd::Import);
    act(&mut t, &api, Action::Confirm);
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("closed")
    };
    assert_eq!(p.error.as_deref(), Some("Type a file path"));
}

// ---- the live map -----------------------------------------------------------------

#[test]
fn rows_that_arrive_during_a_rebuild_are_kept() {
    let api = Fake::default();
    let mut t = Target::default();
    let now = Instant::now();
    let mut cx = cx_at(now);
    t.on_attach(&mut cx);
    t.tree.request_rebuild(Some(&api));
    let id = api.next.get();
    assert_eq!(api.calls(), [Call::Rebuild]);
    // Two rows arrive while it is built from the first five.
    let rows = fixture();
    for r in &rows[5..] {
        t.tree.on_added(r, now);
    }
    assert!(t.tree.on_map(
        id,
        &Ok(Arc::new(map_of(&rows[..5], &everything()))),
        Some(&api),
        now
    ));
    t.tree.tick(now);
    assert_eq!(t.tree.map().rows(), 7);
    assert_eq!(t.tree.map().roots().len(), 3);
    // A stale answer is ignored.
    assert!(!t
        .tree
        .on_map(99, &Ok(Arc::new(SiteMap::new())), Some(&api), now));
    // History changes in bulk: rebuild.
    api.clear();
    notice(&mut t, &api, EngineNotice::HistoryChanged { total: 3 });
    assert_eq!(api.calls(), [Call::Rebuild]);
}

#[test]
fn scope_changes_rescope_small_maps_inline_and_big_ones_on_the_engine() {
    let api = Fake::default();
    let mut t = loaded();
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("cdn.test").unwrap());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    assert!(api.calls().is_empty(), "small: inline");
    let cdn = t.tree.rows()[0].id;
    assert_eq!(t.tree.map().node(cdn).unwrap().scope, ScopeMark::In);
    // A big map goes to the engine; the copy that comes back is shown.
    let big: Vec<HistorySummary> = (0..=INLINE_RESCOPE as i64)
        .map(|i| row(i + 1, Scheme::Https, "big.test", 443, &format!("/p{i}")))
        .collect();
    t.tree.set_map(map_of(&big, &everything()));
    *api.scope.borrow_mut() = Scope::new();
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    assert_eq!(api.calls(), [Call::Rescope]);
    let id = api.next.get();
    let mut back = SiteMap::clone(&t.tree.shared_map());
    back.rescope(&everything());
    assert!(t
        .tree
        .on_map(id, &Ok(Arc::new(back)), Some(&api), Instant::now()));
}

#[test]
fn proxy_scope_chip_filters_the_history_by_scope() {
    use crate::tools::proxy::Proxy;
    let api = Fake::default();
    let mut p = Proxy::default();
    let mut cx = cx_at(Instant::now());
    p.handle_with(
        &Action::History(crate::action::HistoryAction::Filter(
            crate::tools::proxy::actions::FilterToggle::InScope,
        )),
        Some(&api),
        &mut cx,
    );
    // No 'not available' toast; with no rule enabled, the chip says it
    // keeps every row (T14).
    assert_eq!(
        toasts(&cx.take_requests()),
        ["No scope rules · every row stays"]
    );
    let q = api
        .calls()
        .into_iter()
        .find_map(|c| match c {
            Call::Count(q) => Some(q),
            _ => None,
        })
        .unwrap();
    assert!(q.in_scope_only);
    // A scope change queries again.
    api.clear();
    p.on_notice(&EngineNotice::ScopeChanged, Some(&api), Instant::now());
    assert!(api
        .calls()
        .iter()
        .any(|c| matches!(c, Call::Count(q) if q.in_scope_only)));
}

// ---- the real app: keys, mouse, snapshots -------------------------------------------

fn app_with(t: Target, w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.install(Box::new(t));
    app.act(Action::SelectTab(TabId(4)));
    assert_eq!(app.active(), ToolId::Target);
    app
}

/// [`app_with`] drawing the classic shell: the Site map, Services and
/// Graph views, which the lens draws as Map › surface (map.md §1). ST0.b:
/// classic-only, delete with the classic shell.
fn classic_app_with(t: Target, w: u16, h: u16) -> App {
    let mut app = app_with(t, w, h);
    app.classic();
    app
}

#[test]
fn keymap_keys_reach_the_tree() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(loaded(), 120, 40);
    app.keys("j j right");
    assert!(
        app.screen().contains("▼ https://shop.test"),
        "{}",
        app.screen()
    );
    app.keys("l l");
    assert!(app.screen().contains("users"), "{}", app.screen());
    app.keys("h h h");
    assert!(
        app.screen().contains("▶ https://shop.test"),
        "{}",
        app.screen()
    );
    app.keys("*");
    assert!(app.screen().contains("app.css"), "{}", app.screen());
    app.keys("/").type_text("adm").keys("enter");
    assert!(app.screen().contains("Filter: adm"), "{}", app.screen());
    assert!(!app.screen().contains("cdn.test"), "{}", app.screen());
    app.keys("x");
    assert!(app.screen().contains("cdn.test"), "{}", app.screen());
}

#[test]
fn mouse_selects_toggles_and_switches_views() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(loaded(), 120, 40);
    // The arrow expands without a double click.
    let (x, y) =
        app.find(|h| *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::ToggleRow(1)))));
    app.click(x, y);
    assert!(
        app.screen().contains("▼ https://shop.test"),
        "{}",
        app.screen()
    );
    // A double click on a row toggles it.
    let (x, y) = app.find_text("api");
    app.dbl(x, y);
    assert!(app.screen().contains("users"), "{}", app.screen());
    // A click selects (the marker follows).
    let (x, y) = app.find_text("missing");
    app.click(x, y);
    let line = app
        .screen()
        .lines()
        .nth(usize::from(y))
        .unwrap_or_default()
        .to_owned();
    assert!(line.contains("▸") && line.contains("missing"), "{line}");
    // Chips and the strip are buttons.
    let (x, y) = app.find_text("hide:404");
    app.click(x, y);
    assert!(!app.screen().contains("missing"), "{}", app.screen());
    let (x, y) = app.find_text(" Scope ");
    app.click(x + 1, y);
    assert!(app.screen().contains("No scope rules"), "{}", app.screen());
    let (x, y) = app.find_text(" Site map ");
    app.click(x + 1, y);
    assert!(
        app.screen().contains("https://cdn.test"),
        "{}",
        app.screen()
    );
    // The wheel scrolls without moving the selection.
    let (x, y) = app.pane(TREE);
    app.wheel(x, y, 1);
}

/// A Target on the Services view with the fixture hosts loaded and the first
/// row (a host) selected (U6: the Space menu's Act group on a host node).
pub(crate) fn services_host_selected() -> Target {
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let (hosts, svcs) = crate::tools::target::services::fixture::data();
    t.services.set_data(hosts, svcs);
    t.services.select(0);
    t
}

/// A Target with an expanded tree, a selected item, a Contents page and a
/// loaded request (driven through the fake), for snapshots.
pub(crate) fn browsing() -> Target {
    let api = Fake::default();
    let mut t = Target::default();
    let view = ScopeView::new(
        Arc::new(
            Scope::new().include(
                ScopeRule::host("shop.test")
                    .unwrap()
                    .with_path("/api")
                    .unwrap(),
            ),
        ),
        true,
    );
    *api.scope.borrow_mut() = view.scope().clone();
    t.tree.set_map(map_of(&fixture(), &everything()));
    t.tree.on_scope(view, None);
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::Expand);
    select(&mut t, "api");
    cmd(&mut t, &api, TargetCmd::Expand);
    select(&mut t, "users");
    t.sync(Some(&api), Instant::now());
    let later = Instant::now() + Duration::from_secs(1);
    t.contents.on_tick(later, Some(&api));
    let rows = vec![shop(2, "/api/users?id=1&page=2", 200, MimeKind::Json)];
    let tally = HistoryTally {
        matched: 1,
        total: 7,
        last_id: Some(HistoryId(7)),
        position: None,
    };
    let id = api.next.get();
    notice(
        &mut t,
        &api,
        EngineNotice::HistoryCount {
            request: id,
            result: Ok(tally),
        },
    );
    let page = api.next.get();
    notice(
        &mut t,
        &api,
        EngineNotice::HistoryPage {
            request: page,
            result: Ok(rows.clone()),
            tally: Some(tally),
        },
    );
    t.map_panes.set_focus(CONTENTS);
    act(&mut t, &api, Action::ScrollDown);
    let load = api.next.get();
    let rec = HistoryRecord {
        summary: rows[0].clone(),
        request: HttpMessage::request(b"GET /api/users?id=1&page=2 HTTP/1.1\r\nHost: shop.test\r\nAccept: */*\r\n\r\n".to_vec()),
        response: Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 18\r\n\r\n{\"users\":[1,2,3]}\n".to_vec(),
        )),
    };
    notice(
        &mut t,
        &api,
        EngineNotice::HistoryRecord {
            request: load,
            result: Ok(Some(Box::new(rec))),
        },
    );
    t.map_panes.set_focus(TREE);
    t
}

#[test]
fn snapshots_site_map() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    let app = classic_app_with(Target::default(), 80, 24);
    assert_screen!(app, "target_empty");
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = classic_app_with(browsing(), w, h);
        app.settle();
        assert_screen!(app, "target_site_map");
    }
}

/// T5: the message deck (80×16) and the detail deck below 80 columns
/// (79×24, 60×16), showing the last focused member.
#[test]
fn snapshots_site_map_decks() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 16), (79, 24), (60, 16)] {
        let mut t = browsing();
        t.map_panes.set_focus(REQUEST);
        t.map_panes.set_focus(TREE);
        let mut app = classic_app_with(t, w, h);
        app.settle();
        assert_screen!(app, "target_site_map_deck");
    }
}

fn with_rules() -> Target {
    let api = Fake::default();
    let mut t = Target::default();
    let scope = Scope::new()
        .include(
            ScopeRule::host("*.shop.test")
                .unwrap()
                .with_path("/api")
                .unwrap(),
        )
        .include(
            ScopeRule::host("10.0.0.0/8")
                .unwrap()
                .with_ports("443,8443")
                .unwrap()
                .with_protocol(Protocol::Https),
        )
        .include(ScopeRule {
            comment: "staging, ask Ana first".into(),
            ..ScopeRule::host("staging.shop.test").unwrap().enabled(false)
        })
        .exclude(ScopeRule::default().with_path("/logout").unwrap());
    *api.scope.borrow_mut() = scope;
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    t.scope_path = api.scope_path();
    t.view = View::Scope;
    t.rules.selected = Some(1);
    t
}

#[test]
fn snapshots_scope() {
    let empty = Target {
        view: View::Scope,
        ..Target::default()
    };
    let app = app_with(empty, 80, 24);
    assert_screen!(app, "target_scope_empty");
    for (w, h) in [(80, 24), (120, 40)] {
        let app = app_with(with_rules(), w, h);
        assert_screen!(app, "target_scope");
    }
    // The rule form, with an error.
    let mut app = app_with(with_rules(), 80, 24);
    app.keys("f2");
    app.keys("tab tab").type_text("99999").keys("enter");
    assert_screen!(app, "target_rule_form");
    app.keys("esc");
    app.act(Action::Target(TargetCmd::Import));
    assert_screen!(app, "target_import_prompt");
}

/// QA-CQ4-T1 (CQ-1): once the project folder is known to be gone the scope
/// pane no longer says `Saved to <path>`.
#[test]
fn the_scope_header_stops_saying_saved_once_the_project_folder_is_gone() {
    let app = app_with(with_rules(), 80, 24);
    let screen = app.screen();
    assert!(screen.contains("Saved to "), "{screen}");
    let api = Fake::default();
    let mut t = with_rules();
    notice(
        &mut t,
        &api,
        EngineNotice::ProjectGone("Project folder gone (moved?)".into()),
    );
    // 120 cells: at 80 the lens Scope rule cuts the note (QA-2747).
    let app = app_with(t, 120, 40);
    let screen = app.screen();
    assert!(!screen.contains("Saved to"), "{screen}");
    assert!(
        screen.contains("Not saved · project folder is gone: reopen the project"),
        "{screen}"
    );
}

#[test]
fn rule_list_keys_and_hints() {
    let mut app = app_with(with_rules(), 120, 40);
    // Space toggles (without an engine it says so); Del asks.
    app.keys("space");
    assert!(app.toast().contains("engine"), "{}", app.toast());
    app.keys("delete");
    assert!(
        app.screen().contains("Remove scope rule?"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    // `a` opens the include form; Esc closes it.
    app.keys("a");
    assert!(
        app.screen().contains("Add include rule"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    assert!(
        !app.screen().contains("Add include rule"),
        "{}",
        app.screen()
    );
    // A double click on a rule edits it.
    let (x, y) = app.find_text("10.0.0.0/8");
    app.dbl(x, y);
    assert!(
        app.screen().contains("Edit include rule"),
        "{}",
        app.screen()
    );
}

// ---- the real engine ----------------------------------------------------------------

fn entry(host: &str, path: &str) -> hexe_core::history::NewEntry {
    use hexe_core::net::Target as NetTarget;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    hexe_core::history::NewEntry::new(
        ToolSource::Proxy,
        NetTarget::new(Scheme::Https, host, 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>".to_vec(),
        )),
    )
}

async fn wait_until(what: &str, f: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn add_to_scope_from_the_menu_reaches_shared_scope_and_the_file() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(4)));
    handle
        .history()
        .unwrap()
        .insert(vec![entry("shop.test", "/api/a"), entry("cdn.test", "/x")])
        .await
        .unwrap();
    app.wait_for_screen(&mut rig, "shop.test").await;
    // The menu on the Map's shop.test host row: Include in scope, by
    // mouse (the pivots lead the menu).
    let (x, y) = app.find_text("shop.test");
    app.click(x, y);
    app.keys("alt+m");
    assert!(
        app.screen().contains("Include in scope"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("Include in scope");
    app.click(x, y);
    // The first include asks once (T2); Enter is the affirmative default.
    assert!(
        app.screen().contains("Start the target scope?"),
        "{}",
        app.screen()
    );
    assert!(
        app.screen().contains("Only shop.test will be in scope"),
        "{}",
        app.screen()
    );
    assert!(handle.scope().get().include.is_empty(), "nothing yet");
    // Opened from the menu, the confirm key is `y`; the key line names it.
    assert!(
        app.screen().contains("Enter or Y adds it · Esc cancels"),
        "{}",
        app.screen()
    );
    app.keys("y");
    let scope = handle.scope().get();
    assert_eq!(scope.include.len(), 1, "{scope:?}");
    assert!(scope.url_in_scope("https://shop.test/anything"));
    assert!(!scope.url_in_scope("https://cdn.test/x"));
    app.wait_for_screen(&mut rig, "● ▶ shop.test").await;
    // The history's scope filter sees it too.
    let rows = handle
        .history()
        .unwrap()
        .query(HistoryQuery {
            in_scope_only: true,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].host, "shop.test");
    // Saved owner-only.
    let file = handle.scope_path().unwrap().to_path_buf();
    wait_until("scope saved", || file.exists()).await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scope_rules_survive_a_restart_and_round_trip_through_files() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(4)));
    // The context line's `scope` view.
    let (x, y) =
        app.find(|h| *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::ShowScope))));
    app.click(x, y);
    app.keys("a")
        .type_text("*.shop.test")
        .keys("tab tab")
        .type_text("/api")
        .keys("enter");
    app.keys("e")
        .type_text("shop.test")
        .keys("tab tab")
        .type_text("/logout")
        .keys("enter");
    let handle = rig.engine.handle();
    let want = handle.scope().get();
    assert_eq!((want.include.len(), want.exclude.len()), (1, 1), "{want:?}");
    let file = handle.scope_path().unwrap().to_path_buf();
    wait_until("both rules saved", || {
        std::fs::read_to_string(&file).is_ok_and(|t| t.contains("/logout"))
    })
    .await;

    // Export both formats, then remove everything and import them back.
    let out = rig.dir.path().join("exported.toml");
    let json = rig.dir.path().join("exported.json");
    for path in [&out, &json] {
        app.act(Action::Target(TargetCmd::Export));
        app.type_text(&path.display().to_string()).keys("enter");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        app.wait_for_screen(&mut rig, &format!("Exported to {name}"))
            .await;
        assert!(path.exists());
    }
    app.keys("g delete y delete y");
    wait_until("rules removed", || handle.scope().get().include.is_empty()).await;
    assert!(handle.scope().get().exclude.is_empty());
    app.act(Action::Target(TargetCmd::Import));
    app.type_text(&out.display().to_string()).keys("enter");
    app.wait_for_screen(&mut rig, "Imported 2 scope rules")
        .await;
    assert_eq!(*handle.scope().get(), *want);
    // The scope-export JSON reads back with the same meaning.
    let back = Scope::from_json(&std::fs::read_to_string(&json).unwrap()).unwrap();
    assert!(back.url_in_scope("https://a.shop.test/api/x"));
    assert!(!back.url_in_scope("https://shop.test/logout"));
    // Importing what is already there adds nothing.
    app.act(Action::Target(TargetCmd::Import));
    app.type_text(&out.display().to_string()).keys("enter");
    app.wait_for_screen(&mut rig, "Nothing new to import").await;
    wait_until("import saved", || {
        std::fs::read_to_string(&file)
            .is_ok_and(|t| t.contains("/logout") && t.contains("shop.test"))
    })
    .await;

    // Restart: the rules are loaded, applied, and shown.
    let mut rig = rig.restart().await;
    let handle = rig.engine.handle();
    assert_eq!(*handle.scope().get(), *want);
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(4)));
    // The context line's `scope` view.
    let (x, y) =
        app.find(|h| *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::ShowScope))));
    app.click(x, y);
    app.wait_for_screen(&mut rig, "*.shop.test /api").await;
    assert!(
        app.screen().contains("shop.test /logout"),
        "{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_broken_scope_file_is_set_aside_with_a_warning() {
    let rig = RealEngine::start().await;
    let file = rig.engine.handle().scope_path().unwrap().to_path_buf();
    std::fs::write(&file, "[[include]]\nhost = \"bad host\"\n").unwrap();
    let mut rig = rig.restart().await;
    rig.wait_for(
        "warning",
        |n| matches!(n, EngineNotice::Warning(t) if t.contains("scope.toml")),
    )
    .await;
    assert!(rig.engine.handle().scope().get().include.is_empty());
    let mut bad = file.clone().into_os_string();
    bad.push(".bad");
    assert!(std::path::PathBuf::from(bad).exists());
    rig.shutdown(Duration::from_secs(3)).await;
}

mod g1_fix;
mod g1_polish;
mod g1_qa;
mod graph_view;
mod l10;
mod l11;
mod l1_l4;
mod l3;
mod l3l5_review;
mod l5;
mod l6;
mod l8;
mod l9;
mod m9c;
mod playtest2;
mod playtest_a1;
mod s2;
mod s3;
mod s3_qa;
mod s5;
mod s6;
mod s7;
mod s7_ux;
