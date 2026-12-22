//! The site map model under the Map: the map (`hexe_core::sitemap`), its
//! scope marks, the Map's filter and the item the Map's tree selected.
//!
//! # Keeping the map current
//!
//! The map is built by the engine ([`TargetApi::rebuild`]) and then kept
//! current here from `HistoryAdded` notices (an insert is O(depth)). While
//! a rebuild or a rescope is in flight, new rows are inserted into the
//! shown map *and* remembered (up to [`BUFFER_MAX`]); when the new map
//! arrives they are inserted into it too (the map ignores rows it already
//! has), so nothing that arrived meanwhile is lost. Past the bound another
//! rebuild follows.
//!
//! # Scope marks
//!
//! After a scope change the marks are recomputed: on the UI thread for
//! maps of at most [`INLINE_RESCOPE`] nodes (a few milliseconds), else by
//! the engine on a copy ([`TargetApi::rescope`]). A map that arrives for
//! an older scope is rescoped again.
//!
//! # Under the Map
//!
//! The Map's surface tree draws the map (ST0.c removed the old Site map
//! rows): it selects items itself and pins the one it selected here
//! ([`Tree::pin`]) so the scope verbs act on it. Live inserts are
//! debounced by [`ROWS_DEBOUNCE`]. The surface tree's off-thread row build
//! holds a share of the map for a moment; a row recorded meanwhile waits in
//! the replay buffer (up to [`BUFFER_MAX`]) instead of copying the map on
//! the UI thread (QA-2201).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::history::HistorySummary;
use hexe_core::sitemap::{NodeId, Origin, ScopeView, SiteMap};

use super::actions::TreeToggle;
use super::api::TargetApi;
use crate::engine::RequestId;

/// Rows remembered while a rebuild is in flight.
pub const BUFFER_MAX: usize = 20_000;
/// Ticks rows wait for a shared map before it is copied anyway (U9: a map
/// someone keeps holding, a notice kept by a test harness or a slow build,
/// never strands the rows; at most this many debounces, 100 ms each). With
/// an engine the copy is made **off the UI thread** (QA-2255: the rows go
/// to a rescope of the shown map on the blocking pool and are replayed
/// into the copy it brings back); only without one (tests) is it inline.
pub const REPLAY_PATIENCE: u8 = 5;
/// Largest map rescoped on the UI thread.
pub const INLINE_RESCOPE: usize = 4_096;
/// Live rows go into the map at most this often.
pub const ROWS_DEBOUNCE: Duration = Duration::from_millis(100);

/// An item as it survives a rebuild: its origin and path.
pub type NodeKey = (Origin, String);

/// What the site map shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeFilter {
    /// Case-insensitive substring of an item's label; matches show with
    /// the items above and below them.
    pub text: String,
    /// Only items in scope (and the ones above them).
    pub in_scope: bool,
    /// Hide items whose every request answered 404.
    pub hide_404: bool,
    /// Hide items whose every response is a static asset.
    pub hide_static: bool,
    /// The kinds of service that are unchecked on the hosts page (a
    /// [`super::kinds::Kind::bit`] each): their services are hidden, and a
    /// host left with none.
    pub kinds_off: u8,
    /// Which paths show: all, the visited ones, the ones only found.
    pub seen: super::kinds::Seen,
}

impl TreeFilter {
    /// True when anything narrows the tree.
    pub fn is_active(&self) -> bool {
        !self.text.trim().is_empty()
            || self.in_scope
            || self.hide_404
            || self.hide_static
            || self.kinds_off != 0
            || self.seen != super::kinds::Seen::All
    }

    /// True when services of `kind` show.
    pub fn kind_on(&self, kind: super::kinds::Kind) -> bool {
        self.kinds_off & kind.bit() == 0
    }

    /// Applies a toggle (`Clear` resets everything, text included).
    pub fn toggle(&mut self, t: TreeToggle) {
        match t {
            TreeToggle::InScope => self.in_scope = !self.in_scope,
            TreeToggle::Hide404 => self.hide_404 = !self.hide_404,
            TreeToggle::HideStatic => self.hide_static = !self.hide_static,
            TreeToggle::Clear => *self = Self::default(),
        }
    }

    /// True if toggle `t` is on (chip styling).
    pub fn is_on(&self, t: TreeToggle) -> bool {
        match t {
            TreeToggle::InScope => self.in_scope,
            TreeToggle::Hide404 => self.hide_404,
            TreeToggle::HideStatic => self.hide_static,
            TreeToggle::Clear => false,
        }
    }

    /// The text and the chips that narrow which services show, as one line
    /// (`name:http in scope`; empty with no filter): the batch pick list's
    /// title (ST0.d). `hide:404` and `hide:static` hide paths, never a
    /// service, so they are left out.
    pub fn describe_services(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        let text = self.text.trim();
        if !text.is_empty() {
            parts.push(text);
        }
        if self.in_scope {
            parts.push("in scope");
        }
        parts.join(" ")
    }
}

/// A rebuild or rescope in flight.
#[derive(Debug)]
struct Pending {
    id: RequestId,
    /// The scope generation it was asked under.
    gen: u64,
    /// Rows that arrived since.
    buffer: Vec<HistorySummary>,
    /// More rows arrived than [`BUFFER_MAX`].
    overflow: bool,
    /// A rebuild from the history (the Map's discovered endpoints go back
    /// into what it brings).
    rebuild: bool,
}

/// The tree model. See the [module docs](self).
#[derive(Debug)]
pub struct Tree {
    map: Arc<SiteMap>,
    view: ScopeView,
    /// What the Map shows.
    pub filter: TreeFilter,
    due: Option<Instant>,
    pending: Option<Pending>,
    /// Rows to insert into a map that just arrived (see [`Tree::on_map`]).
    replay: Vec<HistorySummary>,
    /// Ticks the replay waited for the shared map (see [`REPLAY_PATIENCE`]).
    replay_waited: u8,
    rebuild_again: bool,
    scope_gen: u64,
    loaded: bool,
    error: Option<String>,
    /// URLs tools found (L6), kept as `◌` nodes across rebuilds; at most
    /// [`MAX_DISCOVERED`].
    discovered: Vec<NodeKey>,
    discovered_set: HashSet<NodeKey>,
    /// A new map arrived: put the discovered nodes back on the next tick.
    rediscover: bool,
    /// The item the Map's surface tree pinned (U8, [`Tree::pin`]).
    pinned: Option<Option<NodeKey>>,
    /// Bumped whenever the map is replaced or copied (not by an in-place
    /// insert): what the Map's join is keyed by.
    map_gen: u64,
    /// The Map's discovered endpoints (U8), put into the map by the engine
    /// off the UI thread ([`Tree::discover_found`]).
    found: Option<Arc<hexe_core::surface::SurfaceExtras>>,
    /// They go (again) into the map once the request in flight lands.
    found_due: bool,
}

/// Most discovered URLs the tree keeps as `◌` nodes.
pub const MAX_DISCOVERED: usize = 50_000;

impl Default for Tree {
    fn default() -> Self {
        Self {
            map: Arc::new(SiteMap::new()),
            view: ScopeView::default(),
            filter: TreeFilter::default(),
            due: None,
            pending: None,
            replay: Vec::new(),
            replay_waited: 0,
            rebuild_again: false,
            scope_gen: 0,
            loaded: false,
            error: None,
            discovered: Vec::new(),
            discovered_set: HashSet::new(),
            rediscover: false,
            pinned: None,
            map_gen: 0,
            found: None,
            found_due: false,
        }
    }
}

impl Tree {
    // ---- read access -----------------------------------------------------

    /// The map.
    pub fn map(&self) -> &SiteMap {
        &self.map
    }

    /// The map as shared (the Map's off-thread row build reads it).
    pub fn map_arc(&self) -> Arc<SiteMap> {
        Arc::clone(&self.map)
    }

    /// Bumped whenever the map is replaced (a rebuild, a rescope, a copy):
    /// equal generations and equal root counts mean the same origins.
    pub fn map_gen(&self) -> u64 {
        self.map_gen
    }

    /// The map, for writing: a shared map is copied (and its generation
    /// bumped, since it is another map then).
    fn map_mut(&mut self) -> &mut SiteMap {
        if Arc::strong_count(&self.map) > 1 {
            self.map_gen += 1;
        }
        Arc::make_mut(&mut self.map)
    }

    /// The scope the marks were computed with.
    pub fn view(&self) -> &ScopeView {
        &self.view
    }

    /// Bumped by every scope change ([`Tree::on_scope`]): what a cache of
    /// scope readings is keyed by.
    pub fn scope_gen(&self) -> u64 {
        self.scope_gen
    }

    /// Visible rows.
    /// The item the Map's surface tree selected ([`Tree::pin`]).
    pub fn selected_id(&self) -> Option<NodeId> {
        let (o, p) = self.pinned.as_ref()?.as_ref()?;
        self.map.locate(o, p)
    }

    /// U8: the Map lens's surface tree selects site map items itself (a
    /// path, or a traffic host's origin); the scope verbs and menus that
    /// read [`Tree::selected_id`] act on that item (`Some(None)` and
    /// `None`: on nothing).
    pub fn pin(&mut self, key: Option<Option<NodeKey>>) {
        self.pinned = key;
    }

    /// True once a map has arrived (or failed to).
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// True while a rebuild or rescope is in flight.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// The last rebuild error.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// When [`Tree::tick`] wants to run.
    pub fn deadline(&self) -> Option<Instant> {
        self.due
    }

    // ---- the map ---------------------------------------------------------

    /// Asks for a new map (or for another one once the one in flight
    /// lands).
    pub fn request_rebuild(&mut self, api: Option<&dyn TargetApi>) {
        let Some(api) = api else { return };
        if self.pending.is_some() {
            self.rebuild_again = true;
            return;
        }
        self.rebuild_again = false;
        self.pending = Some(Pending {
            id: api.rebuild(),
            gen: self.scope_gen,
            buffer: Vec::new(),
            overflow: false,
            rebuild: true,
        });
    }

    /// A map arrived; false if it was not for this tree. The rows that
    /// arrived meanwhile are inserted on the next tick (once the notice,
    /// which shares the map, is gone, so the insert does not copy it).
    pub fn on_map(
        &mut self,
        request: RequestId,
        result: &Result<Arc<SiteMap>, String>,
        api: Option<&dyn TargetApi>,
        now: Instant,
    ) -> bool {
        if self.pending.as_ref().is_none_or(|p| p.id != request) {
            return false;
        }
        let Some(pending) = self.pending.take() else {
            return false;
        };
        self.loaded = true;
        // The rows that arrived while it was made, after those that were
        // already waiting for a shared map when it was asked for: a copy
        // (the discovered endpoints, a rescope) does not have those, and
        // dropping them left the map short until the next rebuild (ST0.c).
        // Rows a rebuilt map already has are ignored by the insert.
        let mut rows = std::mem::take(&mut self.replay);
        rows.extend(pending.buffer);
        rows.sort_by_key(|r| r.id);
        rows.dedup_by_key(|r| r.id);
        self.replay = rows;
        match result {
            Ok(map) => {
                self.error = None;
                self.map = map.clone();
                self.map_gen += 1;
                self.rediscover = !self.discovered.is_empty();
            }
            Err(e) => {
                // Rows not yet in the shown map (see `on_added`) go into
                // it; those it has are ignored.
                self.error = Some(e.clone());
            }
        }
        if pending.rebuild && self.found.is_some() {
            self.found_due = true;
        }
        if pending.overflow || self.rebuild_again {
            self.request_rebuild(api);
        } else if pending.gen != self.scope_gen {
            self.rescope(api);
        } else if self.found_due {
            self.send_found(api);
        }
        self.due = None;
        if !self.replay.is_empty() || self.rediscover {
            self.due = Some(now);
        }
        true
    }

    /// Inserts the rows that arrived while the shown map was built (or
    /// while the Map's row build shared it); false when the map is still
    /// shared and the buffer has room, so they wait for a later tick
    /// instead of copying it (QA-2201).
    /// `tick`: a debounce passed (only those count towards
    /// [`REPLAY_PATIENCE`]; a live row arriving is not a wait).
    fn apply_replay(&mut self, api: Option<&dyn TargetApi>, tick: bool) -> bool {
        if self.replay.is_empty() && !self.rediscover {
            return true;
        }
        let shared = Arc::strong_count(&self.map) > 1;
        if shared && self.replay.len() < BUFFER_MAX && self.replay_waited < REPLAY_PATIENCE {
            if tick {
                self.replay_waited += 1;
            }
            return false;
        }
        if shared {
            // QA-2255: patience ran out, or the buffer is full, while the
            // map is still shared. Copying it here would clone the whole
            // map on the UI thread; the engine copies it instead.
            if api.is_some_and(|a| self.offload_replay(a)) {
                return false;
            }
        }
        self.replay_waited = 0;
        let view = self.view.clone();
        if self.rediscover {
            self.rediscover = false;
            let found = std::mem::take(&mut self.discovered);
            let map = self.map_mut();
            for (o, p) in &found {
                map.discover(o, p, &view);
            }
            self.discovered = found;
        }
        if self.replay.is_empty() {
            return true;
        }
        let rows = std::mem::take(&mut self.replay);
        let map = self.map_mut();
        for s in &rows {
            map.insert(s, &view);
        }
        true
    }

    /// The waiting rows go **into** a copy of the shown map made off the
    /// UI thread (the engine inserts them; answered through
    /// [`Tree::on_map`]), so a build that holds the new map at once cannot
    /// keep them out again (each round makes progress); with a rebuild,
    /// rescope or discover already in flight they join its buffer, oldest
    /// first. False when there is no engine to copy it (the caller copies
    /// it inline then).
    fn offload_replay(&mut self, api: &dyn TargetApi) -> bool {
        if self.pending.is_none() {
            let rows = std::mem::take(&mut self.replay);
            match api.replay_into(self.map.clone(), rows.clone(), self.view.clone()) {
                Some(id) => {
                    self.replay_waited = 0;
                    // `on_map` puts the discovered nodes back into the copy.
                    self.rediscover = false;
                    self.pending = Some(Pending {
                        id,
                        gen: self.scope_gen,
                        buffer: Vec::new(),
                        overflow: false,
                        rebuild: false,
                    });
                    return true;
                }
                None => {
                    self.replay = rows;
                    return false;
                }
            }
        }
        self.replay_waited = 0;
        let rows = std::mem::take(&mut self.replay);
        // `on_map` puts the discovered nodes back into what comes back.
        self.rediscover = false;
        match self.pending.as_mut() {
            Some(p) => {
                let mut rows = rows;
                rows.append(&mut p.buffer);
                // Oldest first: the map ignores a row below its newest.
                rows.sort_by_key(|r| r.id);
                rows.dedup_by_key(|r| r.id);
                if rows.len() > BUFFER_MAX {
                    rows.truncate(BUFFER_MAX);
                    p.overflow = true;
                }
                p.buffer = rows;
            }
            None => self.replay = rows,
        }
        true
    }

    /// True while live rows wait for the shared map (tests).
    #[cfg(test)]
    pub fn replay_waiting(&self) -> usize {
        self.replay.len()
    }

    /// A row was recorded (tests: no engine).
    #[cfg(test)]
    pub fn on_added(&mut self, s: &HistorySummary, now: Instant) {
        self.on_added_with(s, now, None);
    }

    /// [`Tree::on_added`] with the engine, so a map shared too long is
    /// copied off the UI thread (QA-2255).
    pub fn on_added_with(&mut self, s: &HistorySummary, now: Instant, api: Option<&dyn TargetApi>) {
        // Older rows first: the map ignores rows below its newest.
        let applied = self.apply_replay(api, false);
        if let Some(p) = self.pending.as_mut() {
            if p.buffer.len() < BUFFER_MAX {
                p.buffer.push(s.clone());
            } else {
                p.overflow = true;
            }
            // A rescope in flight shares the shown map: inserting now would
            // copy all of it on the UI thread. The row is replayed into
            // the copy that comes back (or the rebuild after an overflow).
            if Arc::strong_count(&self.map) > 1 {
                return;
            }
        }
        // QA-2201: the Map's row build shares the map for a moment; the
        // row waits (in order, after any still waiting) for the next tick
        // instead of copying the whole map here.
        if !applied || (Arc::strong_count(&self.map) > 1 && self.replay.len() < BUFFER_MAX) {
            self.replay.push(s.clone());
            if self.due.is_none() {
                self.due = Some(now + ROWS_DEBOUNCE);
            }
            return;
        }
        let view = self.view.clone();
        if self.map_mut().insert(s, &view) && self.due.is_none() {
            self.due = Some(now + ROWS_DEBOUNCE);
        }
    }

    /// The scope changed to `view`: marks are recomputed.
    pub fn on_scope(&mut self, view: ScopeView, api: Option<&dyn TargetApi>) {
        self.view = view;
        self.scope_gen += 1;
        self.rescope(api);
        self.due = None;
    }

    fn rescope(&mut self, api: Option<&dyn TargetApi>) {
        match api {
            Some(api) if self.map.len() > INLINE_RESCOPE => {
                if self.pending.is_none() {
                    self.pending = Some(Pending {
                        id: api.rescope(self.map.clone()),
                        gen: self.scope_gen,
                        buffer: Vec::new(),
                        overflow: false,
                        rebuild: false,
                    });
                }
                // Else the answer in flight is rescoped when it lands.
            }
            _ => {
                let view = self.view.clone();
                self.map_mut().rescope(&view);
            }
        }
    }

    #[cfg(test)]
    /// Puts the debounced live rows into the map when due; false while they
    /// still wait for the shared map (the Map's row build holds it), so the
    /// caller does not start another build that would hold it again (U9:
    /// a tree tick that kept touching the Map livelocked the replay).
    pub fn tick(&mut self, now: Instant) -> bool {
        self.tick_with(now, None)
    }

    /// [`Tree::tick`] with the engine (QA-2255: a map shared too long is
    /// copied off the UI thread, never here).
    pub fn tick_with(&mut self, now: Instant, api: Option<&dyn TargetApi>) -> bool {
        if self.due.is_some_and(|d| d <= now) {
            let applied = self.apply_replay(api, true);
            self.due = None;
            if !applied {
                self.due = Some(now + ROWS_DEBOUNCE);
            }
            return applied;
        }
        true
    }

    /// The Map's discovered endpoints (U8): the engine puts them into a
    /// copy of the map off the UI thread (QA-2201: 100 000 of them took
    /// 718 ms inline in a debug build), and again into every map a rebuild
    /// brings. Without an engine (tests) they go in here.
    pub fn discover_found(
        &mut self,
        found: Arc<hexe_core::surface::SurfaceExtras>,
        api: Option<&dyn TargetApi>,
    ) {
        if found.discovered.is_empty() && self.found.is_none() {
            return;
        }
        self.found = Some(found);
        self.found_due = true;
        if self.pending.is_none() {
            self.send_found(api);
        }
    }

    /// Sends the discovered endpoints to the engine (or puts them in here
    /// without one).
    fn send_found(&mut self, api: Option<&dyn TargetApi>) {
        let Some(found) = self.found.clone() else {
            self.found_due = false;
            return;
        };
        self.found_due = false;
        if let Some(id) = api.and_then(|a| a.discover(self.map.clone(), found.clone())) {
            self.pending = Some(Pending {
                id,
                gen: self.scope_gen,
                buffer: Vec::new(),
                overflow: false,
                rebuild: false,
            });
            return;
        }
        let keys: Vec<NodeKey> = found
            .discovered
            .iter()
            .map(|d| (d.origin.clone(), d.path.clone()))
            .collect();
        self.discover(keys);
    }

    /// Adds URLs a tool found (`origin`, path) as not-requested `◌` nodes
    /// (L6), kept across rebuilds; the first [`MAX_DISCOVERED`] only.
    pub fn discover(&mut self, found: impl IntoIterator<Item = NodeKey>) {
        let mut new = Vec::new();
        for k in found {
            if self.discovered.len() + new.len() >= MAX_DISCOVERED {
                break;
            }
            if self.discovered_set.insert(k.clone()) {
                new.push(k);
            }
        }
        if new.is_empty() {
            return;
        }
        // A rebuild in flight puts every one back when it lands.
        if self.pending.is_none() || Arc::strong_count(&self.map) == 1 {
            let view = self.view.clone();
            let map = self.map_mut();
            for (o, p) in &new {
                map.discover(o, p, &view);
            }
            self.due = None;
        }
        self.discovered.extend(new);
    }

    /// The node of `path` under `origin` (Show in Site map from a
    /// discovered URL), added as a `◌` node if the map has none; `None` if
    /// it could not be added (the map is full).
    pub fn discover_path(&mut self, origin: &Origin, path: &str) -> Option<NodeId> {
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let path = if path == "/" { "" } else { path };
        if self.map.locate(origin, path).is_none() {
            self.discover([(origin.clone(), path.to_owned())]);
        }
        self.map.locate(origin, path)
    }

    /// Applies a filter toggle.
    pub fn toggle_filter(&mut self, t: TreeToggle) {
        self.filter.toggle(t);
        self.due = None;
    }

    /// Sets the filter text.
    pub fn set_text(&mut self, text: &str) {
        if self.filter.text != text {
            self.filter.text = text.to_owned();
            self.due = None;
        }
    }

    /// Forgets the map (tests and a cleared history before the rebuild).
    #[cfg(test)]
    pub fn set_map(&mut self, map: SiteMap) {
        self.map = Arc::new(map);
        self.map_gen += 1;
        self.loaded = true;
        self.due = None;
    }

    /// The map as an `Arc` (for a rescope request).
    #[cfg(test)]
    pub fn shared_map(&self) -> Arc<SiteMap> {
        self.map.clone()
    }
}
