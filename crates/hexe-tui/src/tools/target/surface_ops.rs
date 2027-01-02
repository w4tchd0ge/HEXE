//! The Map lens's surface view in the Target tool (U8, `docs/ux/map.md`
//! §4–§6): routing actions, clicks, notices and menus to the surface tree
//! while the lens shell draws it, and pinning the Site map and Services
//! selections to the selected row so every existing verb (scope, Run ▸,
//! scans, imports, pivots) acts on it through its ordinary path.

use std::time::Instant;

use hexe_core::graph::world::Method;
use hexe_core::graph::HistoryFilter;
use hexe_core::sitemap::Origin;

use super::actions::{TargetCmd, TreeToggle};
use super::card::{Act, Line};
use super::services::Key as SvcKey;
use super::surface::{Landed, Row, RowKind, SKey, Snapshot, SurfaceJob};
use super::{
    NameChoice, RuleKind, Target, TargetApi, View, SURFACE_EXCHANGE_HINTS, SURFACE_NARROW_HINTS,
    SURFACE_NARROW_HINTS_NO_RUN, SURFACE_PATH_HINTS, SURFACE_PATH_HINTS_NO_RUN,
    SURFACE_PATH_NARROW_HINTS, SURFACE_PATH_NARROW_HINTS_NO_RUN, SURFACE_PEEK_HINTS,
    SURFACE_PEEK_HINTS_NO_RUN, SURFACE_PREVIEW_HINTS, SURFACE_TREE_HINTS,
    SURFACE_TREE_HINTS_NO_RUN, SURF_CARD, SURF_PREVIEW, SURF_TREE,
};
use crate::action::{Action, MouseAt};
use crate::engine::EngineNotice;
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::menu::{Entry, Item, Menu};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, Hint, ToolCx};
use hexe_core::graph::NodeId;

/// `r` on a row with nothing scanned to run on (QA-2226).
const RUN_NEEDS_SCAN: &str = "Run needs a scanned service · scan or import this host first";

/// What a surface build reads, from the tool's other models: shared
/// snapshots, a handful of `Arc` clones (QA-2201).
fn snapshot(tree: &super::tree::Tree, services: &super::services::Services) -> Snapshot {
    Snapshot {
        map: tree.map_arc(),
        map_gen: tree.map_gen(),
        assets: services.shared(),
        assets_gen: services.data_gen(),
        scope: tree.view().clone(),
        scope_gen: tree.scope_gen(),
        filter: tree.filter.clone(),
    }
}

/// A pivot's node waiting for the Map's rows (UA2, MENU-01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingNode {
    /// The node to select.
    node: NodeId,
    /// Open its Run ▸ once selected (`→ run a tool on …`).
    run: bool,
    /// Its ancestors were opened already (one rebuild, never a loop).
    revealed: bool,
}

impl PendingNode {
    /// `node`, waiting for the first build.
    pub fn new(node: NodeId) -> Self {
        Self {
            node,
            run: false,
            revealed: false,
        }
    }
}

/// A collapsed host group's header selected (playtest H1): the line names
/// the key that opens it (a header has no card, `map.md` §24).
const GROUP_CLOSED_HINTS: &[Hint] = &[Hint::new(
    crate::action::Action::Target(super::actions::TargetCmd::Expand),
    "expand group",
)
.kept()];

/// An open host group's header selected: the key that closes it.
const GROUP_OPEN_HINTS: &[Hint] = &[Hint::new(
    crate::action::Action::Target(super::actions::TargetCmd::Collapse),
    "collapse group",
)
.kept()];

impl Target {
    /// True while the lens shell shows the surface view: Site map, Services
    /// and Graph are its `surface` view (`map.md` §1).
    pub(super) fn surface_on(&self) -> bool {
        matches!(self.view, View::SiteMap | View::Services | View::Graph)
            && self.services.urls.is_none()
    }

    /// Rebuilds the surface rows here, at once (tests, and no engine).
    #[cfg(test)]
    pub(super) fn surface_refresh(&mut self) {
        self.surface_rebuild(None, None);
    }

    /// Rebuilds the surface rows here with every node open (Expand all,
    /// built without an engine; tests).
    #[cfg(test)]
    pub(super) fn surface_open_all(&mut self) {
        self.surface_refresh();
        // `*` on every host row in turn (it opens what is below the
        // selected row); the selection is put back on its key.
        let keep = self.surface.selected_row().and_then(|r| r.key.clone());
        let hosts: Vec<_> = self
            .surface
            .rows()
            .iter()
            .filter(|r| r.host)
            .filter_map(|r| r.key.clone())
            .collect();
        for key in hosts {
            let Some(i) = self
                .surface
                .rows()
                .iter()
                .position(|r| r.key.as_ref() == Some(&key))
            else {
                continue;
            };
            self.surface.select(i);
            if let Some(job) = self
                .surface
                .expand_all_job(snapshot(&self.tree, &self.services))
            {
                let l = self.surface.build_inline(job);
                self.surface_landed(l, None, None);
            }
        }
        if let Some(i) = keep.and_then(|k| {
            self.surface
                .rows()
                .iter()
                .position(|r| r.key.as_ref() == Some(&k))
        }) {
            self.surface.select(i);
        }
    }

    /// Asks for the surface rows again: off the UI thread with an engine
    /// (the old rows stay until the new ones land), here without one.
    pub(super) fn surface_rebuild(&mut self, api: Option<&dyn TargetApi>, cx: Option<&mut ToolCx>) {
        let job = Box::new(self.surface.job(snapshot(&self.tree, &self.services)));
        self.send_surface(job, api, cx);
    }

    fn send_surface(
        &mut self,
        job: Box<SurfaceJob>,
        api: Option<&dyn TargetApi>,
        cx: Option<&mut ToolCx>,
    ) {
        // QA-EG2-2: this build reads the changed data; its landing (or a
        // later one superseding it) asks the card again.
        self.reask_on_land |= std::mem::take(&mut self.rows_changed);
        let job = match api {
            Some(a) => match a.surface_rows(job) {
                Ok(id) => {
                    self.engine_seen = true;
                    self.surface.sent(id, Instant::now());
                    return;
                }
                Err(job) => job,
            },
            None => job,
        };
        let landed = self.surface.build_inline(*job);
        self.surface_landed(landed, api, cx);
    }

    /// A pivot's node on the Map (UA2, MENU-01, MAP-02): a host or service
    /// selects its tree row (its card shows), another node the card can
    /// stand on grows the trail; anything else says why. Before the tree is
    /// built the node waits for it.
    pub(super) fn show_node(&mut self, node: NodeId, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        if !matches!(
            self.view,
            super::View::SiteMap | super::View::Services | super::View::Graph
        ) {
            self.view = super::View::SiteMap;
        }
        self.services.close_urls();
        if !self.surface.loaded() {
            self.pending_node = Some(PendingNode::new(node));
            self.surface_rebuild(api, Some(cx));
            return;
        }
        self.pending_node = None;
        self.place_node(node, false, api, cx);
    }

    /// Selects `node` in the tree (or the card), then, with `run`, opens its
    /// Run ▸ (the generic `→ run a tool on …` pivot).
    fn place_node(
        &mut self,
        node: NodeId,
        run: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let from_browser = self.from_browser.take();
        if let Some(key) = self.pivot_tree_key(&node) {
            if self.surface.reveal(key) {
                // Still on its way: the browser's host waits with it.
                self.from_browser = from_browser;
                // An ancestor opened: the row is selected once it lands.
                self.pending_node = Some(PendingNode {
                    node,
                    run,
                    revealed: true,
                });
                self.surface_rebuild(api, Some(cx));
                return;
            }
            self.surface.card_open = false;
            self.surface_panes.set_focus(SURF_TREE);
            self.sync_pins();
            self.card_sync(api);
            self.just_placed = true;
            if run {
                self.surface_run(true, cx);
            }
            return;
        }
        match node {
            // BX3: a host HEXE's browser asked for that the Map does not
            // have: the Map stays unmoved and says so (nothing is created).
            NodeId::Host(h) if from_browser.as_deref() == Some(h.as_str()) => {
                cx.toast(
                    crate::glass::jump_toast("Map", Some(&h), crate::glass::NOT_MAPPED),
                    ToastLevel::Info,
                );
            }
            NodeId::Host(h) | NodeId::Service { host: h, .. } => {
                self.pivot_missed = true;
                cx.toast(
                    format!(
                        "{} is not on the Map · a filter may hide it",
                        crate::tools::proxy::columns::clean(&h)
                    ),
                    ToastLevel::Info,
                );
            }
            NodeId::Request(_) | NodeId::Finding(_) | NodeId::InsertionPoint { .. } => cx.toast(
                "The Map shows hosts, services and paths · open it from its list",
                ToastLevel::Info,
            ),
            other => {
                let title = crate::tools::proxy::columns::clean(&node_title(&other));
                if self
                    .card
                    .push(hexe_core::graph::view::EntityRef::from_node(other), title)
                {
                    self.card_sync(api);
                }
                if self.surface.selected_row().is_some() {
                    if !self.level.has_exchange() {
                        self.surface.card_open = true;
                    }
                    self.surface_panes.set_focus(SURF_CARD);
                }
            }
        }
    }

    /// The tree landed: a waiting pivot node is placed now (UA2).
    pub(super) fn place_pending(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(p) = self.pending_node.take() else {
            return;
        };
        // A key still not in the rows after its ancestors opened is not
        // revealed again (no rebuild loop): it stays the wanted selection.
        if p.revealed {
            if let Some(key) = self.pivot_tree_key(&p.node) {
                if !self.surface.has_row(&key) {
                    self.surface.reveal(key);
                    self.pivot_missed = true;
                    self.from_browser = None;
                    cx.toast(
                        "That row is not on the Map · a filter may hide it",
                        ToastLevel::Info,
                    );
                    return;
                }
            }
        }
        self.place_node(p.node, p.run, api, cx);
    }

    /// `r` while a pivot's node waits for the tree: Run ▸ opens once it is
    /// selected. False when nothing waits.
    pub(super) fn run_when_placed(&mut self) -> bool {
        match self.pending_node.as_mut() {
            Some(p) => {
                p.run = true;
                true
            }
            None => false,
        }
    }

    /// The tree key of a host or service node (`None`: not in the tree,
    /// or another kind).
    fn pivot_tree_key(&self, node: &NodeId) -> Option<SKey> {
        match node {
            NodeId::Host(h) => self.surface.host_key_named(h),
            NodeId::Service { host, port } => {
                let mut k = self.surface.host_key_named(host)?;
                k.port = Some(*port);
                Some(k)
            }
            _ => None,
        }
    }

    /// A picture landed: the old one is dropped off the UI thread, an
    /// expand-all says how far it went, the selection is pinned again.
    fn surface_landed(
        &mut self,
        l: Landed,
        api: Option<&dyn TargetApi>,
        mut cx: Option<&mut ToolCx>,
    ) {
        if let Some(old) = l.old {
            match api {
                Some(a) => a.retire(old),
                None => self.surface.retire(old),
            }
        }
        if let (Some((n, stopped)), Some(cx)) = (l.expand_all, cx.as_deref_mut()) {
            match (n, stopped) {
                (0, _) => cx.toast("Nothing to expand", ToastLevel::Info),
                (n, true) => cx.toast(format!("Expanded the first {n} items"), ToastLevel::Info),
                _ => {}
            }
        }
        self.sync_pins();
        // UA2 (MENU-01): a pivot's node waiting for these rows (a build
        // with no context, a test's, leaves it waiting).
        if let Some(cx) = cx {
            self.place_pending(api, cx);
        }
        // QA-EG2-2, QA-EG2-3, QA-EG5-7: the card samples this tree when its
        // answer lands, so a re-ask made at the change notice (before this
        // build landed) baked the previous rows — the card lagged one change
        // behind (a stale count, a deleted finding's chip) until the next
        // change. Asked again against the rows that just landed when they
        // carry a data change (a fold or a filter does not); what is applied
        // on screen still waits for the P6 gate.
        if std::mem::take(&mut self.reask_on_land) {
            self.card.rows_landed();
        }
    }

    /// Points the Site map and Services selections at the surface row, so
    /// their verbs act on it; Services for a scanned host or service, Site
    /// map for a path or a host only traffic showed.
    pub(super) fn sync_pins(&mut self) {
        let Some(row) = self.surface.selected_row().cloned() else {
            self.tree.pin(Some(None));
            self.services.pin(Some(None));
            return;
        };
        let tree = self.surface.tree();
        let origin_root = |o: Option<&Origin>| o.map(|o| (o.clone(), String::new()));
        match row.kind {
            RowKind::Host(hi) => {
                let h = tree.hosts.get(hi);
                let first = h.and_then(|h| h.services.iter().find_map(|s| s.origins.first()));
                let tree_pin = origin_root(first);
                match h.and_then(|h| h.asset) {
                    Some(id) => {
                        self.services.pin(Some(Some(SvcKey::Host(id))));
                        self.view = View::Services;
                    }
                    None => {
                        self.services.pin(Some(None));
                        self.view = View::SiteMap;
                    }
                }
                self.tree.pin(Some(tree_pin));
            }
            RowKind::Service(hi, si)
            | RowKind::Share {
                host: hi, svc: si, ..
            } => {
                let svc = tree.hosts.get(hi).and_then(|h| h.services.get(si));
                let tree_pin = origin_root(svc.and_then(|s| s.origins.first()));
                match svc.and_then(|s| s.asset) {
                    Some(id) => {
                        self.services.pin(Some(Some(SvcKey::Service(id))));
                        self.view = View::Services;
                    }
                    None => {
                        self.services.pin(Some(None));
                        self.view = View::SiteMap;
                    }
                }
                self.tree.pin(Some(tree_pin));
            }
            RowKind::Path { host, svc, .. } => {
                let key = row
                    .at
                    .as_ref()
                    .and_then(|a| Some((a.origins.first()?.clone(), a.path.clone())));
                // QA-2226: a path under a scanned service pins that service
                // too, so Run ▸ acts on it.
                let asset = tree
                    .hosts
                    .get(host)
                    .and_then(|h| h.services.get(svc))
                    .and_then(|s| s.asset);
                self.tree.pin(Some(key));
                self.services.pin(Some(asset.map(SvcKey::Service)));
                self.view = View::SiteMap;
            }
            RowKind::Group(_) | RowKind::More(_) | RowKind::Full => {
                self.tree.pin(Some(None));
                self.services.pin(Some(None));
            }
        }
    }

    /// True when the card slot is on screen (beside the tree, as the peek or
    /// opened).
    pub(super) fn card_shown(&self) -> bool {
        self.level.has_exchange() || self.surface.peek || self.surface.card_open
    }

    fn focus_tree(&mut self) {
        self.surface_panes.set_focus(SURF_TREE);
    }

    fn focus_card(&mut self) {
        self.surface_panes.set_focus(SURF_CARD);
    }

    /// `Enter` (§4, decision 1): from 100 cells focus the card, under 100
    /// open the whole card over the body.
    fn open_card(&mut self) {
        if self.surface.selected_row().is_none() {
            return;
        }
        if !self.level.has_exchange() {
            self.surface.card_open = true;
        }
        self.focus_card();
    }

    /// A Target command under the surface view; false to run the ordinary
    /// one.
    pub(super) fn surface_command(
        &mut self,
        cmd: TargetCmd,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        // MAP-SRC: in the file browser the tree's fold keys walk folders,
        // and the Map's row verbs have no row to act on.
        if self.browsing() && !self.keys_on_page() {
            match cmd {
                TargetCmd::Expand | TargetCmd::Collapse => {
                    return self.share_dispatch(&Action::Target(cmd), api, cx);
                }
                TargetCmd::Share(c) => {
                    self.share_command(c, api, cx);
                    return true;
                }
                TargetCmd::MapHosts
                | TargetCmd::ShowScope
                | TargetCmd::ShowCredentials
                | TargetCmd::ShowSiteMap
                | TargetCmd::ShowServices
                | TargetCmd::ShowGraph
                | TargetCmd::MapSelectRow(_)
                | TargetCmd::MapHostsScroll(_) => {}
                _ => {
                    cx.toast("Esc back to the services first", ToastLevel::Info);
                    return true;
                }
            }
        } else if cmd == TargetCmd::Expand && self.share_row().is_some() {
            self.share_command(super::actions::ShareCmd::Open, api, cx);
            return true;
        }
        match cmd {
            // §1: the old views' actions open `surface` (Show graph focuses
            // the card).
            TargetCmd::ShowSiteMap | TargetCmd::ShowServices => {
                self.focus_tree();
                self.surface_rebuild(api, Some(cx));
            }
            TargetCmd::ShowGraph => {
                self.surface_rebuild(api, Some(cx));
                self.open_card();
            }
            TargetCmd::MapBack | TargetCmd::MapForward | TargetCmd::MapCrumb(_) => {
                self.card_nav(cmd, api, cx);
            }
            TargetCmd::MapRevealValue | TargetCmd::MapRevealAt(_) => self.card_reveal(cmd, cx),
            TargetCmd::MapCopyCertName => self.copy_cert_name(cx),
            TargetCmd::MapFindSubdomains => self.find_subdomains(cx),
            TargetCmd::MapRemove => {
                self.focus_tree();
                self.map_remove(cx);
            }
            TargetCmd::MapRestore => self.map_restore(api, cx),
            TargetCmd::MapRemoveMatching => self.open_remove_form(api),
            TargetCmd::MapRestoreRemoved => self.list_removals(api, cx),
            TargetCmd::MapLiftRemoval(at) => self.lift_removals(at, api, cx),
            TargetCmd::MapCardRetry => self.card_retry(api),
            TargetCmd::MapPlaces
            | TargetCmd::MapHosts
            | TargetCmd::MapKind(_)
            | TargetCmd::MapSeen(_)
            | TargetCmd::MapInsertionPoints
            | TargetCmd::MapHostsScroll(_) => {
                self.page_command(cmd, api, cx);
            }
            TargetCmd::Share(c) => self.share_command(c, api, cx),
            TargetCmd::MapSelectRow(i) => {
                self.focus_tree();
                if let Some(i) = self
                    .surface
                    .drawn_row(usize::try_from(i).unwrap_or(usize::MAX))
                {
                    self.surface.select(i);
                    self.page.keys = self.surface.on_page();
                    if self.page.keys && self.surface.expand_top() {
                        self.surface_rebuild(api, Some(cx));
                    }
                }
                self.sync_pins();
            }
            // MAP-E2: on the page `→` goes into the shown host's rows and
            // `←` has nothing to fold.
            TargetCmd::Expand
            | TargetCmd::ServicesExpand
            | TargetCmd::Collapse
            | TargetCmd::ServicesCollapse
                if self.page_keys(&Action::Target(cmd), api, cx) => {}
            TargetCmd::Expand | TargetCmd::ServicesExpand => {
                if self.surface.expand() {
                    self.surface_rebuild(api, Some(cx));
                }
                self.sync_pins();
            }
            TargetCmd::Collapse | TargetCmd::ServicesCollapse if self.page_collapse() => {}
            TargetCmd::Collapse | TargetCmd::ServicesCollapse => {
                if self.surface.collapse() {
                    self.surface_rebuild(api, Some(cx));
                }
                // MAP-E2: from a service row it went to its host, on the
                // page.
                if self.surface.on_page() {
                    self.page.keys = true;
                }
                self.sync_pins();
            }
            TargetCmd::ExpandAll | TargetCmd::ServicesExpandAll => {
                match self
                    .surface
                    .expand_all_job(snapshot(&self.tree, &self.services))
                {
                    Some(job) => self.send_surface(Box::new(job), api, Some(cx)),
                    None => cx.toast("Nothing to expand", ToastLevel::Info),
                }
                self.sync_pins();
            }
            TargetCmd::CollapseAll | TargetCmd::ServicesCollapseAll => {
                self.surface.collapse_all();
                self.surface_rebuild(api, Some(cx));
            }
            TargetCmd::ToggleRow(i) => {
                self.focus_tree();
                // QA-2210: the row the frame drew, by its key.
                let drawn = self
                    .surface
                    .drawn_row(usize::try_from(i).unwrap_or(usize::MAX));
                if let Some(i) = drawn {
                    if self.surface.toggle(i) {
                        self.surface_rebuild(api, Some(cx));
                    }
                }
                self.sync_pins();
            }
            // QA-2206: a Run ▸ row is an index into the rows of the
            // service the menu was built for; after the tree rebuilt under
            // the open menu and the selection moved, it must not fire at
            // another service.
            TargetCmd::RunEntry(_) | TargetCmd::RunEntryWith(..) => {
                let now = match self.services.selection() {
                    (Some(h), Some(s)) => Some((h.id, s.id)),
                    _ => None,
                };
                if now.is_none() || now != self.run_menu_for {
                    cx.toast(
                        "The selection changed · open the menu again",
                        ToastLevel::Info,
                    );
                    return true;
                }
                return false;
            }
            TargetCmd::MapScrollTo(row) => self.surface.scroll_to(row),
            TargetCmd::MapPeek => self.toggle_peek(cx),
            TargetCmd::MapFocusCard => self.open_card(),
            TargetCmd::MapShowInTraffic => self.show_in_traffic(cx),
            // UA2: a pivot's node still waiting for the tree runs once placed.
            TargetCmd::RunAction if self.run_when_placed() => {}
            TargetCmd::RunAction => {
                let pivot = std::mem::take(&mut self.just_placed);
                self.surface_run(pivot, cx);
            }
            TargetCmd::Include => self.surface_scope(RuleKind::Include, false, api, cx),
            TargetCmd::Exclude => self.surface_scope(RuleKind::Exclude, false, api, cx),
            TargetCmd::IncludeHost => self.surface_scope(RuleKind::Include, true, api, cx),
            TargetCmd::ExcludeHost => self.surface_scope(RuleKind::Exclude, true, api, cx),
            TargetCmd::Filter(t) => {
                if t == TreeToggle::Clear {
                    self.filter_before.clear();
                    if let Some(f) = self.filter.as_mut() {
                        *f = crate::tools::proxy::filter::LineInput::default();
                    }
                }
                self.tree.toggle_filter(t);
                // T14: a chip that changes nothing still answers.
                if t == TreeToggle::InScope && self.tree.filter.is_on(t) && self.scope().is_empty()
                {
                    cx.toast("No scope rules · every item stays", ToastLevel::Info);
                }
                self.surface_rebuild(api, Some(cx));
            }
            // Services-only state chips stay palette rows of their own view.
            _ => return false,
        }
        true
    }

    /// Runs a Target command with no engine (tests).
    #[cfg(test)]
    pub(crate) fn command_for_test(&mut self, cmd: TargetCmd) {
        let mut cx = ToolCx::default();
        self.command(cmd, None, &mut cx);
    }

    /// `{map.peek}` (§9): under 100 cells the peek under the tree; from 100
    /// it moves focus between the tree and the card.
    fn toggle_peek(&mut self, cx: &mut ToolCx) {
        if self.level.has_exchange() {
            if self.surface_panes.focus() == SURF_CARD {
                self.focus_tree();
            } else {
                self.focus_card();
            }
            return;
        }
        if self.surface.peek {
            self.surface.peek = false;
            self.focus_tree();
            return;
        }
        let tall = self
            .tree_area
            .is_none_or(|r| crate::tools::peek::content_rows(r.height.saturating_add(1)).is_some());
        if !tall {
            cx.toast("Too short for a peek", ToastLevel::Info);
            return;
        }
        self.surface.peek = true;
    }

    /// "These requests in Traffic" (§4, G7): the Logger narrowed to the
    /// selected host, service or path.
    fn show_in_traffic(&mut self, cx: &mut ToolCx) {
        let Some(row) = self.surface.selected_row().cloned() else {
            cx.toast("Select a host, service or path first", ToastLevel::Info);
            return;
        };
        if row.req.is_none() {
            cx.toast("No requests here yet", ToastLevel::Info);
            return;
        }
        let Some(filter) = self.surface_filter(&row) else {
            cx.toast("No requests here yet", ToastLevel::Info);
            return;
        };
        cx.request(AppRequest::ShowLoggerFilter(filter.logger_text()));
    }

    /// Why `r` cannot run on the selected row, or `None` when it can
    /// (QA-2226): a scanned host opens its menu (Rescan, Run on its HTTP
    /// services), a scanned service or a path under one opens Run ▸ for
    /// that service; traffic-only rows have nothing to run on.
    pub(super) fn surface_run_blocked(&self) -> Option<&'static str> {
        let Some(row) = self.surface.selected_row() else {
            return Some("Select a host, service or path first");
        };
        let tree = self.surface.tree();
        let scanned = match row.kind {
            RowKind::Host(hi) => tree.hosts.get(hi).is_some_and(|h| h.asset.is_some()),
            RowKind::Service(hi, si)
            | RowKind::Share {
                host: hi, svc: si, ..
            }
            | RowKind::Path {
                host: hi, svc: si, ..
            } => tree
                .hosts
                .get(hi)
                .and_then(|h| h.services.get(si))
                .is_some_and(|s| s.asset.is_some()),
            RowKind::Group(_) | RowKind::More(_) | RowKind::Full => {
                return Some("Select a host, service or path first")
            }
        };
        (!scanned).then_some(RUN_NEEDS_SCAN)
    }

    /// `r` under the Map (QA-2226): the selected row's Run ▸ (see
    /// [`Self::surface_run_blocked`]), else a toast saying what is missing.
    /// With `open_run` (the `→ run a tool on …` pivot) a service's Run list
    /// opens too, or its reason is toasted.
    fn surface_run(&mut self, open_run: bool, cx: &mut ToolCx) {
        let api = super::api_of(cx);
        let m = self.surface_run_menu(api.as_ref().map(|a| a as &dyn TargetApi));
        let mut m = match m {
            Ok(m) => m,
            Err(why) => {
                cx.toast(why, ToastLevel::Info);
                return;
            }
        };
        if open_run {
            m.open_submenu("Run");
        }
        cx.request(AppRequest::OpenOverlay(Box::new(
            crate::app::Overlay::Menu(m),
        )));
    }

    /// The menu `r` opens on the selected row: the Services menu of the
    /// pinned host or service, built as the Services view builds it (the
    /// pin stays, so a Run row still fires at this service after a rebuild,
    /// QA-2206), or why there is none.
    pub(super) fn surface_run_menu(
        &mut self,
        api: Option<&dyn TargetApi>,
    ) -> Result<Menu, &'static str> {
        self.sync_pins();
        if let Some(why) = self.surface_run_blocked() {
            return Err(why);
        }
        // The pinned service's observations and job results: the menu's
        // Replay hits and finding rows read them (ST0.c: the Map never
        // loaded them, so those rows said loading).
        self.services.sync_selected(api);
        let back = self.view;
        self.view = View::Services;
        self.menu_refresh(api);
        let mut m = self.services_menu();
        self.view = back;
        m.chain = self.surface_chain(self.surface_panes.focus());
        m.target = Some(crate::menu::MenuTarget::Keyboard);
        m.select_first();
        Ok(m)
    }

    /// The history filter of a row's requests (QA-2222: the one builder,
    /// [`HistoryFilter::requests_under`], for Show in Traffic, the pivot
    /// rows and the card): every traffic name the row counts (QA-2209,
    /// `host:a,b` matches any of them), the service's port, and a path
    /// row's path (`/` is the root's own rows, QA-2204); a method row (EG5)
    /// adds its method, so its count is what opens (the `OTHER` bucket
    /// names no method a request has, so it opens the whole path).
    pub(super) fn surface_filter(&self, row: &Row) -> Option<HistoryFilter> {
        let tree = self.surface.tree();
        let names = |origins: &mut dyn Iterator<Item = &Origin>| {
            let mut v: Vec<String> = Vec::new();
            for o in origins {
                if !v.iter().any(|h| h.eq_ignore_ascii_case(&o.host)) {
                    v.push(o.host.clone());
                }
            }
            v
        };
        let (hosts, port, path) = match row.kind {
            RowKind::Host(hi) => tree.hosts.get(hi).map(|h| {
                let mut all = h.services.iter().flat_map(|s| s.origins.iter());
                (names(&mut all), None, None)
            }),
            RowKind::Service(hi, si) => {
                let svc = tree.hosts.get(hi).and_then(|h| h.services.get(si));
                svc.map(|s| (names(&mut s.origins.iter()), Some(s.port), None))
            }
            RowKind::Path { .. } => row.at.as_ref().map(|at| {
                (
                    names(&mut at.origins.iter()),
                    at.origins.first().map(|o| o.port),
                    Some(at.path.as_str()),
                )
            }),
            RowKind::Share { .. } | RowKind::Group(_) | RowKind::More(_) | RowKind::Full => None,
        }?;
        if hosts.is_empty() {
            return None;
        }
        let mut f = HistoryFilter::requests_under(&hosts, port, path);
        f.method = row
            .at
            .as_ref()
            .and_then(|at| at.method.clone())
            .filter(|m| m != hexe_core::graph::world::Method::OTHER);
        Some(f)
    }

    /// The scope verbs by node kind (§4: one key, the existing ids): a
    /// scanned host or service through the Services path (every address),
    /// a path or a traffic-only host through the Site map's.
    fn surface_scope(
        &mut self,
        kind: RuleKind,
        host_only: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.sync_pins();
        let Some(row) = self.surface.selected_row().cloned() else {
            cx.toast("Select a host, service or path first", ToastLevel::Info);
            return;
        };
        let asset = match row.kind {
            RowKind::Host(hi) => self.surface.tree().hosts.get(hi).and_then(|h| h.asset),
            RowKind::Service(hi, si) => self
                .surface
                .tree()
                .hosts
                .get(hi)
                .and_then(|h| h.services.get(si))
                .and_then(|s| s.asset)
                .and(self.surface.tree().hosts.get(hi).and_then(|h| h.asset)),
            _ => None,
        };
        match (asset, row.kind) {
            (Some(_), _) => self.scope_host(kind, None, false, NameChoice::Ask, api, cx),
            (None, RowKind::Host(_)) => self.scope_item(kind, true, false, api, cx),
            (None, _) => self.scope_item(kind, host_only, false, api, cx),
        }
    }

    /// An action under the surface view; false if it is not the surface's.
    pub(super) fn surface_dispatch(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        // MAP-SRC: the file browser stands in the rows' and the card's
        // place; a press on the hosts page (or its keys) goes on below.
        if self.browsing() {
            let click = matches!(
                action,
                Action::Click(_) | Action::DoubleClick(_) | Action::TripleClick(_)
            );
            if matches!(action, Action::FocusNext | Action::FocusPrev) {
                self.surface_panes.set_focus(SURF_TREE);
                if self.surface.host_only() {
                    self.page.keys = !self.page.keys;
                }
                return true;
            }
            if (click || !self.keys_on_page()) && self.share_dispatch(action, api, cx) {
                return true;
            }
            if !click && !self.keys_on_page() {
                // Nothing of the hidden rows answers a key.
                return false;
            }
        }
        if self.filter.is_some() && self.surface_filter_key(action, api, cx) {
            return true;
        }
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let double = !matches!(action, Action::Click(_));
                if self.card_click(at, double, api, cx) {
                    return true;
                }
                return self.surface_click(at, double, api, cx);
            }
            // A drag in the opened exchange selects in the viewer it began in.
            Action::Drag { .. } | Action::DragEnd { .. }
                if self.card.exchange || self.card.preview_panes().is_some() =>
            {
                if self.card.exchange {
                    return self.card_dispatch(action, api, cx);
                }
                // A drag that began outside the preview's panes (a
                // splitter) keeps its own routing.
                if self.card_dispatch(action, api, cx) {
                    return true;
                }
            }
            // The preview's switch works from the tree and the card too (a
            // click on it, a message node's `view.*`).
            Action::View(_) | Action::MessageView { .. }
                if self.card.preview_shown && !self.card.exchange =>
            {
                return self.card_dispatch(action, api, cx);
            }
            // A press on the bottom bar of one of the shown messages.
            Action::PaneFind { .. }
                if self.card.exchange || self.card.preview_panes().is_some() =>
            {
                if self.card.exchange {
                    return self.card_dispatch(action, api, cx);
                }
                return self.message_dispatch(action, cx);
            }
            Action::FocusNext | Action::FocusPrev if !self.card.exchange => {
                // Tab order: tree, preview (only while drawn), card;
                // `map.md` section 10 and section 31.7.
                // MAP-E2: the hosts page is the first stop while it is
                // drawn (page, rows, card, preview).
                if self.surface.host_only() && self.page_tab(*action == Action::FocusNext) {
                    return true;
                }
                if self.card_shown() {
                    let preview = self.card.preview_shown;
                    // MAP-E2: from 100 cells the preview stands over the
                    // sections, so it comes first (reading order).
                    let first = super::card_render::preview_first(self);
                    let next = match (self.surface_panes.focus(), action) {
                        (SURF_TREE, Action::FocusNext) if preview && first => SURF_PREVIEW,
                        (SURF_TREE, Action::FocusNext) => SURF_CARD,
                        (SURF_PREVIEW, Action::FocusNext) if first => SURF_CARD,
                        (SURF_PREVIEW, Action::FocusPrev) if first => SURF_TREE,
                        (SURF_PREVIEW, Action::FocusPrev) => SURF_CARD,
                        (SURF_CARD, Action::FocusNext) if preview && !first => SURF_PREVIEW,
                        (SURF_CARD, Action::FocusPrev) if preview && first => SURF_PREVIEW,
                        (SURF_CARD, Action::FocusPrev) => SURF_TREE,
                        (SURF_TREE, Action::FocusPrev) if preview && !first => SURF_PREVIEW,
                        (SURF_TREE, Action::FocusPrev) => SURF_CARD,
                        _ => SURF_TREE,
                    };
                    self.surface_panes.set_focus(next);
                }
                return true;
            }
            _ => {}
        }
        if self.card.exchange || self.surface_panes.focus() != SURF_TREE {
            return self.card_dispatch(action, api, cx);
        }
        // MAP-E2: the keys walk the hosts while they are on the page.
        if self.page_keys(action, api, cx) {
            return true;
        }
        match action {
            Action::ScrollUp => self.surface.move_by(-1),
            Action::ScrollDown => self.surface.move_by(1),
            Action::PageUp => self.surface.page_by(-1),
            Action::PageDown => self.surface.page_by(1),
            Action::ScrollTop => self.surface.select_end(false),
            Action::ScrollBottom => self.surface.select_end(true),
            Action::Search => {
                self.open_filter();
                self.focus_tree();
            }
            Action::Confirm => {
                // QA-2976: Enter on a group header folds or unfolds it, as
                // its arrow click and its menu row do (playtest H1); a
                // header is not an entity, so it never opens an empty card.
                if let Some(i) = self.surface.selected() {
                    if matches!(
                        self.surface.selected_row().map(|r| &r.kind),
                        Some(RowKind::Group(_))
                    ) {
                        if self.surface.toggle(i) {
                            self.surface_rebuild(api, Some(cx));
                        }
                        self.sync_pins();
                        return true;
                    }
                }
                // MAP-SRC: a share opens its file browser.
                if self.share_row().is_some() {
                    self.share_command(super::actions::ShareCmd::Open, api, cx);
                    return true;
                }
                self.open_card()
            }
            Action::Cancel if self.surface.peek => self.surface.peek = false,
            _ => return false,
        }
        self.sync_pins();
        true
    }

    /// Send and copy verbs on the selected row: a path's URL, a scanned
    /// service's URL and example request (the ordinary Services path); the
    /// request verbs need a request, which the node card lists.
    pub(super) fn surface_row_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        // U9: on an endpoint the request verbs act on the card's previewed
        // request (its selected one, else the newest; map.md section 6).
        let endpoint = matches!(
            self.surface.selected_row().map(|r| r.kind),
            Some(RowKind::Path { .. })
        );
        if (endpoint || self.surface_panes.focus() != SURF_TREE)
            && self.card_request_action(action, cx)
        {
            return true;
        }
        let services = self.view == View::Services;
        match action {
            Action::CopyUrl | Action::SendToRecast if services => self.row_action(action, cx),
            Action::CopyUrl => {
                match self.tree.selected_id() {
                    Some(id) => cx.request(AppRequest::Copy {
                        text: self.tree.map().url(id),
                        what: "URL",
                    }),
                    None => cx.toast("Select a path first", ToastLevel::Info),
                }
                true
            }
            // UA2 (MENU-02, MAP-05): with no card to read (under 100 cells
            // it is not loaded) a path sends its newest request, or asks
            // for the URL a tool found, through the ordinary pivot path.
            Action::SendToRecast | Action::SendToRitual if endpoint => {
                self.path_send(*action == Action::SendToRecast, cx);
                true
            }
            // BK 1.1: a path replays its newest request.
            Action::Replay(cmd) if endpoint && cmd.is_from_elsewhere() => {
                match self
                    .surface
                    .selected_row()
                    .and_then(|r| self.path_newest(r))
                {
                    Some(id) => cx.request(AppRequest::ReplayAs {
                        source: Box::new(crate::engine::replay::ReplaySource::Row(id)),
                        identity: *cmd == crate::action::ReplayCmd::IdentityFrom,
                        from: None,
                    }),
                    None => cx.toast("No request seen here yet", ToastLevel::Info),
                }
                true
            }
            Action::SendToRecast
            | Action::SendToRitual
            | Action::CopyAsCurl
            | Action::CopyAsHttp => {
                cx.toast(
                    "Pick a request first · these requests in Traffic list them",
                    ToastLevel::Info,
                );
                true
            }
            _ => false,
        }
    }

    /// The newest request at or below a path row, over every origin it
    /// stands for (the site map's own figure); a method row's newest with
    /// its method (EG5).
    pub(super) fn path_newest(&self, row: &Row) -> Option<hexe_core::history::HistoryId> {
        let at = row.at.as_ref()?;
        let map = self.tree.map();
        at.origins
            .iter()
            .filter_map(|o| map.locate(o, &at.path))
            .filter_map(|id| {
                let n = map.node(id)?;
                match &at.method {
                    Some(m) => n.stats.by_method.get(m).and_then(|c| c.newest),
                    None => n.stats.newest,
                }
            })
            .max()
    }

    /// An unseen path's URL a tool found, the asset host it is on and, when
    /// an API description names it, the method to open it with (OPENAPI: a
    /// method row's own, else the first).
    fn path_found_url(
        &self,
        row: &Row,
    ) -> Option<(String, hexe_core::assets::HostId, Option<Method>)> {
        let at = row.at.as_ref()?;
        let (source, _) = at.found_by.as_ref()?;
        let RowKind::Path { host, .. } = row.kind else {
            return None;
        };
        let host_id = self.surface.tree().hosts.get(host)?.asset?;
        let origin = at.origins.first()?;
        let path = if at.path.is_empty() { "/" } else { &at.path };
        let method = (source == hexe_core::assets::API_SOURCE)
            .then(|| at.method.as_deref().or(at.methods.split(' ').next()))
            .flatten()
            .map(|m| Method::new(m.as_bytes()));
        Some((format!("{}{}", origin.label(), path), host_id, method))
    }

    /// The finding source of a path row (UA2): the request the card
    /// previews, once loaded; `None` off a path row (the ordinary rules).
    pub(super) fn path_finding_source(
        &self,
    ) -> Option<Result<crate::tools::findings::source::FindingSource, &'static str>> {
        let row = self.surface.selected_row()?;
        if !matches!(row.kind, RowKind::Path { .. }) {
            return None;
        }
        if row.req.is_none() {
            return Some(Err("no request here yet"));
        }
        let loaded = self
            .card
            .subject()
            .filter(|_| self.card.current())
            .and_then(|id| self.card.loaded_for(id));
        Some(match loaded {
            Some(l) => Ok(crate::tools::findings::source::from_history(
                &l.record.summary,
                Some(&l.record),
                None,
                "Map",
            )),
            None => Err("open its card first"),
        })
    }

    /// Send to Recast / Ritual on a path row (UA2): its newest request, or
    /// the found URL of an unseen one (in Ritual only what an API description
    /// gives values for).
    fn path_send(&self, recast: bool, cx: &mut ToolCx) {
        use hexe_core::graph::PivotAction;
        let Some(row) = self.surface.selected_row() else {
            return;
        };
        if let Some(id) = self.path_newest(row) {
            let pivot = if recast {
                PivotAction::SendToRecast(id)
            } else {
                PivotAction::SendToRitual(id)
            };
            cx.request(AppRequest::Run(Box::new(Action::Pivot(Box::new(pivot)))));
            return;
        }
        match self.path_found_url(row) {
            Some((url, host_id, method)) if recast => {
                cx.request(AppRequest::Run(Box::new(Action::SendUrlToRecast {
                    url,
                    host_id,
                    method,
                })));
            }
            Some((url, host_id, Some(method))) => {
                cx.request(AppRequest::Run(Box::new(Action::SendUrlToRitual {
                    url,
                    host_id,
                    method,
                })));
            }
            Some(_) => cx.toast(
                "No request here yet · Send to Recast requests it",
                ToastLevel::Info,
            ),
            None => cx.toast("No request here yet", ToastLevel::Info),
        }
    }

    /// The filter field's keys (Enter keeps, Esc restores, `↑ ↓` move).
    fn surface_filter_key(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        use crate::keymap::chord::Key;
        let changed = match action {
            Action::Key(chord)
                if chord.mods == crate::keymap::Mods::NONE && chord.key == Key::Enter =>
            {
                self.close_filter(true);
                return true;
            }
            Action::Key(chord)
                if chord.mods == crate::keymap::Mods::NONE
                    && matches!(chord.key, Key::Up | Key::Down) =>
            {
                self.surface
                    .move_by(if chord.key == Key::Up { -1 } else { 1 });
                self.sync_pins();
                return true;
            }
            Action::Key(chord) => {
                let Some(field) = self.filter.as_mut() else {
                    return false;
                };
                match field.key(chord) {
                    Some(true) => true,
                    Some(false) => return true,
                    None => return false,
                }
            }
            Action::Paste(text) => {
                let first = text.lines().next().unwrap_or_default();
                if let Some(f) = self.filter.as_mut() {
                    f.insert_str(first);
                }
                true
            }
            Action::Cancel => {
                self.close_filter(false);
                self.surface_rebuild(api, Some(cx));
                return true;
            }
            Action::Confirm => {
                self.close_filter(true);
                return true;
            }
            _ => return false,
        };
        if changed {
            let text = self
                .filter
                .as_ref()
                .map(|f| f.text().to_owned())
                .unwrap_or_default();
            // The field shows the key at once; the rows follow when the
            // build answers (QA-2201).
            self.tree.set_text(&text);
            self.surface_rebuild(api, Some(cx));
        }
        true
    }

    /// A click in the surface view.
    fn surface_click(
        &mut self,
        at: &MouseAt,
        double: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        match &at.target {
            Some(HitTarget::Row {
                pane: SURF_TREE,
                row,
                ..
            }) => {
                self.close_filter(true);
                self.focus_tree();
                // QA-2210: the row the frame drew, by its key (a new picture
                // may have landed since).
                let Some(i) = self
                    .surface
                    .drawn_row(usize::try_from(*row).unwrap_or(usize::MAX))
                else {
                    return true;
                };
                // MAP-E2: a host on the page is shown, never folded.
                let paged_host = self.surface.host_only()
                    && self
                        .surface
                        .rows()
                        .get(i)
                        .is_some_and(|r| matches!(r.kind, RowKind::Host(_)));
                let paged_group = self.surface.host_only()
                    && self
                        .surface
                        .rows()
                        .get(i)
                        .is_some_and(|r| matches!(r.kind, RowKind::Group(_)));
                if paged_group {
                    // A group header on the page has no arrow of its own:
                    // a click folds or opens it (a double click once).
                    self.page.keys = true;
                    if double {
                        self.surface.select(i);
                    } else if self.surface.toggle(i) {
                        self.surface_rebuild(api, Some(cx));
                    }
                } else if paged_host {
                    // A click shows the host (it opens if it was folded);
                    // a double click goes into its rows.
                    self.surface.select(i);
                    self.page.keys = true;
                    if self.surface.expand_top() {
                        self.surface_rebuild(api, Some(cx));
                    }
                    if double {
                        self.page_into_rows();
                    }
                } else if double {
                    // U9: a leaf has nothing to toggle; a double click opens
                    // it (the card), as `Enter` does.
                    let leaf = self.surface.rows().get(i).is_some_and(|r| !r.has_children);
                    if leaf {
                        self.surface.select(i);
                        self.sync_pins();
                        if self.share_row().is_some() {
                            self.share_command(super::actions::ShareCmd::Open, api, cx);
                            return true;
                        }
                        self.open_card();
                        return true;
                    }
                    if self.surface.toggle(i) {
                        self.surface_rebuild(api, Some(cx));
                    }
                } else {
                    self.surface.select(i);
                    self.page.keys = self.surface.on_page();
                }
                self.sync_pins();
                true
            }
            Some(HitTarget::Pane { pane, .. }) => {
                if *pane == SURF_CARD {
                    self.close_filter(true);
                    self.focus_card();
                } else {
                    self.focus_tree();
                }
                true
            }
            _ => false,
        }
    }

    /// A press that selects (the app's `point_at`).
    pub(super) fn surface_point(&mut self, at: &MouseAt) {
        if let Some(HitTarget::Row {
            pane: SURF_TREE,
            row,
            ..
        }) = &at.target
        {
            if let Some(i) = self
                .surface
                .drawn_row(usize::try_from(*row).unwrap_or(usize::MAX))
            {
                self.surface.select(i);
            }
            self.sync_pins();
        }
        // Playtest I3: a right click on a certificate name of the card
        // selects it (its menu is that row's); any other card row keeps
        // the tree's menu.
        if let Some(HitTarget::Row {
            pane: SURF_CARD,
            row,
            ..
        }) = &at.target
        {
            let (gen, i) = super::card::row_of_hit(*row);
            let Some(i) = self.card.remap(gen, i) else {
                return;
            };
            let is_name = matches!(
                self.card
                    .shown
                    .as_ref()
                    .and_then(|s| s.lines.get(i))
                    .and_then(Line::act),
                Some(Act::CertName { .. })
            );
            if is_name && self.card.select(i) {
                self.close_filter(true);
                self.surface_panes.set_focus(SURF_CARD);
            }
        }
    }

    /// Engine notices for the surface (after the ordinary handling).
    pub(super) fn surface_notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let now = cx.now();
        match notice {
            // A pending row's end changes its counts too (CQ-5).
            // Not before the tab was first drawn (`drawn`): its first
            // frame builds the rows.
            EngineNotice::HistoryAdded { .. } | EngineNotice::HistoryUpdated { .. } => {
                if self.drawn {
                    self.surface.touch(now);
                }
            }
            EngineNotice::FindingsChanged(_) | EngineNotice::FindingsResync => {
                self.surface.findings_changed(now);
                self.card_invalidate();
            }
            EngineNotice::Surface { request, result } => {
                if let Some(found) = self.surface.on_extras(*request, result) {
                    // The discovered endpoints go into the map off the UI
                    // thread (QA-2201); the map that comes back rebuilds.
                    if let Some(x) = found {
                        self.tree.discover_found(x, api);
                    }
                    self.surface_rebuild(api, Some(cx));
                    // A change while this read ran asks again (QA-2220).
                    self.surface.want_extras(api);
                }
            }
            EngineNotice::SurfaceRows { request, result } => match result {
                Ok(built) => {
                    if let Some(l) = self.surface.on_built(*request, built.clone()) {
                        self.surface_landed(l, api, Some(cx));
                    }
                }
                Err(_) => self.surface.on_build_failed(*request),
            },
            EngineNotice::JobImported { .. } | EngineNotice::BrowserCaptured(_) => {
                self.surface.extras_stale();
                self.surface.want_extras(api);
                self.surface_rebuild(api, Some(cx));
                self.card_invalidate();
            }
            EngineNotice::JobChanged(job) if job.state.is_finished() => {
                // An ffuf run may have filed URLs.
                self.surface.extras_stale();
                self.surface.want_extras(api);
                self.card_invalidate();
            }
            EngineNotice::Sitemap { .. } if !self.drawn => {}
            EngineNotice::Sitemap { .. } => self.surface_rebuild(api, Some(cx)),
            EngineNotice::ScopeChanged
            | EngineNotice::Assets { .. }
            | EngineNotice::HistoryChanged { .. }
            | EngineNotice::Resync(_) => {
                self.surface_rebuild(api, Some(cx));
                self.card_invalidate();
            }
            _ => {}
        }
    }

    /// The tick: the debounced row refresh, the findings re-read and the
    /// slow-build mark.
    pub(super) fn surface_tick(
        &mut self,
        now: Instant,
        api: Option<&dyn TargetApi>,
        cx: Option<&mut ToolCx>,
    ) {
        self.surface.want_extras(api);
        if self.surface.tick(now, api) {
            self.surface_rebuild(api, cx);
        }
    }

    /// The surface's focus chain.
    pub(super) fn surface_chain(&self, pane: usize) -> Vec<Context> {
        match pane {
            // A find field of the shown message has the keys.
            _ if (self.card.exchange || pane == SURF_PREVIEW) && self.bar_typing() => {
                vec![Context::TextInput, Context::Target]
            }
            // The preview's panes take the editor's keys as the opened
            // exchange's do.
            _ if self.card.exchange
                || (pane == SURF_PREVIEW && self.card.preview_panes().is_some()) =>
            {
                vec![
                    Context::Editor,
                    Context::MapCard,
                    Context::List,
                    Context::Target,
                ]
            }
            SURF_CARD | SURF_PREVIEW => vec![Context::MapCard, Context::List, Context::Target],
            _ if self.filter.is_some() || self.share_typing() => vec![
                Context::TextInput,
                Context::MapTree,
                Context::List,
                Context::Sitemap,
                Context::Services,
                Context::Target,
            ],
            _ => vec![
                Context::MapTree,
                Context::List,
                Context::Sitemap,
                Context::Services,
                Context::Target,
            ],
        }
    }

    /// The surface's status hints (§5).
    pub(super) fn surface_hints(&self) -> &'static [Hint] {
        if self.filter.is_some() || self.share_typing() {
            return super::FIELD_HINTS;
        }
        if self.browsing() && !self.keys_on_page() {
            return super::SHARE_HINTS;
        }
        if self.card.exchange {
            return SURFACE_EXCHANGE_HINTS;
        }
        if self.surface_panes.focus() == SURF_PREVIEW {
            return SURFACE_PREVIEW_HINTS;
        }
        if self.surface_panes.focus() == SURF_CARD {
            return self.card_hints();
        }
        // QA-3084: with the keys on the hosts page the line says what
        // they do there.
        if self.keys_on_page()
            && self
                .surface
                .selected_row()
                .is_none_or(|r| !matches!(r.kind, RowKind::Group(_)))
        {
            return super::PAGE_HINTS;
        }
        // ST0 (U6): with no host there is nothing to open or peek; the
        // empty Map offers what fills it (`n scan · i import`).
        if self.surface.host_count() == 0 {
            return super::EMPTY_SERVICE_HINTS;
        }
        // QA H1: on a group header the line names what Enter does to it.
        if let Some(r) = self
            .surface
            .selected_row()
            .filter(|r| matches!(r.kind, RowKind::Group(_)))
        {
            return if r.expanded {
                GROUP_OPEN_HINTS
            } else {
                GROUP_CLOSED_HINTS
            };
        }
        // ST0.d (QA-2776): while a batch runs, `stop batch` leads.
        if self.batch.running_tool().is_some() {
            return match (self.level.has_exchange(), self.surface.peek) {
                (true, _) => super::SURFACE_BATCH_HINTS,
                (false, true) => super::SURFACE_BATCH_PEEK_HINTS,
                (false, false) => super::SURFACE_BATCH_NARROW_HINTS,
            };
        }
        // QA-2226: `run` is not advertised where it cannot run.
        let run = self.surface_run_blocked().is_none();
        // ST0.d (QA-2776): a service whose results can make a finding
        // offers it (its results are scanned, so `run` is offered too).
        let service = self
            .surface
            .selected_row()
            .is_some_and(|r| matches!(r.kind, RowKind::Service(..)));
        if service && run && crate::tools::Sources::finding_source(self).is_ok() {
            return match (self.level.has_exchange(), self.surface.peek) {
                (true, _) => super::SURFACE_TREE_FINDING_HINTS,
                (false, true) => super::SURFACE_PEEK_FINDING_HINTS,
                (false, false) => super::SURFACE_NARROW_FINDING_HINTS,
            };
        }
        // UA2 (MAP-05): a path with requests leads with its pivots.
        let path = self
            .surface
            .selected_row()
            .is_some_and(|r| matches!(r.kind, RowKind::Path { .. }) && r.req.is_some());
        if path && !self.surface.peek {
            return match (self.level.has_exchange(), run) {
                (true, true) => SURFACE_PATH_HINTS,
                (true, false) => SURFACE_PATH_HINTS_NO_RUN,
                (false, true) => SURFACE_PATH_NARROW_HINTS,
                (false, false) => SURFACE_PATH_NARROW_HINTS_NO_RUN,
            };
        }
        match (self.level.has_exchange(), self.surface.peek, run) {
            (true, _, true) => SURFACE_TREE_HINTS,
            (true, _, false) => SURFACE_TREE_HINTS_NO_RUN,
            (false, true, true) => SURFACE_PEEK_HINTS,
            (false, true, false) => SURFACE_PEEK_HINTS_NO_RUN,
            (false, false, true) => SURFACE_NARROW_HINTS,
            (false, false, false) => SURFACE_NARROW_HINTS_NO_RUN,
        }
    }

    /// The selected row as an old graph node: a host, a service, or a
    /// path's endpoint (a method row too: [`Self::card_ref`] narrows it to
    /// the method's own endpoint for the card, the pivot popup and the
    /// Space menu's title).
    pub(super) fn surface_graph_node(&self) -> Option<hexe_core::graph::NodeId> {
        use hexe_core::graph::NodeId;
        let row = self.surface.selected_row()?;
        let tree = self.surface.tree();
        let name = |hi: usize| {
            tree.hosts.get(hi).map(|h| {
                h.services
                    .iter()
                    .find_map(|s| s.origins.first().map(|o| o.host.clone()))
                    .unwrap_or_else(|| h.label.clone())
            })
        };
        match row.kind {
            RowKind::Host(hi) => name(hi).map(NodeId::Host),
            RowKind::Service(hi, si)
            | RowKind::Share {
                host: hi, svc: si, ..
            } => {
                let port = tree.hosts.get(hi)?.services.get(si)?.port;
                Some(NodeId::Service {
                    host: name(hi)?,
                    port,
                })
            }
            RowKind::Path { .. } => {
                let at = row.at.as_ref()?;
                // QA-2227: the root row is `/` (its own rows, QA-2204).
                let path = match at.path.as_str() {
                    "" => "/".to_owned(),
                    p => p.to_owned(),
                };
                Some(NodeId::Endpoint {
                    origin: at.origins.first()?.label(),
                    path,
                })
            }
            RowKind::Group(_) | RowKind::More(_) | RowKind::Full => None,
        }
    }

    /// QA-2222: a path row's "requests under" pivot opens exactly what Show
    /// in Traffic opens ([`Self::surface_filter`]); with several traffic
    /// names (the engine counted one) its count is the row's.
    pub(super) fn surface_adjust_pivots(
        &self,
        entity: &hexe_core::graph::view::EntityRef,
        pivots: &mut [hexe_core::graph::Pivot],
    ) {
        use hexe_core::graph::{Count, PivotAction};
        if self.card_ref().as_ref() != Some(entity) {
            return;
        }
        let Some(row) = self.surface.selected_row() else {
            return;
        };
        if !matches!(row.kind, RowKind::Path { .. }) {
            return;
        }
        let Some(want) = self.surface_filter(row) else {
            return;
        };
        for p in pivots.iter_mut() {
            let PivotAction::FilterHistory(f) = &mut p.action else {
                continue;
            };
            if f.path_prefix.is_none() || f.path_prefix != want.path_prefix {
                continue;
            }
            // A method row (EG5) counts its own method's rows.
            if !want.also_hosts.is_empty() || want.method.is_some() {
                if let Some(n) = row.req.and_then(|n| usize::try_from(n).ok()) {
                    p.count = Some(Count::Exact(n));
                }
            }
            *f = want.clone();
        }
    }

    /// The selected row's menu (§4): Scope, Run ▸ for a scanned service,
    /// Show in Traffic, Copy, Expand / Collapse (the pivot section is the
    /// app's, first).
    pub(super) fn surface_menu(&self) -> Option<Menu> {
        let row = self.surface.selected_row()?;
        if matches!(row.kind, RowKind::More(_) | RowKind::Full) {
            return None;
        }
        // Playtest H1: a group header opens and closes, nothing else.
        if let RowKind::Group(_) = row.kind {
            let (cmd, label) = if row.expanded {
                (TargetCmd::Collapse, "Collapse group")
            } else {
                (TargetCmd::Expand, "Expand group")
            };
            return Some(Menu::new(vec![Item::new(Action::Target(cmd))
                .label(label)
                .into()]));
        }
        let remove = match self.removable(self.scope()) {
            Ok(_) => None,
            Err(why) => Some(why.reason()),
        };
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::Target(TargetCmd::Include))
                .label("Include in scope")
                .into(),
            Item::new(Action::Target(TargetCmd::Exclude))
                .label("Exclude from scope")
                .into(),
            Item::new(Action::Target(TargetCmd::RemoveFromScope))
                .label("Remove from scope…")
                .enabled_if(remove.is_none(), remove.unwrap_or("no rule added it"))
                .into(),
            self.undo_entry(),
            Entry::Separator,
        ];
        match (self.services.selection(), row.kind) {
            ((Some(h), Some(s)), RowKind::Service(..) | RowKind::Path { .. }) => {
                entries.extend(self.run.group(h, s));
            }
            _ => entries.push(
                Item::new(Action::Target(TargetCmd::RunAction))
                    .label("Run ▸")
                    .enabled_if(false, "for a scanned service")
                    .into(),
            ),
        }
        // UA2 (MENU-02, MAP-05): a path's way to a ready request, its
        // newest one (or, unseen, the URL a tool found) in a preloaded tab.
        if let RowKind::Path { .. } = row.kind {
            if row.req.is_some() {
                entries.push(Item::new(Action::SendToRecast).into());
                entries.push(Item::new(Action::SendToRitual).into());
                // One row: the menu is long, and the view makes identities.
                entries.extend(crate::menu::replay_entries(None).into_iter().take(1));
            } else if let Some((_, _, method)) = self.path_found_url(row) {
                entries.push(
                    Item::new(Action::SendToRecast)
                        .label(match method {
                            Some(_) => "Open it in Recast",
                            None => "Request it in Recast",
                        })
                        .into(),
                );
                if method.is_some() {
                    entries.push(
                        Item::new(Action::SendToRitual)
                            .label("Open it in Ritual")
                            .into(),
                    );
                }
            }
        }
        entries.push(
            Item::new(Action::Target(TargetCmd::MapShowInTraffic))
                .label("Show these requests in Traffic")
                .enabled_if(row.req.is_some(), "no requests yet")
                .into(),
        );
        entries.push(Entry::Separator);
        let path_row = matches!(row.kind, RowKind::Path { .. });
        entries.push(
            Item::new(Action::CopyUrl)
                .label("Copy URL")
                .enabled_if(path_row, "for a path")
                .into(),
        );
        if matches!(row.kind, RowKind::Host(_) | RowKind::Service(..))
            && self.services.selection().0.is_some()
        {
            entries.push(
                Item::new(Action::Target(TargetCmd::ServicesCopyHost))
                    .label("Copy address")
                    .into(),
            );
        }
        // Playtest J1: remove the row (asks), and the one undo.
        entries.push(Entry::Separator);
        // One row for the three (the menu is long at 80×24).
        entries.push(
            crate::menu::Submenu::new(
                super::remove::MENU_GROUP,
                vec![
                    Item::new(Action::Target(TargetCmd::MapRemove))
                        .label(super::remove::MENU_REMOVE)
                        .into(),
                    Item::new(Action::Target(TargetCmd::MapRemoveMatching))
                        .label(super::remove::MENU_REMOVE_MATCHING)
                        .into(),
                    Item::new(Action::Target(TargetCmd::MapRestore))
                        .label(super::remove::MENU_RESTORE)
                        .enabled_if(self.can_restore, super::remove::NOTHING_TO_RESTORE)
                        .into(),
                    Item::new(Action::Target(TargetCmd::MapRestoreRemoved))
                        .label(super::remove::MENU_RESTORE_REMOVED)
                        .into(),
                ],
            )
            .into(),
        );
        entries.push(Entry::Separator);
        entries.push(
            Item::new(Action::Target(TargetCmd::ExpandAll))
                .label("Expand everything below")
                .enabled_if(row.has_children, "nothing below")
                .into(),
        );
        entries.push(
            Item::new(Action::Target(TargetCmd::CollapseAll))
                .label("Collapse the whole map")
                .into(),
        );
        // ST0.d (QA-2776): any service with discovered URLs offers them
        // (an SMB service's ffuf hits too), an HTTP one always.
        if let RowKind::Service(..) = row.kind {
            if let (Some(_), Some(s)) = self.services.selection() {
                // The card says so before the service's results load.
                let urls = self.card.lists_urls()
                    || self
                        .services
                        .results(s.id)
                        .is_some_and(|r| !r.urls.is_empty());
                if urls || super::services::text::is_http(s) {
                    entries.push(
                        Item::new(Action::Target(TargetCmd::UrlsOpen))
                            .label("Show discovered URLs")
                            .into(),
                    );
                }
            }
        }
        Some(Menu::new(entries))
    }

    /// The Space menu's Act rows for the selection (§6): the Map's five.
    pub(super) fn surface_act_rows(&self) -> Vec<(Action, &'static str)> {
        // UA2 (MAP-05): a path row leads with its sends (host and service
        // rows have no single request to send).
        let path = self
            .surface
            .selected_row()
            .is_some_and(|r| matches!(r.kind, RowKind::Path { .. }));
        let mut rows = Vec::new();
        if path {
            rows.push((Action::SendToRecast, "recast"));
            rows.push((Action::SendToRitual, "ritual"));
        }
        rows.extend([
            (Action::Target(TargetCmd::Include), "include"),
            (Action::Target(TargetCmd::Exclude), "exclude"),
            (Action::Target(TargetCmd::RunAction), "run ▸"),
            (Action::Target(TargetCmd::MapShowInTraffic), "in Traffic"),
        ]);
        rows
    }
}

/// A short name of `node` for the card's trail.
fn node_title(node: &NodeId) -> String {
    match node {
        NodeId::Request(r) => format!("request {r}"),
        NodeId::Host(h) => h.clone(),
        NodeId::Service { host, port } => format!("{host}:{port}"),
        NodeId::Endpoint { path, .. } if path.is_empty() => "/".to_owned(),
        NodeId::Endpoint { path, .. } => path.clone(),
        NodeId::ParamName(n) => format!("param {n}"),
        NodeId::ParamValue { name, value } => format!("{name}={value}"),
        NodeId::Cookie(n) => format!("cookie {n}"),
        NodeId::Jwt(_) => "JWT".to_owned(),
        NodeId::Cred(k) => format!("credential {k}"),
        NodeId::Finding(f) => format!("finding {f}"),
        NodeId::InsertionPoint { taxonomy, .. } => taxonomy.clone(),
        NodeId::Session(s) => format!("session {s}"),
    }
}
