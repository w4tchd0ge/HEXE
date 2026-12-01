//! Pivot providers (design 5.11): "entities with component X offer action
//! Y". A provider declares the components it needs; the registry asks every
//! provider whose requirements an entity meets and collects the rows.
//!
//! Providers may be third-party code, so each call runs under
//! [`crate::contain`]: a panic costs that provider its rows and disables it,
//! never the session.
//!
//! **The environment (EG5).** A provider runs under the world's read lock,
//! synchronously, so it can never query a store itself. What the built-in
//! providers need besides the world (the scope, the service-action
//! catalogue, the asset row of a host, a finding's request, bounded history
//! counts) reaches them through a [`PivotEnv`]: the caller fetches what the
//! environment was asked for **off the lock**, answers it, and asks the
//! providers again ([`PivotEnv::wanted`], [`PivotEnv::answer`]). A provider
//! is a pure function of the world and the environment, so asking twice
//! gives the same rows with the counts filled in.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::component::CompName;
use super::entity::EntityId;
use super::World;
use crate::contain::contained;
use crate::graph::derive::{Caps, Orchestration};
use crate::graph::edge::Count;
use crate::graph::node::NodeId;
use crate::graph::pivot::HistoryFilter;
use crate::graph::Pivot;
use crate::history::HistoryId;
use crate::scope::SharedScope;

/// Most history counts one environment collects (a provider asking for
/// more gets rows without a count).
pub const MAX_WANTED_COUNTS: usize = 64;

/// What a provider may read while it builds pivots.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PivotCx<'a> {
    /// The world, read-only.
    pub world: &'a World,
    /// What the caller supplies besides the world (EG5); `None` for a
    /// caller that has no stores at hand (rows then come without counts).
    pub env: Option<&'a PivotEnv>,
}

impl<'a> PivotCx<'a> {
    /// A context over `world` alone.
    pub fn new(world: &'a World) -> Self {
        Self { world, env: None }
    }

    /// A context over `world` with an environment.
    pub fn with_env(world: &'a World, env: &'a PivotEnv) -> Self {
        Self {
            world,
            env: Some(env),
        }
    }

    /// The bounded count of `filter`'s rows (probing `cap + 1`), if the
    /// caller answered it; otherwise records the wish and gives `None`.
    pub fn count(&self, filter: &HistoryFilter, cap: usize) -> Option<Count> {
        self.env.and_then(|env| env.count(filter, cap))
    }
}

/// The asset rows of the host a pivot stands on, read by the caller.
pub type AssetRows = (crate::assets::Host, Vec<crate::assets::Service>);

/// What the caller of the providers supplies besides the world (EG5): the
/// read-only context the store-backed pivot rows need. Nothing in it can
/// send, scan or run anything; Orchestrate rows are still gated through
/// [`crate::scope`] by the provider, never through the world's markers.
#[derive(Default)]
pub struct PivotEnv {
    /// The caps every count and sample keeps to.
    pub caps: Caps,
    /// The project scope (gates Orchestrate rows exactly as the store
    /// derivation did).
    pub scope: Option<SharedScope>,
    /// The service-action catalogue and tool availability (M9c).
    pub orchestration: Option<Orchestration>,
    /// The node as the user addressed it (its spelling names the rows:
    /// `→ requests to shop.example`); `None`: the entity's own key.
    pub subject: Option<NodeId>,
    /// The asset host row (and its TCP/UDP services) of the host or port
    /// the pivots stand on, as the store returned it.
    pub asset: Option<AssetRows>,
    /// The history row the finding the pivots stand on names.
    pub finding_row: Option<HistoryId>,
    counts: Mutex<Counts>,
}

#[derive(Default)]
struct Counts {
    answered: Vec<(HistoryFilter, usize, Count)>,
    wanted: Vec<(HistoryFilter, usize)>,
}

impl fmt::Debug for PivotEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PivotEnv")
            .field("caps", &self.caps)
            .field("scope", &self.scope.is_some())
            .field("orchestration", &self.orchestration)
            .field("subject", &self.subject)
            .field("asset", &self.asset.is_some())
            .field("finding_row", &self.finding_row)
            .finish_non_exhaustive()
    }
}

impl PivotEnv {
    /// An environment with these caps and nothing else.
    pub fn new(caps: Caps) -> Self {
        Self {
            caps,
            ..Self::default()
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Counts> {
        // A poisoned lock only means a provider panicked mid-call (contained).
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The answered count of `filter` at `cap`; records it as wanted when
    /// it has no answer yet.
    pub fn count(&self, filter: &HistoryFilter, cap: usize) -> Option<Count> {
        let mut counts = self.lock();
        if let Some((_, _, n)) = counts
            .answered
            .iter()
            .find(|(f, c, _)| *c == cap && f == filter)
        {
            return Some(*n);
        }
        let known = counts.wanted.iter().any(|(f, c)| *c == cap && f == filter);
        if !known && counts.wanted.len() < MAX_WANTED_COUNTS {
            counts.wanted.push((filter.clone(), cap));
        }
        None
    }

    /// The counts asked for and not answered yet (the wishes are cleared).
    pub fn wanted(&self) -> Vec<(HistoryFilter, usize)> {
        std::mem::take(&mut self.lock().wanted)
    }

    /// Answers a count.
    pub fn answer(&self, filter: HistoryFilter, cap: usize, count: Count) {
        let mut counts = self.lock();
        if !counts
            .answered
            .iter()
            .any(|(f, c, _)| *c == cap && *f == filter)
        {
            counts.answered.push((filter, cap, count));
        }
    }

    /// The node as addressed, if any.
    pub fn subject(&self) -> Option<&NodeId> {
        self.subject.as_ref()
    }
}

/// A source of pivot rows for entities that have certain components.
pub trait PivotProvider: Send + Sync {
    /// A stable id for logs and failure reports (`builtin.host`, a plugin id).
    fn id(&self) -> &str;

    /// The components an entity must have for this provider to be asked.
    /// Empty: every entity.
    fn requires(&self) -> &[CompName];

    /// The pivots this provider offers on `id`.
    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot>;
}

/// A provider whose call panicked (and was contained).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFailure {
    /// The provider's id.
    pub provider: String,
    /// The panic message, first line.
    pub message: String,
}

/// One registered provider and whether a panic disabled it.
struct Entry {
    provider: Arc<dyn PivotProvider>,
    disabled: AtomicBool,
}

/// The registered pivot providers, asked in registration order.
///
/// A clone shares the providers **and** their disabled flags with the
/// registry it was cloned from (EG5: the engine's readers ask the world
/// task's own registry, plugins' adapter included, through a clone taken
/// once its providers are registered; a provider a panic disabled is
/// disabled for both). Providers registered on one after the clone are not
/// seen by the other.
#[derive(Default, Clone)]
pub struct PivotRegistry {
    entries: Vec<Arc<Entry>>,
}

impl fmt::Debug for PivotRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PivotRegistry")
            .field("providers", &self.entries.len())
            .finish()
    }
}

impl PivotRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a provider (asked after those already registered).
    pub fn register(&mut self, provider: Arc<dyn PivotProvider>) {
        self.entries.push(Arc::new(Entry {
            provider,
            disabled: AtomicBool::new(false),
        }));
    }

    /// Number of registered providers.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no provider is registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The pivots of every enabled provider whose required components `id`
    /// has, in registration order, plus the providers that panicked on this
    /// call (each is disabled from then on).
    pub fn pivots(&self, world: &World, id: EntityId) -> (Vec<Pivot>, Vec<ProviderFailure>) {
        self.pivots_in(PivotCx::new(world), id)
    }

    /// [`Self::pivots`] with the context `cx` (EG5: with an environment).
    pub fn pivots_in(&self, cx: PivotCx<'_>, id: EntityId) -> (Vec<Pivot>, Vec<ProviderFailure>) {
        let (lists, failures) = self.pivots_by_provider(cx, id);
        (lists.into_iter().flatten().collect(), failures)
    }

    /// [`Self::pivots_in`], one row list per provider that offered rows, in
    /// registration order (EG5: the caller places a later provider's rows
    /// at the end of their group, after the earlier ones).
    pub fn pivots_by_provider(
        &self,
        cx: PivotCx<'_>,
        id: EntityId,
    ) -> (Vec<Vec<Pivot>>, Vec<ProviderFailure>) {
        let world = cx.world;
        let mut rows: Vec<Vec<Pivot>> = Vec::new();
        let mut failures = Vec::new();
        if !world.is_alive(id) {
            return (rows, failures);
        }
        for entry in &self.entries {
            if entry.disabled.load(Ordering::Relaxed) {
                continue;
            }
            // `requires` and `id` are provider code too: contain them all.
            let call = contained(|| {
                let provider = &entry.provider;
                let wanted = provider
                    .requires()
                    .iter()
                    .all(|name| world.has_named(id, name.as_str()));
                wanted.then(|| provider.pivots(&cx, id))
            });
            match call {
                Ok(Some(found)) if !found.is_empty() => rows.push(found),
                Ok(Some(_)) => {}
                Ok(None) => {}
                Err(message) => {
                    entry.disabled.store(true, Ordering::Relaxed);
                    let provider = contained(|| entry.provider.id().to_owned())
                        .unwrap_or_else(|_| "?".to_owned());
                    failures.push(ProviderFailure { provider, message });
                }
            }
        }
        (rows, failures)
    }
}
