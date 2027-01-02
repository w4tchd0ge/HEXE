//! Entity graph (M9, EG5): the engine side of [`EngineHandle::graph`].
//!
//! The graph is the engine's in-memory world ([`hexe_core::graph::world`]),
//! read through [`WorldGraph`]; the store is asked only for what the world
//! never holds (requests, values, JWTs, insertion points, sessions). This
//! API never touches SQLite or the world lock on the UI thread: every call
//! returns a [`RequestId`] at once and answers later with one
//! [`EngineNotice::Entity`] carrying an [`EntityReply`] (or the error text,
//! worded for a toast). Each call spawns its read with the project's
//! stores, scope, world and the world task's live pivot providers
//! (built-ins plus every loaded plugin's), off the UI thread (rule 5).

use std::future::Future;
use std::sync::Arc;

use hexe_core::graph::view::{
    EditPart, EditState, EntityCard, EntityEdit, EntityEnrichment, EntityFocus, EntityNode,
    EntityRef, WorldGraph,
};
use hexe_core::graph::world::PivotRegistry;
use hexe_core::graph::{CredRef, GraphResult, NodeId, Orchestration, Pivot};
use hexe_core::history::{HistoryId, HistoryStore};

use super::notice::{EngineNotice, RequestId};
use super::EngineHandle;

/// Request-id access to the entity graph ([`EngineHandle::graph`]). Every
/// method returns at once and answers with one [`EngineNotice::Entity`].
#[derive(Debug, Clone, Copy)]
pub struct GraphApi<'a> {
    handle: &'a EngineHandle,
}

/// What a world read-API request produced, delivered as
/// [`EngineNotice::Entity`]. Every variant that reads counts from the
/// world says whether the world was still `building` (counts are lower
/// bounds then).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityReply {
    // QA-2773 (ST0.c): the Graph view was this read's one caller; the
    // engine API and its tests stay (the agent surface may use it).
    #[allow(dead_code)]
    /// [`GraphApi::entity_focus`].
    Focus(Box<EntityFocus>),
    // QA-2773 (ST0.c): the Graph view was this read's one caller; the
    // engine API and its tests stay (the agent surface may use it).
    #[allow(dead_code)]
    /// [`GraphApi::entity_roots`].
    Roots {
        /// Entry nodes.
        nodes: Vec<EntityNode>,
        /// The world was still building.
        building: bool,
    },
    /// [`GraphApi::entity_pivots`] (and the selection's,
    /// [`EngineHandle::entity_select_pivots`]).
    Pivots {
        /// The ref the pivots are for.
        entity: EntityRef,
        /// Its pivots.
        pivots: Vec<Pivot>,
        /// The menu title when the ref says nothing (a finding's `F-N`).
        title: Option<String>,
        /// The world was still building.
        building: bool,
    },
    /// [`GraphApi::entity_card`].
    Card {
        /// The ref asked about.
        entity: EntityRef,
        /// The card (carries `building`).
        card: Box<EntityCard>,
    },
    /// [`GraphApi::entity_enrich`]; `None` when the row is gone.
    Enrich {
        /// The request.
        id: HistoryId,
        /// Its enrichment (carries `building`).
        enrichment: Option<EntityEnrichment>,
    },
    /// [`GraphApi::entity_edit_load`] and the edits (EG5b): the entity's
    /// tags and whole note, after the edit when there was one.
    Edited {
        /// The ref edited.
        entity: EntityRef,
        /// Its tags and note now.
        state: Box<EditState>,
    },
}

impl<'a> GraphApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    /// Whether a history store is open (the graph needs at least that).
    pub fn available(&self) -> bool {
        self.handle.inner.history.is_some()
    }

    /// Spawns `f` with a [`GraphCtx`] over the project stores, scope, world
    /// and live pivot providers, answering with [`EngineNotice::Entity`].
    /// `orchestrate` attaches the service-action catalogue (M9c) so a host
    /// or service offers concrete Orchestrate rows; every other call skips
    /// it and its tool probe. Also hands back the task (the card's slot
    /// aborts a superseded one).
    fn spawn<F, Fut>(&self, orchestrate: bool, f: F) -> (RequestId, tokio::task::JoinHandle<()>)
    where
        F: FnOnce(GraphCtx) -> Fut + Send + 'static,
        Fut: Future<Output = GraphResult<EntityReply>> + Send + 'static,
    {
        let request = self.handle.next_request();
        let ctx = GraphCtx::of(&self.handle.inner);
        let inner = Arc::clone(&self.handle.inner);
        let ui = self.handle.inner.ui.clone();
        let task = tokio::spawn(async move {
            let result = match ctx {
                Some(mut ctx) => {
                    // M9c: the orchestration catalogue, off the UI thread,
                    // from the same registry + availability cache the Run ▸
                    // menu uses (no parallel runner). The example project
                    // runs no external tool, so its cards offer none.
                    if orchestrate && inner.example.is_none() {
                        ctx.orchestration = build_orchestration(&inner).await;
                    }
                    f(ctx).await.map_err(|e| e.to_string())
                }
                None => Err("the entity graph is not available".to_owned()),
            };
            ui.deliver(EngineNotice::Entity { request, result }).await;
        });
        (request, task)
    }

    // QA-2773 (ST0.c): the Graph view was this read's one caller; the
    // engine API and its tests stay (the agent surface may use it).
    #[allow(dead_code)]
    /// Focuses a ref: view, neighbours, pivots, enrichment, facets and the
    /// card facts the Graph view shows.
    pub fn entity_focus(&self, entity: EntityRef) -> RequestId {
        let orchestrate = entity_orchestrates(&entity);
        self.spawn(orchestrate, move |ctx| async move {
            let focus = ctx.world_graph().focus(&entity).await?;
            Ok(EntityReply::Focus(Box::new(focus)))
        })
        .0
    }

    // QA-2773 (ST0.c): the Graph view was this read's one caller; the
    // engine API and its tests stay (the agent surface may use it).
    #[allow(dead_code)]
    /// Entry nodes: one per host entity.
    pub fn entity_roots(&self) -> RequestId {
        self.spawn(false, move |ctx| async move {
            let g = ctx.world_graph();
            let nodes = g.roots().await?;
            Ok(EntityReply::Roots {
                nodes,
                building: g.building(),
            })
        })
        .0
    }

    /// The pivots of a ref, through the world's pivot providers (plugins'
    /// rows included).
    pub fn entity_pivots(&self, entity: EntityRef) -> RequestId {
        let orchestrate = entity_orchestrates(&entity);
        self.spawn(orchestrate, move |ctx| async move {
            let g = ctx.world_graph();
            let pivots = g.pivots(&entity).await?;
            // UA2 (CONV-20): a finding is titled by its `F-N`, not its UUID.
            let title = match entity.to_node() {
                Some(NodeId::Finding(_)) => g.resolve(&entity).await?.node.detail,
                _ => None,
            };
            Ok(EntityReply::Pivots {
                entity,
                pivots,
                title,
                building: g.building(),
            })
        })
        .0
    }

    /// One ref's card (U9, `map.md` §7): every section, bounded, in one
    /// call. A newer card request **aborts** the one in flight (a moved
    /// selection never pays for the old node's card); the UI keeps the last
    /// card on screen until the new one lands and drops a stale answer by
    /// its request id.
    pub fn entity_card(&self, entity: EntityRef) -> RequestId {
        let orchestrate = entity_orchestrates(&entity);
        let (request, task) = self.spawn(orchestrate, move |ctx| async move {
            let card = ctx.world_graph().card(&entity).await?;
            Ok(EntityReply::Card {
                entity,
                card: Box::new(card),
            })
        });
        let mut slot = self
            .handle
            .inner
            .card_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(old) = slot.replace(task) {
            old.abort();
        }
        request
    }

    /// A request's reverse enrichment (spec P3/P4, QA-1246): the muted
    /// `derived ·` readout of the Proxy/Recast request detail.
    pub fn entity_enrich(&self, id: HistoryId) -> RequestId {
        self.spawn(false, move |ctx| async move {
            let enrichment = match ctx.history.get(id).await? {
                Some(_) => Some(ctx.world_graph().enrich(id).await?),
                None => None,
            };
            Ok(EntityReply::Enrich { id, enrichment })
        })
        .0
    }
}

/// Tags and notes (EG5b, spec `docs/ux/entity-graph.md` P5b). Every call
/// answers with one [`EngineNotice::Entity`] carrying
/// [`EntityReply::Edited`] or the refusal worded for the dialog. An edit is
/// planned and applied by the world task (the one writer,
/// `WorldSlot::submit`) against the world as it is then, and saved through
/// the EG3 overlay; every view sees it through the usual `GraphChanged`
/// refresh. Nothing here takes the world lock on the UI thread, and nothing
/// reads the keychain: a note is the user's own text.
impl GraphApi<'_> {
    /// The entity's tags and whole note, for an edit dialog to open on (or
    /// why it takes none: a request, a finding, the overlay unavailable).
    // The app opens a dialog on one part (`entity_edit_open`); tests read
    // the whole state.
    #[cfg(test)]
    pub fn entity_edit_load(&self, entity: EntityRef) -> RequestId {
        self.edit(entity, Ask::Load(None))
    }

    /// [`Self::entity_edit_load`] for a dialog that edits `part`: refused
    /// with the reason when that part's saved row is one this build keeps
    /// untouched (QA-EG5b-1), so the dialog never opens on a value it
    /// could not save.
    pub fn entity_edit_open(&self, entity: EntityRef, part: EditPart) -> RequestId {
        self.edit(entity, Ask::Load(Some(part)))
    }

    /// Adds `tag` (as typed: folded to lower case and checked).
    pub fn entity_tag_add(&self, entity: EntityRef, tag: String) -> RequestId {
        self.edit(entity, Ask::Edit(EntityEdit::TagAdd(tag)))
    }

    /// Takes `tag` (as stored) off.
    pub fn entity_tag_remove(&self, entity: EntityRef, tag: String) -> RequestId {
        self.edit(entity, Ask::Edit(EntityEdit::TagRemove(tag)))
    }

    /// Replaces the note; an empty `text` removes it.
    pub fn entity_note_set(&self, entity: EntityRef, text: String) -> RequestId {
        self.edit(entity, Ask::Edit(EntityEdit::NoteSet(text)))
    }

    /// Runs `edit` after every edit sent before it. Each call used to be
    /// its own task that submitted to the world inbox whenever it got to
    /// run, so under load `tag_remove "one"` could be planned before the
    /// `tag_add "one"` sent ahead of it (`Tag not set`). The order is fixed
    /// here, at the call: each edit takes the previous one's "done" end
    /// and leaves its own, and its task starts by waiting for that. A load
    /// goes through the same chain, so it sees the edits sent before it.
    fn edit(&self, entity: EntityRef, edit: Ask) -> RequestId {
        let request = self.handle.next_request();
        let inner = Arc::clone(&self.handle.inner);
        let ui = self.handle.inner.ui.clone();
        let (done, mine) = tokio::sync::oneshot::channel::<()>();
        let before = self
            .handle
            .inner
            .edit_chain
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(mine);
        tokio::spawn(async move {
            if let Some(before) = before {
                // Resolves when the edit before is done; an error is its
                // task ending without saying so, which frees the turn too.
                let _ = before.await;
            }
            let named = match &edit {
                Ask::Edit(EntityEdit::TagAdd(tag)) => Some(tag.clone()),
                _ => None,
            };
            let result = run_edit(&inner, &entity, edit).await;
            // TAGS: one list of names for the Map and the requests.
            if let Some(tag) = named.filter(|_| result.is_ok()) {
                super::tags::note_map_tag(&inner, tag).await;
            }
            let result = result.map(|state| EntityReply::Edited {
                entity,
                state: Box::new(state),
            });
            // Applied (or refused): the next edit may be planned.
            drop(done);
            ui.deliver(EngineNotice::Entity { request, result }).await;
        });
        request
    }
}

/// What a [`GraphApi::edit`] call asks for.
enum Ask {
    /// The state, for a dialog on this part (`None`: any).
    Load(Option<EditPart>),
    /// This edit.
    Edit(EntityEdit),
}

/// Reads or edits `entity`'s tags and note, off the UI thread.
async fn run_edit(
    inner: &super::Inner,
    entity: &EntityRef,
    edit: Ask,
) -> Result<EditState, String> {
    if inner.history.is_none() {
        return Err("the entity graph is not available".to_owned());
    }
    // Spec P5b: while the overlay is unavailable nothing would be saved,
    // so the edit is refused with the reason (the rest of the graph works).
    if let Some(why) = inner.world.overlay_unavailable() {
        return Err(format!("Tags and notes are not saved here · {why}"));
    }
    // Review fix: until the overlay's load has been decided (the world
    // task's start, a rebuild's first moment) it may still turn out
    // unavailable, and an edit applied then would show as saved while
    // nothing is written. Once loaded it stays loaded for the session.
    if !inner.world.shared().coverage().overlay.is_loaded() {
        return Err("Tags and notes are still loading · try again".to_owned());
    }
    let edit = match edit {
        Ask::Load(part) => {
            // Read by the world task, in the inbox's order: an edit answers
            // when it is planned, a moment before its commands are applied,
            // so a read of the shared world right after an edit's answer
            // could still show the state before it (a tag just removed).
            let (tx, rx) = tokio::sync::oneshot::channel();
            let r = entity.clone();
            let queued = inner.world.submit_covered(move |world, coverage| {
                let state = match part {
                    Some(part) => {
                        hexe_core::graph::view::edit_state_for(world, &coverage.overlay, &r, part)
                    }
                    None => hexe_core::graph::view::edit_state(world, &r),
                };
                let _ = tx.send(state.map_err(|e| e.to_string()));
                hexe_core::graph::world::Commands::new()
            });
            if !queued {
                return Err("The graph is busy · try again".to_owned());
            }
            return rx
                .await
                .unwrap_or_else(|_| Err("The graph stopped before answering".to_owned()));
        }
        Ask::Edit(edit) => edit,
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let r = entity.clone();
    // QA-EG5b-1: planned with the overlay's coverage in the same lock, so an
    // edit of a row the overlay keeps untouched is refused before anything
    // changes (the world never holds a value that is not saved).
    let queued =
        inner.world.submit_covered(
            move |world, coverage| match hexe_core::graph::view::plan_edit(
                world,
                &coverage.overlay,
                &r,
                &edit,
            ) {
                Ok((commands, state)) => {
                    let _ = tx.send(Ok(state));
                    commands
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    hexe_core::graph::world::Commands::new()
                }
            },
        );
    if !queued {
        return Err("The graph is busy · try again".to_owned());
    }
    // A plan dropped unrun (the project closing) drops its sender.
    rx.await
        .unwrap_or_else(|_| Err("The graph stopped before saving".to_owned()))
}

/// Only a host or a service derives Orchestrate rows (M9c); any other ref
/// skips the catalogue and its tool probe (QA-2262: a request or finding
/// pivot paid a version-probe round it never used).
fn entity_orchestrates(entity: &EntityRef) -> bool {
    entity
        .to_node()
        .is_some_and(|n| matches!(n, NodeId::Host(_) | NodeId::Service { .. }))
}

/// How long a host or service derivation waits for tool probes before it
/// goes on with what is cached (QA-2262: a cold or slow `--version` must
/// not hold a pivot menu or a card on `loading…` for seconds).
pub(super) const ORCHESTRATION_WAIT: std::time::Duration = std::time::Duration::from_millis(400);

/// Builds the M9c orchestration catalogue from the engine's action slot: the
/// loaded registry plus the availability of every tool it names (probed once,
/// then cached — the same probe the Run ▸ menu uses). `None` when no action is
/// loaded, so a host/service node falls back to the generic nav pivot. A
/// probe still running after [`ORCHESTRATION_WAIT`] keeps running on its own
/// task (it fills the cache for the next ask); this answer uses the cache,
/// and [`EngineNotice::ToolsChecked`] follows when the probe ends, so the
/// card asks again (QA-2979: its rows stayed "not checked yet").
async fn build_orchestration(inner: &Arc<super::Inner>) -> Option<Orchestration> {
    let registry = inner.actions.registry();
    if registry.actions().is_empty() {
        return None;
    }
    let tools: Vec<_> = registry.tools().cloned().collect();
    let mut probe = {
        let inner = Arc::clone(inner);
        let tools = tools.clone();
        tokio::spawn(async move { inner.actions.tool_availability(tools).await })
    };
    let availability = match tokio::time::timeout(ORCHESTRATION_WAIT, &mut probe).await {
        Ok(Ok(a)) => a,
        Ok(Err(_)) => inner.actions.cached_availability(&tools),
        Err(_) => {
            let ui = inner.ui.clone();
            tokio::spawn(async move {
                if probe.await.is_ok() {
                    ui.deliver(EngineNotice::ToolsChecked).await;
                }
            });
            inner.actions.cached_availability(&tools)
        }
    };
    Some(Orchestration::new(registry, availability))
}

/// Builds the graph's credential references from the project's keychain
/// references: the opaque key is the credential id, the hosts its host hints.
/// The detail is `kind · who` (never a secret: the keychain holds it).
pub(super) fn cred_refs(refs: &[hexe_core::creds::CredentialRef]) -> Vec<CredRef> {
    refs.iter()
        .map(|c| {
            let who = c.who();
            let detail = if who.is_empty() || who == "—" {
                c.kind.as_str().to_owned()
            } else {
                format!("{} · {who}", c.kind.as_str())
            };
            CredRef {
                key: c.id.to_string(),
                label: c.label.clone(),
                hosts: c.hosts.clone(),
                detail,
            }
        })
        .collect()
}

/// Owned stores, scope, world and pivot providers for one spawned read
/// (history always present).
pub(super) struct GraphCtx {
    history: HistoryStore,
    findings: Option<hexe_core::findings::FindingsStore>,
    assets: Option<hexe_core::assets::AssetStore>,
    scope: hexe_core::scope::SharedScope,
    /// QA-1214: the project's keychain-backed credential references, from
    /// the last-seen snapshot (synchronous, never blocks).
    creds: Vec<CredRef>,
    orchestration: Option<Orchestration>,
    /// The engine's in-memory world, built from these stores (EG2).
    world: Arc<hexe_core::graph::SharedWorld>,
    /// The world task's pivot providers: built-ins and the plugins'
    /// adapter (EG6), the very registry the task holds.
    pivots: Arc<PivotRegistry>,
}

impl GraphCtx {
    /// The context of the engine's project, without a catalogue (the
    /// caller attaches one); `None` without a traffic store.
    pub(super) fn of(inner: &super::Inner) -> Option<Self> {
        Some(Self {
            history: inner.history.clone()?,
            findings: inner.findings.clone(),
            assets: inner.assets.clone(),
            scope: inner.scope.clone(),
            creds: cred_refs(&inner.creds.snapshot().0),
            orchestration: None,
            world: inner.world.shared(),
            pivots: inner.world.pivots(),
        })
    }

    /// The world read API over this context's stores and world.
    pub(super) fn world_graph(&self) -> WorldGraph<'_> {
        let mut g = WorldGraph::new(&self.history, &self.world, &self.pivots)
            .with_scope(self.scope.clone())
            .with_creds(self.creds.clone());
        if let Some(f) = &self.findings {
            g = g.with_findings(f);
        }
        if let Some(a) = &self.assets {
            g = g.with_assets(a);
        }
        if let Some(o) = &self.orchestration {
            g = g.with_orchestration(o.clone());
        }
        g
    }
}

impl EngineHandle {
    /// The entity graph (M9, EG5): the world read API, request-id calls
    /// answered by [`EngineNotice::Entity`].
    pub fn graph(&self) -> GraphApi<'_> {
        GraphApi::new(self)
    }
}

#[cfg(test)]
#[path = "graph_entity_tests.rs"]
mod entity_tests;

#[cfg(test)]
#[path = "graph_edit_tests.rs"]
mod edit_tests;
